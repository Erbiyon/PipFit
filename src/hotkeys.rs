use std::collections::HashMap;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tracing::{error, info, warn};

use crate::audio;
use crate::error::PipFitError;
use crate::gaming_mode::GamingModeController;
use crate::menu::MenuSyncHandles;
use crate::state::{save_state_atomic, AppState, HotkeyBindings};
use crate::tray::{tooltip_for_mode, TRAY_ID};
use crate::webview::{controls, MAIN_WINDOW_LABEL};
use crate::window::WindowController;

const VOLUME_STEP: f32 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    GamingMode,
    AlwaysOnTop,
    CompactMode,
    ClickThrough,
    OpenClipboardUrl,
    PlayPause,
    SeekBackward,
    SeekForward,
    Mute,
    VolumeUp,
    VolumeDown,
    Back,
    Forward,
    Reload,
    ResetWindowPosition,
}

/// Executes a PipFit window, media, navigation, or mode action cleanly and keeps
/// System Tray menu checkmarks synchronized.
pub fn execute_action<R: Runtime>(app: &AppHandle<R>, action: HotkeyAction) {
    match action {
        HotkeyAction::GamingMode => {
            if let Some(controller) = app.try_state::<GamingModeController>() {
                match controller.toggle() {
                    Ok(enabled) => {
                        if let Some(handles) = app.try_state::<MenuSyncHandles<R>>() {
                            handles.sync_gaming_mode(enabled);
                        }
                        if let Some(tray) = app.tray_by_id(TRAY_ID) {
                            let _ = tray.set_tooltip(Some(tooltip_for_mode(enabled)));
                        }
                        if let (Some(win_ctrl), Some(window)) = (
                            app.try_state::<WindowController>(),
                            app.get_webview_window(MAIN_WINDOW_LABEL),
                        ) {
                            win_ctrl.sync_chrome(app, &window);
                        }
                    }
                    Err(err) => error!(error = %err, "failed to toggle Gaming Mode"),
                }
            }
        }
        HotkeyAction::AlwaysOnTop => {
            if let (Some(win_ctrl), Some(window)) = (
                app.try_state::<WindowController>(),
                app.get_webview_window(MAIN_WINDOW_LABEL),
            ) {
                match win_ctrl.toggle_always_on_top(app, &window) {
                    Ok(enabled) => {
                        if let Some(handles) = app.try_state::<MenuSyncHandles<R>>() {
                            handles.sync_always_on_top(enabled);
                        }
                    }
                    Err(err) => error!(error = %err, "failed to toggle Always-on-Top"),
                }
            }
        }
        HotkeyAction::CompactMode => {
            if let (Some(win_ctrl), Some(window)) = (
                app.try_state::<WindowController>(),
                app.get_webview_window(MAIN_WINDOW_LABEL),
            ) {
                match win_ctrl.toggle_compact_mode(app, &window) {
                    Ok(enabled) => {
                        if let Some(handles) = app.try_state::<MenuSyncHandles<R>>() {
                            handles.sync_compact_mode(enabled);
                        }
                    }
                    Err(err) => error!(error = %err, "failed to toggle Borderless Compact Mode"),
                }
            }
        }
        HotkeyAction::ClickThrough => {
            if let (Some(win_ctrl), Some(window)) = (
                app.try_state::<WindowController>(),
                app.get_webview_window(MAIN_WINDOW_LABEL),
            ) {
                match win_ctrl.toggle_click_through(app, &window) {
                    Ok(enabled) => {
                        if let Some(handles) = app.try_state::<MenuSyncHandles<R>>() {
                            handles.sync_click_through(enabled);
                        }
                    }
                    Err(err) => error!(error = %err, "failed to toggle Click-Through Overlay"),
                }
            }
        }
        HotkeyAction::OpenClipboardUrl => {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                controls::open_youtube_from_clipboard(&window);
            }
        }
        HotkeyAction::PlayPause => audio::toggle_play_pause(),
        HotkeyAction::SeekBackward => {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                controls::seek_relative_10s(&window, false);
            }
        }
        HotkeyAction::SeekForward => {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                controls::seek_relative_10s(&window, true);
            }
        }
        HotkeyAction::Mute => {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                controls::toggle_mute(&window);
            }
        }
        HotkeyAction::VolumeUp => audio::adjust_pipfit_volume(VOLUME_STEP),
        HotkeyAction::VolumeDown => audio::adjust_pipfit_volume(-VOLUME_STEP),
        HotkeyAction::Back => {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                controls::go_back(&window);
            }
        }
        HotkeyAction::Forward => {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                controls::go_forward(&window);
            }
        }
        HotkeyAction::Reload => {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                controls::reload(&window);
            }
        }
        HotkeyAction::ResetWindowPosition => {
            if let (Some(win_ctrl), Some(window)) = (
                app.try_state::<WindowController>(),
                app.get_webview_window(MAIN_WINDOW_LABEL),
            ) {
                match win_ctrl.reset_to_primary_center(app, &window) {
                    Ok(()) => {
                        if let Some(handles) = app.try_state::<MenuSyncHandles<R>>() {
                            handles.sync_compact_mode(false);
                            handles.sync_click_through(false);
                        }
                    }
                    Err(err) => error!(error = %err, "failed to reset window position"),
                }
            }
        }
    }
}

/// Manages configurable global shortcuts registered with Windows via `tauri-plugin-global-shortcut`.
pub struct HotkeyController {
    enabled: AtomicBool,
    bindings: Mutex<HashMap<Shortcut, HotkeyAction>>,
    shared_state: Arc<Mutex<AppState>>,
    state_path: PathBuf,
}

impl HotkeyController {
    pub fn new(
        initial_enabled: bool,
        shared_state: Arc<Mutex<AppState>>,
        state_path: PathBuf,
    ) -> Self {
        Self {
            enabled: AtomicBool::new(initial_enabled),
            bindings: Mutex::new(HashMap::new()),
            shared_state,
            state_path,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    /// Registers all configured hotkeys if `global_hotkeys_enabled` is true.
    /// Individual conflicts (e.g., another app owns a shortcut) are logged and skipped cleanly.
    pub fn register_from_state<R: Runtime>(&self, app: &AppHandle<R>) {
        if !self.is_enabled() {
            info!("global hotkeys are disabled in preferences");
            return;
        }

        let bindings_cfg = {
            let guard = self
                .shared_state
                .lock()
                .expect("shared state mutex should not be poisoned");
            guard.preferences.hotkeys.clone()
        };

        let parsed = parse_bindings(&bindings_cfg);
        let manager = app.global_shortcut();
        let mut active_map = self
            .bindings
            .lock()
            .expect("hotkey bindings mutex should not be poisoned");
        active_map.clear();

        let mut registered = 0usize;
        for (shortcut, action, label) in parsed {
            match manager.register(shortcut) {
                Ok(()) => {
                    active_map.insert(shortcut, action);
                    registered += 1;
                }
                Err(err) => {
                    warn!(
                        shortcut = label,
                        error = %err,
                        "failed to register global hotkey (may already be bound)"
                    );
                }
            }
        }

        info!(count = registered, "registered global hotkeys");
    }

    /// Unregisters all active global shortcuts.
    pub fn unregister_all<R: Runtime>(&self, app: &AppHandle<R>) {
        if let Err(err) = app.global_shortcut().unregister_all() {
            warn!(error = %err, "failed to unregister global hotkeys");
        }
        if let Ok(mut guard) = self.bindings.lock() {
            guard.clear();
        }
    }

    /// Reloads global hotkey registrations from current `AppState` preferences (used when
    /// settings are edited/reloaded or reset to defaults).
    pub fn reload_bindings<R: Runtime>(&self, app: &AppHandle<R>, enabled: bool) {
        self.unregister_all(app);
        self.enabled.store(enabled, Ordering::Release);
        if enabled {
            self.register_from_state(app);
        } else {
            info!("global hotkeys disabled after settings reload");
        }
    }

    /// Toggles global hotkeys on/off dynamically and persists the preference.
    pub fn toggle_enabled<R: Runtime>(&self, app: &AppHandle<R>) -> Result<bool, PipFitError> {
        let next = !self.is_enabled();
        self.enabled.store(next, Ordering::Release);

        if next {
            self.register_from_state(app);
        } else {
            self.unregister_all(app);
            info!("disabled global hotkeys");
        }

        let gaming_active = app
            .try_state::<GamingModeController>()
            .is_some_and(|gm| gm.is_active());

        if let Ok(mut guard) = self.shared_state.lock() {
            guard.preferences.global_hotkeys_enabled = next;
            if !gaming_active {
                if let Err(err) = save_state_atomic(&self.state_path, &guard) {
                    warn!(error = %err, "failed to persist global_hotkeys_enabled");
                }
            }
        }

        Ok(next)
    }

    pub fn handle_shortcut_event<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        shortcut: &Shortcut,
        state: ShortcutState,
    ) {
        if state != ShortcutState::Pressed || !self.is_enabled() {
            return;
        }

        let action = self
            .bindings
            .lock()
            .ok()
            .and_then(|guard| guard.get(shortcut).copied());

        if let Some(act) = action {
            execute_action(app, act);
        }
    }
}

fn parse_bindings(cfg: &HotkeyBindings) -> Vec<(Shortcut, HotkeyAction, &str)> {
    let entries = [
        (cfg.gaming_mode.as_str(), HotkeyAction::GamingMode),
        (cfg.always_on_top.as_str(), HotkeyAction::AlwaysOnTop),
        (cfg.compact_mode.as_str(), HotkeyAction::CompactMode),
        (cfg.click_through.as_str(), HotkeyAction::ClickThrough),
        (
            cfg.open_clipboard_url.as_str(),
            HotkeyAction::OpenClipboardUrl,
        ),
        (cfg.play_pause.as_str(), HotkeyAction::PlayPause),
        (cfg.seek_backward.as_str(), HotkeyAction::SeekBackward),
        (cfg.seek_forward.as_str(), HotkeyAction::SeekForward),
        (cfg.mute.as_str(), HotkeyAction::Mute),
        (cfg.volume_up.as_str(), HotkeyAction::VolumeUp),
        (cfg.volume_down.as_str(), HotkeyAction::VolumeDown),
        (cfg.back.as_str(), HotkeyAction::Back),
        (cfg.forward.as_str(), HotkeyAction::Forward),
        (cfg.reload.as_str(), HotkeyAction::Reload),
    ];

    let mut out = Vec::with_capacity(entries.len());
    for (raw, action) in entries {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        match Shortcut::from_str(trimmed) {
            Ok(shortcut) => out.push((shortcut, action, trimmed)),
            Err(err) => {
                warn!(shortcut = trimmed, error = %err, "ignoring invalid global hotkey syntax");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_hotkeys_all_parse_cleanly() {
        let defaults = HotkeyBindings::default();
        let parsed = parse_bindings(&defaults);
        assert_eq!(parsed.len(), 14, "all 14 default hotkeys must parse");
    }
}
