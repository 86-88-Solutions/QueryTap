use std::collections::HashMap;

use crate::window::Window;
use crate::{Issue, MAX_CACHED, Rule, Rules};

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

/// Describes lock and concurrency errors: PostgreSQL SQLSTATEs and MySQL error numbers.
pub(crate) fn lock_conflict(code: &str) -> Option<&'static str> {
    match code {
        "40P01" | "1213" => {
            Some("Deadlock detected: the server aborted this statement to break it.")
        }
        "55P03" | "1205" | "3572" => {
            Some("Lock timeout: the statement waited too long for a lock.")
        }
        "40001" => Some("Serialization failure: retry the transaction."),
        _ => None,
    }
}
