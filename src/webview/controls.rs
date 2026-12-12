use std::sync::{Arc, Mutex};

use tauri::{Runtime, WebviewWindow};
use tracing::{info, warn};

use crate::state::validate_youtube_url;
use crate::window::win32;

/// Navigates backward in the WebView2 history stack without JS injection.
pub fn go_back<R: Runtime>(window: &WebviewWindow<R>) {
    #[cfg(windows)]
    let _ = window.with_webview(|platform_webview| {
        if let Ok(core) = unsafe { platform_webview.controller().CoreWebView2() } {
            let mut can_go_back = windows_core::BOOL::from(false);
            if unsafe { core.CanGoBack(&mut can_go_back) }.is_ok() && can_go_back.as_bool() {
                if let Err(err) = unsafe { core.GoBack() } {
                    warn!(error = %err, "WebView2 GoBack failed");
                }
            }
        }
    });
}

/// Navigates forward in the WebView2 history stack without JS injection.
pub fn go_forward<R: Runtime>(window: &WebviewWindow<R>) {
    #[cfg(windows)]
    let _ = window.with_webview(|platform_webview| {
        if let Ok(core) = unsafe { platform_webview.controller().CoreWebView2() } {
            let mut can_go_forward = windows_core::BOOL::from(false);
            if unsafe { core.CanGoForward(&mut can_go_forward) }.is_ok() && can_go_forward.as_bool()
            {
                if let Err(err) = unsafe { core.GoForward() } {
                    warn!(error = %err, "WebView2 GoForward failed");
                }
            }
        }
    });
}

/// Reloads the active YouTube page natively.
pub fn reload<R: Runtime>(window: &WebviewWindow<R>) {
    if let Err(err) = window.reload() {
        warn!(error = %err, "failed to reload WebView2");
    } else {
        info!("reloaded YouTube page");
    }
}

/// Reads the Windows clipboard, validates that it contains an HTTPS YouTube URL,
/// and navigates the single WebView2 instance directly via `ICoreWebView2::Navigate`.
pub fn open_youtube_from_clipboard<R: Runtime>(window: &WebviewWindow<R>) -> bool {
    let Some(raw_text) = win32::read_clipboard_text() else {
        warn!("clipboard does not contain readable Unicode text");
        return false;
    };

    let validated = match validate_youtube_url(&raw_text) {
        Ok(url) => url,
        Err(err) => {
            warn!(error = %err, "clipboard text is not a valid HTTPS YouTube URL");
            return false;
        }
    };

    let target = validated.to_string();
    info!(url = %target, "navigating WebView2 to clipboard YouTube URL");

    #[cfg(windows)]
    let res = window.with_webview(move |platform_webview| {
        if let Ok(core) = unsafe { platform_webview.controller().CoreWebView2() } {
            let hurl = windows_core::HSTRING::from(target.as_str());
            if let Err(err) = unsafe { core.Navigate(&hurl) } {
                warn!(error = %err, "ICoreWebView2::Navigate failed");
            }
        }
    });

    #[cfg(windows)]
    return res.is_ok();

    #[cfg(not(windows))]
    false
}

/// Toggles native WebView2 audio mute (`ICoreWebView2_8::SetIsMuted`) without touching the DOM.
pub fn toggle_mute<R: Runtime>(window: &WebviewWindow<R>) {
    #[cfg(windows)]
    let _ = window.with_webview(|platform_webview| {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
        use windows_core::Interface;

        let Ok(core) = (unsafe { platform_webview.controller().CoreWebView2() }) else {
            return;
        };
        let Ok(core8) = core.cast::<ICoreWebView2_8>() else {
            warn!("ICoreWebView2_8 interface unavailable on current WebView2 runtime");
            return;
        };

        let mut is_muted = windows_core::BOOL::from(false);
        if unsafe { core8.IsMuted(&mut is_muted) }.is_ok() {
            let next = !is_muted.as_bool();
            if let Err(err) = unsafe { core8.SetIsMuted(next) } {
                warn!(error = %err, "ICoreWebView2_8::SetIsMuted failed");
            } else {
                info!(muted = next, "toggled WebView2 mute state");
            }
        }
    });
}

/// Returns `true` if `raw_url` points to a playable YouTube video/live/shorts page
/// where entering HTML5 video-only fullscreen makes sense during Borderless Compact Mode.
pub fn is_youtube_video_url(raw_url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw_url.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host_lower = host.to_ascii_lowercase();
    let path = parsed.path();

    if host_lower == "youtu.be" {
        return !path.trim_matches('/').is_empty();
    }

    let is_youtube_host = matches!(
        host_lower.as_str(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com"
    );
    if !is_youtube_host {
        return false;
    }

    path == "/watch"
        || path.starts_with("/watch/")
        || path.starts_with("/live/")
        || path.starts_with("/shorts/")
}

#[cfg(windows)]
unsafe extern "system" fn find_render_widget_host_proc(
    hwnd: windows::Win32::Foundation::HWND,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows_core::BOOL {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;

    let mut buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut buf);
    if len > 0 {
        let name = String::from_utf16_lossy(&buf[..len as usize]);
        if name == "Chrome_RenderWidgetHostHWND" {
            let out_ptr = lparam.0 as *mut Option<windows::Win32::Foundation::HWND>;
            if !out_ptr.is_null() {
                *out_ptr = Some(hwnd);
            }
            return windows_core::BOOL::from(false);
        }
    }
    windows_core::BOOL::from(true)
}

#[cfg(windows)]
fn find_webview_render_host(
    owner_hwnd: windows::Win32::Foundation::HWND,
) -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;

    let mut found: Option<windows::Win32::Foundation::HWND> = None;
    let out_ptr = (&mut found as *mut Option<windows::Win32::Foundation::HWND>) as isize;
    // SAFETY: `owner_hwnd` is a valid live window handle and `out_ptr` outlives `EnumChildWindows`.
    let _ = unsafe {
        EnumChildWindows(
            Some(owner_hwnd),
            Some(find_render_widget_host_proc),
            LPARAM(out_ptr),
        )
    };
    found
}

/// Synchronizes YouTube's native HTML5 video fullscreen state with Borderless Compact Mode
/// using Win32 key messages (`F` to enter, `Esc` to exit) with zero JS/CSS injection.
pub fn sync_video_fullscreen_for_compact<R: Runtime>(
    window: &WebviewWindow<R>,
    enter_video_only: bool,
) {
    #[cfg(windows)]
    {
        let Ok(owner_hwnd) = win32::hwnd_from_window(window) else {
            return;
        };
        let owner_hwnd_raw = owner_hwnd.0 as isize;

        let _ = window.with_webview(move |platform_webview| {
            use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC;
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                MapVirtualKeyW, MAPVK_VK_TO_VSC,
            };
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP};

            let owner_hwnd = HWND(owner_hwnd_raw as *mut std::ffi::c_void);

            let controller = platform_webview.controller();
            let Ok(core) = (unsafe { controller.CoreWebView2() }) else {
                return;
            };

            let mut is_fullscreen = windows_core::BOOL::from(false);
            if unsafe { core.ContainsFullScreenElement(&mut is_fullscreen) }.is_err() {
                return;
            }
            if enter_video_only == is_fullscreen.as_bool() {
                return;
            }

            if enter_video_only {
                let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
            }

            let Some(target_hwnd) = find_webview_render_host(owner_hwnd) else {
                warn!("Chrome_RenderWidgetHostHWND not found for compact video fullscreen sync");
                return;
            };

            let vk: u16 = if enter_video_only { 0x46 } else { 0x1B };
            let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as isize;
            let lparam_down = LPARAM(1isize | (scan << 16));
            let lparam_up = LPARAM(1isize | (scan << 16) | (1isize << 30) | (1isize << 31));

            let _ = unsafe {
                PostMessageW(
                    Some(target_hwnd),
                    WM_KEYDOWN,
                    WPARAM(usize::from(vk)),
                    lparam_down,
                )
            };
            let _ = unsafe {
                PostMessageW(
                    Some(target_hwnd),
                    WM_KEYUP,
                    WPARAM(usize::from(vk)),
                    lparam_up,
                )
            };
            info!(
                enter_video_only,
                "dispatched native fullscreen key to WebView2 render host"
            );
        });
    }
}

/// Live media playback, mute, volume, and navigation state queried from WebView2 + WASAPI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MediaStatusSnapshot {
    pub is_playing: bool,
    pub is_muted: bool,
    pub volume_percent: Option<u32>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

impl MediaStatusSnapshot {
    pub const fn for_static_tray() -> Self {
        Self {
            is_playing: false,
            is_muted: false,
            volume_percent: None,
            can_go_back: true,
            can_go_forward: true,
        }
    }
}

/// Queries live playback (`IsDocumentPlayingAudio`), mute (`IsMuted`), navigation history
/// (`CanGoBack`/`CanGoForward`), and WASAPI volume percentage without JS injection.
pub fn query_media_status<R: Runtime>(window: &WebviewWindow<R>) -> MediaStatusSnapshot {
    let snapshot = Arc::new(Mutex::new(MediaStatusSnapshot {
        volume_percent: crate::audio::get_pipfit_volume_percent(),
        ..MediaStatusSnapshot::default()
    }));

    #[cfg(windows)]
    {
        let out = Arc::clone(&snapshot);
        let _ = window.with_webview(move |platform_webview| {
            use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
            use windows_core::Interface;

            let Ok(core) = (unsafe { platform_webview.controller().CoreWebView2() }) else {
                return;
            };

            let mut can_back = windows_core::BOOL::from(false);
            let mut can_forward = windows_core::BOOL::from(false);
            let _ = unsafe { core.CanGoBack(&mut can_back) };
            let _ = unsafe { core.CanGoForward(&mut can_forward) };

            let mut is_playing = windows_core::BOOL::from(false);
            let mut is_muted = windows_core::BOOL::from(false);
            if let Ok(core8) = core.cast::<ICoreWebView2_8>() {
                let _ = unsafe { core8.IsDocumentPlayingAudio(&mut is_playing) };
                let _ = unsafe { core8.IsMuted(&mut is_muted) };
            }

            if let Ok(mut guard) = out.lock() {
                guard.is_playing = is_playing.as_bool();
                guard.is_muted = is_muted.as_bool();
                guard.can_go_back = can_back.as_bool();
                guard.can_go_forward = can_forward.as_bool();
            }
        });
    }

    let result = snapshot.lock().map(|g| *g).unwrap_or_default();
    result
}

#[cfg(test)]
mod tests {
    use super::{is_youtube_video_url, MediaStatusSnapshot};

    #[test]
    fn static_tray_snapshot_defaults_allow_navigation() {
        let snap = MediaStatusSnapshot::for_static_tray();
        assert!(!snap.is_playing);
        assert!(!snap.is_muted);
        assert!(snap.volume_percent.is_none());
        assert!(snap.can_go_back);
        assert!(snap.can_go_forward);
    }

    #[test]
    fn youtube_video_url_detection_matches_playback_routes_only() {
        assert!(is_youtube_video_url(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        ));
        assert!(is_youtube_video_url("https://youtu.be/dQw4w9WgXcQ"));
        assert!(is_youtube_video_url("https://www.youtube.com/live/abc123"));
        assert!(is_youtube_video_url("https://www.youtube.com/shorts/abc123"));

        assert!(!is_youtube_video_url("https://www.youtube.com/"));
        assert!(!is_youtube_video_url(
            "https://www.youtube.com/results?search_query=rust"
        ));
        assert!(!is_youtube_video_url("https://example.com/watch?v=123"));
        assert!(!is_youtube_video_url("not a url"));
    }
}
