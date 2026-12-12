use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Runtime};

use crate::error::PipFitError;
use crate::menu::{
    build_bookmarks_submenu, build_media_submenu, build_settings_submenu, build_snap_submenu,
    scoped_id, MenuSyncHandles, KEY_ALWAYS_ON_TOP, KEY_CLICK_THROUGH, KEY_COMPACT_MODE,
    KEY_GAMING_MODE, KEY_OPEN_CLIPBOARD, KEY_QUIT, KEY_RESET_POSITION, KEY_SHOW_FOCUS,
};
use crate::state::AppState;
use crate::webview::controls::MediaStatusSnapshot;

pub const TRAY_ID: &str = "pipfit-tray";

/// Builds the native Windows System Tray menu exposing all window, overlay,
/// media, clipboard, and Settings controls, synced with the Window Menu Bar.
/// Both left-click and right-click open the menu immediately.
pub fn init_tray<R: Runtime>(
    app: &AppHandle<R>,
    initial_state: &AppState,
    sync: &MenuSyncHandles<R>,
) -> Result<(), PipFitError> {
    let prefix = "tray";
    let hk = &initial_state.preferences.hotkeys;

    let show_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_SHOW_FOCUS),
        "Show / Focus PipFit",
        true,
        None::<&str>,
    )?;

    let gaming_mode_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_GAMING_MODE),
        format!("Gaming Mode ({})", hk.gaming_mode),
        true,
        initial_state.preferences.gaming_mode,
        None::<&str>,
    )?;
    let always_on_top_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_ALWAYS_ON_TOP),
        format!("Always on Top ({})", hk.always_on_top),
        true,
        initial_state.window.always_on_top,
        None::<&str>,
    )?;
    let compact_mode_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_COMPACT_MODE),
        format!("Borderless Compact Mode ({})", hk.compact_mode),
        true,
        initial_state.window.compact_mode,
        None::<&str>,
    )?;
    let click_through_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_CLICK_THROUGH),
        format!("Click-Through Overlay ({})", hk.click_through),
        true,
        false,
        None::<&str>,
    )?;

    sync.register_gaming_mode(gaming_mode_item.clone());
    sync.register_always_on_top(always_on_top_item.clone());
    sync.register_compact_mode(compact_mode_item.clone());
    sync.register_click_through(click_through_item.clone());

    let open_clipboard_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_OPEN_CLIPBOARD),
        format!("Open YouTube URL from Clipboard ({})", hk.open_clipboard_url),
        true,
        None::<&str>,
    )?;

    let bookmarks_submenu =
        build_bookmarks_submenu(app, prefix, &initial_state.bookmarks, None, Some(sync))?;
    let snap_submenu = build_snap_submenu(app, prefix)?;
    let media_submenu = build_media_submenu(
        app,
        prefix,
        initial_state,
        MediaStatusSnapshot::for_static_tray(),
        Some(sync),
        "Media && Navigation",
    )?;
    let settings_submenu = build_settings_submenu(app, prefix, initial_state, Some(sync))?;
    let reset_pos_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_RESET_POSITION),
        "Reset Window Position",
        true,
        None::<&str>,
    )?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_QUIT),
        "Quit PipFit",
        true,
        None::<&str>,
    )?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &open_clipboard_item,
            &bookmarks_submenu,
            &sep1,
            &gaming_mode_item,
            &always_on_top_item,
            &compact_mode_item,
            &click_through_item,
            &snap_submenu,
            &reset_pos_item,
            &sep2,
            &media_submenu,
            &settings_submenu,
            &sep3,
            &quit_item,
        ],
    )?;

    let initial_tooltip = tooltip_for_mode(initial_state.preferences.gaming_mode);

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(initial_tooltip)
        .menu(&menu)
        .show_menu_on_left_click(true);

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}

pub const fn tooltip_for_mode(gaming_mode: bool) -> &'static str {
    if gaming_mode {
        "PipFit — Gaming Mode"
    } else {
        "PipFit — YouTube Gaming Companion"
    }
}
