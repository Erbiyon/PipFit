use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, Runtime};
use tracing::{info, warn};

use crate::error::PipFitError;
use crate::gaming_mode::GamingModeController;
use crate::hotkeys::HotkeyController;
use crate::menu::MenuSyncHandles;
use crate::state::{load_state, save_state_atomic, AppState, Preferences};
use crate::tray::{tooltip_for_mode, TRAY_ID};
use crate::webview::MAIN_WINDOW_LABEL;
use crate::window::WindowController;

pub const OPACITY_PRESETS: &[(u8, &str)] = &[
    (255, "100% (Opaque)"),
    (230, "90% (Default)"),
    (204, "80%"),
    (179, "70%"),
    (128, "50%"),
];

pub const COMPACT_SIZE_PRESETS: &[(u32, u32, &str)] = &[
    (640, 360, "Small (640x360)"),
    (800, 450, "Medium (800x450)"),
    (960, 540, "Large (960x540)"),
];

/// Maps any persisted opacity value to the closest preset for menu checkmark display.
pub fn nearest_opacity_preset(opacity: u8) -> u8 {
    OPACITY_PRESETS
        .iter()
        .map(|&(val, _)| val)
        .min_by_key(|&val| val.abs_diff(opacity))
        .unwrap_or(230)
}

/// Returns `(w, h)` when the given bounds match a built-in Compact Size Preset.
pub fn matching_compact_preset(width: u32, height: u32) -> Option<(u32, u32)> {
    COMPACT_SIZE_PRESETS
        .iter()
        .find(|&&(w, h, _)| w == width && h == height)
        .map(|&(w, h, _)| (w, h))
}

/// Manages runtime settings actions: editing `state.json`, opening logs, reloading
/// configuration/hotkeys from disk, and resetting preferences to defaults.
pub struct SettingsController {
    shared_state: Arc<Mutex<AppState>>,
    state_path: PathBuf,
    log_dir: PathBuf,
}

impl SettingsController {
    pub fn new(shared_state: Arc<Mutex<AppState>>, state_path: PathBuf, log_dir: PathBuf) -> Self {
        Self {
            shared_state,
            state_path,
            log_dir,
        }
    }

    /// Flushes `state.json` to disk and opens it in Notepad for editing hotkeys or bounds.
    pub fn open_config_file(&self) -> Result<(), PipFitError> {
        if let Ok(guard) = self.shared_state.lock() {
            save_state_atomic(&self.state_path, &guard)?;
        }

        info!(path = %self.state_path.display(), "opening state.json in Notepad");
        Command::new("notepad.exe")
            .arg(&self.state_path)
            .spawn()
            .map_err(|err| PipFitError::WindowOp(format!("failed to launch Notepad: {err}")))?;
        Ok(())
    }

    /// Opens `%LOCALAPPDATA%\PipFit\logs` in Windows Explorer.
    pub fn open_logs_folder(&self) -> Result<(), PipFitError> {
        std::fs::create_dir_all(&self.log_dir).map_err(|source| PipFitError::CreateDir {
            path: self.log_dir.clone(),
            source,
        })?;

        info!(dir = %self.log_dir.display(), "opening logs folder in Explorer");
        Command::new("explorer.exe")
            .arg(&self.log_dir)
            .spawn()
            .map_err(|err| PipFitError::WindowOp(format!("failed to launch Explorer: {err}")))?;
        Ok(())
    }

    /// Reloads `preferences` (including custom `hotkeys`, `click_through_opacity`,
    /// `gaming_mode`, and `global_hotkeys_enabled`) from `state.json` without restarting.
    pub fn reload_from_disk<R: Runtime>(&self, app: &AppHandle<R>) -> Result<AppState, PipFitError> {
        let disk_state = load_state(&self.state_path);
        let prefs = disk_state.preferences.clone();

        {
            let mut guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
            guard.preferences = prefs.clone();
        }

        self.apply_preferences_runtime(app, &prefs)?;
        info!("reloaded preferences and hotkeys from state.json");

        let snapshot = self
            .shared_state
            .lock()
            .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?
            .clone();
        Ok(snapshot)
    }

    /// Resets `preferences` (hotkeys, opacity, gaming mode, global hotkeys toggle) to defaults,
    /// saves `state.json`, and updates all active runtime subsystems and menus.
    pub fn reset_to_defaults<R: Runtime>(&self, app: &AppHandle<R>) -> Result<AppState, PipFitError> {
        let defaults = Preferences::default();

        {
            let mut guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
            guard.preferences = defaults.clone();
            save_state_atomic(&self.state_path, &guard)?;
        }

        self.apply_preferences_runtime(app, &defaults)?;
        info!("reset PipFit preferences to defaults");

        let snapshot = self
            .shared_state
            .lock()
            .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?
            .clone();
        Ok(snapshot)
    }

    fn apply_preferences_runtime<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        prefs: &Preferences,
    ) -> Result<(), PipFitError> {
        if let Some(gm) = app.try_state::<GamingModeController>() {
            gm.set_enabled(prefs.gaming_mode)?;
        }

        if let Some(hk) = app.try_state::<HotkeyController>() {
            hk.reload_bindings(app, prefs.global_hotkeys_enabled);
        }

        if let (Some(win_ctrl), Some(window)) = (
            app.try_state::<WindowController>(),
            app.get_webview_window(MAIN_WINDOW_LABEL),
        ) {
            if let Err(err) =
                win_ctrl.set_click_through_opacity(app, &window, prefs.click_through_opacity)
            {
                warn!(error = %err, "failed to apply click-through opacity during settings sync");
            }
            win_ctrl.sync_chrome(app, &window);
        }

        if let Some(tray) = app.tray_by_id(TRAY_ID) {
            let _ = tray.set_tooltip(Some(tooltip_for_mode(prefs.gaming_mode)));
        }

        let compact_bounds = self
            .shared_state
            .lock()
            .map(|g| g.window.compact_bounds)
            .ok();

        if let Some(sync) = app.try_state::<MenuSyncHandles<R>>() {
            sync.sync_gaming_mode(prefs.gaming_mode);
            sync.sync_global_hotkeys(prefs.global_hotkeys_enabled);
            sync.sync_opacity(prefs.click_through_opacity);
            if let Some(bounds) = compact_bounds {
                sync.sync_compact_preset(bounds.width, bounds.height);
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        matching_compact_preset, nearest_opacity_preset, COMPACT_SIZE_PRESETS, OPACITY_PRESETS,
    };

    #[test]
    fn opacity_presets_include_default_and_map_nearest_values() {
        assert!(OPACITY_PRESETS.iter().any(|&(v, _)| v == 230));
        assert_eq!(nearest_opacity_preset(230), 230);
        assert_eq!(nearest_opacity_preset(255), 255);
        assert_eq!(nearest_opacity_preset(200), 204);
        assert_eq!(nearest_opacity_preset(100), 128);
    }

    #[test]
    fn compact_size_presets_match_16_9_and_ignore_custom_bounds() {
        assert_eq!(COMPACT_SIZE_PRESETS.len(), 3);
        assert_eq!(matching_compact_preset(640, 360), Some((640, 360)));
        assert_eq!(matching_compact_preset(800, 450), Some((800, 450)));
        assert_eq!(matching_compact_preset(960, 540), Some((960, 540)));
        assert_eq!(matching_compact_preset(700, 400), None);
    }
}
