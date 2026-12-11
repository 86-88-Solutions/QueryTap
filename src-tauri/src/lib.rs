mod ca;
mod commands;
mod listeners;
mod state;
mod tray;
mod updates;

use tauri::{AppHandle, Manager, Runtime, WindowEvent};

pub const MAIN_WINDOW: &str = "main";

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_main_window(app)
        }))
        .invoke_handler(tauri::generate_handler![
            commands::storage,
            commands::set_retention,
            commands::prune_captures,
            commands::clear_captures,
            commands::listeners,
            commands::save_listener,
            commands::delete_listener,
            commands::start_listener,
            commands::stop_listener,
            commands::start_all,
            commands::stop_all,
            commands::queries,
            commands::rules,
            commands::set_rules,
            commands::tuning,
            commands::set_tuning,
            commands::mute_query,
            commands::unmute_query,
            commands::recheck,
            commands::issue_groups,
            commands::ca_status,
            commands::regenerate_ca,
            commands::export_ca,
            commands::trust_ca,
            commands::untrust_ca,
            commands::masking,
            commands::set_masking,
            updates::update_settings,
            updates::set_update_settings,
            updates::check_for_updates,
            updates::open_release,
        ])
        .setup(|app| {
            app.manage(state::AppState::new(app.handle())?);
            tray::create(app.handle())?;
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                handle.state::<state::AppState>().start_all(true).await;
                state::listeners_changed(&handle);
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == MAIN_WINDOW
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("failed to build QueryTap")
        .run(|_app, _event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                show_main_window(_app);
            }
        });
}

pub fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}
