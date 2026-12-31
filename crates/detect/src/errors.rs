use std::collections::HashMap;

use crate::window::Window;
use crate::{Dialect, Issue, MAX_CACHED, Rule, Rules};

/// Counts failed statements per listener and per query shape.
#[derive(Debug, Default)]
pub(crate) struct Errors {
    listeners: HashMap<u64, Window>,
    queries: HashMap<(u64, String), Window>,
}

impl Errors {
    pub fn record(
        &mut self,
        rules: &Rules,
        listener: u64,
        fingerprint: &str,
        at_ms: u64,
    ) -> Option<Issue> {
        if !rules.error_spike {
            return None;
        }
        let (count, window) = (rules.error_spike_count, rules.error_spike_window_ms);
        if self.queries.len() >= MAX_CACHED {
            self.queries.clear();
        }
        let same = self
            .queries
            .entry((listener, fingerprint.to_owned()))
            .or_default()
            .hit(at_ms, window, count);
        let all = self
            .listeners
            .entry(listener)
            .or_default()
            .hit(at_ms, window, count);
        let detail = match (same, all) {
            (Some(n), _) => format!("This query failed {n} times in {} s.", window / 1000),
            (None, Some(n)) => format!("{n} statements failed in {} s.", window / 1000),
            _ => return None,
        };
        Some(Issue {
            rule: Rule::ErrorSpike,
            detail,
        })
    }
}

/// Describes lock and concurrency errors: PostgreSQL SQLSTATEs, or the error
/// numbers of MySQL and SQL Server, where 1205 means different things.
pub(crate) fn lock_conflict(code: &str, dialect: Dialect) -> Option<&'static str> {
    use Dialect::{MySql, Postgres, SqlServer};
    match (dialect, code) {
        (Postgres, "40P01") | (MySql, "1213") | (SqlServer, "1205") => {
            Some("Deadlock detected: the server aborted this statement to break it.")
        }
        (Postgres, "55P03") | (MySql, "1205" | "3572") | (SqlServer, "1222") => {
            Some("Lock timeout: the statement waited too long for a lock.")
        }
        (Postgres, "40001") | (SqlServer, "3960") => {
            Some("Serialization failure: retry the transaction.")
        }
        _ => None,
    }
}
