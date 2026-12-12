pub mod audio;
pub mod error;
pub mod gaming_mode;
pub mod hotkeys;
pub mod logging;
pub mod menu;
pub mod settings;
pub mod state;
pub mod tray;
pub mod webview;
pub mod window;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Context;
use tauri::{Manager, RunEvent, WindowEvent};
use tracing::{error, info, warn, Level};

use crate::gaming_mode::GamingModeController;
use crate::hotkeys::HotkeyController;
use crate::settings::SettingsController;
use crate::state::{
    load_state, resolve_app_data_dir, resolve_webview_user_data_dir, save_state_atomic,
    state_file_path, AppState, WindowBounds,
};
use crate::webview::{RecoveryCoordinator, MAIN_WINDOW_LABEL};
use crate::window::monitor::{MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH};
use crate::window::win32::{focus_existing_pipfit_window, SingleInstanceGuard};
use crate::window::WindowController;

/// Entry point for the PipFit application.
pub fn run() -> anyhow::Result<()> {
    #[cfg(windows)]
    let _single_instance_guard = match SingleInstanceGuard::acquire_default()? {
        Some(guard) => guard,
        None => {
            focus_existing_pipfit_window();
            return Ok(());
        }
    };

    let app_data_dir = resolve_app_data_dir().context("failed to resolve PipFit app data dir")?;
    let state_path = state_file_path(&app_data_dir);
    let initial_state = load_state(&state_path);
    let initial_gaming_mode = initial_state.preferences.gaming_mode;
    let initial_hotkeys_enabled = initial_state.preferences.global_hotkeys_enabled;

    let initial_log_level = if initial_gaming_mode {
        Level::ERROR
    } else {
        Level::INFO
    };
    let logging_guard =
        logging::init_logging(&app_data_dir, initial_log_level).context("failed to init logging")?;

    info!(
        version = env!("CARGO_PKG_VERSION"),
        app_data_dir = %app_data_dir.display(),
        log_dir = %logging_guard.log_dir().display(),
        gaming_mode = initial_gaming_mode,
        "starting PipFit"
    );

    let user_data_dir = resolve_webview_user_data_dir(&app_data_dir)
        .context("failed to resolve WebView2 UserData directory")?;
    let shared_state = Arc::new(Mutex::new(initial_state));

    let setup_state = Arc::clone(&shared_state);
    let exit_state = Arc::clone(&shared_state);
    let exit_state_path = state_path.clone();
    let flushed_on_exit = Arc::new(AtomicBool::new(false));
    let close_flushed = Arc::clone(&flushed_on_exit);

    let log_dir = logging_guard.log_dir().to_path_buf();
    let gaming_controller = GamingModeController::new(
        initial_gaming_mode,
        logging_guard,
        Arc::clone(&shared_state),
        state_path.clone(),
    );
    let window_controller = WindowController::new(Arc::clone(&shared_state), state_path.clone());
    let hotkey_controller = HotkeyController::new(
        initial_hotkeys_enabled,
        Arc::clone(&shared_state),
        state_path.clone(),
    );
    let settings_controller =
        SettingsController::new(Arc::clone(&shared_state), state_path.clone(), log_dir);

    let recovery_coordinator =
        RecoveryCoordinator::new(user_data_dir.clone(), Arc::clone(&shared_state));

    let shortcut_plugin = tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            if let Some(ctrl) = app.try_state::<HotkeyController>() {
                ctrl.handle_shortcut_event(app, shortcut, event.state());
            }
        })
        .build();

    let app = tauri::Builder::default()
        .plugin(shortcut_plugin)
        .manage(gaming_controller)
        .manage(window_controller)
        .manage(hotkey_controller)
        .manage(settings_controller)
        .manage(recovery_coordinator)
        .on_menu_event(|app, event| menu::handle_menu_event(app, event.id().as_ref()))
        .setup(move |app| {
            let handle = app.handle();
            let snapshot = setup_state
                .lock()
                .expect("shared state mutex should not be poisoned")
                .clone();
            let sync_handles = menu::MenuSyncHandles::new();
            tray::init_tray(handle, &snapshot, &sync_handles)?;
            app.manage(sync_handles);
            webview::create_main_window(handle, user_data_dir, setup_state)?;
            handle.state::<HotkeyController>().register_from_state(handle);
            Ok(())
        })
        .on_window_event(move |window, event| {
            if window.label() != MAIN_WINDOW_LABEL {
                return;
            }
            match event {
                WindowEvent::Moved(_) => {
                    let app = window.app_handle();
                    if let (Some(win_ctrl), Some(wv)) = (
                        app.try_state::<WindowController>(),
                        app.get_webview_window(MAIN_WINDOW_LABEL),
                    ) {
                        win_ctrl.sync_compact_bar(app, &wv);
                    }
                }
                WindowEvent::Resized(_) => {
                    let app = window.app_handle();
                    if let (Some(win_ctrl), Some(wv)) = (
                        app.try_state::<WindowController>(),
                        app.get_webview_window(MAIN_WINDOW_LABEL),
                    ) {
                        if win_ctrl.is_compact_mode() && wv.is_fullscreen().unwrap_or(false) {
                            win_ctrl.reclaim_compact_from_fullscreen(app, &wv);
                            return;
                        }
                        win_ctrl.refresh_titlebar_visual(&wv);
                        win_ctrl.sync_compact_bar(app, &wv);
                    }
                }
                WindowEvent::CloseRequested { .. } => {
                    let is_recovering = window
                        .app_handle()
                        .try_state::<RecoveryCoordinator>()
                        .is_some_and(|r| r.is_recovering());
                    if !is_recovering {
                        capture_window_geometry(window, &shared_state);
                        flush_state_once(&state_path, &shared_state, &close_flushed);
                    }
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .context("failed to build PipFit Tauri application")?;

    app.run(move |app_handle, event| match &event {
        RunEvent::ExitRequested { api, .. } => {
            if app_handle
                .try_state::<RecoveryCoordinator>()
                .is_some_and(|r| r.is_recovering())
            {
                api.prevent_exit();
                return;
            }
            shutdown_cleanup(app_handle, &exit_state, &exit_state_path, &flushed_on_exit);
        }
        RunEvent::Exit => {
            shutdown_cleanup(app_handle, &exit_state, &exit_state_path, &flushed_on_exit);
        }
        _ => {}
    });

    Ok(())
}

fn shutdown_cleanup<R: tauri::Runtime>(
    app_handle: &tauri::AppHandle<R>,
    shared_state: &Arc<Mutex<AppState>>,
    state_path: &std::path::Path,
    flushed_on_exit: &AtomicBool,
) {
    if let Some(hk) = app_handle.try_state::<HotkeyController>() {
        hk.unregister_all(app_handle);
    }
    if let Some(window) = app_handle.get_webview_window(MAIN_WINDOW_LABEL) {
        capture_window_geometry(&window.as_ref().window(), shared_state);
    }
    if flush_state_once(state_path, shared_state, flushed_on_exit) {
        info!("PipFit shutdown complete");
    }
}

fn capture_window_geometry<R: tauri::Runtime>(
    window: &tauri::Window<R>,
    shared_state: &Arc<Mutex<AppState>>,
) {
    let is_maximized = window.is_maximized().unwrap_or(false);
    let is_minimized = window.is_minimized().unwrap_or(false);
    let is_fullscreen = window.is_fullscreen().unwrap_or(false);

    if let Ok(mut guard) = shared_state.lock() {
        guard.window.maximized = is_maximized;
        if !is_maximized && !is_minimized && !is_fullscreen {
            if let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) {
                let bounds = WindowBounds {
                    x: pos.x,
                    y: pos.y,
                    width: size.width.max(MIN_WINDOW_WIDTH),
                    height: size.height.max(MIN_WINDOW_HEIGHT),
                };
                if guard.window.compact_mode {
                    guard.window.compact_bounds = bounds;
                } else {
                    guard.window.normal_bounds = bounds;
                }
            }
        }
    }
}

/// Flushes `state.json` at most once per shutdown sequence. Returns `true` if this call
/// performed the flush.
fn flush_state_once(
    path: &std::path::Path,
    shared_state: &Arc<Mutex<AppState>>,
    already_flushed: &AtomicBool,
) -> bool {
    if already_flushed.swap(true, Ordering::AcqRel) {
        return false;
    }

    match shared_state.lock() {
        Ok(guard) => {
            if let Err(err) = save_state_atomic(path, &guard) {
                error!(path = %path.display(), error = %err, "failed to flush state.json");
            } else {
                info!(path = %path.display(), url = %guard.last_url, "flushed state.json");
            }
        }
        Err(err) => {
            warn!(error = %err, "shared state mutex poisoned during flush");
        }
    }
    true
}
