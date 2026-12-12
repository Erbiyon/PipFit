pub mod monitor;
pub mod win32;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};
use tracing::{info, warn};

use crate::error::PipFitError;
use crate::gaming_mode::GamingModeController;
use crate::state::{save_state_atomic, AppState, WindowBounds};

/// Coordinates window mode transitions (Always-on-Top, Borderless Compact Mode,
/// Click-Through Overlay) and DPI-aware multi-monitor placement.
pub struct WindowController {
    shared_state: Arc<Mutex<AppState>>,
    state_path: PathBuf,
    click_through: AtomicBool,
    pre_click_through_topmost: Mutex<Option<bool>>,
}

impl WindowController {
    pub fn new(shared_state: Arc<Mutex<AppState>>, state_path: PathBuf) -> Self {
        Self {
            shared_state,
            state_path,
            click_through: AtomicBool::new(false),
            pre_click_through_topmost: Mutex::new(None),
        }
    }

    pub fn is_click_through(&self) -> bool {
        self.click_through.load(Ordering::Acquire)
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

        if is_compact {
            if let Err(err) = window.set_decorations(false) {
                warn!(error = %err, "failed to disable decorations for startup compact mode");
            }
        }

        if !is_maximized {
            apply_physical_bounds(window, validated);
        }

        if is_compact {
            if let Ok(hwnd) = win32::hwnd_from_window(window) {
                win32::ensure_resizable_frame(hwnd);
            }
        }

        if state.window.always_on_top {
            if let Ok(hwnd) = win32::hwnd_from_window(window) {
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

        let (next_compact, target_bounds) = {
            let mut guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;

            let was_compact = guard.window.compact_mode;
            if !is_minimized && !is_maximized {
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
            (next, raw_target)
        };

        let (monitors, primary) = monitor::enumerate_work_areas();
        let validated = monitor::validate_bounds_for_monitors(target_bounds, &monitors, primary);

        if is_maximized {
            let _ = window.unmaximize();
        }
        window.set_decorations(!next_compact)?;
        apply_physical_bounds(window, validated);

        if next_compact {
            let hwnd = win32::hwnd_from_window(window)?;
            win32::ensure_resizable_frame(hwnd);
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
            let _ = self.toggle_click_through(window);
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

        if window.is_maximized().unwrap_or(false) {
            let _ = window.unmaximize();
        }
        window.set_decorations(true)?;
        apply_physical_bounds(window, target);

        if let Ok(mut guard) = self.shared_state.lock() {
            guard.window.compact_mode = false;
            guard.window.maximized = false;
            guard.window.normal_bounds = target;
        }

        self.persist_if_not_gaming_mode(app);
        info!(?target, "reset window position to primary monitor center");
        Ok(())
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
