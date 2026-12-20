mod askai;
mod audit;
mod commands;
mod keychain;
mod lock;
mod mcp;
mod remote;
mod startup;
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
        .invoke_handler(lock::guard(tauri::generate_handler![
            remote::probe_server,
            remote::servers,
            remote::save_server,
            remote::delete_server,
            remote::connect_server,
            remote::disconnect_server,
            remote::sign_in_server,
            remote::sign_out_server,
            remote::remote,
            commands::audit::audit_log,
            commands::audit::audit_actions,
            commands::audit::verify_audit,
            commands::audit::export_audit,
            startup::store_status,
            startup::start_fresh,
            lock::lock_status,
            lock::unlock,
            lock::wipe_locked_app,
            lock::lock_settings,
            lock::enable_lock,
            lock::set_lock_options,
            lock::change_lock_passphrase,
            lock::disable_lock,
            lock::lock_now,
            lock::lock_activity,
            commands::audit::audit_log,
            commands::audit::audit_actions,
            commands::audit::verify_audit,
            commands::audit::export_audit,
            commands::storage::storage,
            commands::storage::change_store_key,
            commands::storage::set_retention,
            commands::storage::prune_captures,
            commands::storage::clear_captures,
            commands::storage::count_deletable,
            commands::storage::delete_captures,
            commands::storage::compact_store,
            commands::storage::wipe_all_data,
            commands::listeners::listeners,
            commands::listeners::save_listener,
            commands::listeners::delete_listener,
            commands::listeners::start_listener,
            commands::listeners::stop_listener,
            commands::listeners::start_all,
            commands::listeners::stop_all,
            commands::queries::queries,
            commands::rules::rules,
            commands::rules::set_rules,
            commands::tuning::tuning,
            commands::tuning::set_tuning,
            commands::tuning::mute_query,
            commands::tuning::unmute_query,
            commands::rules::recheck,
            commands::rules::issue_groups,
            commands::stats::query_stats,
            commands::timeline::timeline,
            commands::indexes::index_suggestions,
            commands::replay::replay_preview,
            commands::replay::replay_start,
            commands::replay::replay_status,
            commands::replay::replay_cancel,
            commands::stats::query_trends,
            commands::stats::compare_stats,
            commands::stats::tag_keys,
            commands::stats::tag_stats,
            commands::ca::ca_status,
            commands::ca::regenerate_ca,
            commands::ca::export_ca,
            commands::ca::trust_ca,
            commands::ca::untrust_ca,
            commands::masking::masking,
            commands::masking::set_masking,
            commands::masking::test_masking,
            commands::masking::apply_masking,
            commands::explain::explain_login,
            commands::explain::explain_writes,
            commands::explain::explain_query,
            commands::askai::ask_ai_settings,
            commands::askai::set_ask_ai_settings,
            commands::askai::ask_ai_models,
            commands::askai::test_ask_ai,
            commands::askai::ask_ai_preview,
            commands::askai::ask_ai,
            commands::autoexplain::auto_explain,
            commands::autoexplain::set_auto_explain,
            commands::autoexplain::query_plan,
            commands::planhistory::plan_history,
            commands::planhistory::history_plan,
            commands::export::export_log,
            commands::export::inline_params,
            updates::update_settings,
            updates::set_update_settings,
            updates::check_for_updates,
            updates::open_release,
            mcp::mcp_settings,
            mcp::set_mcp_settings,
            mcp::new_mcp_token,
        ]))
        .setup(|app| {
            app.manage(startup::Startup::default());
            app.manage(remote::Remote::default());
            app.manage(mcp::LocalMcp::default());
            app.manage(lock::Lock::default());
            tray::create(app.handle())?;
            startup::begin(app.handle());
            lock::watch(app.handle());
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
