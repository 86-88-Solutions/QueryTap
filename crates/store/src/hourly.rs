//! Hourly totals per query shape, kept after the raw queries are deleted.
//!
//! The store writer adds each batch to `query_stats_hourly` in the same transaction as the
//! queries. Durations go into a log scale histogram with 16 buckets per doubling, so a
//! percentile read from it is within about 3% of the exact value.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, params};

use crate::{QueryRecord, Result};

pub(crate) const HOUR_MS: u64 = 60 * 60 * 1000;

/// The start of the hour that holds `ms`.
pub(crate) fn hour_of(ms: u64) -> u64 {
    ms - ms % HOUR_MS
}

/// The histogram bucket for a duration. Durations under 16 µs get one bucket each.
fn bucket(us: u64) -> u16 {
    if us < 16 {
        return us as u16;
    }
    let exp = 63 - u64::from(us.leading_zeros());
    let mantissa = (us >> (exp - 4)) & 15;
    (16 * (exp - 3) + mantissa) as u16
}

/// The middle of a bucket, as a duration in µs.
fn bucket_value(index: u16) -> u64 {
    let index = u64::from(index);
    if index < 16 {
        return index;
    }
    let exp = index / 16 + 3;
    let width = 1u64 << (exp - 4);
    (16 + index % 16) * width + width / 2
}

/// Counts per histogram bucket.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Histogram(BTreeMap<u16, u64>);

impl Histogram {
    pub(crate) fn add(&mut self, us: u64) {
        *self.0.entry(bucket(us)).or_default() += 1;
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (b, n) in &other.0 {
            *self.0.entry(*b).or_default() += n;
        }
    }

    /// Takes `other`'s counts away, dropping buckets that reach zero.
    fn subtract(&mut self, other: &Self) {
        for (b, n) in &other.0 {
            if let Some(count) = self.0.get_mut(b) {
                *count = count.saturating_sub(*n);
                if *count == 0 {
                    self.0.remove(b);
                }
            }
        }
    }

    /// Two bytes of bucket and four of count per used bucket, little endian.
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.0.len() * 6);
        for (b, n) in &self.0 {
            out.extend_from_slice(&b.to_le_bytes());
            out.extend_from_slice(&u32::try_from(*n).unwrap_or(u32::MAX).to_le_bytes());
        }
        out
    }

    pub(crate) fn decode(bytes: &[u8]) -> Self {
        let mut hist = Self::default();
        hist.decode_into(bytes);
        hist
    }

    fn decode_into(&mut self, bytes: &[u8]) {
        for [b0, b1, n0, n1, n2, n3] in bytes.as_chunks::<6>().0 {
            let b = u16::from_le_bytes([*b0, *b1]);
            let n = u32::from_le_bytes([*n0, *n1, *n2, *n3]);
            *self.0.entry(b).or_default() += u64::from(n);
        }
    }

    /// The nearest-rank percentile, `pct` out of 100, capped at `max`.
    pub(crate) fn percentile(&self, pct: u64, max: u64) -> u64 {
        let total: u64 = self.0.values().sum();
        let rank = (total * pct).div_ceil(100).max(1);
        let mut seen = 0;
        for (b, n) in &self.0 {
            seen += n;
            if seen >= rank {
                return bucket_value(*b).min(max);
            }
        }
        max
    }
}

/// Totals for one shape over some span of time.
#[derive(Debug, Clone, Default)]
pub(crate) struct Totals {
    pub calls: u64,
    pub total_us: u64,
    pub max_us: u64,
    pub rows: u64,
    pub errors: u64,
    pub last_at: u64,
    pub hist: Histogram,
}

impl Totals {
    pub(crate) fn add(&mut self, at: u64, us: u64, rows: u64, failed: bool) {
        self.calls += 1;
        self.total_us += us;
        self.max_us = self.max_us.max(us);
        self.rows += rows;
        self.errors += u64::from(failed);
        self.last_at = self.last_at.max(at);
        self.hist.add(us);
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        self.calls += other.calls;
        self.total_us += other.total_us;
        self.max_us = self.max_us.max(other.max_us);
        self.rows += other.rows;
        self.errors += other.errors;
        self.last_at = self.last_at.max(other.last_at);
        self.hist.merge(&other.hist);
    }
}

type Key = (u64, String, u64);

/// Adds the hourly totals of `totals`, keyed by listener, fingerprint and hour start.
fn write(conn: &Connection, totals: HashMap<Key, Totals>) -> Result<()> {
    let mut read = conn.prepare_cached(
        "select hist from query_stats_hourly where hour = ? and listener = ? and fingerprint = ?",
    )?;
    let mut upsert = conn.prepare_cached(
        "insert into query_stats_hourly
           (hour, listener, fingerprint, calls, total_us, max_us, rows, errors, last_at, hist)
         values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         on conflict (hour, listener, fingerprint) do update set
           calls = calls + ?4, total_us = total_us + ?5, max_us = max(max_us, ?6),
           rows = rows + ?7, errors = errors + ?8, last_at = max(last_at, ?9), hist = ?10",
    )?;
    for ((listener, fingerprint, hour), t) in totals {
        let mut hist = t.hist.clone();
        let mut old = read.query(params![hour, listener, fingerprint])?;
        if let Some(row) = old.next()? {
            hist.decode_into(row.get_ref(0)?.as_blob()?);
        }
        drop(old);
        upsert.execute(params![
            hour,
            listener,
            fingerprint,
            t.calls,
            t.total_us,
            t.max_us,
            t.rows,
            t.errors,
            t.last_at,
            hist.encode()
        ])?;
    }
    Ok(())
}

/// Adds stored queries to the hourly totals.
pub(crate) fn add(conn: &Connection, records: &[QueryRecord]) -> Result<()> {
    let mut totals: HashMap<Key, Totals> = HashMap::new();
    for r in records.iter().filter(|r| !r.fingerprint.is_empty()) {
        totals
            .entry((r.listener, r.fingerprint.clone(), hour_of(r.started_at_ms)))
            .or_default()
            .add(
                r.started_at_ms,
                r.duration_us,
                r.rows.unwrap_or(0),
                r.error.is_some(),
            );
    }
    write(conn, totals)
}

/// Fills the hourly totals from the queries stored before they existed.
pub(crate) fn backfill(conn: &Connection) -> Result<()> {
    let mut totals: HashMap<Key, Totals> = HashMap::new();
    let mut stmt = conn.prepare(
        "select listener, fingerprint, started_at, duration_us, coalesce(rows, 0), error is not null
         from queries where fingerprint != ''",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let at: u64 = r.get(2)?;
        totals
            .entry((r.get(0)?, r.get(1)?, hour_of(at)))
            .or_default()
            .add(at, r.get(3)?, r.get(4)?, r.get(5)?);
    }
    write(conn, totals)
}

/// Takes the queries matching `conditions` out of the hourly totals, before they are deleted.
/// Hours left with no calls go. The longest duration stays, since the others' is not kept.
pub(crate) fn subtract(
    conn: &Connection,
    conditions: &str,
    args: &[rusqlite::types::Value],
) -> Result<()> {
    let mut totals: HashMap<Key, Totals> = HashMap::new();
    let mut stmt = conn.prepare(&format!(
        "select listener, fingerprint, started_at, duration_us, coalesce(rows, 0), error is not null
         from queries where fingerprint != '' and {conditions}"
    ))?;
    let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
    while let Some(r) = rows.next()? {
        let at: u64 = r.get(2)?;
        totals
            .entry((r.get(0)?, r.get(1)?, hour_of(at)))
            .or_default()
            .add(at, r.get(3)?, r.get(4)?, r.get(5)?);
    }
    let mut read = conn.prepare_cached(
        "select hist from query_stats_hourly where hour = ? and listener = ? and fingerprint = ?",
    )?;
    let mut update = conn.prepare_cached(
        "update query_stats_hourly set calls = max(calls - ?4, 0), total_us = max(total_us - ?5, 0),
           rows = max(rows - ?6, 0), errors = max(errors - ?7, 0), hist = ?8
         where hour = ?1 and listener = ?2 and fingerprint = ?3",
    )?;
    for ((listener, fingerprint, hour), t) in totals {
        let mut old = read.query(params![hour, listener, fingerprint])?;
        let Some(row) = old.next()? else {
            continue;
        };
        let mut hist = Histogram::decode(row.get_ref(0)?.as_blob()?);
        drop(old);
        hist.subtract(&t.hist);
        update.execute(params![
            hour,
            listener,
            fingerprint,
            t.calls,
            t.total_us,
            t.rows,
            t.errors,
            hist.encode()
        ])?;
    }
    conn.execute("delete from query_stats_hourly where calls = 0", [])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_are_ordered_and_close() {
        let mut last = 0;
        for us in [0, 1, 15, 16, 17, 31, 32, 100, 1_000, 2_000, 65_535, 1 << 40] {
            let b = bucket(us);
            assert!(b >= last, "{us}");
            last = b;
            let value = bucket_value(b);
            let off = value.abs_diff(us) as f64 / us.max(1) as f64;
            assert!(off <= 0.035, "{us} -> {value}");
        }
        assert_eq!(bucket(u64::MAX), 16 * 60 + 15);
    }

    #[test]
    fn histogram_round_trips_and_ranks() {
        let mut h = Histogram::default();
        for us in 1..=100 {
            h.add(us * 10);
        }
        let mut back = Histogram::default();
        back.decode_into(&h.encode());
        assert_eq!(back, h);
        let p95 = h.percentile(95, 1_000);
        assert!((930..=970).contains(&p95), "{p95}");
        assert_eq!(h.percentile(100, 990), 990);
    }
}
