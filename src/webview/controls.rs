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
