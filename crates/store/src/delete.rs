//! Deletes you start yourself, and the clean-up that makes deleted captures hard to recover:
//! `secure_delete` zeroes freed content, the WAL is checkpointed and truncated, and freed pages
//! go back to the OS.

use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

use crate::hourly::{HOUR_MS, hour_of};
use crate::{QueryFilter, Result, Store};

const LAST_COMPACTION: &str = "last_compaction";

/// What to delete.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum DeleteScope {
    /// The queries a Query log filter matches, such as a time range or a listener. The limit
    /// is ignored.
    Filter { filter: QueryFilter },
    /// Chosen queries.
    Queries { ids: Vec<i64> },
    /// Every capture, connection and hourly total. Settings stay.
    All,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deleted {
    pub queries: u64,
}

/// A filter that only names a time range and maybe a listener: its whole hours of hourly
/// totals go, also the ones from queries already pruned.
fn range_only(f: &QueryFilter) -> bool {
    f.text.as_deref().is_none_or(str::is_empty)
        && f.connection.is_none()
        && f.status.is_none()
        && f.min_duration_us.is_none()
        && !f.issues_only
        && f.rule.is_none()
        && f.fingerprint.is_none()
        && f.tag.as_deref().is_none_or(str::is_empty)
        && f.before.is_none()
        && f.after.is_none()
        && (f.since_ms.is_some() || f.until_ms.is_some() || f.listener.is_some())
}

impl Store {
    fn scope_sql(&self, scope: &DeleteScope) -> Result<(String, Vec<Value>)> {
        Ok(match scope {
            DeleteScope::Filter { filter } => {
                // `filter_sql` has no limit; `before` and `after` bound the Query log's view.
                self.filter_sql(filter)?
            }
            DeleteScope::Queries { ids } => (
                "id in (select value from json_each(?))".into(),
                vec![serde_json::to_string(ids)?.into()],
            ),
            DeleteScope::All => ("1".into(), Vec::new()),
        })
    }

    /// How many queries a delete would remove, for the confirm step.
    pub fn count_deletable(&self, scope: &DeleteScope) -> Result<u64> {
        let (conditions, args) = self.scope_sql(scope)?;
        Ok(self.conn.query_row(
            &format!("select count(*) from queries where {conditions}"),
            rusqlite::params_from_iter(args),
            |r| r.get(0),
        )?)
    }

    /// Deletes the queries in `scope` with their issues, plans, plan history and hourly
    /// totals, and connections left with no queries. Then cleans up so the deleted SQL is
    /// not left in the store or WAL files.
    pub fn delete_captures(&self, scope: &DeleteScope) -> Result<Deleted> {
        let (conditions, args) = self.scope_sql(scope)?;
        let tx = self.conn.unchecked_transaction()?;
        let queries = match scope {
            DeleteScope::All => {
                let n = tx.execute("delete from queries", [])?;
                tx.execute_batch("delete from connections; delete from query_stats_hourly;")?;
                n
            }
            DeleteScope::Filter { filter } => {
                crate::hourly::subtract(&tx, &conditions, &args)?;
                let n = tx.execute(
                    &format!("delete from queries where {conditions}"),
                    rusqlite::params_from_iter(&args),
                )?;
                if range_only(filter) {
                    delete_whole_hours(&tx, filter)?;
                    delete_idle_connections(&tx, filter)?;
                }
                n
            }
            DeleteScope::Queries { .. } => {
                crate::hourly::subtract(&tx, &conditions, &args)?;
                tx.execute(
                    &format!("delete from queries where {conditions}"),
                    rusqlite::params_from_iter(&args),
                )?
            }
        };
        tx.commit()?;
        self.secure_cleanup()?;
        Ok(Deleted {
            queries: queries as u64,
        })
    }

    /// Moves the WAL into the store and truncates it, then returns free pages to the OS when
    /// the store allows it. With `secure_delete` on, the freed content is already zeroed.
    pub fn secure_cleanup(&self) -> Result<()> {
        self.conn
            .query_row("pragma wal_checkpoint(truncate)", [], |_| Ok(()))?;
        let auto_vacuum: i64 = self
            .conn
            .pragma_query_value(None, "auto_vacuum", |r| r.get(0))?;
        if auto_vacuum == 2 {
            self.conn.execute_batch("pragma incremental_vacuum;")?;
        }
        Ok(())
    }

    /// Rewrites the store into the least space, and turns on incremental vacuum for the
    /// deletes after it.
    pub fn compact(&self) -> Result<()> {
        self.conn
            .execute_batch("pragma auto_vacuum = incremental; vacuum;")?;
        self.secure_cleanup()
    }

    /// Compacts once a day, at the first call after the retention's `compact_at` local time.
    /// Returns whether it compacted.
    pub fn compact_if_due(&self, now: &jiff::Zoned) -> Result<bool> {
        let Some(at) = self.retention()?.compact_time() else {
            return Ok(false);
        };
        let today = now.date().to_string();
        let last: Option<String> = self.setting(LAST_COMPACTION)?;
        if now.time() < at || last.as_deref() == Some(today.as_str()) {
            return Ok(false);
        }
        self.compact()?;
        self.set_setting(LAST_COMPACTION, &today)?;
        Ok(true)
    }
}

/// Hourly totals for hours wholly inside the filter's range, on its listener.
fn delete_whole_hours(conn: &rusqlite::Connection, f: &QueryFilter) -> Result<()> {
    // The first hour that starts at or after `since`, and the last that ends by `until`.
    let from = f.since_ms.map_or(0, |s| hour_of(s + HOUR_MS - 1));
    let to = f.until_ms.map_or(i64::MAX, |u| (hour_of(u)) as i64);
    conn.execute(
        "delete from query_stats_hourly where hour >= ?1 and hour < ?2
           and (?3 is null or listener = ?3)",
        rusqlite::params![from as i64, to, f.listener.map(|l| l as i64)],
    )?;
    Ok(())
}

/// Closed connections in the range with no queries left, so the timeline forgets them too.
fn delete_idle_connections(conn: &rusqlite::Connection, f: &QueryFilter) -> Result<()> {
    conn.execute(
        "delete from connections where closed_at is not null
           and opened_at >= ?1 and opened_at < ?2 and (?3 is null or listener = ?3)
           and not exists (select 1 from queries where connection = connections.id)",
        rusqlite::params![
            f.since_ms.unwrap_or(0) as i64,
            f.until_ms.map_or(i64::MAX, |u| u as i64),
            f.listener.map(|l| l as i64)
        ],
    )?;
    Ok(())
}
