use std::hash::{DefaultHasher, Hash, Hasher};

use crate::nplusone::Bursts;
use crate::shape::count_table;
use crate::{Issue, Rule, Rules, Runtime};

/// Follows queries repeated within a short window on one connection: the same query with
/// the same parameters, the same statement prepared again, and `count(*)` on one table.
#[derive(Debug, Default)]
pub struct Repeats {
    bursts: Bursts,
}

impl Repeats {
    #[allow(clippy::too_many_arguments)]
    pub fn check(
        &mut self,
        rules: &Rules,
        connection: u64,
        started_at_ms: u64,
        duration_us: u64,
        sql: &str,
        runtime: &Runtime,
        is_read: bool,
    ) -> Vec<Issue> {
        let mut out = Vec::new();
        let mut record = |key: String, count: usize, window: u64, rule: Rule, what: &str| {
            let burst =
                self.bursts
                    .record(connection, &key, started_at_ms, duration_us, count, window);
            if let Some(b) = burst.filter(|b| b.opened) {
                out.push(Issue {
                    rule,
                    detail: format!(
                        "{what} {} times within {} ms on this connection.",
                        b.count,
                        b.last_ms - b.first_ms
                    ),
                });
            }
        };
        if rules.repeated_query && is_read {
            let key = format!("q{:x}", hash(&(sql, runtime.params_hash)));
            record(
                key,
                rules.repeated_query_count,
                rules.repeated_query_window_ms,
                Rule::RepeatedQuery,
                "The same query with the same values ran",
            );
        }
        if rules.repeated_prepare && runtime.parsed {
            record(
                format!("p{:x}", hash(&sql)),
                rules.repeated_prepare_count,
                rules.repeated_prepare_window_ms,
                Rule::RepeatedPrepare,
                "The same statement was prepared",
            );
        }
        if rules.repeated_count
            && let Some(table) = count_table(sql, runtime.dialect)
        {
            record(
                format!("c{}", table.rsplit('.').next().unwrap_or_default()),
                rules.repeated_count_times,
                rules.repeated_count_window_ms,
                Rule::RepeatedCount,
                &format!("COUNT(*) on {table} ran"),
            );
        }
        out
    }

    pub fn forget(&mut self, connection: u64) {
        self.bursts.forget(connection);
    }
}

fn hash(value: &impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}
