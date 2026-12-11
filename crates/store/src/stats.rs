use rusqlite::params;
use serde::{Deserialize, Serialize};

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
    /// Per-shape totals, busiest first, at most 1,000 shapes. The 95th percentile is the
    /// nearest-rank value of the shape's durations.
    pub fn query_stats(&self, filter: &StatsFilter) -> Result<Vec<QueryStats>> {
        let mut stmt = self.conn.prepare_cached(
            "with q as (
               select fingerprint, duration_us d, rows, error, started_at,
                 row_number() over (partition by fingerprint order by duration_us) rn,
                 count(*) over (partition by fingerprint) n
               from queries
               where fingerprint != ''
                 and (?1 is null or listener = ?1)
                 and (?2 is null or started_at >= ?2)
                 and (?3 is null or started_at <= ?3))
             select fingerprint, max(n), sum(d), sum(coalesce(rows, 0)),
               sum(error is not null), max(started_at), max(d),
               max(case when rn = (n * 95 + 99) / 100 then d end)
             from q group by fingerprint order by 3 desc limit 1000",
        )?;
        let rows = stmt.query_map(
            params![filter.listener, filter.from_ms, filter.to_ms],
            |r| {
                let (calls, total_us): (u64, u64) = (r.get(1)?, r.get(2)?);
                Ok(QueryStats {
                    fingerprint: r.get(0)?,
                    calls,
                    total_us,
                    mean_us: total_us / calls.max(1),
                    rows: r.get(3)?,
                    errors: r.get(4)?,
                    last_seen_ms: r.get(5)?,
                    max_us: r.get(6)?,
                    p95_us: r.get(7)?,
                })
            },
        )?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}
