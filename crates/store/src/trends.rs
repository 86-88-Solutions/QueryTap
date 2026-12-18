//! How query shapes change over time: trend lines per shape, a compare of two time ranges, and
//! totals per request tag value.

use std::collections::HashMap;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::hourly::{HOUR_MS, Histogram, Totals};
use crate::{QueryStats, Result, StatsFilter, Store};

/// Bucket sizes a trend picks from, smallest first.
const STEPS_MS: &[u64] = &[
    1_000,
    5_000,
    15_000,
    30_000,
    60_000,
    5 * 60_000,
    15 * 60_000,
    30 * 60_000,
    HOUR_MS,
    3 * HOUR_MS,
    6 * HOUR_MS,
    12 * HOUR_MS,
    24 * HOUR_MS,
    7 * 24 * HOUR_MS,
];

/// Which trend lines to draw. Empty fields match everything.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TrendFilter {
    pub listener: Option<u64>,
    pub from_ms: Option<u64>,
    pub to_ms: Option<u64>,
    /// Only these shapes. Empty means every shape.
    pub fingerprints: Vec<String>,
    /// About how many buckets to draw; 0 means 24.
    pub points: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrendPoint {
    pub calls: u64,
    pub total_us: u64,
    pub p95_us: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trend {
    pub fingerprint: String,
    /// One point per bucket, oldest first, including empty buckets.
    pub points: Vec<TrendPoint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trends {
    /// Start of the first bucket.
    pub from_ms: u64,
    pub bucket_ms: u64,
    pub shapes: Vec<Trend>,
}

/// One shape in two time ranges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsChange {
    pub fingerprint: String,
    /// `None` when the shape is new in the second range.
    pub before: Option<QueryStats>,
    /// `None` when the shape is gone in the second range.
    pub after: Option<QueryStats>,
    /// Time the second range spent on top of the first range's mean, over its calls. New shapes
    /// count all their time and gone shapes count none of what they used to take.
    pub extra_us: i64,
}

/// What queries with one value of a request tag cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagStats {
    pub value: String,
    pub calls: u64,
    pub total_us: u64,
    pub mean_us: u64,
    pub p95_us: u64,
    pub max_us: u64,
    pub errors: u64,
    /// How many query shapes ran with this value.
    pub shapes: u64,
    pub last_seen_ms: u64,
}

fn bucket_for(span_ms: u64, points: usize) -> u64 {
    let want = span_ms.div_ceil(points.max(1) as u64);
    STEPS_MS
        .iter()
        .copied()
        .find(|&s| s >= want)
        .unwrap_or(want.div_ceil(24 * HOUR_MS) * 24 * HOUR_MS)
}

fn signed(us: u64) -> i64 {
    i64::try_from(us).unwrap_or(i64::MAX)
}

impl Store {
    /// The first time with stored data, in the hourly totals or the raw queries.
    fn oldest_ms(&self) -> Result<Option<u64>> {
        Ok(self.conn.query_row(
            "select min(t) from (select min(hour) t from query_stats_hourly
                                 union all select min(started_at) from queries)",
            [],
            |r| r.get(0),
        )?)
    }

    /// Calls, total time and p95 per bucket for each shape. Buckets of an hour or more come from
    /// the hourly totals, smaller ones from the stored queries.
    pub fn query_trends(&self, filter: &TrendFilter) -> Result<Trends> {
        let to = filter.to_ms.unwrap_or_else(crate::now_ms);
        let from = match filter.from_ms {
            Some(from) => from,
            None => self.oldest_ms()?.unwrap_or(to),
        }
        .min(to);
        let points = if filter.points == 0 {
            24
        } else {
            filter.points.min(500)
        };
        let bucket = bucket_for(to - from + 1, points);
        let start = from - from % bucket;
        let count = usize::try_from((to - start) / bucket + 1).unwrap_or(usize::MAX);
        let wanted = |fp: &str| {
            filter.fingerprints.is_empty() || filter.fingerprints.iter().any(|f| f == fp)
        };
        let mut cells: HashMap<String, Vec<Totals>> = HashMap::new();
        let mut add = |fp: &str, at: u64, totals: Option<Totals>, raw: (u64, u64, bool)| {
            if !wanted(fp) || at < start {
                return;
            }
            let i = usize::try_from((at - start) / bucket).unwrap_or(usize::MAX);
            if i >= count {
                return;
            }
            let row = cells
                .entry(fp.to_owned())
                .or_insert_with(|| vec![Totals::default(); count]);
            match totals {
                Some(t) => row[i].merge(&t),
                None => row[i].add(at, raw.0, raw.1, raw.2),
            }
        };
        let (from_i, to_i) = (
            i64::try_from(start).unwrap_or(i64::MAX),
            i64::try_from(to).unwrap_or(i64::MAX),
        );
        if bucket >= HOUR_MS {
            let mut stmt = self.conn.prepare_cached(
                "select fingerprint, hour, calls, total_us, max_us, rows, errors, last_at, hist
                 from query_stats_hourly
                 where hour between ?1 and ?2 and (?3 is null or listener = ?3)",
            )?;
            let mut rows = stmt.query(params![from_i, to_i, filter.listener])?;
            while let Some(r) = rows.next()? {
                let t = Totals {
                    calls: r.get(2)?,
                    total_us: r.get(3)?,
                    max_us: r.get(4)?,
                    rows: r.get(5)?,
                    errors: r.get(6)?,
                    last_at: r.get(7)?,
                    hist: Histogram::decode(r.get_ref(8)?.as_blob()?),
                };
                add(r.get_ref(0)?.as_str()?, r.get(1)?, Some(t), (0, 0, false));
            }
        } else {
            let mut stmt = self.conn.prepare_cached(
                "select fingerprint, started_at, duration_us, error is not null from queries
                 where started_at between ?1 and ?2 and fingerprint != ''
                   and (?3 is null or listener = ?3)",
            )?;
            let mut rows = stmt.query(params![from_i, to_i, filter.listener])?;
            while let Some(r) = rows.next()? {
                add(
                    r.get_ref(0)?.as_str()?,
                    r.get(1)?,
                    None,
                    (r.get(2)?, 0, r.get(3)?),
                );
            }
        }
        let mut shapes: Vec<Trend> = cells
            .into_iter()
            .map(|(fingerprint, row)| Trend {
                fingerprint,
                points: row
                    .iter()
                    .map(|t| TrendPoint {
                        calls: t.calls,
                        total_us: t.total_us,
                        p95_us: if t.calls == 0 {
                            0
                        } else {
                            t.hist.percentile(95, t.max_us)
                        },
                    })
                    .collect(),
            })
            .collect();
        shapes.sort_by(|a, b| a.fingerprint.cmp(&b.fingerprint));
        Ok(Trends {
            from_ms: start,
            bucket_ms: bucket,
            shapes,
        })
    }

    /// Every shape in either range with its totals in both, the biggest regression first.
    pub fn compare_stats(
        &self,
        before: &StatsFilter,
        after: &StatsFilter,
    ) -> Result<Vec<StatsChange>> {
        let mut old: HashMap<String, QueryStats> = self
            .query_stats(before)?
            .into_iter()
            .map(|s| (s.fingerprint.clone(), s))
            .collect();
        let mut changes: Vec<StatsChange> =
            self.query_stats(after)?
                .into_iter()
                .map(|now| {
                    let before = old.remove(&now.fingerprint);
                    let extra_us = match &before {
                        Some(b) => (signed(now.mean_us) - signed(b.mean_us))
                            .saturating_mul(signed(now.calls)),
                        None => signed(now.total_us),
                    };
                    StatsChange {
                        fingerprint: now.fingerprint.clone(),
                        before,
                        after: Some(now),
                        extra_us,
                    }
                })
                .collect();
        changes.extend(old.into_values().map(|b| StatsChange {
            fingerprint: b.fingerprint.clone(),
            extra_us: -signed(b.total_us),
            before: Some(b),
            after: None,
        }));
        changes.sort_by(|a, b| {
            b.extra_us
                .cmp(&a.extra_us)
                .then_with(|| a.fingerprint.cmp(&b.fingerprint))
        });
        Ok(changes)
    }

    /// Request tag keys seen in the latest 100,000 tagged queries, most used first.
    pub fn tag_keys(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(
            "select json_extract(j.value, '$.key') k, count(*) n
             from (select tags from queries where tags != '[]' order by id desc limit 100000) q,
               json_each(q.tags) j
             group by k order by n desc, k limit 100",
        )?;
        let keys = stmt.query_map([], |r| r.get(0))?;
        Ok(keys.collect::<std::result::Result<_, _>>()?)
    }

    /// Totals per value of the request tag `key` over the stored queries, busiest first, at most
    /// 1,000 values. Queries without the tag are left out.
    pub fn tag_stats(&self, filter: &StatsFilter, key: &str) -> Result<Vec<TagStats>> {
        let mut stmt = self.conn.prepare_cached(
            "select v, fingerprint, started_at, duration_us, error is not null from (
               select fingerprint, started_at, duration_us, error,
                 (select json_extract(value, '$.value') from json_each(queries.tags)
                  where json_extract(value, '$.key') = ?1 limit 1) v
               from queries
               where tags != '[]'
                 and (?2 is null or listener = ?2)
                 and (?3 is null or started_at >= ?3)
                 and (?4 is null or started_at <= ?4))
             where v is not null",
        )?;
        let mut rows = stmt.query(params![
            key,
            filter.listener,
            filter.from_ms.map(|v| v.min(i64::MAX as u64)),
            filter.to_ms.map(|v| v.min(i64::MAX as u64))
        ])?;
        let mut values: HashMap<String, (Totals, std::collections::HashSet<String>)> =
            HashMap::new();
        while let Some(r) = rows.next()? {
            let value = r.get_ref(0)?.as_str()?;
            if !values.contains_key(value) {
                values.insert(value.to_owned(), Default::default());
            }
            let (totals, shapes) = values.get_mut(value).expect("inserted above");
            totals.add(r.get(2)?, r.get(3)?, 0, r.get(4)?);
            let fingerprint = r.get_ref(1)?.as_str()?;
            if !shapes.contains(fingerprint) {
                shapes.insert(fingerprint.to_owned());
            }
        }
        let mut stats: Vec<TagStats> = values
            .into_iter()
            .map(|(value, (t, shapes))| TagStats {
                value,
                calls: t.calls,
                total_us: t.total_us,
                mean_us: t.total_us / t.calls.max(1),
                p95_us: t.hist.percentile(95, t.max_us),
                max_us: t.max_us,
                errors: t.errors,
                shapes: shapes.len() as u64,
                last_seen_ms: t.last_at,
            })
            .collect();
        stats.sort_by(|a, b| {
            b.total_us
                .cmp(&a.total_us)
                .then_with(|| a.value.cmp(&b.value))
        });
        stats.truncate(1000);
        Ok(stats)
    }
}
