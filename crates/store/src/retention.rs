use rusqlite::params;
use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

use crate::{Result, Store};

const KEY: &str = "retention";
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const CHUNK: i64 = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Retention {
    /// `None` keeps captures until they are deleted.
    pub max_age_days: Option<u32>,
    /// `None` means no size cap.
    pub max_bytes: Option<u64>,
    /// How long hourly totals per query shape stay. `None` keeps them until deleted.
    #[serde(default = "default_stats_days")]
    pub stats_days: Option<u32>,
    /// Local time of the daily compaction, `HH:MM`. `None` turns it off.
    #[serde(default = "default_compact_at")]
    pub compact_at: Option<String>,
    /// How long audit log entries stay, apart from captures. `None` keeps them until deleted.
    #[serde(default = "default_audit_days")]
    pub audit_days: Option<u32>,
}

#[allow(clippy::unnecessary_wraps)]
fn default_compact_at() -> Option<String> {
    Some("03:00".into())
}

#[allow(clippy::unnecessary_wraps)]
fn default_audit_days() -> Option<u32> {
    Some(365)
}

#[allow(clippy::unnecessary_wraps)]
fn default_stats_days() -> Option<u32> {
    Some(90)
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            max_age_days: Some(7),
            max_bytes: Some(10 << 30),
            stats_days: default_stats_days(),
            compact_at: default_compact_at(),
            audit_days: default_audit_days(),
        }
    }
}

impl Retention {
    /// The compaction time, if it is on and reads as `HH:MM`.
    pub fn compact_time(&self) -> Option<jiff::civil::Time> {
        let (h, m) = self.compact_at.as_deref()?.trim().split_once(':')?;
        jiff::civil::Time::new(h.parse().ok()?, m.parse().ok()?, 0, 0).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub bytes: u64,
    pub queries: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pruned {
    pub queries: u64,
}

impl Store {
    pub fn retention(&self) -> Result<Retention> {
        self.setting(KEY)
    }

    pub fn set_retention(&self, retention: &Retention) -> Result<()> {
        if retention.compact_at.is_some() && retention.compact_time().is_none() {
            return Err(crate::Error::Invalid(
                "Set the compaction time as HH:MM, such as 03:00.".into(),
            ));
        }
        self.set_setting(KEY, retention)
    }

    /// Bytes the store uses on disk, without counting its queries.
    pub fn bytes(&self) -> Result<u64> {
        // SQLCipher answers page_size with its cipher page size, as text.
        let page = |name: &str| -> Result<u64> {
            let value: Value = self.conn.pragma_query_value(None, name, |r| r.get(0))?;
            Ok(match value {
                Value::Integer(n) => n.max(0) as u64,
                Value::Text(t) => t.trim().parse().unwrap_or(0),
                _ => 0,
            })
        };
        Ok((page("page_count")? - page("freelist_count")?) * page("page_size")?)
    }

    pub fn usage(&self) -> Result<Usage> {
        let bytes = self.bytes()?;
        let queries = self
            .conn
            .query_row("select count(*) from queries", [], |r| r.get(0))?;
        Ok(Usage { bytes, queries })
    }

    /// Deletes captures past the age limit, then the oldest ones until the store fits its cap.
    pub fn prune(&self, now_ms: u64) -> Result<Pruned> {
        let retention = self.retention()?;
        let mut pruned = Pruned::default();
        if let Some(days) = retention.max_age_days {
            let cutoff = now_ms.saturating_sub(u64::from(days) * DAY_MS);
            pruned.queries += self
                .conn
                .execute("delete from queries where started_at < ?", [cutoff])?
                as u64;
            self.conn
                .execute("delete from connections where closed_at < ?", [cutoff])?;
        }
        if let Some(days) = retention.audit_days {
            self.prune_audit(now_ms.saturating_sub(u64::from(days) * DAY_MS))?;
        }
        if let Some(days) = retention.stats_days {
            let cutoff = now_ms.saturating_sub(u64::from(days) * DAY_MS);
            self.conn.execute(
                "delete from query_stats_hourly where hour < ?",
                [crate::hourly::hour_of(cutoff)],
            )?;
        }
        if let Some(max_bytes) = retention.max_bytes {
            while self.usage()?.bytes > max_bytes {
                let deleted = self.conn.execute(
                    "delete from queries where id in (select id from queries order by id limit ?)",
                    params![CHUNK],
                )?;
                if deleted == 0 {
                    break;
                }
                pruned.queries += deleted as u64;
            }
            self.conn.execute(
                "delete from connections where closed_at is not null
                 and not exists (select 1 from queries where connection = connections.id)",
                [],
            )?;
        }
        Ok(pruned)
    }
}

impl Store {
    /// Writes a consistent copy of the store to `path` while it stays in use.
    pub fn backup(&self, path: &std::path::Path) -> Result<()> {
        let path = path.to_str().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the backup path is not UTF-8",
            )
        })?;
        self.conn.execute("vacuum into ?", [path])?;
        Ok(())
    }
}
