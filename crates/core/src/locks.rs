//! Finds out which session blocks a query that is still running past the slow threshold, on
//! listeners that opted in to auto-EXPLAIN, and files a "blocked by another session" issue on
//! the query once it finishes. Only reads; never cancels or ends a session.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use querytap_explain::{BlockerView, Blocking, blocked_detail, blocking};
use querytap_proxy::Capture;
use querytap_store::{Issue, QueryRecord, Rule, Store, Wait, inline_params};
use tokio::runtime::Handle;
use tokio::sync::Mutex as AsyncMutex;
use tracing::warn;

use crate::explain::target;
use crate::secrets::Secrets;

/// A connection is looked up again only this long after its last lookup.
const WINDOW: Duration = Duration::from_secs(10);
/// A lookup waits this long for its query to finish before it is dropped.
const KEEP: Duration = Duration::from_secs(900);

type Gates = Mutex<HashMap<u64, Arc<AsyncMutex<()>>>>;

static GATES: OnceLock<Gates> = OnceLock::new();
static SEEN: OnceLock<Mutex<HashMap<(u64, u64), Instant>>> = OnceLock::new();
/// Lookups whose query has not finished, by stored connection and start time.
static PENDING: OnceLock<Mutex<HashMap<(u64, u64), Found>>> = OnceLock::new();

/// Why the last lookup of a listener failed, until one works.
static FAILED: OnceLock<Mutex<HashMap<u64, String>>> = OnceLock::new();

struct Found {
    at: Instant,
    blocking: Blocking,
    blockers: Vec<BlockerView>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn claim(listener: u64, connection: u64) -> bool {
    claim_in(
        &mut lock(SEEN.get_or_init(Default::default)),
        (listener, connection),
        Instant::now(),
    )
}

/// Claims a lookup for `key` at `now`. A skipped wait keeps the time of the last lookup, so a
/// connection that waits more often than the window still gets looked up once per window.
fn claim_in(seen: &mut HashMap<(u64, u64), Instant>, key: (u64, u64), now: Instant) -> bool {
    seen.retain(|_, at| now.saturating_duration_since(*at) < WINDOW);
    if seen.contains_key(&key) {
        return false;
    }
    seen.insert(key, now);
    true
}

/// One lookup at a time per listener.
fn gate(listener: u64) -> Arc<AsyncMutex<()>> {
    lock(GATES.get_or_init(Default::default))
        .entry(listener)
        .or_default()
        .clone()
}

/// Starts a lookup for each query that is still running past the threshold. Returns at once.
pub fn schedule(
    rt: &Handle,
    store: &Arc<Mutex<Store>>,
    secrets: &Arc<dyn Secrets>,
    waits: Vec<Wait>,
) {
    for wait in waits {
        let Some(pid) = wait.pid else { continue };
        if !claim(wait.listener, wait.connection) {
            continue;
        }
        let store = store.clone();
        let secrets = secrets.clone();
        rt.spawn(async move {
            let _gate = gate(wait.listener).lock_owned().await;
            let result = lookup(&store, secrets.as_ref(), &wait, pid).await;
            let mut failed = lock(FAILED.get_or_init(Default::default));
            match result {
                Ok(()) => {
                    failed.remove(&wait.listener);
                }
                Err(e) => {
                    warn!(listener = wait.listener, "lock lookup failed: {e}");
                    failed.insert(wait.listener, e);
                }
            }
        });
    }
}

/// Why the last lookup on this listener failed, such as a missing permission.
pub fn last_error(listener: u64) -> Option<String> {
    lock(FAILED.get()?).get(&listener).cloned()
}

async fn lookup(
    store: &Mutex<Store>,
    secrets: &dyn Secrets,
    wait: &Wait,
    pid: i32,
) -> Result<(), String> {
    let (config, def, masking) = {
        let store = lock(store);
        let config = store
            .auto_explain(wait.listener)
            .map_err(|e| e.to_string())?;
        let defs = store.listeners().map_err(|e| e.to_string())?;
        let masking = store.masking().map_err(|e| e.to_string())?;
        (
            config,
            defs.into_iter().find(|d| d.id == wait.listener),
            masking,
        )
    };
    // Nothing runs without the opt-in login.
    let Some(def) = def.filter(|_| config.enabled) else {
        return Ok(());
    };
    let capture = Capture::for_listener(def.capture, &masking, Some(def.id))?;
    let password = crate::autoexplain::password(secrets, wait.listener)?
        .ok_or("no password saved for the EXPLAIN login")?;
    let engine = def.engine;
    let target = target(def, config.user, config.database, password)?;
    let Some(found) = blocking(engine, &target, pid)
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let mut store = lock(store);
    let blockers = found
        .blocking_pids
        .iter()
        .map(|&pid| {
            let mapped = store
                .mapped_blocker(wait.listener, pid)
                .map_err(|e| e.to_string())?;
            let text = found.blockers.iter().find(|b| b.pid == pid);
            Ok(BlockerView {
                pid,
                connection: mapped.as_ref().map(|m| m.connection),
                // A captured query is already masked; the database's own text is masked here.
                query: mapped.and_then(|m| m.sql).or_else(|| {
                    text.and_then(|b| b.query.as_deref())
                        .map(|q| capture.mask_sql(q))
                }),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let key = (wait.connection, wait.started_at_ms);
    // The query may have finished while the lookup ran.
    match store.find_query(key.0, key.1).map_err(|e| e.to_string())? {
        Some((id, sql)) => {
            let issue = issue(&sql, &found, &blockers);
            store.add_issue(id, &issue).map_err(|e| e.to_string())
        }
        None => {
            let mut pending = lock(PENDING.get_or_init(Default::default));
            pending.retain(|_, f| f.at.elapsed() < KEEP);
            pending.insert(
                key,
                Found {
                    at: Instant::now(),
                    blocking: found,
                    blockers,
                },
            );
            Ok(())
        }
    }
}

fn issue(waiting: &str, blocking: &Blocking, blockers: &[BlockerView]) -> Issue {
    Issue {
        rule: Rule::BlockedByLock,
        detail: blocked_detail(waiting, blocking, blockers),
    }
}

/// Files the issue on queries that finished after a lookup found them blocked. The records are
/// updated too, so the window shows the issue at once.
pub fn file(store: &Mutex<Store>, records: &mut [QueryRecord]) {
    let Some(pending) = PENDING.get() else { return };
    // Taken out first, so the pending lock is never held together with the store lock.
    let found: Vec<_> = {
        let mut pending = lock(pending);
        if pending.is_empty() {
            return;
        }
        records
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((i, pending.remove(&(r.connection, r.started_at_ms))?)))
            .collect()
    };
    for (i, found) in found {
        let record = &mut records[i];
        let issue = issue(
            &inline_params(&record.sql, &record.params, &record.param_names),
            &found.blocking,
            &found.blockers,
        );
        match lock(store).add_issue(record.id, &issue) {
            Ok(()) => record.issues.push(issue),
            Err(e) => warn!("could not file the lock issue: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_that_waits_often_is_looked_up_once_per_window() {
        let mut seen = HashMap::new();
        let start = Instant::now();
        let every = WINDOW * 3 / 4;
        let claimed: Vec<bool> = (0..6)
            .map(|i| claim_in(&mut seen, (1, 7), start + every * i))
            .collect();
        assert_eq!(claimed, [true, false, true, false, true, false]);
    }

    #[test]
    fn connections_are_claimed_apart() {
        let mut seen = HashMap::new();
        let now = Instant::now();
        assert!(claim_in(&mut seen, (1, 7), now));
        assert!(claim_in(&mut seen, (1, 8), now));
        assert!(claim_in(&mut seen, (2, 7), now));
        assert!(!claim_in(&mut seen, (1, 7), now + WINDOW / 2));
        assert!(claim_in(&mut seen, (1, 7), now + WINDOW));
    }
}
