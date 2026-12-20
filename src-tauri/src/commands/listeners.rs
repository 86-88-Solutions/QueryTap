use querytap_store::ListenerDef;
use tauri::{AppHandle, State};

use super::{CmdResult, err};
use crate::state::{AppState, listeners_changed};
use querytap_core::listeners::{ListenerStatus, validate};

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
    crate::audit::record(
        &state,
        if def.id == 0 {
            "listener.add"
        } else {
            "listener.edit"
        },
        format!(
            "{} ({:?} on {}:{} to {}:{}, capture {:?})",
            saved.name,
            saved.engine,
            saved.bind_host,
            saved.bind_port,
            saved.upstream_host,
            saved.upstream_port,
            saved.capture
        ),
    );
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
    let name = state
        .defs()
        .into_iter()
        .find(|d| d.id == id)
        .map_or_else(|| format!("listener {id}"), |d| d.name);
    state.listeners.stop(id).await;
    state.store().delete_listener(id).map_err(err)?;
    crate::audit::record(&state, "listener.delete", name);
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
