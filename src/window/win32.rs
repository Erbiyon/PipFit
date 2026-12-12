use std::ffi::c_void;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tauri::{Runtime, WebviewWindow};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, COLORREF, ERROR_ALREADY_EXISTS, HANDLE, HWND,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowLongPtrW, IsIconic, SetForegroundWindow, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE, HWND_NOTOPMOST,
    HWND_TOPMOST, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_RESTORE, SW_SHOW, WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_THICKFRAME,
};

use crate::error::PipFitError;

const CF_UNICODETEXT_FORMAT: u32 = 13;

/// Extracts the Win32 `HWND` from a Tauri `WebviewWindow` via `raw-window-handle`.
pub fn hwnd_from_window<R: Runtime>(window: &WebviewWindow<R>) -> Result<HWND, PipFitError> {
    let handle = window
        .window_handle()
        .map_err(|err| PipFitError::WindowOp(format!("failed to obtain window handle: {err}")))?;

    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Ok(HWND(win32.hwnd.get() as *mut c_void)),
        other => Err(PipFitError::WindowOp(format!(
            "unsupported raw window handle on Windows: {other:?}"
        ))),
    }
}

/// Toggles `WS_EX_TOPMOST` without stealing focus from a foreground game (`SWP_NOACTIVATE`).
pub fn set_topmost_no_activate(hwnd: HWND, topmost: bool) -> Result<(), PipFitError> {
    let insert_after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };

    // SAFETY: `hwnd` is a valid live window handle obtained from the active Tauri window.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    }
    .map_err(|err| PipFitError::WindowOp(format!("SetWindowPos topmost failed: {err}")))
}

/// Toggles mouse click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`) without activating the window.
/// Removing `WS_EX_LAYERED` when disabled keeps DWM presentation overhead clean.
pub fn set_click_through(hwnd: HWND, enabled: bool, opacity: u8) -> Result<(), PipFitError> {
    // SAFETY: `hwnd` is a valid live window handle; GWL_EXSTYLE read/write occurs on the UI thread.
    unsafe {
        let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let next = if enabled {
            current | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0
        } else {
            current & !(WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0)
        };

        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);

        if enabled {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), opacity, LWA_ALPHA).map_err(|err| {
                PipFitError::WindowOp(format!("SetLayeredWindowAttributes failed: {err}"))
            })?;
        }

        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
        .map_err(|err| PipFitError::WindowOp(format!("SetWindowPos click-through failed: {err}")))?;
    }

    Ok(())
}

/// Ensures `WS_THICKFRAME` remains present on borderless compact windows so edge resizing works.
pub fn ensure_resizable_frame(hwnd: HWND) {
    // SAFETY: `hwnd` is a valid live window handle.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if (style & WS_THICKFRAME.0) == 0 {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (style | WS_THICKFRAME.0) as isize);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// Reads plain Unicode text (`CF_UNICODETEXT`) from the Windows clipboard safely.
pub fn read_clipboard_text() -> Option<String> {
    // SAFETY: Clipboard handle & HGLOBAL pointer are opened, locked, copied to an owned String,
    // unlocked, and closed strictly within this synchronous scope.
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }

        let result = (|| -> Option<String> {
            let handle: HANDLE = GetClipboardData(CF_UNICODETEXT_FORMAT).ok()?;
            let hglobal = windows::Win32::Foundation::HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }

            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();

        let _ = CloseClipboard();
        result
    }
}

const SINGLE_INSTANCE_MUTEX_NAME: &str = "Local\\PipFit_SingleInstance_Mutex";

/// Owns a Windows named mutex preventing concurrent PipFit instances from colliding
/// on `%LOCALAPPDATA%\PipFit\UserData`.
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// Acquires the default PipFit single-instance mutex. Returns `Ok(None)` if another
    /// PipFit instance is already running.
    pub fn acquire_default() -> Result<Option<Self>, PipFitError> {
        Self::acquire_named(SINGLE_INSTANCE_MUTEX_NAME)
    }

    /// Acquires a named Windows mutex. Returns `Ok(None)` if `ERROR_ALREADY_EXISTS`.
    pub fn acquire_named(name: &str) -> Result<Option<Self>, PipFitError> {
        let hname = HSTRING::from(name);
        // SAFETY: `hname` is a valid null-terminated UTF-16 string; returned handle is owned
        // and closed in `Drop`.
        let handle = unsafe { CreateMutexW(None, false, &hname) }.map_err(|err| {
            PipFitError::WindowOp(format!("CreateMutexW({name}) failed: {err}"))
        })?;

        let last_err = unsafe { GetLastError() };
        if last_err == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Ok(None);
        }

        Ok(Some(Self { handle }))
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: `self.handle` is uniquely owned by this guard and not yet closed.
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// Brings an existing `HWND` to the foreground (used before showing native popup menus).
pub fn focus_hwnd(hwnd: HWND) {
    // SAFETY: `hwnd` is a valid live window handle.
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Restores and brings an already-running PipFit window to the foreground.
pub fn focus_existing_pipfit_window() {
    // SAFETY: `FindWindowW` searches top-level windows by title `"PipFit"`.
    unsafe {
        if let Ok(hwnd) = FindWindowW(None, w!("PipFit")) {
            if !hwnd.0.is_null() {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                } else {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                }
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SingleInstanceGuard;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn single_instance_guard_enforces_exclusivity_until_dropped() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let mutex_name = format!("Local\\PipFit_Test_Mutex_{nanos}");

        let first = SingleInstanceGuard::acquire_named(&mutex_name)
            .expect("first acquire should succeed");
        assert!(first.is_some(), "first instance must acquire mutex");

        let second = SingleInstanceGuard::acquire_named(&mutex_name)
            .expect("second acquire should not error");
        assert!(second.is_none(), "second instance must see ERROR_ALREADY_EXISTS");

        drop(first);

        let third = SingleInstanceGuard::acquire_named(&mutex_name)
            .expect("acquire after drop should succeed");
        assert!(third.is_some(), "mutex must be released when guard drops");
    }
}
