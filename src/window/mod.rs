pub mod compact_bar;
pub mod monitor;
pub mod titlebar;
pub mod win32;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};
use tracing::{info, warn};

use crate::error::PipFitError;
use crate::gaming_mode::GamingModeController;
use crate::state::{save_state_atomic, AppState, WindowBounds};
use crate::window::compact_bar::{CompactBar, CompactBarAction, CompactBarMode};
use crate::window::titlebar::{TitleBar, TitleBarAction, TitleBarStateSnapshot};

/// Coordinates window mode transitions (Always-on-Top, Borderless Compact Mode,
/// Click-Through Overlay), integrated single-row TitleBar, and DPI-aware multi-monitor placement.
pub struct WindowController {
    shared_state: Arc<Mutex<AppState>>,
    state_path: PathBuf,
    click_through: AtomicBool,
    reclaiming_compact_fullscreen: AtomicBool,
    can_go_back: AtomicBool,
    can_go_forward: AtomicBool,
    pre_click_through_topmost: Mutex<Option<bool>>,
    compact_bar: CompactBar,
    titlebar: TitleBar,
}

impl WindowController {
    pub fn new(shared_state: Arc<Mutex<AppState>>, state_path: PathBuf) -> Self {
        Self {
            shared_state,
            state_path,
            click_through: AtomicBool::new(false),
            reclaiming_compact_fullscreen: AtomicBool::new(false),
            can_go_back: AtomicBool::new(false),
            can_go_forward: AtomicBool::new(false),
            pre_click_through_topmost: Mutex::new(None),
            compact_bar: CompactBar::new(),
            titlebar: TitleBar::new(),
        }
    }

    pub fn is_click_through(&self) -> bool {
        self.click_through.load(Ordering::Acquire)
    }

    pub fn is_compact_mode(&self) -> bool {
        self.shared_state
            .lock()
            .map(|g| g.window.compact_mode)
            .unwrap_or(false)
    }

    /// Updates cached `CanGoBack` / `CanGoForward` navigation flags from WebView2 events
    /// and repaints the integrated TitleBar icons when changed.
    pub fn update_navigation_state<R: Runtime>(
        &self,
        window: &WebviewWindow<R>,
        can_back: bool,
        can_forward: bool,
    ) {
        let prev_back = self.can_go_back.swap(can_back, Ordering::AcqRel);
        let prev_fwd = self.can_go_forward.swap(can_forward, Ordering::AcqRel);
        if prev_back != can_back || prev_fwd != can_forward {
            self.refresh_titlebar_visual(window);
        }
    }

    /// Reclaims Borderless Compact Mode window bounds after `tauri-runtime-wry`'s built-in
    /// `ContainsFullScreenElementChanged` handler asynchronously sets OS monitor fullscreen.
    pub fn reclaim_compact_from_fullscreen<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        window: &WebviewWindow<R>,
    ) {
        if self
            .reclaiming_compact_fullscreen
            .swap(true, Ordering::AcqRel)
        {
            return;
        }

        let (is_compact, compact_bounds, is_topmost) = self
            .shared_state
            .lock()
            .map(|g| (g.window.compact_mode, g.window.compact_bounds, g.window.always_on_top))
            .unwrap_or((false, WindowBounds::default_compact(), false));

        if is_compact {
            let _ = window.set_fullscreen(false);
            let (monitors, primary) = monitor::enumerate_work_areas();
            let validated = monitor::validate_bounds_for_monitors(compact_bounds, &monitors, primary);
            apply_physical_bounds(window, validated);
            if let Ok(hwnd) = win32::hwnd_from_window(window) {
                win32::ensure_resizable_frame(hwnd);
                let _ = win32::set_topmost_no_activate(hwnd, is_topmost || self.is_click_through());
            }
            self.sync_chrome(app, window);
            info!(
                ?validated,
                "contained YouTube HTML5 fullscreen inside Borderless Compact Mode"
            );
        }

        self.reclaiming_compact_fullscreen
            .store(false, Ordering::Release);
    }

    /// Applies persisted startup bounds validated against currently attached monitors,
    /// as well as persisted Borderless Compact Mode and Always-on-Top states.
    pub fn apply_validated_startup_bounds<R: Runtime>(
        window: &WebviewWindow<R>,
        state: &AppState,
    ) {
        let is_compact = state.window.compact_mode;
        let is_maximized = state.window.maximized && !is_compact;
        let target_saved = if is_compact {
            state.window.compact_bounds
        } else {
            state.window.normal_bounds
        };

        let (monitors, primary) = monitor::enumerate_work_areas();
        let validated = monitor::validate_bounds_for_monitors(target_saved, &monitors, primary);

        if !is_maximized {
            apply_physical_bounds(window, validated);
        }

        if let Ok(hwnd) = win32::hwnd_from_window(window) {
            win32::ensure_resizable_frame(hwnd);
            if state.window.always_on_top {
                if let Err(err) = win32::set_topmost_no_activate(hwnd, true) {
                    warn!(error = %err, "failed to apply startup always-on-top");
                }
            }
        }
    }

    /// Toggles Always-on-Top (`WS_EX_TOPMOST`) without stealing foreground focus.
    pub fn toggle_always_on_top<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        window: &WebviewWindow<R>,
    ) -> Result<bool, PipFitError> {
        let next = {
            let mut guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
            guard.window.always_on_top = !guard.window.always_on_top;
            guard.window.always_on_top
        };

        let hwnd = win32::hwnd_from_window(window)?;
        win32::set_topmost_no_activate(hwnd, next)?;
        self.sync_chrome(app, window);
        self.persist_if_not_gaming_mode(app);
        info!(always_on_top = next, "toggled Always-on-Top");
        Ok(next)
    }

    /// Toggles Borderless Compact Mode (frameless, resizable window that triggers YouTube's
    /// responsive compact layout without any script injection).
    pub fn toggle_compact_mode<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        window: &WebviewWindow<R>,
    ) -> Result<bool, PipFitError> {
        let current_bounds = read_current_physical_bounds(window);
        let is_minimized = window.is_minimized().unwrap_or(false);
        let is_maximized = window.is_maximized().unwrap_or(false);

        let (next_compact, target_bounds, is_video_url) = {
            let mut guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;

            let was_compact = guard.window.compact_mode;
            if !is_minimized && !is_maximized && !window.is_fullscreen().unwrap_or(false) {
                if let Some(bounds) = current_bounds {
                    if was_compact {
                        guard.window.compact_bounds = bounds;
                    } else {
                        guard.window.normal_bounds = bounds;
                    }
                }
            }

            let next = !was_compact;
            guard.window.compact_mode = next;
            let raw_target = if next {
                guard.window.compact_bounds
            } else {
                guard.window.normal_bounds
            };
            let is_video = crate::webview::controls::is_youtube_video_url(&guard.last_url);
            (next, raw_target, is_video)
        };

        let (monitors, primary) = monitor::enumerate_work_areas();
        let validated = monitor::validate_bounds_for_monitors(target_bounds, &monitors, primary);

        if window.is_fullscreen().unwrap_or(false) {
            let _ = window.set_fullscreen(false);
        }
        if is_maximized {
            let _ = window.unmaximize();
        }
        apply_physical_bounds(window, validated);

        if let Ok(hwnd) = win32::hwnd_from_window(window) {
            win32::ensure_resizable_frame(hwnd);
        }

        self.sync_chrome(app, window);
        if next_compact {
            if is_video_url {
                crate::webview::controls::sync_video_fullscreen_for_compact(window, true);
            }
        } else {
            crate::webview::controls::sync_video_fullscreen_for_compact(window, false);
        }
        self.persist_if_not_gaming_mode(app);
        info!(compact_mode = next_compact, "toggled Borderless Compact Mode");
        Ok(next_compact)
    }

    /// Toggles mouse Click-Through Overlay mode (`WS_EX_LAYERED | WS_EX_TRANSPARENT`).
    /// Click-Through forces Always-on-Top while active and restores prior topmost state on exit.
    /// Never persisted across restarts so the app always launches interactive.
    pub fn toggle_click_through<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        window: &WebviewWindow<R>,
    ) -> Result<bool, PipFitError> {
        let next = !self.is_click_through();
        let (opacity, current_topmost) = {
            let guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
            (
                guard.preferences.click_through_opacity.max(64),
                guard.window.always_on_top,
            )
        };

        let hwnd = win32::hwnd_from_window(window)?;

        if next {
            if let Ok(mut prev_guard) = self.pre_click_through_topmost.lock() {
                *prev_guard = Some(current_topmost);
            }
            win32::set_topmost_no_activate(hwnd, true)?;
            win32::set_click_through(hwnd, true, opacity)?;
        } else {
            win32::set_click_through(hwnd, false, 255)?;
            let restore_topmost = self
                .pre_click_through_topmost
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .unwrap_or(current_topmost);
            win32::set_topmost_no_activate(hwnd, restore_topmost)?;
        }

        self.click_through.store(next, Ordering::Release);
        self.sync_chrome(app, window);
        info!(click_through = next, "toggled Click-Through Overlay");
        Ok(next)
    }

    /// Resets the window out of Compact/Maximized/Click-Through modes and centers it
    /// cleanly on the primary monitor's work area (`1280x760` clamped to display bounds).
    pub fn reset_to_primary_center<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        window: &WebviewWindow<R>,
    ) -> Result<(), PipFitError> {
        if self.is_click_through() {
            let _ = self.toggle_click_through(app, window);
        }

        let (_, primary) = monitor::enumerate_work_areas();
        let default_normal = WindowBounds::default_normal();
        let target = if let Some(p) = primary {
            let w = default_normal.width.min(p.width).max(monitor::MIN_WINDOW_WIDTH.min(p.width));
            let h = default_normal.height.min(p.height).max(monitor::MIN_WINDOW_HEIGHT.min(p.height));
            WindowBounds {
                x: p.x + ((p.width as i32 - w as i32) / 2).max(0),
                y: p.y + ((p.height as i32 - h as i32) / 2).max(0),
                width: w,
                height: h,
            }
        } else {
            default_normal
        };

        if window.is_fullscreen().unwrap_or(false) {
            let _ = window.set_fullscreen(false);
        }
        if window.is_maximized().unwrap_or(false) {
            let _ = window.unmaximize();
        }
        apply_physical_bounds(window, target);

        if let Ok(mut guard) = self.shared_state.lock() {
            guard.window.compact_mode = false;
            guard.window.maximized = false;
            guard.window.normal_bounds = target;
        }

        self.sync_chrome(app, window);
        crate::webview::controls::sync_video_fullscreen_for_compact(window, false);
        self.persist_if_not_gaming_mode(app);
        info!(?target, "reset window position to primary monitor center");
        Ok(())
    }

    /// Snaps the window cleanly into a corner of the monitor currently containing it,
    /// reserving top clearance when the floating `CompactBar` is visible.
    pub fn snap_to_corner<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        window: &WebviewWindow<R>,
        corner: monitor::SnapCorner,
    ) -> Result<(), PipFitError> {
        if window.is_fullscreen().unwrap_or(false) {
            let _ = window.set_fullscreen(false);
        }
        if window.is_maximized().unwrap_or(false) {
            let _ = window.unmaximize();
        }

        let current_bounds = read_current_physical_bounds(window);
        let (is_compact, fallback_bounds) = {
            let guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
            let fb = if guard.window.compact_mode {
                guard.window.compact_bounds
            } else {
                guard.window.normal_bounds
            };
            (guard.window.compact_mode, fb)
        };

        let base = current_bounds.unwrap_or(fallback_bounds);
        let (monitors, primary) = monitor::enumerate_work_areas();
        let target = if let Some(work_area) = monitor::monitor_for_bounds(base, &monitors, primary) {
            let scale = window.scale_factor().unwrap_or(1.0).clamp(1.0, 4.0);
            let margin = (12.0 * scale).round() as i32;
            monitor::compute_corner_snap_bounds(base, corner, work_area, margin, margin)
        } else {
            base
        };

        apply_physical_bounds(window, target);
        if let Ok(hwnd) = win32::hwnd_from_window(window) {
            win32::ensure_resizable_frame(hwnd);
        }

        if let Ok(mut guard) = self.shared_state.lock() {
            guard.window.maximized = false;
            if is_compact {
                guard.window.compact_bounds = target;
            } else {
                guard.window.normal_bounds = target;
            }
        }

        self.sync_chrome(app, window);
        self.persist_if_not_gaming_mode(app);
        info!(?corner, ?target, "snapped window to monitor corner");
        Ok(())
    }

    /// Updates Click-Through overlay opacity (`64..=255`) and applies it immediately if
    /// Click-Through mode is currently active.
    pub fn set_click_through_opacity<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        window: &WebviewWindow<R>,
        opacity: u8,
    ) -> Result<u8, PipFitError> {
        let clamped = opacity.max(64);
        {
            let mut guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
            guard.preferences.click_through_opacity = clamped;
        }

        if self.is_click_through() {
            let hwnd = win32::hwnd_from_window(window)?;
            win32::set_click_through(hwnd, true, clamped)?;
        }

        self.persist_if_not_gaming_mode(app);
        info!(opacity = clamped, "updated click-through overlay opacity");
        Ok(clamped)
    }

    /// Updates the Borderless Compact Mode preset size and resizes immediately if Compact
    /// Mode is currently active.
    pub fn apply_compact_preset<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        window: &WebviewWindow<R>,
        width: u32,
        height: u32,
    ) -> Result<(), PipFitError> {
        let (is_compact, target_bounds) = {
            let mut guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
            guard.window.compact_bounds.width = width.max(monitor::MIN_WINDOW_WIDTH);
            guard.window.compact_bounds.height = height.max(monitor::MIN_WINDOW_HEIGHT);
            (guard.window.compact_mode, guard.window.compact_bounds)
        };

        if is_compact {
            let (monitors, primary) = monitor::enumerate_work_areas();
            let validated = monitor::validate_bounds_for_monitors(target_bounds, &monitors, primary);
            apply_physical_bounds(window, validated);
            self.sync_chrome(app, window);
        }

        self.persist_if_not_gaming_mode(app);
        info!(width, height, is_compact, "applied compact size preset");
        Ok(())
    }

    fn titlebar_snapshot<R: Runtime>(&self, window: &WebviewWindow<R>) -> TitleBarStateSnapshot {
        let (gaming_mode, always_on_top, compact_mode) = self
            .shared_state
            .lock()
            .map(|g| {
                (
                    g.preferences.gaming_mode,
                    g.window.always_on_top,
                    g.window.compact_mode,
                )
            })
            .unwrap_or((false, false, false));

        let is_fullscreen = window.is_fullscreen().unwrap_or(false);
        let is_maximized = window.is_maximized().unwrap_or(false);
        let click_through = self.is_click_through();
        TitleBarStateSnapshot {
            visible: !compact_mode && !is_fullscreen && !click_through,
            gaming_mode,
            always_on_top,
            compact_mode,
            click_through,
            maximized: is_maximized,
            can_go_back: self.can_go_back.load(Ordering::Acquire),
            can_go_forward: self.can_go_forward.load(Ordering::Acquire),
        }
    }

    #[cfg(windows)]
    pub fn init_titlebar<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        window: &WebviewWindow<R>,
        controller: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
    ) {
        let Ok(owner_hwnd) = win32::hwnd_from_window(window) else {
            return;
        };
        let snapshot = self.titlebar_snapshot(window);
        let scale = window.scale_factor().unwrap_or(1.0);
        let app_handle = app.clone();

        self.titlebar.attach(owner_hwnd, controller, snapshot, scale, move |action| {
            let app_for_main = app_handle.clone();
            let _ = app_handle.run_on_main_thread(move || match action {
                TitleBarAction::OpenSubmenu {
                    kind,
                    anchor_x,
                    anchor_y,
                } => {
                    if let (Some(win_ctrl), Some(win)) = (
                        app_for_main.try_state::<WindowController>(),
                        app_for_main.get_webview_window(crate::webview::MAIN_WINDOW_LABEL),
                    ) {
                        let state_copy = win_ctrl
                            .shared_state
                            .lock()
                            .map(|g| g.clone())
                            .unwrap_or_default();
                        if let Err(err) = crate::menu::show_titlebar_dropdown(
                            &app_for_main,
                            &win,
                            &state_copy,
                            win_ctrl.is_click_through(),
                            kind,
                            anchor_x,
                            anchor_y,
                        ) {
                            warn!(error = %err, "failed to open titlebar dropdown menu");
                        }
                    }
                }
                TitleBarAction::GoBack => {
                    crate::hotkeys::execute_action(
                        &app_for_main,
                        crate::hotkeys::HotkeyAction::Back,
                    );
                }
                TitleBarAction::GoForward => {
                    crate::hotkeys::execute_action(
                        &app_for_main,
                        crate::hotkeys::HotkeyAction::Forward,
                    );
                }
                TitleBarAction::Reload => {
                    crate::hotkeys::execute_action(
                        &app_for_main,
                        crate::hotkeys::HotkeyAction::Reload,
                    );
                }
                TitleBarAction::ToggleGamingMode => {
                    crate::hotkeys::execute_action(
                        &app_for_main,
                        crate::hotkeys::HotkeyAction::GamingMode,
                    );
                }
                TitleBarAction::ToggleAlwaysOnTop => {
                    crate::hotkeys::execute_action(
                        &app_for_main,
                        crate::hotkeys::HotkeyAction::AlwaysOnTop,
                    );
                }
                TitleBarAction::ToggleCompactMode => {
                    crate::hotkeys::execute_action(
                        &app_for_main,
                        crate::hotkeys::HotkeyAction::CompactMode,
                    );
                }
                TitleBarAction::ToggleClickThrough => {
                    crate::hotkeys::execute_action(
                        &app_for_main,
                        crate::hotkeys::HotkeyAction::ClickThrough,
                    );
                }
                TitleBarAction::Minimize => {
                    if let Some(win) =
                        app_for_main.get_webview_window(crate::webview::MAIN_WINDOW_LABEL)
                    {
                        let _ = win.minimize();
                    }
                }
                TitleBarAction::ToggleMaximize => {
                    if let Some(win) =
                        app_for_main.get_webview_window(crate::webview::MAIN_WINDOW_LABEL)
                    {
                        if win.is_maximized().unwrap_or(false) {
                            let _ = win.unmaximize();
                        } else {
                            let _ = win.maximize();
                        }
                    }
                }
                TitleBarAction::Close => {
                    if let Some(win) =
                        app_for_main.get_webview_window(crate::webview::MAIN_WINDOW_LABEL)
                    {
                        let _ = win.close();
                    }
                }
            });
        });
    }

    pub fn sync_chrome<R: Runtime>(&self, app: &AppHandle<R>, window: &WebviewWindow<R>) {
        #[cfg(windows)]
        if let Ok(owner_hwnd) = win32::hwnd_from_window(window) {
            let snapshot = self.titlebar_snapshot(window);
            let scale = window.scale_factor().unwrap_or(1.0);
            self.titlebar.sync(owner_hwnd, snapshot, scale);
        }
        self.sync_compact_bar(app, window);
    }

    /// Lightweight visual repaint for `WindowEvent::Resized` (host layout is already handled
    /// synchronously by the `WM_SIZE` subclass without triggering extra resize events).
    pub fn refresh_titlebar_visual<R: Runtime>(&self, window: &WebviewWindow<R>) {
        #[cfg(windows)]
        {
            let snapshot = self.titlebar_snapshot(window);
            let scale = window.scale_factor().unwrap_or(1.0);
            self.titlebar.refresh_visual_state(snapshot, scale);
        }
    }

    /// Synchronizes visibility, topmost Z-order, mode, and position of the native Win32
    /// floating handle (`Move | Menu | Normal` in Compact Mode, `Move | Menu | Unlock`
    /// while Click-Through Overlay is active).
    pub fn sync_compact_bar<R: Runtime>(&self, app: &AppHandle<R>, window: &WebviewWindow<R>) {
        let (is_compact, is_topmost) = self
            .shared_state
            .lock()
            .map(|g| (g.window.compact_mode, g.window.always_on_top))
            .unwrap_or((false, false));

        let click_through = self.is_click_through();
        let is_minimized = window.is_minimized().unwrap_or(false);
        let is_fullscreen = window.is_fullscreen().unwrap_or(false);
        let visible = (is_compact || click_through) && !is_minimized && !is_fullscreen;
        let topmost = is_topmost || click_through;
        let mode = if click_through {
            CompactBarMode::ClickThrough
        } else {
            CompactBarMode::Compact
        };
        let scale = window.scale_factor().unwrap_or(1.0);

        #[cfg(windows)]
        if let Ok(owner_hwnd) = win32::hwnd_from_window(window) {
            let app_handle = app.clone();
            self.compact_bar.sync_visibility_and_position(
                owner_hwnd,
                visible,
                topmost,
                mode,
                scale,
                move |action| {
                    let app_for_main = app_handle.clone();
                    let _ = app_handle.run_on_main_thread(move || match action {
                        CompactBarAction::OpenMenu => {
                            if let (Some(win_ctrl), Some(win)) = (
                                app_for_main.try_state::<WindowController>(),
                                app_for_main.get_webview_window(crate::webview::MAIN_WINDOW_LABEL),
                            ) {
                                let snapshot = win_ctrl
                                    .shared_state
                                    .lock()
                                    .map(|g| g.clone())
                                    .unwrap_or_default();
                                if let Err(err) = crate::menu::show_popup_menu(
                                    &app_for_main,
                                    &win,
                                    &snapshot,
                                    win_ctrl.is_click_through(),
                                ) {
                                    warn!(error = %err, "failed to open compact bar popup menu");
                                }
                            }
                        }
                        CompactBarAction::ExitCompact => {
                            crate::hotkeys::execute_action(
                                &app_for_main,
                                crate::hotkeys::HotkeyAction::CompactMode,
                            );
                        }
                        CompactBarAction::DisableClickThrough => {
                            if app_for_main
                                .try_state::<WindowController>()
                                .is_some_and(|w| w.is_click_through())
                            {
                                crate::hotkeys::execute_action(
                                    &app_for_main,
                                    crate::hotkeys::HotkeyAction::ClickThrough,
                                );
                            }
                        }
                    });
                },
            );
        }
    }

    fn persist_if_not_gaming_mode<R: Runtime>(&self, app: &AppHandle<R>) {
        let gaming_active = app
            .try_state::<GamingModeController>()
            .is_some_and(|gm| gm.is_active());
        if gaming_active {
            return;
        }

        if let Ok(guard) = self.shared_state.lock() {
            if let Err(err) = save_state_atomic(&self.state_path, &guard) {
                warn!(error = %err, "failed to persist window state");
            }
        }
    }
}

fn apply_physical_bounds<R: Runtime>(window: &WebviewWindow<R>, bounds: WindowBounds) {
    if let Err(err) = window.set_size(PhysicalSize::new(bounds.width, bounds.height)) {
        warn!(error = %err, "failed to apply physical window size");
    }
    if let Err(err) = window.set_position(PhysicalPosition::new(bounds.x, bounds.y)) {
        warn!(error = %err, "failed to apply physical window position");
    }
}

fn read_current_physical_bounds<R: Runtime>(window: &WebviewWindow<R>) -> Option<WindowBounds> {
    let pos = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    Some(WindowBounds {
        x: pos.x,
        y: pos.y,
        width: size.width.max(monitor::MIN_WINDOW_WIDTH),
        height: size.height.max(monitor::MIN_WINDOW_HEIGHT),
    })
}
