pub mod controls;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tracing::{debug, error, info, warn};

use crate::error::PipFitError;
use crate::menu::MenuSyncHandles;
use crate::state::{validate_youtube_url, AppState};
use crate::window::WindowController;

pub const MAIN_WINDOW_LABEL: &str = "main";
const RECOVERY_COOLDOWN: Duration = Duration::from_secs(5);
const RECOVERY_WINDOW: Duration = Duration::from_secs(60);
const MAX_RECOVERIES_PER_WINDOW: usize = 3;

/// Bounded crash-recovery rate limiter preventing infinite reload/recreate loops.
pub struct RecoveryLimiter {
    cooldown: Duration,
    window: Duration,
    max_per_window: usize,
    timestamps: VecDeque<Instant>,
}

impl RecoveryLimiter {
    pub fn new(cooldown: Duration, window: Duration, max_per_window: usize) -> Self {
        Self {
            cooldown,
            window,
            max_per_window,
            timestamps: VecDeque::with_capacity(max_per_window),
        }
    }

    pub fn allow_now(&mut self) -> bool {
        self.allow_at(Instant::now())
    }

    pub fn allow_at(&mut self, now: Instant) -> bool {
        while let Some(&front) = self.timestamps.front() {
            if now.saturating_duration_since(front) >= self.window {
                self.timestamps.pop_front();
            } else {
                break;
            }
        }

        if let Some(&last) = self.timestamps.back() {
            if now.saturating_duration_since(last) < self.cooldown {
                return false;
            }
        }

        if self.timestamps.len() >= self.max_per_window {
            return false;
        }

        self.timestamps.push_back(now);
        true
    }
}

/// Shared coordinator managing WebView2 crash recovery state across window recreations.
pub struct RecoveryCoordinator {
    user_data_dir: PathBuf,
    shared_state: Arc<Mutex<AppState>>,
    recovering: AtomicBool,
    limiter: Mutex<RecoveryLimiter>,
}

impl RecoveryCoordinator {
    pub fn new(user_data_dir: PathBuf, shared_state: Arc<Mutex<AppState>>) -> Self {
        Self {
            user_data_dir,
            shared_state,
            recovering: AtomicBool::new(false),
            limiter: Mutex::new(RecoveryLimiter::new(
                RECOVERY_COOLDOWN,
                RECOVERY_WINDOW,
                MAX_RECOVERIES_PER_WINDOW,
            )),
        }
    }

    pub fn is_recovering(&self) -> bool {
        self.recovering.load(Ordering::Acquire)
    }

    fn try_claim_recovery(&self) -> bool {
        self.limiter
            .lock()
            .map(|mut lim| lim.allow_now())
            .unwrap_or(false)
    }
}

/// Conservative WebView2/Chromium arguments that suppress unused Edge shell features
/// and background telemetry without affecting hardware video decoding (VP9/AV1/H.264),
/// Widevine/DRM, sandboxing, web security, or Google authentication.
pub const CONSERVATIVE_BROWSER_ARGS: &str = concat!(
    "--disable-background-networking ",
    "--disable-sync ",
    "--metrics-recording-only ",
    "--disable-features=msEdgeSmartScreen,msEdgeShoppingAssistant,msEdgeCollections,Translate"
);

/// Creates the single PipFit WebView2 window pointing directly to YouTube.
///
/// Architectural invariant: PipFit instantiates strictly ONE WebView2 instance
/// with isolated `UserDataFolder` (`%LOCALAPPDATA%\PipFit\UserData`) and zero
/// injected JavaScript/CSS.
pub fn create_main_window<R: Runtime>(
    app: &AppHandle<R>,
    user_data_dir: PathBuf,
    shared_state: Arc<Mutex<AppState>>,
) -> Result<WebviewWindow<R>, PipFitError> {
    let (start_url, state_snapshot) = {
        let guard = shared_state
            .lock()
            .expect("shared state mutex should not be poisoned");
        (guard.validated_start_url(), guard.clone())
    };
    let bounds = if state_snapshot.window.compact_mode {
        state_snapshot.window.compact_bounds
    } else {
        state_snapshot.window.normal_bounds
    };
    let maximized = state_snapshot.window.maximized && !state_snapshot.window.compact_mode;
    let always_on_top = state_snapshot.window.always_on_top;

    info!(
        url = %start_url,
        user_data_dir = %user_data_dir.display(),
        width = bounds.width,
        height = bounds.height,
        "creating single WebView2 main window"
    );

    let nav_state = Arc::clone(&shared_state);
    let mut builder =
        WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::External(start_url))
            .title("PipFit")
            .decorations(false)
            .min_inner_size(320.0, 200.0)
            .resizable(true)
            .always_on_top(always_on_top)
            .data_directory(user_data_dir)
            .additional_browser_args(CONSERVATIVE_BROWSER_ARGS)
            .on_navigation(move |url| {
                // Allow all navigations (including Google OAuth / YouTube CDN redirects),
                // but only record valid YouTube URLs as `last_url`.
                if validate_youtube_url(url.as_str()).is_ok() {
                    if let Ok(mut guard) = nav_state.lock() {
                        guard.last_url = url.to_string();
                    }
                    debug!(url = %url, "recorded top-level YouTube navigation");
                }
                true
            });

    if maximized {
        builder = builder.maximized(true);
    }

    let window = builder.build()?;

    // Validate and apply persisted bounds against attached monitors (handles multi-monitor
    // coordinates, DPI physical pixels, and disconnected-monitor fallback).
    WindowController::apply_validated_startup_bounds(&window, &state_snapshot);

    #[cfg(windows)]
    attach_windows_webview2_handlers(&window, shared_state)?;

    if let Some(win_ctrl) = app.try_state::<WindowController>() {
        win_ctrl.sync_chrome(app, &window);
    }

    Ok(window)
}

/// Attaches native `ICoreWebView2` event handlers:
/// - `SourceChanged`: tracks YouTube SPA (`history.pushState`) video URL changes without JS injection.
/// - `ProcessFailed`: logs failure kind and performs cooldown-guarded clean recovery.
#[cfg(windows)]
fn attach_windows_webview2_handlers<R: Runtime>(
    window: &WebviewWindow<R>,
    shared_state: Arc<Mutex<AppState>>,
) -> Result<(), PipFitError> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_8, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
    };
    use webview2_com::{
        take_pwstr, ContainsFullScreenElementChangedEventHandler,
        IsDocumentPlayingAudioChangedEventHandler, IsMutedChangedEventHandler,
        NavigationCompletedEventHandler, ProcessFailedEventHandler, SourceChangedEventHandler,
    };
    use windows_core::{Interface, PWSTR};

    let fs_window = window.clone();
    let nav_window = window.clone();
    let recovery_app = window.app_handle().clone();
    let startup_compact = shared_state
        .lock()
        .map(|g| g.window.compact_mode)
        .unwrap_or(false);
    let startup_compact_pending = Arc::new(AtomicBool::new(startup_compact));
    window.with_webview(move |platform_webview| {
        let controller = platform_webview.controller();
        if let Some(win_ctrl) = recovery_app.try_state::<WindowController>() {
            win_ctrl.init_titlebar(&recovery_app, &fs_window, controller.clone());
        }
        let core_webview = match unsafe { controller.CoreWebView2() } {
            Ok(wv) => wv,
            Err(err) => {
                error!(error = %err, "failed to acquire ICoreWebView2 from controller");
                return;
            }
        };

        // 1. Native SPA URL tracking + live Back/Forward button state via SourceChanged.
        let source_state = Arc::clone(&shared_state);
        let source_window = fs_window.clone();
        let source_handler = SourceChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(wv) = sender {
                let mut uri_ptr = PWSTR::null();
                if unsafe { wv.Source(&mut uri_ptr) }.is_ok() {
                    let uri = take_pwstr(uri_ptr);
                    if validate_youtube_url(&uri).is_ok() {
                        if let Ok(mut guard) = source_state.lock() {
                            if guard.last_url != uri {
                                debug!(url = %uri, "recorded YouTube SPA source change");
                                guard.last_url = uri;
                            }
                        }
                    }
                }
                let mut can_back = windows_core::BOOL::from(false);
                let mut can_forward = windows_core::BOOL::from(false);
                let _ = unsafe { wv.CanGoBack(&mut can_back) };
                let _ = unsafe { wv.CanGoForward(&mut can_forward) };
                if let Some(win_ctrl) = source_window.app_handle().try_state::<WindowController>() {
                    win_ctrl.update_navigation_state(
                        &source_window,
                        can_back.as_bool(),
                        can_forward.as_bool(),
                    );
                }
            }
            Ok(())
        }));

        let mut source_token = 0i64;
        if let Err(err) = unsafe { core_webview.add_SourceChanged(&source_handler, &mut source_token) }
        {
            warn!(error = %err, "failed to register ICoreWebView2::SourceChanged handler");
        } else {
            info!("registered native WebView2 SourceChanged handler for SPA URL tracking");
        }

        // 2. Native crash/hang observability and bounded self-healing via ProcessFailed.
        let failed_app = recovery_app.clone();
        let failed_handler = ProcessFailedEventHandler::create(Box::new(move |sender, args| {
            let mut kind = Default::default();
            if let Some(event_args) = args {
                let _ = unsafe { event_args.ProcessFailedKind(&mut kind) };
            }

            error!(
                process_failed_kind = kind.0,
                "WebView2 ProcessFailed event received"
            );

            let coord = failed_app.try_state::<RecoveryCoordinator>();

            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                let allowed = coord.as_ref().is_some_and(|c| c.try_claim_recovery());
                if allowed {
                    if let Some(ref c) = coord {
                        c.recovering.store(true, Ordering::Release);
                    }
                    let app_for_main = failed_app.clone();
                    warn!("WebView2 browser process exited; scheduling main window recreation");
                    let _ = failed_app.run_on_main_thread(move || {
                        if let Some(old_win) = app_for_main.get_webview_window(MAIN_WINDOW_LABEL) {
                            let _ = old_win.close();
                        }
                        if let Some(c) = app_for_main.try_state::<RecoveryCoordinator>() {
                            if let Err(err) = create_main_window(
                                &app_for_main,
                                c.user_data_dir.clone(),
                                Arc::clone(&c.shared_state),
                            ) {
                                error!(error = %err, "failed to recreate WebView2 window after crash");
                            } else {
                                info!("recovered WebView2 window cleanly after browser process exit");
                            }
                            c.recovering.store(false, Ordering::Release);
                        }
                    });
                } else {
                    error!("WebView2 browser process recovery rate-limited; restart required");
                }
                return Ok(());
            }

            let should_reload = kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED
                || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE;

            if should_reload {
                let allowed = coord.as_ref().is_some_and(|c| c.try_claim_recovery());
                if allowed {
                    if let Some(wv) = sender {
                        warn!("attempting clean WebView2 reload after ProcessFailed");
                        if let Err(err) = unsafe { wv.Reload() } {
                            error!(error = %err, "WebView2 Reload failed during recovery");
                        }
                    }
                } else {
                    warn!("suppressing WebView2 reload (recovery cooldown/rate limit active)");
                }
            }

            Ok(())
        }));

        let mut failed_token = 0i64;
        if let Err(err) = unsafe { core_webview.add_ProcessFailed(&failed_handler, &mut failed_token) }
        {
            warn!(error = %err, "failed to register ICoreWebView2::ProcessFailed handler");
        } else {
            info!("registered native WebView2 ProcessFailed recovery handler");
        }

        // 3. Native YouTube HTML5 fullscreen synchronization (zero JS injection).
        let fs_handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(
            move |sender, _args| {
                if let Some(wv) = sender {
                    let mut is_fullscreen = windows_core::BOOL::from(false);
                    if unsafe { wv.ContainsFullScreenElement(&mut is_fullscreen) }.is_ok() {
                        let entering = is_fullscreen.as_bool();
                        let app = fs_window.app_handle();
                        let win_ctrl = app.try_state::<WindowController>();
                        let is_compact = win_ctrl.as_ref().is_some_and(|c| c.is_compact_mode());
                        debug!(
                            fullscreen = entering,
                            compact_mode = is_compact,
                            "WebView2 fullscreen state changed"
                        );
                        // In Borderless Compact Mode, keep YouTube's HTML5 fullscreen element
                        // contained inside the compact borderless window so the floating
                        // CompactBar (`Move | Menu | Normal`) remains visible above the video.
                        if !(is_compact && entering) {
                            if let Err(err) = fs_window.set_fullscreen(entering) {
                                warn!(error = %err, fullscreen = entering, "failed to sync window fullscreen state");
                            }
                        }
                        if let Some(win_ctrl) = win_ctrl {
                            win_ctrl.sync_chrome(app, &fs_window);
                        }
                    }
                }
                Ok(())
            },
        ));

        let mut fs_token = 0i64;
        if let Err(err) = unsafe {
            core_webview.add_ContainsFullScreenElementChanged(&fs_handler, &mut fs_token)
        } {
            warn!(error = %err, "failed to register ICoreWebView2::ContainsFullScreenElementChanged handler");
        } else {
            info!("registered native WebView2 ContainsFullScreenElementChanged handler");
        }

        // 4. Native WebView2 audio state synchronization (zero JS injection / zero polling).
        if let Ok(core8) = core_webview.cast::<ICoreWebView2_8>() {
            let mute_app = recovery_app.clone();
            let mute_handler = IsMutedChangedEventHandler::create(Box::new(move |sender, _args| {
                if let Some(wv) = sender {
                    if let Ok(wv8) = wv.cast::<ICoreWebView2_8>() {
                        let mut muted = windows_core::BOOL::from(false);
                        if unsafe { wv8.IsMuted(&mut muted) }.is_ok() {
                            if let Some(sync) = mute_app.try_state::<MenuSyncHandles<tauri::Wry>>() {
                                sync.sync_muted(muted.as_bool());
                            }
                        }
                    }
                }
                Ok(())
            }));
            let mut mute_token = 0i64;
            if let Err(err) = unsafe { core8.add_IsMutedChanged(&mute_handler, &mut mute_token) } {
                warn!(error = %err, "failed to register ICoreWebView2_8::IsMutedChanged handler");
            } else {
                info!("registered native WebView2 IsMutedChanged handler");
            }

            let play_app = recovery_app.clone();
            let play_handler =
                IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _args| {
                    if let Some(wv) = sender {
                        if let Ok(wv8) = wv.cast::<ICoreWebView2_8>() {
                            let mut playing = windows_core::BOOL::from(false);
                            if unsafe { wv8.IsDocumentPlayingAudio(&mut playing) }.is_ok() {
                                if let Some(sync) =
                                    play_app.try_state::<MenuSyncHandles<tauri::Wry>>()
                                {
                                    sync.sync_playing(playing.as_bool());
                                }
                            }
                        }
                    }
                    Ok(())
                }));
            let mut play_token = 0i64;
            if let Err(err) =
                unsafe { core8.add_IsDocumentPlayingAudioChanged(&play_handler, &mut play_token) }
            {
                warn!(error = %err, "failed to register ICoreWebView2_8::IsDocumentPlayingAudioChanged handler");
            } else {
                info!("registered native WebView2 IsDocumentPlayingAudioChanged handler");
            }
        } else {
            warn!("ICoreWebView2_8 unavailable; live audio menu sync disabled");
        }

        // 5. Startup auto-entry into Video-Only fullscreen when launching in persisted Compact Mode.
        let nav_handler = NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
            let mut is_success = windows_core::BOOL::from(false);
            if let Some(event_args) = args {
                let _ = unsafe { event_args.IsSuccess(&mut is_success) };
            }
            if is_success.as_bool() {
                if let Some(ref wv) = sender {
                    let mut can_back = windows_core::BOOL::from(false);
                    let mut can_forward = windows_core::BOOL::from(false);
                    let _ = unsafe { wv.CanGoBack(&mut can_back) };
                    let _ = unsafe { wv.CanGoForward(&mut can_forward) };
                    if let Some(win_ctrl) = nav_window.app_handle().try_state::<WindowController>()
                    {
                        win_ctrl.update_navigation_state(
                            &nav_window,
                            can_back.as_bool(),
                            can_forward.as_bool(),
                        );
                    }
                }
            }
            if is_success.as_bool() && startup_compact_pending.swap(false, Ordering::AcqRel) {
                if let Some(wv) = sender {
                    let mut uri_ptr = PWSTR::null();
                    if unsafe { wv.Source(&mut uri_ptr) }.is_ok() {
                        let uri = take_pwstr(uri_ptr);
                        let app = nav_window.app_handle();
                        let is_compact = app
                            .try_state::<WindowController>()
                            .is_some_and(|c| c.is_compact_mode());
                        if is_compact && controls::is_youtube_video_url(&uri) {
                            let deferred_app = app.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(1500));
                                let app_for_main = deferred_app.clone();
                                let _ = deferred_app.run_on_main_thread(move || {
                                    if let (Some(win_ctrl), Some(win)) = (
                                        app_for_main.try_state::<WindowController>(),
                                        app_for_main.get_webview_window(MAIN_WINDOW_LABEL),
                                    ) {
                                        if win_ctrl.is_compact_mode() {
                                            controls::sync_video_fullscreen_for_compact(&win, true);
                                        }
                                    }
                                });
                            });
                        }
                    }
                }
            }
            Ok(())
        }));
        let mut nav_token = 0i64;
        if let Err(err) =
            unsafe { core_webview.add_NavigationCompleted(&nav_handler, &mut nav_token) }
        {
            warn!(error = %err, "failed to register ICoreWebView2::NavigationCompleted handler");
        } else {
            info!("registered native WebView2 NavigationCompleted handler");
        }
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{RecoveryLimiter, CONSERVATIVE_BROWSER_ARGS};
    use std::time::{Duration, Instant};

    #[test]
    fn browser_args_never_disable_gpu_sandbox_or_security() {
        let forbidden = [
            "--disable-gpu",
            "--disable-d3d11",
            "--disable-accelerated-video-decode",
            "--no-sandbox",
            "--disable-web-security",
            "--single-process",
            "--renderer-process-limit",
            "--disable-frame-rate-limit",
            "--use-gl=swiftshader",
        ];

        for flag in forbidden {
            assert!(
                !CONSERVATIVE_BROWSER_ARGS.contains(flag),
                "forbidden flag '{flag}' must never appear in CONSERVATIVE_BROWSER_ARGS"
            );
        }
    }

    #[test]
    fn recovery_limiter_enforces_cooldown_and_window_cap() {
        let mut limiter = RecoveryLimiter::new(Duration::from_secs(5), Duration::from_secs(60), 3);
        let t0 = Instant::now();

        assert!(limiter.allow_at(t0), "first recovery allowed");
        assert!(!limiter.allow_at(t0 + Duration::from_secs(2)), "blocked during 5s cooldown");
        assert!(limiter.allow_at(t0 + Duration::from_secs(6)), "second recovery allowed");
        assert!(limiter.allow_at(t0 + Duration::from_secs(12)), "third recovery allowed");
        assert!(!limiter.allow_at(t0 + Duration::from_secs(20)), "fourth within 60s window blocked");
        assert!(
            limiter.allow_at(t0 + Duration::from_secs(61)),
            "allowed again once oldest entry leaves 60s window"
        );
    }
}
