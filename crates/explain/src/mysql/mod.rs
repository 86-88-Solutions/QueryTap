//! `EXPLAIN` for MySQL and MariaDB.

pub(crate) mod client;
pub mod plan;

use std::time::Duration;

use serde_json::Value;

use crate::{Blocker, Blocking, Error, Plan, Target};
use client::Client;

const TIMEOUT: Duration = Duration::from_secs(10);
const STATEMENT_TIMEOUT_SECS: u64 = 30;

pub async fn explain(
    target: &Target,
    sql: &str,
    analyze: bool,
    writes: bool,
) -> Result<Plan, Error> {
    tokio::time::timeout(
        TIMEOUT + Duration::from_secs(STATEMENT_TIMEOUT_SECS + 5),
        run(target, sql, analyze, writes),
    )
    .await
    .map_err(|_| Error::new("The database did not answer in time."))?
}

async fn run(target: &Target, sql: &str, analyze: bool, writes: bool) -> Result<Plan, Error> {
    let mut client = tokio::time::timeout(TIMEOUT, Client::connect(target))
        .await
        .map_err(|_| Error::new("The database did not answer in time."))??;
    let mariadb = client.mariadb();
    // MySQL 8.3 and newer print a tree with timings; older servers do not know the setting.
    let tree = !mariadb
        && client
            .query("SET SESSION explain_json_format_version = 2")
            .await
            .is_ok();
    if analyze && !mariadb && !tree {
        return Err(Error::new(
            "EXPLAIN ANALYZE needs MySQL 8.3 or newer. Run EXPLAIN without ANALYZE instead.",
        ));
    }
    let statement = match (analyze, mariadb) {
        (true, true) => format!("ANALYZE FORMAT=JSON {sql}"),
        (true, false) => format!("EXPLAIN ANALYZE FORMAT=JSON {sql}"),
        (false, _) => format!("EXPLAIN FORMAT=JSON {sql}"),
    };
    let result = async {
        if analyze {
            let limit = if mariadb {
                format!("SET SESSION max_statement_time = {STATEMENT_TIMEOUT_SECS}")
            } else {
                format!(
                    "SET SESSION max_execution_time = {}",
                    STATEMENT_TIMEOUT_SECS * 1000
                )
            };
            client.query(&limit).await?;
            let begin = if writes {
                "START TRANSACTION"
            } else {
                "START TRANSACTION READ ONLY"
            };
            client.query(begin).await?;
        }
        client.query(&statement).await
    }
    .await;
    if analyze {
        let _ = client.query("ROLLBACK").await;
    }
    let rows = result?;
    let text = rows
        .first()
        .and_then(|row| row.first().cloned().flatten())
        .ok_or_else(|| Error::new("The server returned no plan."))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| Error::new("The server returned a plan in an unknown format."))?;
    let parsed = if value.get("query_block").is_some() {
        plan::parse_blocks(&value, sql)
    } else {
        plan::parse_tree(&value)
    };
    let mut plan =
        parsed.ok_or_else(|| Error::new("The server returned a plan in an unknown format."))?;
    plan.server_version = Some(client.server_version.clone());
    Ok(plan)
}

/// Lock waits of the connection `pid`, by the id the server sent in its greeting. MySQL lists
/// them in `performance_schema`, MariaDB in `information_schema`.
fn waiting_sql(mariadb: bool, pid: u32) -> String {
    if mariadb {
        format!(
            "SELECT b.trx_mysql_thread_id, l.lock_type, l.lock_mode, l.lock_table,
                (SELECT TIME_MS FROM information_schema.PROCESSLIST WHERE ID = {pid})
             FROM information_schema.INNODB_LOCK_WAITS w
             JOIN information_schema.INNODB_TRX r ON r.trx_id = w.requesting_trx_id
             JOIN information_schema.INNODB_TRX b ON b.trx_id = w.blocking_trx_id
             JOIN information_schema.INNODB_LOCKS l ON l.lock_id = w.requested_lock_id
             WHERE r.trx_mysql_thread_id = {pid}"
        )
    } else {
        format!(
            "SELECT bt.PROCESSLIST_ID, l.LOCK_TYPE, l.LOCK_MODE,
                CONCAT(l.OBJECT_SCHEMA, '.', l.OBJECT_NAME), rt.PROCESSLIST_TIME * 1000
             FROM performance_schema.data_lock_waits w
             JOIN performance_schema.threads rt ON rt.THREAD_ID = w.REQUESTING_THREAD_ID
             JOIN performance_schema.threads bt ON bt.THREAD_ID = w.BLOCKING_THREAD_ID
             JOIN performance_schema.data_locks l
                 ON l.ENGINE_LOCK_ID = w.REQUESTING_ENGINE_LOCK_ID
             WHERE rt.PROCESSLIST_ID = {pid}"
        )
    }
}

/// The blocking sessions with their current query, or on MySQL the last one they ran.
fn blockers_sql(mariadb: bool, pids: &[i32]) -> String {
    let list = pids
        .iter()
        .map(i32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    if mariadb {
        format!(
            "SELECT p.ID, p.COMMAND, COALESCE(p.INFO, t.trx_query)
             FROM information_schema.PROCESSLIST p
             LEFT JOIN information_schema.INNODB_TRX t ON t.trx_mysql_thread_id = p.ID
             WHERE p.ID IN ({list})"
        )
    } else {
        format!(
            "SELECT t.PROCESSLIST_ID, t.PROCESSLIST_COMMAND, COALESCE(t.PROCESSLIST_INFO, e.SQL_TEXT)
             FROM performance_schema.threads t
             LEFT JOIN performance_schema.events_statements_current e ON e.THREAD_ID = t.THREAD_ID
             WHERE t.PROCESSLIST_ID IN ({list})"
        )
    }
}

/// InnoDB lock modes such as `X,REC_NOT_GAP` in words: `exclusive row`.
fn lock_mode(mode: &str) -> String {
    let mut parts = mode.split(',');
    let strength = match parts.next().unwrap_or_default() {
        "X" => "exclusive",
        "S" => "shared",
        "IX" => "intention exclusive",
        "IS" => "intention shared",
        "AUTO_INC" => "auto-increment",
        other => other,
    };
    let scope = parts
        .map(|p| match p {
            "REC_NOT_GAP" => "row",
            "GAP" => "gap",
            "INSERT_INTENTION" => "insert intention",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" ");
    if scope.is_empty() {
        strength.to_owned()
    } else {
        format!("{strength} {scope}")
    }
}

fn int(value: Option<&Option<String>>) -> Option<i64> {
    value?.as_deref()?.split('.').next()?.parse().ok()
}

pub async fn blocking(target: &Target, pid: i32) -> Result<Option<Blocking>, Error> {
    let Ok(id) = u32::try_from(pid) else {
        return Ok(None);
    };
    tokio::time::timeout(TIMEOUT * 2, async {
        let mut client = tokio::time::timeout(TIMEOUT, Client::connect(target))
            .await
            .map_err(|_| Error::new("The database did not answer in time."))??;
        let mariadb = client.mariadb();
        let look = |e: Error| Error::new(format!("Could not look up locks: {e}"));
        let rows = client
            .query(&waiting_sql(mariadb, id))
            .await
            .map_err(look)?;
        let mut blocking_pids: Vec<i32> = rows
            .iter()
            .filter_map(|r| int(r.first()).and_then(|p| i32::try_from(p).ok()))
            .collect();
        blocking_pids.sort_unstable();
        blocking_pids.dedup();
        let Some(first) = rows.first() else {
            return Ok(None);
        };
        if blocking_pids.is_empty() {
            return Ok(None);
        }
        let text = |i: usize| first.get(i).cloned().flatten();
        let blockers = client
            .query(&blockers_sql(mariadb, &blocking_pids))
            .await
            .map_err(look)?
            .iter()
            .filter_map(|r| {
                Some(Blocker {
                    pid: i32::try_from(int(r.first())?).ok()?,
                    state: r.get(1).cloned().flatten().map(|s| s.to_lowercase()),
                    query: r.get(2).cloned().flatten(),
                })
            })
            .collect();
        Ok(Some(Blocking {
            waiting_pid: pid,
            blocking_pids,
            lock_type: text(1).map(|t| t.to_lowercase()),
            lock_mode: text(2).map(|m| lock_mode(&m)),
            relation: text(3).map(|r| r.replace('`', "")),
            wait_event: Some("lock wait".to_owned()),
            waited_ms: int(first.get(4)).unwrap_or(0).max(0) as u64,
            blockers,
        }))
    })
    .await
    .map_err(|_| Error::new("The database did not answer in time."))?
}

#[cfg(test)]
mod tests {
    use super::lock_mode;

    #[test]
    fn lock_modes_in_words() {
        assert_eq!(lock_mode("X,REC_NOT_GAP"), "exclusive row");
        assert_eq!(lock_mode("IX"), "intention exclusive");
        assert_eq!(lock_mode("S,GAP"), "shared gap");
    }
}
