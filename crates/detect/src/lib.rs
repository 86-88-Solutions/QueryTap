//! Query fingerprints and the detection rules that run on every captured query.

mod fingerprint;
mod shape;
mod tuning;

pub use fingerprint::{fingerprint, select_star_without_limit, select_without_limit};
pub use shape::{Shapes, shapes};
pub use tuning::{Exclusion, RulesOverride, Tuning, tables};

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    SlowQuery,
    NPlusOne,
    SelectStar,
    LongTransaction,
    UnboundedResult,
    UnknownTraffic,
    WriteWithoutWhere,
    LeadingWildcardLike,
    LimitWithoutOrder,
}

impl Rule {
    pub fn as_str(self) -> &'static str {
        match self {
            Rule::SlowQuery => "slow_query",
            Rule::NPlusOne => "n_plus_one",
            Rule::SelectStar => "select_star",
            Rule::LongTransaction => "long_transaction",
            Rule::UnboundedResult => "unbounded_result",
            Rule::UnknownTraffic => "unknown_traffic",
            Rule::WriteWithoutWhere => "write_without_where",
            Rule::LeadingWildcardLike => "leading_wildcard_like",
            Rule::LimitWithoutOrder => "limit_without_order",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Rule::SlowQuery,
            Rule::NPlusOne,
            Rule::SelectStar,
            Rule::LongTransaction,
            Rule::UnboundedResult,
            Rule::UnknownTraffic,
            Rule::WriteWithoutWhere,
            Rule::LeadingWildcardLike,
            Rule::LimitWithoutOrder,
        ]
        .into_iter()
        .find(|r| r.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub rule: Rule,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Rules {
    pub slow_query: bool,
    pub slow_query_ms: u64,
    pub n_plus_one: bool,
    pub n_plus_one_count: usize,
    pub n_plus_one_window_ms: u64,
    pub select_star: bool,
    pub long_transaction: bool,
    pub long_transaction_ms: u64,
    pub idle_in_transaction_ms: u64,
    pub unbounded_result: bool,
    pub unbounded_result_rows: u64,
    pub unbounded_result_bytes: u64,
    pub unknown_traffic: bool,
    pub write_without_where: bool,
    pub leading_wildcard_like: bool,
    pub limit_without_order: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            slow_query: true,
            slow_query_ms: 200,
            n_plus_one: true,
            n_plus_one_count: 10,
            n_plus_one_window_ms: 1000,
            select_star: true,
            long_transaction: true,
            long_transaction_ms: 10_000,
            idle_in_transaction_ms: 5_000,
            unbounded_result: true,
            unbounded_result_rows: 5_000,
            unbounded_result_bytes: 4 << 20,
            unknown_traffic: true,
            write_without_where: true,
            leading_wildcard_like: true,
            limit_without_order: true,
        }
    }
}

/// Connection state and response data the proxy saw around one query.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Runtime {
    /// When the open transaction the query ran in began, if it ran in one.
    pub txn_started_at_ms: Option<u64>,
    /// How long the connection sat idle inside a transaction before the query was sent.
    pub idle_in_txn_ms: Option<u64>,
    pub rows: Option<u64>,
    pub bytes: u64,
    /// The listener the query came through, for per-listener rule settings.
    pub listener: u64,
}

/// What the detector found for one query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Analysis {
    pub fingerprint: String,
    pub issues: Vec<Issue>,
}

const MAX_TRACKED: usize = 50_000;
const MAX_CACHED: usize = 10_000;

/// Runs the rules over queries in the order they finished. Keeps a short history per
/// connection for N+1 detection.
#[derive(Debug, Default)]
pub struct Detector {
    pub rules: Rules,
    tuning: Tuning,
    /// Rules with the per-listener settings applied.
    listener_rules: HashMap<u64, Rules>,
    recent: HashMap<(u64, String), VecDeque<u64>>,
    select_star: HashMap<String, bool>,
    unbounded: HashMap<String, bool>,
    flagged_txn: HashMap<u64, u64>,
    unknown: HashSet<u64>,
}

impl Detector {
    pub fn new(rules: Rules) -> Self {
        Self {
            rules,
            ..Self::default()
        }
    }

    pub fn check(
        &mut self,
        connection: u64,
        started_at_ms: u64,
        duration_us: u64,
        sql: &str,
    ) -> Analysis {
        self.check_with(
            connection,
            started_at_ms,
            duration_us,
            sql,
            &Runtime::default(),
        )
    }

    pub fn check_with(
        &mut self,
        connection: u64,
        started_at_ms: u64,
        duration_us: u64,
        sql: &str,
        runtime: &Runtime,
    ) -> Analysis {
        let fingerprint = fingerprint(sql);
        let mut issues = Vec::new();
        if self.tuning.is_muted(&fingerprint) {
            return Analysis {
                fingerprint,
                issues,
            };
        }
        let rules = self
            .listener_rules
            .get(&runtime.listener)
            .copied()
            .unwrap_or(self.rules);

        if rules.slow_query && duration_us >= rules.slow_query_ms * 1000 {
            issues.push(Issue {
                rule: Rule::SlowQuery,
                detail: format!(
                    "Took {} ms, over the {} ms limit.",
                    duration_us / 1000,
                    rules.slow_query_ms
                ),
            });
        }

        if rules.n_plus_one && is_read(&fingerprint) {
            if self.recent.len() >= MAX_TRACKED {
                self.recent.clear();
            }
            let times = self
                .recent
                .entry((connection, fingerprint.clone()))
                .or_default();
            times.push_back(started_at_ms);
            let since = started_at_ms.saturating_sub(rules.n_plus_one_window_ms);
            while times.front().is_some_and(|&t| t < since) {
                times.pop_front();
            }
            if times.len() >= rules.n_plus_one_count.max(2) {
                issues.push(Issue {
                    rule: Rule::NPlusOne,
                    detail: format!(
                        "Ran {} times on this connection within {} ms.",
                        times.len(),
                        rules.n_plus_one_window_ms
                    ),
                });
            }
        }

        if rules.select_star {
            if self.select_star.len() >= MAX_CACHED {
                self.select_star.clear();
            }
            let flagged = *self
                .select_star
                .entry(fingerprint.clone())
                .or_insert_with(|| select_star_without_limit(sql));
            if flagged {
                issues.push(Issue {
                    rule: Rule::SelectStar,
                    detail: "Selects every column with no LIMIT or FETCH.".into(),
                });
            }
        }

        self.check_transaction(
            &rules,
            connection,
            started_at_ms,
            duration_us,
            runtime,
            &mut issues,
        );
        self.check_unbounded(&rules, &fingerprint, sql, runtime, &mut issues);
        if rules.write_without_where || rules.leading_wildcard_like || rules.limit_without_order {
            let found = shapes(sql);
            let hits = [
                (
                    rules.write_without_where && found.write_without_where,
                    Rule::WriteWithoutWhere,
                    "Updates or deletes every row: no WHERE, or a WHERE that is always true.",
                ),
                (
                    rules.leading_wildcard_like && found.leading_wildcard_like,
                    Rule::LeadingWildcardLike,
                    "LIKE pattern starts with a wildcard, so an index cannot be used.",
                ),
                (
                    rules.limit_without_order && found.limit_without_order,
                    Rule::LimitWithoutOrder,
                    "LIMIT with no ORDER BY returns an arbitrary set of rows.",
                ),
            ];
            for (hit, rule, detail) in hits {
                if hit {
                    issues.push(Issue {
                        rule,
                        detail: detail.into(),
                    });
                }
            }
        }

        if issues.iter().any(|i| self.tuning.excludes(i.rule)) {
            let touched = tables(sql);
            issues.retain(|i| !self.tuning.is_excluded(i.rule, &touched));
        }

        Analysis {
            fingerprint,
            issues,
        }
    }

    fn check_transaction(
        &mut self,
        rules: &Rules,
        connection: u64,
        started_at_ms: u64,
        duration_us: u64,
        runtime: &Runtime,
        issues: &mut Vec<Issue>,
    ) {
        if !rules.long_transaction {
            return;
        }
        if let Some(idle) = runtime.idle_in_txn_ms
            && idle >= rules.idle_in_transaction_ms
        {
            issues.push(Issue {
                rule: Rule::LongTransaction,
                detail: format!(
                    "Idle in a transaction for {} ms, over the {} ms limit.",
                    idle, rules.idle_in_transaction_ms
                ),
            });
        }
        if let Some(begun) = runtime.txn_started_at_ms {
            let open = (started_at_ms + duration_us / 1000).saturating_sub(begun);
            if open >= rules.long_transaction_ms
                && self.flagged_txn.get(&connection) != Some(&begun)
            {
                self.flagged_txn.insert(connection, begun);
                issues.push(Issue {
                    rule: Rule::LongTransaction,
                    detail: format!(
                        "Transaction open for {} ms, over the {} ms limit.",
                        open, rules.long_transaction_ms
                    ),
                });
            }
        }
    }

    fn check_unbounded(
        &mut self,
        rules: &Rules,
        fingerprint: &str,
        sql: &str,
        runtime: &Runtime,
        issues: &mut Vec<Issue>,
    ) {
        if !rules.unbounded_result {
            return;
        }
        let too_many = runtime
            .rows
            .is_some_and(|r| r > rules.unbounded_result_rows);
        let too_big = runtime.bytes > rules.unbounded_result_bytes;
        if !(too_many || too_big) {
            return;
        }
        if self.unbounded.len() >= MAX_CACHED {
            self.unbounded.clear();
        }
        let unbounded = *self
            .unbounded
            .entry(fingerprint.to_owned())
            .or_insert_with(|| select_without_limit(sql));
        if unbounded {
            issues.push(Issue {
                rule: Rule::UnboundedResult,
                detail: format!(
                    "Returned {} rows and {} KB with no LIMIT.",
                    runtime.rows.unwrap_or(0),
                    runtime.bytes / 1024
                ),
            });
        }
    }

    /// Flags traffic QueryTap cannot decode or only forwards, once per connection.
    pub fn unknown_traffic(&mut self, connection: u64, message: &str) -> Option<Issue> {
        if !self.rules.unknown_traffic || !self.unknown.insert(connection) {
            return None;
        }
        Some(Issue {
            rule: Rule::UnknownTraffic,
            detail: message.to_owned(),
        })
    }

    /// Sets the per-listener rules, muted queries and excluded tables.
    pub fn set_tuning(&mut self, tuning: Tuning) {
        self.tuning = tuning;
        self.refresh_listener_rules();
    }

    /// Sets the global rules and recomputes what the listeners inherit from them.
    pub fn set_rules(&mut self, rules: Rules) {
        self.rules = rules;
        self.refresh_listener_rules();
    }

    fn refresh_listener_rules(&mut self) {
        self.listener_rules = self
            .tuning
            .listeners
            .iter()
            .map(|(id, over)| (*id, self.rules.with_override(over)))
            .collect();
    }

    /// Drops the history of a closed connection.
    pub fn forget(&mut self, connection: u64) {
        self.recent.retain(|(c, _), _| *c != connection);
        self.flagged_txn.remove(&connection);
        self.unknown.remove(&connection);
    }
}

fn is_read(fingerprint: &str) -> bool {
    fingerprint.starts_with("select") || fingerprint.starts_with("with")
}

#[cfg(test)]
mod tests;
