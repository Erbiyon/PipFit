use std::sync::Mutex;

use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Manager, PhysicalPosition, Runtime, WebviewWindow};
use tracing::{error, info, warn};

use crate::error::PipFitError;
use crate::hotkeys::{execute_action, HotkeyAction, HotkeyController};
use crate::settings::{
    matching_compact_preset, nearest_opacity_preset, SettingsController, COMPACT_SIZE_PRESETS,
    OPACITY_PRESETS,
};
use crate::state::{AppState, Bookmark};
use crate::webview::controls::{
    navigate_to_youtube_url, query_current_page_info, query_media_status, MediaStatusSnapshot,
};
use crate::webview::MAIN_WINDOW_LABEL;
use crate::window::monitor::SnapCorner;
use crate::window::titlebar::TitleBarMenuKind;
use crate::window::WindowController;

pub const KEY_SHOW_FOCUS: &str = "show-focus";
pub const KEY_OPEN_CLIPBOARD: &str = "open-clipboard";
pub const KEY_BOOKMARK_ADD: &str = "bookmark-add";
pub const KEY_BOOKMARK_REMOVE: &str = "bookmark-remove";
pub const KEY_BOOKMARK_MANAGE: &str = "bookmark-manage";
pub const KEY_GAMING_MODE: &str = "gaming-mode";
pub const KEY_ALWAYS_ON_TOP: &str = "always-on-top";
pub const KEY_COMPACT_MODE: &str = "compact-mode";
pub const KEY_CLICK_THROUGH: &str = "click-through";
pub const KEY_SNAP_TOP_LEFT: &str = "snap-tl";
pub const KEY_SNAP_TOP_RIGHT: &str = "snap-tr";
pub const KEY_SNAP_BOTTOM_LEFT: &str = "snap-bl";
pub const KEY_SNAP_BOTTOM_RIGHT: &str = "snap-br";
pub const KEY_RESET_POSITION: &str = "reset-position";
pub const KEY_PLAY_PAUSE: &str = "play-pause";
pub const KEY_SEEK_BACK: &str = "seek-back";
pub const KEY_SEEK_FORWARD: &str = "seek-forward";
pub const KEY_MUTE: &str = "mute";
pub const KEY_VOL_UP: &str = "vol-up";
pub const KEY_VOL_DOWN: &str = "vol-down";
pub const KEY_BACK: &str = "back";
pub const KEY_FORWARD: &str = "forward";
pub const KEY_RELOAD: &str = "reload";
pub const KEY_GLOBAL_HOTKEYS: &str = "global-hotkeys";
pub const KEY_SETTINGS_EDIT_CONFIG: &str = "settings-open-config";
pub const KEY_SETTINGS_RELOAD: &str = "settings-reload";
pub const KEY_SETTINGS_OPEN_LOGS: &str = "settings-open-logs";
pub const KEY_SETTINGS_RESET: &str = "settings-reset";
pub const KEY_QUIT: &str = "quit";

pub fn scoped_id(prefix: &str, key: &str) -> String {
    format!("{prefix}-{key}")
}

fn opacity_key(val: u8) -> String {
    format!("opacity-{val}")
}

fn compact_preset_key(width: u32, height: u32) -> String {
    format!("compact-{width}x{height}")
}

struct MenuSyncLists<R: Runtime> {
    gaming_mode: Vec<CheckMenuItem<R>>,
    always_on_top: Vec<CheckMenuItem<R>>,
    compact_mode: Vec<CheckMenuItem<R>>,
    click_through: Vec<CheckMenuItem<R>>,
    global_hotkeys: Vec<CheckMenuItem<R>>,
    playing: Vec<CheckMenuItem<R>>,
    muted: Vec<CheckMenuItem<R>>,
    opacity_items: Vec<(u8, CheckMenuItem<R>)>,
    compact_preset_items: Vec<(u32, u32, CheckMenuItem<R>)>,
    bookmarks_submenus: Vec<(String, Submenu<R>)>,
}

impl<R: Runtime> Default for MenuSyncLists<R> {
    fn default() -> Self {
        Self {
            gaming_mode: Vec::new(),
            always_on_top: Vec::new(),
            compact_mode: Vec::new(),
            click_through: Vec::new(),
            global_hotkeys: Vec::new(),
            playing: Vec::new(),
            muted: Vec::new(),
            opacity_items: Vec::new(),
            compact_preset_items: Vec::new(),
            bookmarks_submenus: Vec::new(),
        }
    }
}

/// Synchronizes checkable menu items in the System Tray with live TitleBar/Hotkey state.
pub struct MenuSyncHandles<R: Runtime> {
    lists: Mutex<MenuSyncLists<R>>,
}

impl<R: Runtime> Default for MenuSyncHandles<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: Runtime> MenuSyncHandles<R> {
    pub fn new() -> Self {
        Self {
            lists: Mutex::new(MenuSyncLists::default()),
        }
    }

    pub fn register_gaming_mode(&self, item: CheckMenuItem<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.gaming_mode.push(item);
        }
    }

    pub fn register_always_on_top(&self, item: CheckMenuItem<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.always_on_top.push(item);
        }
    }

    pub fn register_compact_mode(&self, item: CheckMenuItem<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.compact_mode.push(item);
        }
    }

    pub fn register_click_through(&self, item: CheckMenuItem<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.click_through.push(item);
        }
    }

    pub fn register_global_hotkeys(&self, item: CheckMenuItem<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.global_hotkeys.push(item);
        }
    }

    pub fn register_opacity(&self, opacity: u8, item: CheckMenuItem<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.opacity_items.push((opacity, item));
        }
    }

    pub fn register_playing(&self, item: CheckMenuItem<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.playing.push(item);
        }
    }

    pub fn register_muted(&self, item: CheckMenuItem<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.muted.push(item);
        }
    }

    pub fn sync_playing(&self, checked: bool) {
        if let Ok(guard) = self.lists.lock() {
            for item in &guard.playing {
                let _ = item.set_checked(checked);
            }
        }
    }

    pub fn sync_muted(&self, checked: bool) {
        if let Ok(guard) = self.lists.lock() {
            for item in &guard.muted {
                let _ = item.set_checked(checked);
            }
        }
    }

    pub fn sync_gaming_mode(&self, checked: bool) {
        if let Ok(guard) = self.lists.lock() {
            for item in &guard.gaming_mode {
                let _ = item.set_checked(checked);
            }
        }
    }

    pub fn sync_always_on_top(&self, checked: bool) {
        if let Ok(guard) = self.lists.lock() {
            for item in &guard.always_on_top {
                let _ = item.set_checked(checked);
            }
        }
    }

    pub fn sync_compact_mode(&self, checked: bool) {
        if let Ok(guard) = self.lists.lock() {
            for item in &guard.compact_mode {
                let _ = item.set_checked(checked);
            }
        }
    }

    pub fn sync_click_through(&self, checked: bool) {
        if let Ok(guard) = self.lists.lock() {
            for item in &guard.click_through {
                let _ = item.set_checked(checked);
            }
        }
    }

    pub fn sync_global_hotkeys(&self, checked: bool) {
        if let Ok(guard) = self.lists.lock() {
            for item in &guard.global_hotkeys {
                let _ = item.set_checked(checked);
            }
        }
    }

    pub fn sync_opacity(&self, opacity: u8) {
        let matched = nearest_opacity_preset(opacity);
        if let Ok(guard) = self.lists.lock() {
            for &(val, ref item) in &guard.opacity_items {
                let _ = item.set_checked(val == matched);
            }
        }
    }

    pub fn register_compact_preset(&self, width: u32, height: u32, item: CheckMenuItem<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.compact_preset_items.push((width, height, item));
        }
    }

    pub fn sync_compact_preset(&self, width: u32, height: u32) {
        let matched = matching_compact_preset(width, height);
        if let Ok(guard) = self.lists.lock() {
            for &(w, h, ref item) in &guard.compact_preset_items {
                let _ = item.set_checked(matched == Some((w, h)));
            }
        }
    }

    pub fn register_bookmarks_submenu(&self, prefix: &str, submenu: Submenu<R>) {
        if let Ok(mut guard) = self.lists.lock() {
            guard.bookmarks_submenus.push((prefix.to_owned(), submenu));
        }
    }

    pub fn sync_bookmarks(&self, app: &AppHandle<R>, bookmarks: &[Bookmark]) {
        let registered: Vec<(String, Submenu<R>)> = self
            .lists
            .lock()
            .map(|g| g.bookmarks_submenus.clone())
            .unwrap_or_default();
        for (prefix, submenu) in registered {
            while let Ok(Some(_)) = submenu.remove_at(0) {}
            if let Err(err) = populate_bookmarks_items(app, &prefix, bookmarks, None, &submenu) {
                warn!(error = %err, "failed to refresh tray bookmarks submenu");
            }
        }
    }
}

trait MenuContainer<R: Runtime> {
    fn append_item(&self, item: &dyn IsMenuItem<R>) -> tauri::Result<()>;
}

impl<R: Runtime> MenuContainer<R> for Menu<R> {
    fn append_item(&self, item: &dyn IsMenuItem<R>) -> tauri::Result<()> {
        self.append(item)
    }
}

impl<R: Runtime> MenuContainer<R> for Submenu<R> {
    fn append_item(&self, item: &dyn IsMenuItem<R>) -> tauri::Result<()> {
        self.append(item)
    }
}

fn populate_settings_items<R: Runtime, C: MenuContainer<R>>(
    app: &AppHandle<R>,
    prefix: &str,
    state: &AppState,
    sync: Option<&MenuSyncHandles<R>>,
    container: &C,
) -> Result<(), PipFitError> {
    let global_hotkeys_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_GLOBAL_HOTKEYS),
        "Enable Global Hotkeys",
        true,
        state.preferences.global_hotkeys_enabled,
        None::<&str>,
    )?;
    if let Some(s) = sync {
        s.register_global_hotkeys(global_hotkeys_item.clone());
    }

    let active_opacity = nearest_opacity_preset(state.preferences.click_through_opacity);
    let mut opacity_items = Vec::with_capacity(OPACITY_PRESETS.len());
    for &(val, label) in OPACITY_PRESETS {
        let item = CheckMenuItem::with_id(
            app,
            scoped_id(prefix, &opacity_key(val)),
            label,
            true,
            val == active_opacity,
            None::<&str>,
        )?;
        if let Some(s) = sync {
            s.register_opacity(val, item.clone());
        }
        opacity_items.push(item);
    }
    let opacity_refs: Vec<&dyn IsMenuItem<R>> =
        opacity_items.iter().map(|i| i as &dyn IsMenuItem<R>).collect();
    let opacity_submenu = Submenu::with_items(app, "Overlay Opacity", true, &opacity_refs)?;

    let active_compact = matching_compact_preset(
        state.window.compact_bounds.width,
        state.window.compact_bounds.height,
    );
    let mut compact_items = Vec::with_capacity(COMPACT_SIZE_PRESETS.len());
    for &(w, h, label) in COMPACT_SIZE_PRESETS {
        let item = CheckMenuItem::with_id(
            app,
            scoped_id(prefix, &compact_preset_key(w, h)),
            label,
            true,
            active_compact == Some((w, h)),
            None::<&str>,
        )?;
        if let Some(s) = sync {
            s.register_compact_preset(w, h, item.clone());
        }
        compact_items.push(item);
    }
    let compact_refs: Vec<&dyn IsMenuItem<R>> =
        compact_items.iter().map(|i| i as &dyn IsMenuItem<R>).collect();
    let compact_submenu = Submenu::with_items(app, "Compact Size Preset", true, &compact_refs)?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let open_config_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_SETTINGS_EDIT_CONFIG),
        "Edit Config && Hotkeys (state.json)",
        true,
        None::<&str>,
    )?;
    let reload_config_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_SETTINGS_RELOAD),
        "Reload Settings && Hotkeys",
        true,
        None::<&str>,
    )?;
    let open_logs_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_SETTINGS_OPEN_LOGS),
        "Open Logs Folder",
        true,
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let reset_defaults_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_SETTINGS_RESET),
        "Reset Settings to Defaults",
        true,
        None::<&str>,
    )?;

    for item in [
        &global_hotkeys_item as &dyn IsMenuItem<R>,
        &opacity_submenu,
        &compact_submenu,
        &sep1,
        &open_config_item,
        &reload_config_item,
        &open_logs_item,
        &sep2,
        &reset_defaults_item,
    ] {
        container.append_item(item)?;
    }

    Ok(())
}

fn populate_media_items<R: Runtime, C: MenuContainer<R>>(
    app: &AppHandle<R>,
    prefix: &str,
    state: &AppState,
    media: MediaStatusSnapshot,
    sync: Option<&MenuSyncHandles<R>>,
    container: &C,
) -> Result<(), PipFitError> {
    let hk = &state.preferences.hotkeys;
    let play_pause_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_PLAY_PAUSE),
        format!("Play / Pause ({})", hk.play_pause),
        true,
        media.is_playing,
        None::<&str>,
    )?;
    let seek_back_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_SEEK_BACK),
        format!("Seek -10s ({})", hk.seek_backward),
        true,
        None::<&str>,
    )?;
    let seek_forward_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_SEEK_FORWARD),
        format!("Seek +10s ({})", hk.seek_forward),
        true,
        None::<&str>,
    )?;
    let mute_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_MUTE),
        format!("Mute / Unmute ({})", hk.mute),
        true,
        media.is_muted,
        None::<&str>,
    )?;
    if let Some(s) = sync {
        s.register_playing(play_pause_item.clone());
        s.register_muted(mute_item.clone());
    }

    let (vol_up_label, vol_down_label) = match media.volume_percent {
        Some(pct) => (
            format!("Volume +5% [{pct}%] ({})", hk.volume_up),
            format!("Volume -5% [{pct}%] ({})", hk.volume_down),
        ),
        None => (
            format!("Volume +5% ({})", hk.volume_up),
            format!("Volume -5% ({})", hk.volume_down),
        ),
    };
    let vol_up_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_VOL_UP),
        vol_up_label,
        true,
        None::<&str>,
    )?;
    let vol_down_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_VOL_DOWN),
        vol_down_label,
        true,
        None::<&str>,
    )?;
    let sep_media = PredefinedMenuItem::separator(app)?;
    let back_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_BACK),
        format!("Back ({})", hk.back),
        media.can_go_back,
        None::<&str>,
    )?;
    let forward_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_FORWARD),
        format!("Forward ({})", hk.forward),
        media.can_go_forward,
        None::<&str>,
    )?;
    let reload_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_RELOAD),
        format!("Reload YouTube ({})", hk.reload),
        true,
        None::<&str>,
    )?;

    for item in [
        &play_pause_item as &dyn IsMenuItem<R>,
        &seek_back_item,
        &seek_forward_item,
        &mute_item,
        &vol_up_item,
        &vol_down_item,
        &sep_media,
        &back_item,
        &forward_item,
        &reload_item,
    ] {
        container.append_item(item)?;
    }

    Ok(())
}

pub fn build_snap_submenu<R: Runtime>(
    app: &AppHandle<R>,
    prefix: &str,
) -> Result<Submenu<R>, PipFitError> {
    let tl = MenuItem::with_id(app, scoped_id(prefix, KEY_SNAP_TOP_LEFT), "Top-Left", true, None::<&str>)?;
    let tr = MenuItem::with_id(app, scoped_id(prefix, KEY_SNAP_TOP_RIGHT), "Top-Right", true, None::<&str>)?;
    let bl = MenuItem::with_id(app, scoped_id(prefix, KEY_SNAP_BOTTOM_LEFT), "Bottom-Left", true, None::<&str>)?;
    let br = MenuItem::with_id(app, scoped_id(prefix, KEY_SNAP_BOTTOM_RIGHT), "Bottom-Right", true, None::<&str>)?;
    Ok(Submenu::with_items(
        app,
        "Snap to Corner",
        true,
        &[&tl, &tr, &bl, &br],
    )?)
}

fn truncate_menu_label(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn populate_bookmarks_items<R: Runtime>(
    app: &AppHandle<R>,
    prefix: &str,
    bookmarks: &[Bookmark],
    current_url: Option<&str>,
    submenu: &Submenu<R>,
) -> Result<(), PipFitError> {
    let add_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_BOOKMARK_ADD),
        "Bookmark Current Page",
        true,
        None::<&str>,
    )?;
    submenu.append(&add_item)?;

    let is_bookmarked = current_url.is_some_and(|u| bookmarks.iter().any(|b| b.url == u));
    if is_bookmarked {
        let remove_item = MenuItem::with_id(
            app,
            scoped_id(prefix, KEY_BOOKMARK_REMOVE),
            "Remove Current Bookmark",
            true,
            None::<&str>,
        )?;
        submenu.append(&remove_item)?;
    }

    let sep1 = PredefinedMenuItem::separator(app)?;
    submenu.append(&sep1)?;

    if bookmarks.is_empty() {
        let empty_item = MenuItem::with_id(
            app,
            scoped_id(prefix, "bm-empty"),
            "(No bookmarks saved)",
            false,
            None::<&str>,
        )?;
        submenu.append(&empty_item)?;
    } else {
        for (idx, bm) in bookmarks.iter().enumerate() {
            let label = truncate_menu_label(&bm.title, 42).replace('&', "&&");
            let item = MenuItem::with_id(
                app,
                scoped_id(prefix, &format!("bm-{idx}")),
                label,
                true,
                None::<&str>,
            )?;
            submenu.append(&item)?;
        }
    }

    let sep2 = PredefinedMenuItem::separator(app)?;
    let manage_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_BOOKMARK_MANAGE),
        "Manage Bookmarks (state.json)",
        true,
        None::<&str>,
    )?;
    submenu.append(&sep2)?;
    submenu.append(&manage_item)?;
    Ok(())
}

pub fn build_bookmarks_submenu<R: Runtime>(
    app: &AppHandle<R>,
    prefix: &str,
    bookmarks: &[Bookmark],
    current_url: Option<&str>,
    sync: Option<&MenuSyncHandles<R>>,
) -> Result<Submenu<R>, PipFitError> {
    let submenu = Submenu::new(app, "Bookmarks", true)?;
    populate_bookmarks_items(app, prefix, bookmarks, current_url, &submenu)?;
    if let Some(s) = sync {
        s.register_bookmarks_submenu(prefix, submenu.clone());
    }
    Ok(submenu)
}

pub fn build_settings_submenu<R: Runtime>(
    app: &AppHandle<R>,
    prefix: &str,
    state: &AppState,
    sync: Option<&MenuSyncHandles<R>>,
) -> Result<Submenu<R>, PipFitError> {
    let submenu = Submenu::new(app, "Settings", true)?;
    populate_settings_items(app, prefix, state, sync, &submenu)?;
    Ok(submenu)
}

pub fn build_media_submenu<R: Runtime>(
    app: &AppHandle<R>,
    prefix: &str,
    state: &AppState,
    media: MediaStatusSnapshot,
    sync: Option<&MenuSyncHandles<R>>,
    title: &str,
) -> Result<Submenu<R>, PipFitError> {
    let submenu = Submenu::new(app, title, true)?;
    populate_media_items(app, prefix, state, media, sync, &submenu)?;
    Ok(submenu)
}

/// Pops up the requested TitleBar dropdown menu (`PipFit`, `View`, `Media`, or `Settings`)
/// anchored directly below the clicked item on the integrated single-row titlebar.
pub fn show_titlebar_dropdown<R: Runtime>(
    app: &AppHandle<R>,
    window: &WebviewWindow<R>,
    state: &AppState,
    is_click_through: bool,
    kind: TitleBarMenuKind,
    anchor_x: i32,
    anchor_y: i32,
) -> Result<(), PipFitError> {
    let prefix = "pop";
    let hk = &state.preferences.hotkeys;
    let menu = Menu::new(app)?;

    match kind {
        TitleBarMenuKind::PipFit => {
            let open_clipboard_item = MenuItem::with_id(
                app,
                scoped_id(prefix, KEY_OPEN_CLIPBOARD),
                format!("Open YouTube URL from Clipboard ({})", hk.open_clipboard_url),
                true,
                None::<&str>,
            )?;
            let current_url = query_current_page_info(window).map(|(_, u)| u);
            let bookmarks_submenu = build_bookmarks_submenu(
                app,
                prefix,
                &state.bookmarks,
                current_url.as_deref(),
                None,
            )?;
            let reset_pos_item = MenuItem::with_id(
                app,
                scoped_id(prefix, KEY_RESET_POSITION),
                "Reset Window Position",
                true,
                None::<&str>,
            )?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit_item = MenuItem::with_id(
                app,
                scoped_id(prefix, KEY_QUIT),
                "Quit PipFit",
                true,
                None::<&str>,
            )?;
            menu.append_items(&[
                &open_clipboard_item,
                &bookmarks_submenu,
                &reset_pos_item,
                &sep,
                &quit_item,
            ])?;
        }
        TitleBarMenuKind::View => {
            let gaming_mode_item = CheckMenuItem::with_id(
                app,
                scoped_id(prefix, KEY_GAMING_MODE),
                format!("Gaming Mode ({})", hk.gaming_mode),
                true,
                state.preferences.gaming_mode,
                None::<&str>,
            )?;
            let always_on_top_item = CheckMenuItem::with_id(
                app,
                scoped_id(prefix, KEY_ALWAYS_ON_TOP),
                format!("Always on Top ({})", hk.always_on_top),
                true,
                state.window.always_on_top,
                None::<&str>,
            )?;
            let compact_mode_item = CheckMenuItem::with_id(
                app,
                scoped_id(prefix, KEY_COMPACT_MODE),
                format!("Borderless Compact Mode ({})", hk.compact_mode),
                true,
                state.window.compact_mode,
                None::<&str>,
            )?;
            let click_through_item = CheckMenuItem::with_id(
                app,
                scoped_id(prefix, KEY_CLICK_THROUGH),
                format!("Click-Through Overlay ({})", hk.click_through),
                true,
                is_click_through,
                None::<&str>,
            )?;
            let sep_view = PredefinedMenuItem::separator(app)?;
            let snap_submenu = build_snap_submenu(app, prefix)?;
            menu.append_items(&[
                &gaming_mode_item,
                &always_on_top_item,
                &compact_mode_item,
                &click_through_item,
                &sep_view,
                &snap_submenu,
            ])?;
        }
        TitleBarMenuKind::Media => {
            let media = query_media_status(window);
            populate_media_items(app, prefix, state, media, None, &menu)?;
        }
        TitleBarMenuKind::Settings => {
            populate_settings_items(app, prefix, state, None, &menu)?;
        }
    }

    #[cfg(windows)]
    if let Ok(hwnd) = crate::window::win32::hwnd_from_window(window) {
        crate::window::win32::focus_hwnd(hwnd);
    }

    window
        .as_ref()
        .window()
        .popup_menu_at(&menu, PhysicalPosition::new(anchor_x, anchor_y))?;
    Ok(())
}

/// Pops up a full native PipFit menu at the cursor (used by the Compact / Unlock floating bar).
pub fn show_popup_menu<R: Runtime>(
    app: &AppHandle<R>,
    window: &WebviewWindow<R>,
    state: &AppState,
    is_click_through: bool,
) -> Result<(), PipFitError> {
    let prefix = "pop";
    let hk = &state.preferences.hotkeys;

    let open_clipboard_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_OPEN_CLIPBOARD),
        format!("Open YouTube URL from Clipboard ({})", hk.open_clipboard_url),
        true,
        None::<&str>,
    )?;
    let gaming_mode_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_GAMING_MODE),
        format!("Gaming Mode ({})", hk.gaming_mode),
        true,
        state.preferences.gaming_mode,
        None::<&str>,
    )?;
    let always_on_top_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_ALWAYS_ON_TOP),
        format!("Always on Top ({})", hk.always_on_top),
        true,
        state.window.always_on_top,
        None::<&str>,
    )?;
    let compact_mode_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_COMPACT_MODE),
        format!("Borderless Compact Mode ({})", hk.compact_mode),
        true,
        state.window.compact_mode,
        None::<&str>,
    )?;
    let click_through_item = CheckMenuItem::with_id(
        app,
        scoped_id(prefix, KEY_CLICK_THROUGH),
        format!("Click-Through Overlay ({})", hk.click_through),
        true,
        is_click_through,
        None::<&str>,
    )?;
    let reset_pos_item = MenuItem::with_id(
        app,
        scoped_id(prefix, KEY_RESET_POSITION),
        "Reset Window Position",
        true,
        None::<&str>,
    )?;

    let media = query_media_status(window);
    let current_url = query_current_page_info(window).map(|(_, u)| u);
    let bookmarks_submenu = build_bookmarks_submenu(
        app,
        prefix,
        &state.bookmarks,
        current_url.as_deref(),
        None,
    )?;
    let snap_submenu = build_snap_submenu(app, prefix)?;
    let media_submenu =
        build_media_submenu(app, prefix, state, media, None, "Media && Navigation")?;
    let settings_submenu = build_settings_submenu(app, prefix, state, None)?;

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

    let popup = Menu::with_items(
        app,
        &[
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

    #[cfg(windows)]
    if let Ok(hwnd) = crate::window::win32::hwnd_from_window(window) {
        crate::window::win32::focus_hwnd(hwnd);
    }

    window.as_ref().window().popup_menu(&popup)?;
    Ok(())
}

/// Unified menu event dispatcher for System Tray (`tray-*`) and popup/dropdown menus (`pop-*`).
pub fn handle_menu_event<R: Runtime>(app: &AppHandle<R>, menu_id: &str) {
    let key = menu_id
        .strip_prefix("tray-")
        .or_else(|| menu_id.strip_prefix("pop-"))
        .or_else(|| menu_id.strip_prefix("win-"))
        .unwrap_or(menu_id);

    match key {
        KEY_SHOW_FOCUS => focus_main_window(app),
        KEY_OPEN_CLIPBOARD => execute_action(app, HotkeyAction::OpenClipboardUrl),
        KEY_GAMING_MODE => execute_action(app, HotkeyAction::GamingMode),
        KEY_ALWAYS_ON_TOP => execute_action(app, HotkeyAction::AlwaysOnTop),
        KEY_COMPACT_MODE => execute_action(app, HotkeyAction::CompactMode),
        KEY_CLICK_THROUGH => execute_action(app, HotkeyAction::ClickThrough),
        KEY_RESET_POSITION => execute_action(app, HotkeyAction::ResetWindowPosition),
        KEY_SNAP_TOP_LEFT => snap_corner_from_menu(app, SnapCorner::TopLeft),
        KEY_SNAP_TOP_RIGHT => snap_corner_from_menu(app, SnapCorner::TopRight),
        KEY_SNAP_BOTTOM_LEFT => snap_corner_from_menu(app, SnapCorner::BottomLeft),
        KEY_SNAP_BOTTOM_RIGHT => snap_corner_from_menu(app, SnapCorner::BottomRight),
        KEY_PLAY_PAUSE => execute_action(app, HotkeyAction::PlayPause),
        KEY_SEEK_BACK => execute_action(app, HotkeyAction::SeekBackward),
        KEY_SEEK_FORWARD => execute_action(app, HotkeyAction::SeekForward),
        KEY_MUTE => execute_action(app, HotkeyAction::Mute),
        KEY_VOL_UP => execute_action(app, HotkeyAction::VolumeUp),
        KEY_VOL_DOWN => execute_action(app, HotkeyAction::VolumeDown),
        KEY_BACK => execute_action(app, HotkeyAction::Back),
        KEY_FORWARD => execute_action(app, HotkeyAction::Forward),
        KEY_RELOAD => execute_action(app, HotkeyAction::Reload),
        KEY_BOOKMARK_ADD => {
            if let (Some(settings), Some(window)) = (
                app.try_state::<SettingsController>(),
                app.get_webview_window(MAIN_WINDOW_LABEL),
            ) {
                if let Some((title, url)) = query_current_page_info(&window) {
                    match settings.add_or_update_bookmark(title, url) {
                        Ok(list) => {
                            if let Some(sync) = app.try_state::<MenuSyncHandles<R>>() {
                                sync.sync_bookmarks(app, &list);
                            }
                        }
                        Err(err) => error!(error = %err, "failed to save YouTube bookmark"),
                    }
                } else {
                    warn!("active page is not a bookmarkable HTTPS YouTube URL");
                }
            }
        }
        KEY_BOOKMARK_REMOVE => {
            if let (Some(settings), Some(window)) = (
                app.try_state::<SettingsController>(),
                app.get_webview_window(MAIN_WINDOW_LABEL),
            ) {
                if let Some((_, url)) = query_current_page_info(&window) {
                    match settings.remove_bookmark_by_url(&url) {
                        Ok(list) => {
                            if let Some(sync) = app.try_state::<MenuSyncHandles<R>>() {
                                sync.sync_bookmarks(app, &list);
                            }
                        }
                        Err(err) => error!(error = %err, "failed to remove YouTube bookmark"),
                    }
                }
            }
        }
        KEY_BOOKMARK_MANAGE | KEY_SETTINGS_EDIT_CONFIG => {
            if let Some(settings) = app.try_state::<SettingsController>() {
                if let Err(err) = settings.open_config_file() {
                    error!(error = %err, "failed to open state.json");
                }
            }
        }
        KEY_GLOBAL_HOTKEYS => {
            if let Some(hk_ctrl) = app.try_state::<HotkeyController>() {
                match hk_ctrl.toggle_enabled(app) {
                    Ok(enabled) => {
                        if let Some(sync) = app.try_state::<MenuSyncHandles<R>>() {
                            sync.sync_global_hotkeys(enabled);
                        }
                    }
                    Err(err) => error!(error = %err, "failed to toggle global hotkeys"),
                }
            }
        }
        KEY_SETTINGS_RELOAD => {
            if let Some(settings) = app.try_state::<SettingsController>() {
                if let Err(err) = settings.reload_from_disk(app) {
                    error!(error = %err, "failed to reload settings from disk");
                }
            }
        }
        KEY_SETTINGS_OPEN_LOGS => {
            if let Some(settings) = app.try_state::<SettingsController>() {
                if let Err(err) = settings.open_logs_folder() {
                    error!(error = %err, "failed to open logs folder");
                }
            }
        }
        KEY_SETTINGS_RESET => {
            if let Some(settings) = app.try_state::<SettingsController>() {
                if let Err(err) = settings.reset_to_defaults(app) {
                    error!(error = %err, "failed to reset settings to defaults");
                }
            }
        }
        KEY_QUIT => {
            info!("quit requested from menu");
            app.exit(0);
        }
        other => {
            if let Some(val_str) = other.strip_prefix("opacity-") {
                if let Ok(opacity) = val_str.parse::<u8>() {
                    if let (Some(win_ctrl), Some(window)) = (
                        app.try_state::<WindowController>(),
                        app.get_webview_window(MAIN_WINDOW_LABEL),
                    ) {
                        match win_ctrl.set_click_through_opacity(app, &window, opacity) {
                            Ok(applied) => {
                                if let Some(sync) = app.try_state::<MenuSyncHandles<R>>() {
                                    sync.sync_opacity(applied);
                                }
                            }
                            Err(err) => error!(error = %err, "failed to update overlay opacity"),
                        }
                    }
                    return;
                }
            }

            if let Some(dims) = other.strip_prefix("compact-") {
                if let Some((w_str, h_str)) = dims.split_once('x') {
                    if let (Ok(w), Ok(h)) = (w_str.parse::<u32>(), h_str.parse::<u32>()) {
                        if let (Some(win_ctrl), Some(window)) = (
                            app.try_state::<WindowController>(),
                            app.get_webview_window(MAIN_WINDOW_LABEL),
                        ) {
                            if let Err(err) = win_ctrl.apply_compact_preset(app, &window, w, h) {
                                error!(error = %err, "failed to apply compact preset");
                            } else if let Some(sync) = app.try_state::<MenuSyncHandles<R>>() {
                                sync.sync_compact_preset(w, h);
                            }
                        }
                        return;
                    }
                }
            }

            if let Some(idx_str) = other.strip_prefix("bm-") {
                if let Ok(idx) = idx_str.parse::<usize>() {
                    if let (Some(settings), Some(window)) = (
                        app.try_state::<SettingsController>(),
                        app.get_webview_window(MAIN_WINDOW_LABEL),
                    ) {
                        if let Some(url) = settings.bookmark_url_at(idx) {
                            navigate_to_youtube_url(&window, &url);
                        }
                    }
                    return;
                }
            }

            warn!(menu_id = other, "unhandled menu item");
        }
    }
}

fn snap_corner_from_menu<R: Runtime>(app: &AppHandle<R>, corner: SnapCorner) {
    if let (Some(win_ctrl), Some(window)) = (
        app.try_state::<WindowController>(),
        app.get_webview_window(MAIN_WINDOW_LABEL),
    ) {
        if let Err(err) = win_ctrl.snap_to_corner(app, &window, corner) {
            error!(error = %err, ?corner, "failed to snap window to corner");
        }
    }
}

pub fn focus_main_window<R: Runtime>(app: &AppHandle<R>) {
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
