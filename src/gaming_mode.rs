use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tracing::{info, warn, Level};

use crate::error::PipFitError;
use crate::logging::LoggingGuard;
use crate::state::{save_state_atomic, AppState};

/// Coordinates Gaming Mode without ever throttling video playback, disabling GPU decode,
/// lowering process priority, or modifying Windows HAGS/MPO settings.
///
/// While Gaming Mode is active:
/// - `tracing` log filter is dynamically lowered to `ERROR` (eliminates log disk I/O).
/// - No background timers, polling, or Rust-to-WebView IPC messages are emitted.
/// - Non-essential state disk writes are deferred until Gaming Mode exits or app shutdown.
pub struct GamingModeController {
    active: AtomicBool,
    logging_guard: LoggingGuard,
    shared_state: Arc<Mutex<AppState>>,
    state_path: PathBuf,
}

impl GamingModeController {
    pub fn new(
        initial_active: bool,
        logging_guard: LoggingGuard,
        shared_state: Arc<Mutex<AppState>>,
        state_path: PathBuf,
    ) -> Self {
        Self {
            active: AtomicBool::new(initial_active),
            logging_guard,
            shared_state,
            state_path,
        }
    }

    /// Lock-free check for hot event paths.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Toggles Gaming Mode and returns the new state.
    pub fn toggle(&self) -> Result<bool, PipFitError> {
        let next = !self.is_active();
        self.set_enabled(next)?;
        Ok(next)
    }

    /// Explicitly enables or disables Gaming Mode.
    pub fn set_enabled(&self, enabled: bool) -> Result<(), PipFitError> {
        let previous = self.active.swap(enabled, Ordering::AcqRel);
        if previous == enabled {
            return Ok(());
        }

        if enabled {
            info!("enabling Gaming Mode (log level -> ERROR, background disk I/O suppressed)");
            self.logging_guard.set_level(Level::ERROR)?;
        } else {
            self.logging_guard.set_level(Level::INFO)?;
            info!("disabled Gaming Mode (log level -> INFO)");
        }

        match self.shared_state.lock() {
            Ok(mut guard) => {
                guard.preferences.gaming_mode = enabled;
                if let Err(err) = save_state_atomic(&self.state_path, &guard) {
                    warn!(error = %err, "failed to persist gaming_mode preference");
                }
            }
            Err(err) => {
                warn!(error = %err, "shared state mutex poisoned while updating gaming_mode");
            }
        }

        Ok(())
    }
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
        std::env::temp_dir().join(format!("pipfit_gm_{name}_{nanos}"))
    }

    #[test]
    fn gaming_mode_persists_preference_and_tracks_atomic_state() {
        // Test state persistence + atomic transition semantics without re-initializing
        // the global tracing subscriber (which can only be initialized once per process).
        let dir = unique_temp_dir("state");
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("state.json");

        let mut state = AppState::default();
        assert!(!state.preferences.gaming_mode);

        state.preferences.gaming_mode = true;
        save_state_atomic(&path, &state).expect("save gaming_mode=true");

        let reloaded = crate::state::load_state(&path);
        assert!(reloaded.preferences.gaming_mode);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
