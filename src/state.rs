use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use url::Url;

use crate::error::PipFitError;

pub const DEFAULT_YOUTUBE_URL: &str = "https://www.youtube.com/";
pub const STATE_SCHEMA_VERSION: u32 = 1;
const DEFAULT_CLICK_THROUGH_OPACITY: u8 = 230;

/// Physical-pixel window bounds persisted across restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl WindowBounds {
    pub const fn default_normal() -> Self {
        Self {
            x: 100,
            y: 100,
            width: 1280,
            height: 760,
        }
    }

    pub const fn default_compact() -> Self {
        Self {
            x: 100,
            y: 100,
            width: 640,
            height: 360,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
    pub normal_bounds: WindowBounds,
    pub compact_bounds: WindowBounds,
    pub maximized: bool,
    pub compact_mode: bool,
    pub always_on_top: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            normal_bounds: WindowBounds::default_normal(),
            compact_bounds: WindowBounds::default_compact(),
            maximized: false,
            compact_mode: false,
            always_on_top: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyBindings {
    pub gaming_mode: String,
    pub always_on_top: String,
    pub compact_mode: String,
    pub click_through: String,
    pub open_clipboard_url: String,
    pub play_pause: String,
    pub seek_backward: String,
    pub seek_forward: String,
    pub mute: String,
    pub volume_up: String,
    pub volume_down: String,
    pub back: String,
    pub forward: String,
    pub reload: String,
}

impl Default for HotkeyBindings {
    fn default() -> Self {
        Self {
            gaming_mode: "Ctrl+Alt+Shift+G".to_owned(),
            always_on_top: "Ctrl+Alt+Shift+T".to_owned(),
            compact_mode: "Ctrl+Alt+Shift+C".to_owned(),
            click_through: "Ctrl+Alt+Shift+X".to_owned(),
            open_clipboard_url: "Ctrl+Alt+Shift+V".to_owned(),
            play_pause: "Ctrl+Alt+Shift+P".to_owned(),
            seek_backward: "Ctrl+Alt+Shift+J".to_owned(),
            seek_forward: "Ctrl+Alt+Shift+L".to_owned(),
            mute: "Ctrl+Alt+Shift+M".to_owned(),
            volume_up: "Ctrl+Alt+Shift+ArrowUp".to_owned(),
            volume_down: "Ctrl+Alt+Shift+ArrowDown".to_owned(),
            back: "Ctrl+Alt+Shift+ArrowLeft".to_owned(),
            forward: "Ctrl+Alt+Shift+ArrowRight".to_owned(),
            reload: "Ctrl+Alt+Shift+R".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub gaming_mode: bool,
    pub click_through_opacity: u8,
    pub global_hotkeys_enabled: bool,
    pub hotkeys: HotkeyBindings,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            gaming_mode: false,
            click_through_opacity: DEFAULT_CLICK_THROUGH_OPACITY,
            global_hotkeys_enabled: true,
            hotkeys: HotkeyBindings::default(),
        }
    }
}

/// Complete persisted application state stored at `%LOCALAPPDATA%\PipFit\state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppState {
    pub schema_version: u32,
    pub last_url: String,
    pub window: WindowState,
    pub preferences: Preferences,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            last_url: DEFAULT_YOUTUBE_URL.to_owned(),
            window: WindowState::default(),
            preferences: Preferences::default(),
            bookmarks: Vec::new(),
        }
    }
}

impl AppState {
    /// Returns a validated HTTPS YouTube URL suitable for initial navigation.
    pub fn validated_start_url(&self) -> Url {
        validate_youtube_url(&self.last_url)
            .unwrap_or_else(|_| Url::parse(DEFAULT_YOUTUBE_URL).expect("default URL is valid"))
    }
}

/// Resolves `%LOCALAPPDATA%\PipFit` and ensures it exists.
pub fn resolve_app_data_dir() -> Result<PathBuf, PipFitError> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or(PipFitError::LocalAppDataUnavailable)?;
    let dir = PathBuf::from(base).join("PipFit");
    fs::create_dir_all(&dir).map_err(|source| PipFitError::CreateDir {
        path: dir.clone(),
        source,
    })?;
    Ok(dir)
}

/// Resolves `%LOCALAPPDATA%\PipFit\UserData` for isolated WebView2 session/auth storage.
pub fn resolve_webview_user_data_dir(app_data_dir: &Path) -> Result<PathBuf, PipFitError> {
    let dir = app_data_dir.join("UserData");
    fs::create_dir_all(&dir).map_err(|source| PipFitError::CreateDir {
        path: dir.clone(),
        source,
    })?;
    Ok(dir)
}

pub fn state_file_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("state.json")
}

/// Loads `state.json` from disk, falling back to `AppState::default()` if missing or corrupted.
pub fn load_state(path: &Path) -> AppState {
    if !path.exists() {
        info!(path = %path.display(), "state file not found; using defaults");
        return AppState::default();
    }

    match fs::read_to_string(path) {
        Ok(raw) => match serde_json::from_str::<AppState>(&raw) {
            Ok(mut state) => {
                if validate_youtube_url(&state.last_url).is_err() {
                    warn!(
                        url = %state.last_url,
                        "persisted last_url failed YouTube allowlist; resetting to default"
                    );
                    state.last_url = DEFAULT_YOUTUBE_URL.to_owned();
                }
                state
            }
            Err(err) => {
                warn!(path = %path.display(), error = %err, "corrupt state file; falling back to defaults");
                AppState::default()
            }
        },
        Err(err) => {
            warn!(path = %path.display(), error = %err, "unable to read state file; falling back to defaults");
            AppState::default()
        }
    }
}

/// Atomically writes `state.json` via a sibling `.tmp` file + sync + rename.
pub fn save_state_atomic(path: &Path, state: &AppState) -> Result<(), PipFitError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| PipFitError::CreateDir {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let payload = serde_json::to_vec_pretty(state)?;
    let tmp_path = path.with_extension("json.tmp");

    {
        let mut file = File::create(&tmp_path).map_err(|source| PipFitError::WriteState {
            path: tmp_path.clone(),
            source,
        })?;
        file.write_all(&payload)
            .map_err(|source| PipFitError::WriteState {
                path: tmp_path.clone(),
                source,
            })?;
        file.sync_all()
            .map_err(|source| PipFitError::WriteState {
                path: tmp_path.clone(),
                source,
            })?;
    }

    // On Windows, `std::fs::rename` fails if the destination already exists on some filesystems
    // unless replaced; remove target if rename fails due to existing file, or use replace fallback.
    if let Err(rename_err) = fs::rename(&tmp_path, path) {
        if path.exists() {
            fs::remove_file(path).map_err(|source| PipFitError::WriteState {
                path: path.to_path_buf(),
                source,
            })?;
            fs::rename(&tmp_path, path).map_err(|source| PipFitError::WriteState {
                path: path.to_path_buf(),
                source,
            })?;
        } else {
            return Err(PipFitError::WriteState {
                path: path.to_path_buf(),
                source: rename_err,
            });
        }
    }

    Ok(())
}

/// Validates that a URL is an HTTPS YouTube URL suitable for navigation or last-URL persistence.
pub fn validate_youtube_url(input: &str) -> Result<Url, PipFitError> {
    let trimmed = input.trim();
    let parsed = Url::parse(trimmed).map_err(|err| PipFitError::InvalidUrl {
        url: trimmed.to_owned(),
        reason: err.to_string(),
    })?;

    if parsed.scheme() != "https" {
        return Err(PipFitError::InvalidUrl {
            url: trimmed.to_owned(),
            reason: "only https URLs are permitted".to_owned(),
        });
    }

    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    let allowed = matches!(
        host.as_str(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "youtu.be" | "music.youtube.com"
    );

    if !allowed {
        return Err(PipFitError::InvalidUrl {
            url: trimmed.to_owned(),
            reason: format!("host '{host}' is not an allowed YouTube domain"),
        });
    }

    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("pipfit_test_{name}_{nanos}"))
    }

    #[test]
    fn youtube_url_allowlist_accepts_valid_urls() {
        assert!(validate_youtube_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ").is_ok());
        assert!(validate_youtube_url("https://youtu.be/dQw4w9WgXcQ?t=42").is_ok());
        assert!(validate_youtube_url("https://m.youtube.com/watch?v=abc123").is_ok());
        assert!(validate_youtube_url("https://youtube.com/").is_ok());
    }

    #[test]
    fn youtube_url_allowlist_rejects_non_https_and_foreign_hosts() {
        assert!(validate_youtube_url("http://www.youtube.com/watch?v=abc").is_err());
        assert!(validate_youtube_url("javascript:alert(1)").is_err());
        assert!(validate_youtube_url("https://evil-youtube.com/watch?v=abc").is_err());
        assert!(validate_youtube_url("https://accounts.google.com/ServiceLogin").is_err());
    }

    #[test]
    fn atomic_save_and_load_round_trip() {
        let dir = unique_temp_dir("round_trip");
        let path = dir.join("state.json");

        let mut state = AppState {
            last_url: "https://www.youtube.com/watch?v=abc123XYZ".to_owned(),
            window: WindowState {
                always_on_top: true,
                ..Default::default()
            },
            preferences: Preferences {
                gaming_mode: true,
                ..Default::default()
            },
            ..Default::default()
        };

        save_state_atomic(&path, &state).expect("first save succeeds");

        // Overwrite existing file to verify replacement path on Windows.
        state.last_url = "https://youtu.be/xyz987".to_owned();
        save_state_atomic(&path, &state).expect("second save succeeds");

        let loaded = load_state(&path);
        assert_eq!(loaded, state);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_state_recovers_from_corrupt_json() {
        let dir = unique_temp_dir("corrupt");
        fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("state.json");
        fs::write(&path, "{ not valid json").expect("write corrupt");

        let loaded = load_state(&path);
        assert_eq!(loaded, AppState::default());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_state_migrates_legacy_json_without_bookmarks_or_seek_hotkeys() {
        let dir = unique_temp_dir("legacy_v011");
        fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("state.json");
        let legacy = r#"{
            "schema_version": 1,
            "last_url": "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "window": {
                "normal_bounds": { "x": 100, "y": 100, "width": 1280, "height": 760 },
                "compact_bounds": { "x": 140, "y": 140, "width": 640, "height": 360 },
                "maximized": false,
                "compact_mode": false,
                "always_on_top": true
            },
            "preferences": {
                "gaming_mode": true,
                "click_through_opacity": 230,
                "global_hotkeys_enabled": true,
                "hotkeys": {
                    "gaming_mode": "Ctrl+Alt+Shift+G"
                }
            }
        }"#;
        fs::write(&path, legacy).expect("write legacy");

        let loaded = load_state(&path);
        assert!(loaded.bookmarks.is_empty());
        assert_eq!(loaded.preferences.hotkeys.seek_backward, "Ctrl+Alt+Shift+J");
        assert_eq!(loaded.preferences.hotkeys.seek_forward, "Ctrl+Alt+Shift+L");

        let _ = fs::remove_dir_all(&dir);
    }
}
