//! Query fingerprints and the detection rules that run on every captured query.

mod connections;
mod dialect;
mod errors;
mod fingerprint;
mod nplusone;
mod repeats;
mod shape;
mod shape_rules;
mod tsql;
mod tuning;
mod txn;
mod window;

pub use dialect::Dialect;
pub use fingerprint::{
    fingerprint, fingerprint_as, select_star_without_limit, select_without_limit,
};
pub use nplusone::Burst;
pub use shape::{Shapes, shapes};
pub use tuning::{Exclusion, RulesOverride, Tuning, tables};

use std::collections::{HashMap, HashSet};

use connections::Connections;
use errors::{Errors, lock_conflict};
use nplusone::Bursts;
use repeats::Repeats;
use txn::{Chatty, idle_in_transaction};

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
    DeepOffset,
    LargeInList,
    OrderByRandom,
    CartesianJoin,
    NotInSubquery,
    InlinedLiterals,
    RepeatedQuery,
    RepeatedPrepare,
    RepeatedCount,
    FullScan,
    BadEstimate,
    PlanProblem,
    PlanRegressed,
    BlockedByLock,
    IdleInTransaction,
    ChattyTransaction,
    ConnectionChurn,
    TooManyConnections,
    ErrorSpike,
    LockConflict,
}

impl Rule {
    pub const ALL: [Rule; 29] = [
        Rule::SlowQuery,
        Rule::NPlusOne,
        Rule::SelectStar,
        Rule::LongTransaction,
        Rule::UnboundedResult,
        Rule::UnknownTraffic,
        Rule::WriteWithoutWhere,
        Rule::LeadingWildcardLike,
        Rule::LimitWithoutOrder,
        Rule::DeepOffset,
        Rule::LargeInList,
        Rule::OrderByRandom,
        Rule::CartesianJoin,
        Rule::NotInSubquery,
        Rule::InlinedLiterals,
        Rule::RepeatedQuery,
        Rule::RepeatedPrepare,
        Rule::RepeatedCount,
        Rule::FullScan,
        Rule::BadEstimate,
        Rule::PlanProblem,
        Rule::PlanRegressed,
        Rule::BlockedByLock,
        Rule::IdleInTransaction,
        Rule::ChattyTransaction,
        Rule::ConnectionChurn,
        Rule::TooManyConnections,
        Rule::ErrorSpike,
        Rule::LockConflict,
    ];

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
            Rule::DeepOffset => "deep_offset",
            Rule::LargeInList => "large_in_list",
            Rule::OrderByRandom => "order_by_random",
            Rule::CartesianJoin => "cartesian_join",
            Rule::NotInSubquery => "not_in_subquery",
            Rule::InlinedLiterals => "inlined_literals",
            Rule::RepeatedQuery => "repeated_query",
            Rule::RepeatedPrepare => "repeated_prepare",
            Rule::RepeatedCount => "repeated_count",
            Rule::FullScan => "full_scan",
            Rule::BadEstimate => "bad_estimate",
            Rule::PlanProblem => "plan_problem",
            Rule::PlanRegressed => "plan_regressed",
            Rule::BlockedByLock => "blocked_by_lock",
            Rule::IdleInTransaction => "idle_in_transaction",
            Rule::ChattyTransaction => "chatty_transaction",
            Rule::ConnectionChurn => "connection_churn",
            Rule::TooManyConnections => "too_many_connections",
            Rule::ErrorSpike => "error_spike",
            Rule::LockConflict => "lock_conflict",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == s)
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
    pub deep_offset: bool,
    pub deep_offset_rows: u64,
    pub large_in_list: bool,
    pub large_in_list_items: usize,
    pub large_in_list_params: usize,
    pub order_by_random: bool,
    pub cartesian_join: bool,
    pub not_in_subquery: bool,
    pub inlined_literals: bool,
    pub repeated_query: bool,
    pub repeated_query_count: usize,
    pub repeated_query_window_ms: u64,
    pub repeated_prepare: bool,
    pub repeated_prepare_count: usize,
    pub repeated_prepare_window_ms: u64,
    pub repeated_count: bool,
    pub repeated_count_times: usize,
    pub repeated_count_window_ms: u64,
    pub idle_in_transaction: bool,
    pub chatty_transaction: bool,
    pub chatty_transaction_statements: usize,
    pub connection_churn: bool,
    pub connection_churn_count: usize,
    pub connection_churn_window_ms: u64,
    /// A connection that closes after at most this many queries counts as short-lived.
    pub connection_churn_queries: usize,
    pub too_many_connections: bool,
    pub max_connections_per_client: usize,
    pub error_spike: bool,
    pub error_spike_count: usize,
    pub error_spike_window_ms: u64,
    pub lock_conflict: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            slow_query: true,
            slow_query_ms: 200,
            n_plus_one: true,
            n_plus_one_count: 10,
            n_plus_one_window_ms: 500,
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
            deep_offset: true,
            deep_offset_rows: 10_000,
            large_in_list: true,
            large_in_list_items: 200,
            large_in_list_params: 1_000,
            order_by_random: true,
            cartesian_join: true,
            not_in_subquery: true,
            inlined_literals: false,
            repeated_query: true,
            repeated_query_count: 3,
            repeated_query_window_ms: 1_000,
            repeated_prepare: true,
            repeated_prepare_count: 5,
            repeated_prepare_window_ms: 1_000,
            repeated_count: true,
            repeated_count_times: 3,
            repeated_count_window_ms: 10_000,
            idle_in_transaction: true,
            chatty_transaction: true,
            chatty_transaction_statements: 100,
            connection_churn: true,
            connection_churn_count: 20,
            connection_churn_window_ms: 10_000,
            connection_churn_queries: 5,
            too_many_connections: true,
            max_connections_per_client: 50,
            error_spike: true,
            error_spike_count: 10,
            error_spike_window_ms: 10_000,
            lock_conflict: true,
        }
    }
}

/// Connection state and response data the proxy saw around one query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Runtime {
    /// When the open transaction the query ran in began, if it ran in one.
    pub txn_started_at_ms: Option<u64>,
    /// How long the connection sat idle inside a transaction before the query was sent.
    pub idle_in_txn_ms: Option<u64>,
    pub rows: Option<u64>,
    pub bytes: u64,
    /// The listener the query came through, for per-listener rule settings.
    pub listener: u64,
    /// Hash of the parameter values, to tell equal executions apart.
    pub params_hash: u64,
    /// The statement was parsed just before this execution.
    pub parsed: bool,
    /// The error code the server answered with, if it failed: a SQLSTATE on PostgreSQL, the
    /// error number on MySQL and SQL Server.
    pub error_code: Option<String>,
    /// The SQL syntax of the listener's engine.
    pub dialect: Dialect,
}

/// What the detector found for one query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Analysis {
    pub fingerprint: String,
    pub issues: Vec<Issue>,
    /// The N+1 burst the query is part of, whether or not it opened it.
    pub burst: Option<Burst>,
}

const MAX_CACHED: usize = 10_000;

/// Runs the rules over queries in the order they finished. Keeps a short history per
/// connection for N+1 detection.
#[derive(Debug, Default)]
pub struct Detector {
    pub rules: Rules,
    tuning: Tuning,
    /// Rules with the per-listener settings applied.
    listener_rules: HashMap<u64, Rules>,
    bursts: Bursts,
    repeats: Repeats,
    select_star: HashMap<String, bool>,
    unbounded: HashMap<String, bool>,
    flagged_txn: HashMap<u64, u64>,
    unknown: HashSet<u64>,
    chatty: Chatty,
    errors: Errors,
    connections: Connections,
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
        let dialect = runtime.dialect;
        let fingerprint = fingerprint_as(sql, dialect);
        self.connections.query(connection);
        let mut issues = Vec::new();
        if self.tuning.is_muted(&fingerprint) {
            return Analysis {
                fingerprint,
                ..Analysis::default()
            };
        }
        let rules = self.rules_for(runtime.listener);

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

        let mut burst = None;
        if rules.n_plus_one && dialect.is_read(&fingerprint) {
            burst = self.bursts.record(
                connection,
                &fingerprint,
                started_at_ms,
                duration_us,
                rules.n_plus_one_count,
                rules.n_plus_one_window_ms,
            );
            if let Some(b) = burst.filter(|b| b.opened) {
                issues.push(Issue {
                    rule: Rule::NPlusOne,
                    detail: b.detail(),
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
                .or_insert_with(|| select_star_without_limit(sql, dialect));
            if flagged {
                issues.push(Issue {
                    rule: Rule::SelectStar,
                    detail: format!("Selects every column with no {}.", dialect.limit()),
                });
            }
        }

        issues.extend(idle_in_transaction(&rules, runtime));
        issues.extend(self.chatty.record(&rules, connection, runtime));
        if let Some(code) = &runtime.error_code {
            if rules.lock_conflict
                && let Some(detail) = lock_conflict(code, dialect)
            {
                issues.push(Issue {
                    rule: Rule::LockConflict,
                    detail: detail.into(),
                });
            }
            issues.extend(self.errors.record(
                &rules,
                runtime.listener,
                &fingerprint,
                started_at_ms,
            ));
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
        if shape_rules::wanted(&rules) {
            let found = shapes(sql, dialect);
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
                    match dialect {
                        Dialect::SqlServer => {
                            "TOP or FETCH with no ORDER BY returns an arbitrary set of rows."
                        }
                        _ => "LIMIT with no ORDER BY returns an arbitrary set of rows.",
                    },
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
            issues.extend(shape_rules::check(&rules, &found, dialect));
        }
        issues.extend(self.repeats.check(
            &rules,
            connection,
            started_at_ms,
            duration_us,
            sql,
            runtime,
            dialect.is_read(&fingerprint),
        ));

        if issues.iter().any(|i| self.tuning.excludes(i.rule))
            || (burst.is_some() && self.tuning.excludes(Rule::NPlusOne))
        {
            let touched = tables(sql, dialect);
            issues.retain(|i| !self.tuning.is_excluded(i.rule, &touched));
            if self.tuning.is_excluded(Rule::NPlusOne, &touched) {
                burst = None;
            }
        }

        Analysis {
            fingerprint,
            issues,
            burst,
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
            .or_insert_with(|| select_without_limit(sql, runtime.dialect));
        if unbounded {
            issues.push(Issue {
                rule: Rule::UnboundedResult,
                detail: format!(
                    "Returned {} rows and {} KB with no {}.",
                    runtime.rows.unwrap_or(0),
                    runtime.bytes / 1024,
                    match runtime.dialect {
                        Dialect::SqlServer => "TOP or FETCH",
                        _ => "LIMIT",
                    }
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

    fn rules_for(&self, listener: u64) -> Rules {
        self.listener_rules
            .get(&listener)
            .copied()
            .unwrap_or(self.rules)
    }

    /// Notes a new connection. Flags a client that holds too many open at once.
    pub fn connection_opened(
        &mut self,
        listener: u64,
        connection: u64,
        client: &str,
    ) -> Option<Issue> {
        let rules = self.rules_for(listener);
        self.connections
            .opened(&rules, listener, connection, client)
    }

    /// Drops what is known about a closed connection. Flags a client that keeps opening
    /// connections for a few queries each.
    pub fn connection_closed(
        &mut self,
        listener: u64,
        connection: u64,
        at_ms: u64,
    ) -> Option<Issue> {
        self.forget(connection);
        let rules = self.rules_for(listener);
        self.connections.closed(&rules, connection, at_ms)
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
        self.bursts.forget(connection);
        self.repeats.forget(connection);
        self.flagged_txn.remove(&connection);
        self.unknown.remove(&connection);
        self.chatty.forget(connection);
    }
}

#[cfg(test)]
mod mysql_tests;
#[cfg(test)]
mod query_rules_tests;
#[cfg(test)]
mod runtime_tests;
#[cfg(test)]
mod sqlserver_tests;
#[cfg(test)]
mod tests;
