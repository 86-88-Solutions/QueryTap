use std::path::Path;

use querytap_store::{AuditCheck, AuditEntry};
use tauri::{AppHandle, Manager, State};

use super::{CmdResult, err};
use crate::state::AppState;

/// Newest first, a page of at most `limit` entries before `before`, of one action family.
#[tauri::command]
pub async fn audit_log(
    state: State<'_, AppState>,
    before: Option<i64>,
    limit: Option<usize>,
    action: Option<String>,
) -> CmdResult<Vec<AuditEntry>> {
    let limit = limit.unwrap_or(200).clamp(1, 1000);
    state
        .store()
        .audit_log(before, limit, action.as_deref())
        .map_err(err)
}

#[tauri::command]
pub async fn audit_actions(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    state.store().audit_actions().map_err(err)
}

/// Checks the hash chain and reports the first entry that does not match.
#[tauri::command]
pub async fn verify_audit(state: State<'_, AppState>) -> CmdResult<AuditCheck> {
    state.store().verify_audit().map_err(err)
}

/// Writes the whole log, or one action family, as CSV or JSON to the Downloads folder and
/// returns the file's path. In Remote mode it writes the server's log.
#[tauri::command]
pub async fn export_audit(
    app: AppHandle,
    state: State<'_, AppState>,
    action: Option<String>,
    format: String,
    file_name: String,
) -> CmdResult<String> {
    let name = Path::new(&file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "..")
        .ok_or("Enter a file name without folders.")?;
    let path = {
        let paths = app.path();
        paths
            .download_dir()
            .or_else(|_| paths.home_dir())
            .map_err(err)?
            .join(name)
    };
    let remote = app.state::<crate::remote::Remote>();
    let mut entries = Vec::new();
    let mut before = None;
    loop {
        let page: Vec<AuditEntry> = if remote.is_connected().await {
            let args = serde_json::json!({ "before": before, "limit": 1000, "action": action });
            let reply = crate::remote::call(&app, &state, &remote, "audit_log", args).await?;
            serde_json::from_value(reply).map_err(err)?
        } else {
            state
                .store()
                .audit_log(before, 1000, action.as_deref())
                .map_err(err)?
        };
        let Some(last) = page.last() else { break };
        before = Some(last.id);
        entries.extend(page);
    }
    let text = match format.as_str() {
        "json" => serde_json::to_string_pretty(&entries).map_err(err)?,
        "csv" => csv(&entries),
        _ => return Err(format!("{format} is not an export format.")),
    };
    std::fs::write(&path, text).map_err(err)?;
    crate::audit::record(
        &state,
        "export",
        format!(
            "audit log, {} entries as {format}: {}",
            entries.len(),
            path.display()
        ),
    );
    Ok(path.display().to_string())
}

/// Oldest first, with ISO times, like the query log export.
fn csv(entries: &[AuditEntry]) -> String {
    let field = |s: &str| {
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_owned()
        }
    };
    let mut out = String::from("id,time,actor,action,detail,address\n");
    for e in entries.iter().rev() {
        out.push_str(&format!(
            "{},{},{},{},{},{}\n",
            e.id,
            querytap_store::iso_time(e.at_ms),
            field(&e.actor),
            field(&e.action),
            field(&e.detail),
            field(e.address.as_deref().unwrap_or(""))
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quotes_fields_and_runs_oldest_first() {
        let entry = |id, detail: &str| AuditEntry {
            id,
            at_ms: 0,
            actor: "app".into(),
            action: "export".into(),
            detail: detail.into(),
            address: None,
        };
        let text = csv(&[entry(2, "a, \"b\""), entry(1, "plain")]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[1], "1,1970-01-01T00:00:00.000Z,app,export,plain,");
        assert_eq!(
            lines[2],
            "2,1970-01-01T00:00:00.000Z,app,export,\"a, \"\"b\"\"\","
        );
    }
}
