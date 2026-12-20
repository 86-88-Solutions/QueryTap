use querytap_core::replay::{ReplayPreview, ReplayRequest, ReplayStatus};
use tauri::State;

use super::CmdResult;
use crate::state::AppState;

/// How many statements a replay would send and skip.
#[tauri::command]
pub async fn replay_preview(
    state: State<'_, AppState>,
    request: ReplayRequest,
) -> CmdResult<ReplayPreview> {
    state.replay_preview(&request)
}

#[tauri::command]
pub fn replay_start(
    state: State<'_, AppState>,
    request: ReplayRequest,
    password: String,
) -> CmdResult<()> {
    let detail = replay_detail(&state, &request);
    state.replay_start(request, password, None)?;
    crate::audit::record(&state, "replay.start", detail);
    Ok(())
}

/// Where the statements go and as whom. The password is never part of the request.
fn replay_detail(state: &AppState, request: &ReplayRequest) -> String {
    let defs = state.defs();
    let name = |id: u64| {
        defs.iter()
            .find(|d| d.id == id)
            .map_or_else(|| format!("listener {id}"), |d| d.name.clone())
    };
    let target = request.target.unwrap_or(request.listener);
    let target = defs.iter().find(|d| d.id == target).map_or_else(
        || name(target),
        |d| format!("{} ({}:{})", d.name, d.upstream_host, d.upstream_port),
    );
    format!(
        "from {} to {target} as {}@{}{}",
        name(request.listener),
        request.user,
        request.database,
        if request.disposable {
            ", writes included"
        } else {
            ""
        }
    )
}

#[tauri::command]
pub fn replay_status(state: State<'_, AppState>) -> ReplayStatus {
    state.replay_status()
}

#[tauri::command]
pub fn replay_cancel(state: State<'_, AppState>) {
    state.replay_cancel();
}
