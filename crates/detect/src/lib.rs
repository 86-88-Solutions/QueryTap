//! Query fingerprints and the detection rules that run on every captured query.

mod fingerprint;
mod shape;

pub use fingerprint::{fingerprint, select_star_without_limit};
pub use shape::{Shapes, shapes};

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    SlowQuery,
    NPlusOne,
    SelectStar,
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
            write_without_where: true,
            leading_wildcard_like: true,
            limit_without_order: true,
        }
    }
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
    recent: HashMap<(u64, String), VecDeque<u64>>,
    select_star: HashMap<String, bool>,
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
        let fingerprint = fingerprint(sql);
        let mut issues = Vec::new();
        let rules = self.rules;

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

        Analysis {
            fingerprint,
            issues,
        }
    }

    /// Drops the history of a closed connection.
    pub fn forget(&mut self, connection: u64) {
        self.recent.retain(|(c, _), _| *c != connection);
    }
}

fn is_read(fingerprint: &str) -> bool {
    fingerprint.starts_with("select") || fingerprint.starts_with("with")
}

#[cfg(test)]
mod tests;
