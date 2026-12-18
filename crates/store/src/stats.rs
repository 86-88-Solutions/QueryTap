use std::collections::HashMap;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::hourly::{HOUR_MS, Histogram, Totals, hour_of};
use crate::{Result, Store};

/// Which stored queries to count. Empty fields match everything.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StatsFilter {
    pub listener: Option<u64>,
    pub from_ms: Option<u64>,
    pub to_ms: Option<u64>,
}

/// What one query shape cost over the filtered range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryStats {
    pub fingerprint: String,
    pub calls: u64,
    pub total_us: u64,
    pub mean_us: u64,
    pub p95_us: u64,
    pub max_us: u64,
    pub rows: u64,
    pub errors: u64,
    pub last_seen_ms: u64,
}

impl Store {
    /// Per-shape totals, busiest first, at most 1,000 shapes. Whole hours come from the hourly
    /// totals, and the part hours at either end of the range from the stored queries. The 95th
    /// percentile is read from a histogram, within about 3% of the exact value.
    pub fn query_stats(&self, filter: &StatsFilter) -> Result<Vec<QueryStats>> {
        let mut shapes: HashMap<String, Totals> = HashMap::new();
        let (from, to) = (
            filter.from_ms.unwrap_or(0),
            filter.to_ms.unwrap_or(u64::MAX),
        );
        if from > to {
            return Ok(Vec::new());
        }
        // Raw queries before this may be gone, so their hours may only be in the totals.
        let oldest: Option<u64> =
            self.conn
                .query_row("select min(started_at) from queries", [], |r| r.get(0))?;
        // The stored queries cover a part hour when none before it were pruned, or when they
        // still hold every call of that hour, for example in the hour capture started.
        let covered = |start: u64| -> Result<bool> {
            Ok(oldest.is_some_and(|o| o <= start)
                || self.hour_complete(filter.listener, hour_of(start))?)
        };
        let mut first_hour = hour_of(from);
        let mut last_hour = hour_of(to);
        let mut raw = Vec::new();
        if from > first_hour && covered(from)? {
            raw.push((from, to.min(first_hour + HOUR_MS - 1)));
            first_hour += HOUR_MS;
        }
        if to < last_hour.saturating_add(HOUR_MS - 1)
            && last_hour >= first_hour
            && covered(from.max(last_hour))?
        {
            raw.push((from.max(last_hour), to));
            last_hour = last_hour.saturating_sub(HOUR_MS);
        }
        if first_hour <= last_hour {
            self.hourly_totals(filter.listener, first_hour, last_hour, &mut shapes)?;
        }
        for (start, end) in raw {
            self.raw_totals(filter.listener, start, end, &mut shapes)?;
        }
        let mut stats: Vec<QueryStats> = shapes
            .into_iter()
            .map(|(fingerprint, t)| QueryStats {
                fingerprint,
                calls: t.calls,
                total_us: t.total_us,
                mean_us: t.total_us / t.calls.max(1),
                p95_us: t.hist.percentile(95, t.max_us),
                max_us: t.max_us,
                rows: t.rows,
                errors: t.errors,
                last_seen_ms: t.last_at,
            })
            .collect();
        stats.sort_by(|a, b| {
            b.total_us
                .cmp(&a.total_us)
                .then_with(|| a.fingerprint.cmp(&b.fingerprint))
        });
        stats.truncate(1000);
        Ok(stats)
    }

    /// True when the stored queries still hold every call the hourly totals count for `hour`.
    fn hour_complete(&self, listener: Option<u64>, hour: u64) -> Result<bool> {
        let end = hour.saturating_add(HOUR_MS - 1).min(i64::MAX as u64);
        let (raw, totals): (u64, u64) = self.conn.query_row(
            "select
                (select count(*) from queries
                 where started_at between ?1 and ?2 and fingerprint != ''
                   and (?3 is null or listener = ?3)),
                (select coalesce(sum(calls), 0) from query_stats_hourly
                 where hour = ?1 and (?3 is null or listener = ?3))",
            params![hour, end, listener],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(raw == totals)
    }

    /// Adds the hourly totals of the hours from `first` to `last` to `shapes`.
    fn hourly_totals(
        &self,
        listener: Option<u64>,
        first: u64,
        last: u64,
        shapes: &mut HashMap<String, Totals>,
    ) -> Result<()> {
        let mut stmt = self.conn.prepare_cached(
            "select fingerprint, calls, total_us, max_us, rows, errors, last_at, hist
             from query_stats_hourly
             where hour between ?1 and ?2 and (?3 is null or listener = ?3)",
        )?;
        let last = last.min(i64::MAX as u64);
        let mut rows = stmt.query(params![first, last, listener])?;
        while let Some(r) = rows.next()? {
            let hour = Totals {
                calls: r.get(1)?,
                total_us: r.get(2)?,
                max_us: r.get(3)?,
                rows: r.get(4)?,
                errors: r.get(5)?,
                last_at: r.get(6)?,
                hist: Histogram::decode(r.get_ref(7)?.as_blob()?),
            };
            let fingerprint = r.get_ref(0)?.as_str()?;
            match shapes.get_mut(fingerprint) {
                Some(shape) => shape.merge(&hour),
                None => {
                    shapes.insert(fingerprint.to_owned(), hour);
                }
            }
        }
        Ok(())
    }

    /// Adds the stored queries from `start` to `end` to `shapes`.
    fn raw_totals(
        &self,
        listener: Option<u64>,
        start: u64,
        end: u64,
        shapes: &mut HashMap<String, Totals>,
    ) -> Result<()> {
        let mut stmt = self.conn.prepare_cached(
            "select fingerprint, started_at, duration_us, coalesce(rows, 0), error is not null
             from queries
             where started_at between ?1 and ?2 and fingerprint != ''
               and (?3 is null or listener = ?3)",
        )?;
        let mut rows = stmt.query(params![start, end.min(i64::MAX as u64), listener])?;
        while let Some(r) = rows.next()? {
            let fingerprint = r.get_ref(0)?.as_str()?;
            if !shapes.contains_key(fingerprint) {
                shapes.insert(fingerprint.to_owned(), Totals::default());
            }
            shapes.get_mut(fingerprint).expect("inserted above").add(
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            );
        }
        Ok(())
    }
}
