use querytap_store::{Pruned, Retention, Usage};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::{CmdResult, err};
use crate::state::{AppState, now_ms};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    path: String,
    retention: Retention,
    usage: Usage,
    encrypted: bool,
}

#[tauri::command]
pub async fn storage(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Storage> {
    let store = state.store();
    Ok(Storage {
        path: app
            .path()
            .app_data_dir()
            .map_err(err)?
            .display()
            .to_string(),
        retention: store.retention().map_err(err)?,
        usage: store.usage().map_err(err)?,
        encrypted: store.encrypted(),
    })
}

#[tauri::command]
pub async fn set_retention(state: State<'_, AppState>, retention: Retention) -> CmdResult<Pruned> {
    let pruned = {
        let store = state.store();
        store.set_retention(&retention).map_err(err)?;
        store.prune(now_ms()).map_err(err)?
    };
    crate::audit::record(
        &state,
        "retention.change",
        format!(
            "captures {}, size cap {}, hourly stats {}, audit log {}; removed {} queries",
            days(retention.max_age_days),
            retention
                .max_bytes
                .map_or_else(|| "none".into(), |b| format!("{} GB", b >> 30)),
            days(retention.stats_days),
            days(retention.audit_days),
            pruned.queries
        ),
    );
    Ok(pruned)
}

fn days(days: Option<u32>) -> String {
    days.map_or_else(|| "until deleted".into(), |d| format!("{d} days"))
}

#[tauri::command]
pub async fn prune_captures(state: State<'_, AppState>) -> CmdResult<Pruned> {
    let pruned = state.store().prune(now_ms()).map_err(err)?;
    crate::audit::record(
        &state,
        "captures.prune",
        format!("removed {} queries", pruned.queries),
    );
    Ok(pruned)
}

#[tauri::command]
pub async fn clear_captures(state: State<'_, AppState>) -> CmdResult<()> {
    let queries = state.store().usage().map_err(err)?.queries;
    state.store().clear().map_err(err)?;
    crate::audit::record(
        &state,
        "captures.delete_all",
        format!("removed {queries} queries"),
    );
    Ok(())
}

/// Settings > Storage > Change key: re-encrypts the store with a new key in the OS keychain.
#[tauri::command]
pub async fn change_store_key(state: State<'_, AppState>) -> CmdResult<()> {
    crate::startup::change_key(&state)
}
