use querytap_store::{
    IssueGroup, ListenerDef, Pruned, QueryFilter, QueryRecord, Retention, Rules, Usage,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::ca::CaStatus;
use crate::listeners::{ListenerStatus, validate};
use crate::state::{AppState, listeners_changed, now_ms};

type CmdResult<T> = Result<T, String>;

fn err(e: impl ToString) -> String {
    e.to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    path: String,
    retention: Retention,
    usage: Usage,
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
    })
}

#[tauri::command]
pub async fn set_retention(state: State<'_, AppState>, retention: Retention) -> CmdResult<Pruned> {
    let store = state.store();
    store.set_retention(&retention).map_err(err)?;
    store.prune(now_ms()).map_err(err)
}

#[tauri::command]
pub async fn prune_captures(state: State<'_, AppState>) -> CmdResult<Pruned> {
    state.store().prune(now_ms()).map_err(err)
}

#[tauri::command]
pub async fn clear_captures(state: State<'_, AppState>) -> CmdResult<()> {
    state.store().clear().map_err(err)
}

#[tauri::command]
pub async fn listeners(state: State<'_, AppState>) -> CmdResult<Vec<ListenerStatus>> {
    Ok(state.statuses())
}

/// Saves a listener. New listeners start right away and running ones restart.
#[tauri::command]
pub async fn save_listener(
    app: AppHandle,
    state: State<'_, AppState>,
    def: ListenerDef,
) -> CmdResult<ListenerStatus> {
    validate(&def)?;
    let restart = def.id == 0 || state.listeners.is_running(def.id);
    let saved = state.store().save_listener(&def).map_err(err)?;
    if restart {
        let _ = state.start(&saved).await;
    }
    listeners_changed(&app);
    state
        .statuses()
        .into_iter()
        .find(|s| s.def.id == saved.id)
        .ok_or_else(|| "The listener was not saved.".into())
}

#[tauri::command]
pub async fn delete_listener(app: AppHandle, state: State<'_, AppState>, id: u64) -> CmdResult<()> {
    state.listeners.stop(id).await;
    state.store().delete_listener(id).map_err(err)?;
    listeners_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn start_listener(app: AppHandle, state: State<'_, AppState>, id: u64) -> CmdResult<()> {
    let def = state
        .defs()
        .into_iter()
        .find(|d| d.id == id)
        .ok_or("That listener no longer exists.")?;
    let result = state.start(&def).await;
    listeners_changed(&app);
    result
}

#[tauri::command]
pub async fn stop_listener(app: AppHandle, state: State<'_, AppState>, id: u64) -> CmdResult<()> {
    state.listeners.stop(id).await;
    listeners_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn start_all(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    state.start_all(false).await;
    listeners_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn stop_all(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    state.stop_all().await;
    listeners_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn queries(
    state: State<'_, AppState>,
    filter: QueryFilter,
) -> CmdResult<Vec<QueryRecord>> {
    state.store().queries(&filter).map_err(err)
}

#[tauri::command]
pub async fn rules(state: State<'_, AppState>) -> CmdResult<Rules> {
    state.store().rules().map_err(err)
}

#[tauri::command]
pub async fn set_rules(state: State<'_, AppState>, rules: Rules) -> CmdResult<()> {
    state.store().set_rules(&rules).map_err(err)
}

#[tauri::command]
pub async fn issue_groups(state: State<'_, AppState>) -> CmdResult<Vec<IssueGroup>> {
    state.store().issue_groups().map_err(err)
}

#[tauri::command]
pub async fn ca_status(state: State<'_, AppState>) -> CmdResult<Option<CaStatus>> {
    state.ca.status()
}

/// Creates the CA, or replaces it. Running listeners that accept TLS restart with the new CA.
#[tauri::command]
pub async fn regenerate_ca(app: AppHandle, state: State<'_, AppState>) -> CmdResult<CaStatus> {
    state.ca.regenerate()?;
    for def in state.defs() {
        if def.client_tls != "off" && state.listeners.is_running(def.id) {
            let _ = state.start(&def).await;
        }
    }
    listeners_changed(&app);
    state
        .ca
        .status()?
        .ok_or_else(|| "The CA was not created.".into())
}

/// Writes the CA to the Downloads folder as `pem` or `jks` and returns the file path.
#[tauri::command]
pub async fn export_ca(
    app: AppHandle,
    state: State<'_, AppState>,
    format: String,
) -> CmdResult<String> {
    let dir = app.path().download_dir().map_err(err)?;
    Ok(state.ca.export(&format, &dir)?.display().to_string())
}

#[tauri::command]
pub async fn trust_ca(state: State<'_, AppState>) -> CmdResult<()> {
    let ca = state.ca.clone();
    tauri::async_runtime::spawn_blocking(move || ca.trust())
        .await
        .map_err(err)?
}
