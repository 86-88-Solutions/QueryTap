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
    let tls = Upstream::new(&def.upstream_host, &tls_config(&def)?).map_err(err)?;
    Ok(Target {
        host: def.upstream_host,
        port: def.upstream_port,
        user,
        database,
        password,
        tls,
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

#[tauri::command]
pub fn explain_writes(sql: String) -> bool {
    querytap_explain::writes(&sql)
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
    let target = target(def, user, database, password)?;
    querytap_explain::explain(Engine::Postgres, &target, &sql, analyze, confirm_writes)
        .await
        .map_err(err)
}
