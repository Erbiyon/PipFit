use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Runtime};
use tracing::{error, info, warn};

use crate::error::PipFitError;
use crate::hotkeys::{execute_action, HotkeyAction, HotkeyController};
use crate::state::AppState;
use crate::webview::MAIN_WINDOW_LABEL;

pub const TRAY_ID: &str = "pipfit-tray";
const MENU_SHOW_FOCUS: &str = "tray-show-focus";
const MENU_GAMING_MODE: &str = "tray-gaming-mode";
const MENU_ALWAYS_ON_TOP: &str = "tray-always-on-top";
const MENU_COMPACT_MODE: &str = "tray-compact-mode";
const MENU_CLICK_THROUGH: &str = "tray-click-through";
const MENU_OPEN_CLIPBOARD: &str = "tray-open-clipboard";
const MENU_PLAY_PAUSE: &str = "tray-play-pause";
const MENU_MUTE: &str = "tray-mute";
const MENU_VOL_UP: &str = "tray-vol-up";
const MENU_VOL_DOWN: &str = "tray-vol-down";
const MENU_BACK: &str = "tray-back";
const MENU_FORWARD: &str = "tray-forward";
const MENU_RELOAD: &str = "tray-reload";
const MENU_RESET_POSITION: &str = "tray-reset-position";
const MENU_GLOBAL_HOTKEYS: &str = "tray-global-hotkeys";
const MENU_QUIT: &str = "tray-quit";

/// Holds checkable tray menu item handles so global hotkeys and tray clicks stay synchronized.
pub struct TrayMenuHandles<R: Runtime> {
    gaming_mode: CheckMenuItem<R>,
    always_on_top: CheckMenuItem<R>,
    compact_mode: CheckMenuItem<R>,
    click_through: CheckMenuItem<R>,
    global_hotkeys: CheckMenuItem<R>,
}

impl<R: Runtime> TrayMenuHandles<R> {
    pub fn sync_gaming_mode(&self, checked: bool) {
        let _ = self.gaming_mode.set_checked(checked);
    }

    pub fn sync_always_on_top(&self, checked: bool) {
        let _ = self.always_on_top.set_checked(checked);
    }

    pub fn sync_compact_mode(&self, checked: bool) {
        let _ = self.compact_mode.set_checked(checked);
    }

    pub fn sync_click_through(&self, checked: bool) {
        let _ = self.click_through.set_checked(checked);
    }

    pub fn sync_global_hotkeys(&self, checked: bool) {
        let _ = self.global_hotkeys.set_checked(checked);
    }
}

/// Builds the full native Windows System Tray menu exposing all window, overlay,
/// media, clipboard, and hotkey controls.
pub fn init_tray<R: Runtime>(
    app: &AppHandle<R>,
    initial_state: &AppState,
) -> Result<TrayMenuHandles<R>, PipFitError> {
    let hk = &initial_state.preferences.hotkeys;

    let show_item =
        MenuItem::with_id(app, MENU_SHOW_FOCUS, "Show / Focus PipFit", true, None::<&str>)?;

    let gaming_mode_item = CheckMenuItem::with_id(
        app,
        MENU_GAMING_MODE,
        format!("Gaming Mode ({})", hk.gaming_mode),
        true,
        initial_state.preferences.gaming_mode,
        None::<&str>,
    )?;
    let always_on_top_item = CheckMenuItem::with_id(
        app,
        MENU_ALWAYS_ON_TOP,
        format!("Always on Top ({})", hk.always_on_top),
        true,
        initial_state.window.always_on_top,
        None::<&str>,
    )?;
    let compact_mode_item = CheckMenuItem::with_id(
        app,
        MENU_COMPACT_MODE,
        format!("Borderless Compact Mode ({})", hk.compact_mode),
        true,
        initial_state.window.compact_mode,
        None::<&str>,
    )?;
    let click_through_item = CheckMenuItem::with_id(
        app,
        MENU_CLICK_THROUGH,
        format!("Click-Through Overlay ({})", hk.click_through),
        true,
        false,
        None::<&str>,
    )?;

    let open_clipboard_item = MenuItem::with_id(
        app,
        MENU_OPEN_CLIPBOARD,
        format!("Open YouTube URL from Clipboard ({})", hk.open_clipboard_url),
        true,
        None::<&str>,
    )?;

    // Media & Navigation submenu
    let play_pause_item = MenuItem::with_id(
        app,
        MENU_PLAY_PAUSE,
        format!("Play / Pause ({})", hk.play_pause),
        true,
        None::<&str>,
    )?;
    let mute_item = MenuItem::with_id(
        app,
        MENU_MUTE,
        format!("Mute / Unmute ({})", hk.mute),
        true,
        None::<&str>,
    )?;
    let vol_up_item = MenuItem::with_id(
        app,
        MENU_VOL_UP,
        format!("Volume +5% ({})", hk.volume_up),
        true,
        None::<&str>,
    )?;
    let vol_down_item = MenuItem::with_id(
        app,
        MENU_VOL_DOWN,
        format!("Volume -5% ({})", hk.volume_down),
        true,
        None::<&str>,
    )?;
    let sep_media = PredefinedMenuItem::separator(app)?;
    let back_item = MenuItem::with_id(
        app,
        MENU_BACK,
        format!("Back ({})", hk.back),
        true,
        None::<&str>,
    )?;
    let forward_item = MenuItem::with_id(
        app,
        MENU_FORWARD,
        format!("Forward ({})", hk.forward),
        true,
        None::<&str>,
    )?;
    let reload_item = MenuItem::with_id(
        app,
        MENU_RELOAD,
        format!("Reload YouTube ({})", hk.reload),
        true,
        None::<&str>,
    )?;

    let media_submenu = Submenu::with_items(
        app,
        "Media && Navigation",
        true,
        &[
            &play_pause_item,
            &mute_item,
            &vol_up_item,
            &vol_down_item,
            &sep_media,
            &back_item,
            &forward_item,
            &reload_item,
        ],
    )?;

    let global_hotkeys_item = CheckMenuItem::with_id(
        app,
        MENU_GLOBAL_HOTKEYS,
        "Enable Global Hotkeys",
        true,
        initial_state.preferences.global_hotkeys_enabled,
        None::<&str>,
    )?;
    let reset_pos_item = MenuItem::with_id(
        app,
        MENU_RESET_POSITION,
        "Reset Window Position",
        true,
        None::<&str>,
    )?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "Quit PipFit", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &open_clipboard_item,
            &sep1,
            &gaming_mode_item,
            &always_on_top_item,
            &compact_mode_item,
            &click_through_item,
            &reset_pos_item,
            &sep2,
            &media_submenu,
            &global_hotkeys_item,
            &sep3,
            &quit_item,
        ],
    )?;

    let handles = TrayMenuHandles {
        gaming_mode: gaming_mode_item,
        always_on_top: always_on_top_item,
        compact_mode: compact_mode_item,
        click_through: click_through_item,
        global_hotkeys: global_hotkeys_item,
    };

    let initial_tooltip = tooltip_for_mode(initial_state.preferences.gaming_mode);

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(initial_tooltip)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_SHOW_FOCUS => focus_main_window(app),
            MENU_GAMING_MODE => execute_action(app, HotkeyAction::GamingMode),
            MENU_ALWAYS_ON_TOP => execute_action(app, HotkeyAction::AlwaysOnTop),
            MENU_COMPACT_MODE => execute_action(app, HotkeyAction::CompactMode),
            MENU_CLICK_THROUGH => execute_action(app, HotkeyAction::ClickThrough),
            MENU_OPEN_CLIPBOARD => execute_action(app, HotkeyAction::OpenClipboardUrl),
            MENU_PLAY_PAUSE => execute_action(app, HotkeyAction::PlayPause),
            MENU_MUTE => execute_action(app, HotkeyAction::Mute),
            MENU_VOL_UP => execute_action(app, HotkeyAction::VolumeUp),
            MENU_VOL_DOWN => execute_action(app, HotkeyAction::VolumeDown),
            MENU_BACK => execute_action(app, HotkeyAction::Back),
            MENU_FORWARD => execute_action(app, HotkeyAction::Forward),
            MENU_RELOAD => execute_action(app, HotkeyAction::Reload),
            MENU_RESET_POSITION => execute_action(app, HotkeyAction::ResetWindowPosition),
            MENU_GLOBAL_HOTKEYS => {
                if let Some(hk_ctrl) = app.try_state::<HotkeyController>() {
                    match hk_ctrl.toggle_enabled(app) {
                        Ok(enabled) => {
                            if let Some(tray_handles) = app.try_state::<TrayMenuHandles<R>>() {
                                tray_handles.sync_global_hotkeys(enabled);
                            }
                        }
                        Err(err) => error!(error = %err, "failed to toggle global hotkeys"),
                    }
                }
            }
            MENU_QUIT => {
                info!("quit requested from system tray");
                app.exit(0);
            }
            other => warn!(menu_id = other, "unhandled tray menu item"),
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                focus_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(handles)
}

pub const fn tooltip_for_mode(gaming_mode: bool) -> &'static str {
    if gaming_mode {
        "PipFit — Gaming Mode"
    } else {
        "PipFit — YouTube Gaming Companion"
    }
}

fn focus_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        if let Err(err) = window.unminimize() {
            warn!(error = %err, "failed to unminimize main window");
        }
        if let Err(err) = window.show() {
            warn!(error = %err, "failed to show main window");
        }
        if let Err(err) = window.set_focus() {
            warn!(error = %err, "failed to focus main window");
        }
    }
}
