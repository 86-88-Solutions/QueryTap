use querytap_explain::{Engine, Plan, Target};
use querytap_proxy::Upstream;
use querytap_store::ListenerDef;
use serde::Serialize;
use tauri::State;

use super::{CmdResult, err};
use crate::listeners::tls_config;
use crate::state::AppState;

#[derive(Serialize)]
pub struct Login {
    user: String,
    database: String,
}

/// Where to run `EXPLAIN` for a listener: its upstream, with the listener's TLS settings.
pub fn target(
    def: ListenerDef,
    user: String,
    database: String,
    password: String,
) -> CmdResult<Target> {
    let config = tls_config(&def)?;
    let tls = Upstream::new(&def.upstream_host, &config).map_err(err)?;
    Ok(Target {
        host: def.upstream_host,
        port: def.upstream_port,
        user,
        database,
        password,
        tls,
        tls_config: Some(config),
    })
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
    confirm_writes: bool,
) -> CmdResult<Plan> {
    let def = state
        .defs()
        .into_iter()
        .find(|d| d.id == listener)
        .ok_or("This listener no longer exists.")?;
    let engine = def.engine;
    let target = target(def, user, database, password)?;
    querytap_explain::explain(engine, &target, &sql, analyze, confirm_writes)
        .await
        .map_err(err)
}
