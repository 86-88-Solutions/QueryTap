use querytap_store::{DeleteScope, Deleted, Pruned, Retention, Usage};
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
    let deleted = state.delete_captures(&DeleteScope::All)?;
    state.store().compact().map_err(err)?;
    crate::audit::record(
        &state,
        "captures.delete_all",
        format!("removed {} queries", deleted.queries),
    );
    Ok(())
}

/// How many queries a delete would remove, for its confirm step.
#[tauri::command]
pub async fn count_deletable(state: State<'_, AppState>, scope: DeleteScope) -> CmdResult<u64> {
    state.store().count_deletable(&scope).map_err(err)
}

#[tauri::command]
pub async fn delete_captures(state: State<'_, AppState>, scope: DeleteScope) -> CmdResult<Deleted> {
    let deleted = state.delete_captures(&scope)?;
    let what = match &scope {
        DeleteScope::Filter { filter } => {
            // The search text may be the very value deleted, so it stays out of the log.
            let mut parts = Vec::new();
            if let Some(l) = filter.listener {
                parts.push(format!("listener {l}"));
            }
            if let Some(s) = filter.since_ms {
                parts.push(format!("from {}", querytap_store::iso_time(s)));
            }
            if let Some(u) = filter.until_ms {
                parts.push(format!("until {}", querytap_store::iso_time(u)));
            }
            if filter.text.as_deref().is_some_and(|t| !t.is_empty()) {
                parts.push("a search".into());
            }
            if parts.is_empty() {
                "a filter".into()
            } else {
                parts.join(", ")
            }
        }
        DeleteScope::Queries { ids } => format!("{} chosen", ids.len()),
        DeleteScope::All => "everything".into(),
    };
    crate::audit::record(
        &state,
        "captures.delete",
        format!("removed {} queries: {what}", deleted.queries),
    );
    Ok(deleted)
}

/// Rewrites the store into the least space now, as the daily compaction does.
#[tauri::command]
pub async fn compact_store(state: State<'_, AppState>) -> CmdResult<()> {
    state.store().compact().map_err(err)?;
    crate::audit::record(&state, "captures.compact", String::new());
    Ok(())
}

/// Settings > Storage > Wipe all data: restarts the app, which then overwrites the store and
/// makes a new key, so nothing captured before can be read.
#[tauri::command]
pub async fn wipe_all_data(app: AppHandle) -> CmdResult<()> {
    crate::startup::request_wipe(&app)?;
    app.restart();
}

/// Settings > Storage > Change key: re-encrypts the store with a new key in the OS keychain.
#[tauri::command]
pub async fn change_store_key(state: State<'_, AppState>) -> CmdResult<()> {
    crate::startup::change_key(&state)
}
