//! Runs `EXPLAIN` on queries the slow query rule flagged, on listeners that opted in, and files
//! what the plan shows. The login comes from the listener's settings and the OS keychain.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use querytap_explain::{Kind, Plan, explain, explainable, findings, worse, writes};
use querytap_store::{Issue, QueryRecord, Rule, Store, inline_params};
use tauri::async_runtime::Mutex as AsyncMutex;
use tracing::warn;

use crate::commands::explain::target;

/// A query shape is explained again only after this long.
const WINDOW: Duration = Duration::from_secs(600);
const SERVICE: &str = "QueryTap";

/// One `EXPLAIN` at a time, so a burst of slow queries cannot pile onto the database.
static GATE: AsyncMutex<()> = AsyncMutex::const_new(());
static SEEN: OnceLock<Mutex<HashMap<(u64, String), Instant>>> = OnceLock::new();

fn entry(listener: u64) -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new(SERVICE, &format!("EXPLAIN login, listener {listener}"))
}

pub fn password(listener: u64) -> Result<Option<String>, String> {
    match entry(listener).and_then(|e| e.get_password()) {
        Ok(password) => Ok(Some(password)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("The OS keychain is not available: {e}")),
    }
}

pub fn set_password(listener: u64, password: &str) -> Result<(), String> {
    entry(listener)
        .and_then(|e| e.set_password(password))
        .map_err(|e| format!("The OS keychain is not available: {e}"))
}

/// Whether this shape on this listener is due, and marks it as taken.
fn claim(listener: u64, fingerprint: &str) -> bool {
    let mut seen = SEEN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    seen.retain(|_, at| at.elapsed() < WINDOW);
    seen.insert((listener, fingerprint.to_owned()), Instant::now())
        .is_none()
}

/// Starts auto-EXPLAIN for the slow queries in a batch of stored queries. Returns at once, so
/// the writer is never held up.
pub fn schedule(store: &Arc<Mutex<Store>>, records: &[QueryRecord]) {
    let due: Vec<_> = records
        .iter()
        .filter(|r| {
            r.error.is_none()
                && r.issues.iter().any(|i| i.rule == Rule::SlowQuery)
                && explainable(&r.sql)
        })
        .map(|r| {
            (
                r.id,
                r.listener,
                r.fingerprint.clone(),
                inline_params(&r.sql, &r.params),
            )
        })
        .collect();
    if due.is_empty() {
        return;
    }
    let store = store.clone();
    tauri::async_runtime::spawn(async move {
        for (id, listener, fingerprint, sql) in due {
            let _gate = GATE.lock().await;
            if let Err(e) = run(&store, id, listener, &fingerprint, &sql).await {
                warn!(listener, "auto-EXPLAIN failed: {e}");
            }
        }
    });
}

async fn run(
    store: &Mutex<Store>,
    id: i64,
    listener: u64,
    fingerprint: &str,
    sql: &str,
) -> Result<(), String> {
    let (config, def) = {
        let store = store.lock().unwrap_or_else(|e| e.into_inner());
        let config = store.auto_explain(listener).map_err(|e| e.to_string())?;
        let def = store.listeners().map_err(|e| e.to_string())?;
        (config, def.into_iter().find(|d| d.id == listener))
    };
    let Some(def) = def.filter(|_| config.enabled) else {
        return Ok(());
    };
    if !claim(listener, fingerprint) {
        return Ok(());
    }
    let password = password(listener)?.ok_or("no password saved for the EXPLAIN login")?;
    let engine = def.engine;
    let target = target(def, config.user, config.database, password)?;
    // Only a read runs under ANALYZE. A write gets the estimated plan and never executes.
    let analyze = config.analyze && !writes(engine, sql);
    let plan = explain(engine, &target, sql, analyze, false)
        .await
        .map_err(|e| e.to_string())?;
    let previous = {
        let store = store.lock().unwrap_or_else(|e| e.into_inner());
        store
            .last_plan(listener, fingerprint)
            .map_err(|e| e.to_string())?
    }
    .and_then(|v| serde_json::from_value::<Plan>(v).ok());
    let mut issues: Vec<Issue> = findings(&plan)
        .into_iter()
        .map(|f| Issue {
            rule: match f.kind {
                Kind::FullScan => Rule::FullScan,
                Kind::BadEstimate => Rule::BadEstimate,
            },
            detail: f.detail,
        })
        .collect();
    if let Some(reason) = previous.and_then(|old| worse(&old, &plan)) {
        issues.push(Issue {
            rule: Rule::PlanRegressed,
            detail: reason,
        });
    }
    let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
    store
        .save_plan(id, &plan, plan.root.total_cost, &issues)
        .map_err(|e| e.to_string())
}
