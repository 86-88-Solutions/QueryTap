use querytap_core::explain::target;
use querytap_explain::{Engine, Plan};
use serde::Serialize;
use tauri::State;

use super::{CmdResult, err};
use crate::state::AppState;

#[derive(Serialize)]
pub struct Login {
    user: String,
    database: String,
}

/// The user and database to prefill in the editor for a captured connection.
#[tauri::command]
pub fn explain_login(state: State<'_, AppState>, connection: u64) -> CmdResult<Login> {
    let (user, database) = state.store().connection_login(connection).map_err(err)?;
    Ok(Login {
        user: user.unwrap_or_default(),
        database: database.unwrap_or_default(),
    })
}

/// Whether the statement could change data, parsed with the listener's SQL dialect.
#[tauri::command]
pub fn explain_writes(state: State<'_, AppState>, listener: u64, sql: String) -> bool {
    let engine = state
        .defs()
        .into_iter()
        .find(|d| d.id == listener)
        .map_or(Engine::Postgres, |d| d.engine);
    querytap_explain::writes(engine, &sql)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn explain_query(
    state: State<'_, AppState>,
    listener: u64,
    user: String,
    database: String,
    password: String,
    sql: String,
    analyze: bool,
    buffers: Option<bool>,
    confirm_writes: bool,
) -> CmdResult<Plan> {
    let def = state
        .defs()
        .into_iter()
        .find(|d| d.id == listener)
        .ok_or("This listener no longer exists.")?;
    let engine = def.engine;
    let target = target(def, user, database, password)?;
    let options = querytap_explain::Options {
        analyze,
        buffers: buffers.unwrap_or(false),
        confirm_writes,
    };
    querytap_explain::explain(engine, &target, &sql, options)
        .await
        .map_err(err)
}
