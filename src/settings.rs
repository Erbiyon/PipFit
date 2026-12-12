use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, Runtime};
use tracing::{info, warn};

use crate::error::PipFitError;
use crate::gaming_mode::GamingModeController;
use crate::hotkeys::HotkeyController;
use crate::menu::MenuSyncHandles;
use crate::state::{load_state, save_state_atomic, validate_youtube_url, AppState, Bookmark, Preferences};
use crate::tray::{tooltip_for_mode, TRAY_ID};
use crate::webview::MAIN_WINDOW_LABEL;
use crate::window::WindowController;

pub const MAX_BOOKMARKS: usize = 25;
const MAX_BOOKMARK_TITLE_CHARS: usize = 64;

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

/// Normalizes and inserts or updates a YouTube bookmark in-place.
pub fn upsert_bookmark(
    list: &mut Vec<Bookmark>,
    title: String,
    raw_url: String,
) -> Result<(), PipFitError> {
    let validated = validate_youtube_url(&raw_url)?;
    let url = validated.to_string();

    let clean_title: String = title
        .trim()
        .chars()
        .take(MAX_BOOKMARK_TITLE_CHARS)
        .collect::<String>();
    let final_title = if clean_title.is_empty() {
        "YouTube".to_owned()
    } else {
        clean_title
    };

    if let Some(existing) = list.iter_mut().find(|b| b.url == url) {
        existing.title = final_title;
        return Ok(());
    }

    if list.len() >= MAX_BOOKMARKS {
        list.remove(0);
    }
    list.push(Bookmark {
        title: final_title,
        url,
    });
    Ok(())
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
    /// `gaming_mode`, and `global_hotkeys_enabled`) and `bookmarks` from `state.json` without restarting.
    pub fn reload_from_disk<R: Runtime>(&self, app: &AppHandle<R>) -> Result<AppState, PipFitError> {
        let disk_state = load_state(&self.state_path);
        let prefs = disk_state.preferences.clone();
        let bookmarks = disk_state.bookmarks.clone();

        {
            let mut guard = self
                .shared_state
                .lock()
                .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
            guard.preferences = prefs.clone();
            guard.bookmarks = bookmarks.clone();
        }

        self.apply_preferences_runtime(app, &prefs)?;
        if let Some(sync) = app.try_state::<MenuSyncHandles<R>>() {
            sync.sync_bookmarks(app, &bookmarks);
        }
        info!("reloaded preferences, hotkeys, and bookmarks from state.json");

        let snapshot = self
            .shared_state
            .lock()
            .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?
            .clone();
        Ok(snapshot)
    }

    /// Adds or updates a YouTube bookmark in `shared_state` and persists `state.json`.
    pub fn add_or_update_bookmark(
        &self,
        title: String,
        url: String,
    ) -> Result<Vec<Bookmark>, PipFitError> {
        let mut guard = self
            .shared_state
            .lock()
            .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
        upsert_bookmark(&mut guard.bookmarks, title, url)?;
        save_state_atomic(&self.state_path, &guard)?;
        info!(count = guard.bookmarks.len(), "saved YouTube bookmark");
        Ok(guard.bookmarks.clone())
    }

    /// Removes any bookmark matching `url` and persists `state.json`.
    pub fn remove_bookmark_by_url(&self, url: &str) -> Result<Vec<Bookmark>, PipFitError> {
        let normalized = validate_youtube_url(url)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| url.trim().to_owned());
        let mut guard = self
            .shared_state
            .lock()
            .map_err(|e| PipFitError::WindowOp(format!("state lock poisoned: {e}")))?;
        let before = guard.bookmarks.len();
        guard
            .bookmarks
            .retain(|b| b.url != normalized && b.url != url.trim());
        if guard.bookmarks.len() != before {
            save_state_atomic(&self.state_path, &guard)?;
            info!(count = guard.bookmarks.len(), "removed YouTube bookmark");
        }
        Ok(guard.bookmarks.clone())
    }

    /// Returns the URL of the bookmark at `index`, if present.
    pub fn bookmark_url_at(&self, index: usize) -> Option<String> {
        self.shared_state
            .lock()
            .ok()
            .and_then(|g| g.bookmarks.get(index).map(|b| b.url.clone()))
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
        matching_compact_preset, nearest_opacity_preset, upsert_bookmark, Bookmark,
        COMPACT_SIZE_PRESETS, MAX_BOOKMARKS, OPACITY_PRESETS,
    };

    #[test]
    fn upsert_bookmark_deduplicates_and_enforces_capacity() {
        let mut list: Vec<Bookmark> = Vec::new();
        upsert_bookmark(
            &mut list,
            "Guide 1".to_owned(),
            "https://www.youtube.com/watch?v=vid1".to_owned(),
        )
        .expect("valid bookmark");
        assert_eq!(list.len(), 1);

        upsert_bookmark(
            &mut list,
            "Guide 1 Updated".to_owned(),
            "https://www.youtube.com/watch?v=vid1".to_owned(),
        )
        .expect("update existing");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Guide 1 Updated");

        for idx in 2..=(MAX_BOOKMARKS + 3) {
            upsert_bookmark(
                &mut list,
                format!("Video {idx}"),
                format!("https://www.youtube.com/watch?v=vid{idx}"),
            )
            .expect("insert");
        }
        assert_eq!(list.len(), MAX_BOOKMARKS);
        assert!(upsert_bookmark(
            &mut list,
            "Bad".to_owned(),
            "https://example.com/watch?v=1".to_owned()
        )
        .is_err());
    }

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
