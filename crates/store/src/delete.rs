//! Deletes you start yourself, and the clean-up that makes deleted captures hard to recover:
//! `secure_delete` zeroes freed content, and the WAL is checkpointed and truncated.

use serde::{Deserialize, Serialize};

use crate::sweep::{Count, Deletion};
use crate::{QueryFilter, Result, Store};

const LAST_COMPACTION: &str = "last_compaction";

/// What to delete.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum DeleteScope {
    /// The queries a Query log filter matches, such as a time range or a listener. The limit
    /// is ignored.
    Filter { filter: QueryFilter },
    /// Chosen queries.
    Queries { ids: Vec<i64> },
    /// Every capture, connection and hourly total. Settings stay.
    All,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deleted {
    pub queries: u64,
}

/// A filter that only names a time range and maybe a listener: its whole hours of hourly
/// totals go, also the ones from queries already pruned.
pub(crate) fn range_only(f: &QueryFilter) -> bool {
    f.text.as_deref().is_none_or(str::is_empty)
        && f.connection.is_none()
        && f.status.is_none()
        && f.min_duration_us.is_none()
        && !f.issues_only
        && f.rule.is_none()
        && f.fingerprint.is_none()
        && f.tag.as_deref().is_none_or(str::is_empty)
        && f.before.is_none()
        && f.after.is_none()
        && (f.since_ms.is_some() || f.until_ms.is_some() || f.listener.is_some())
}

impl Store {
    /// How many queries a delete would remove. Holds the store until it is done.
    /// [`crate::count_deletable`] does the same in steps, for a store that is taking captures.
    pub fn count_deletable(&self, scope: &DeleteScope) -> Result<u64> {
        let mut count = Count::new(self, scope)?;
        while count.step(self)? {}
        Ok(count.queries)
    }

    /// Deletes the queries in `scope` with their issues, plans, plan history and hourly
    /// totals, and connections left with no queries. Then cleans up so the deleted SQL is
    /// not left in the store or WAL files. [`crate::compact`] returns the space to the OS.
    ///
    /// Holds the store until it is done. [`crate::delete_captures`] does the same in steps,
    /// for a store that is taking captures.
    pub fn delete_captures(&self, scope: &DeleteScope) -> Result<Deleted> {
        let mut deletion = Deletion::new(self, scope)?;
        while deletion.step(self)? {}
        self.truncate_wal()?;
        Ok(Deleted {
            queries: deletion.queries,
        })
    }

    /// Moves the WAL into the store and truncates it. With `secure_delete` on, the freed
    /// content in the store is already zeroed.
    pub(crate) fn truncate_wal(&self) -> Result<()> {
        self.conn
            .query_row("pragma wal_checkpoint(truncate)", [], |_| Ok(()))?;
        Ok(())
    }

    /// Returns up to `pages` free pages to the OS, and whether more are left.
    pub(crate) fn return_pages(&self, pages: u32) -> Result<bool> {
        let free = || -> Result<i64> {
            Ok(self
                .conn
                .pragma_query_value(None, "freelist_count", |r| r.get(0))?)
        };
        let before = free()?;
        if before == 0 {
            return Ok(false);
        }
        // The pragma frees one page per row, so it only runs as far as its rows are read.
        let mut stmt = self
            .conn
            .prepare(&format!("pragma incremental_vacuum({pages})"))?;
        let mut rows = stmt.raw_query();
        while rows.next()?.is_some() {}
        drop(rows);
        // A store without incremental vacuum keeps its free pages and fills them again.
        let after = free()?;
        Ok(after > 0 && after < before)
    }

    /// Whether the daily compaction is due: true once a day, at the first call after the
    /// retention's `compact_at` local time.
    pub(crate) fn compaction_due(&self, now: &jiff::ZonedDateTime) -> Result<bool> {
        let Some(at) = self.retention()?.compact_time() else {
            return Ok(false);
        };
        let today = now.date().to_string();
        let last: Option<String> = self.setting(LAST_COMPACTION)?;
        if now.time() < at || last.as_deref() == Some(today.as_str()) {
            return Ok(false);
        }
        self.set_setting(LAST_COMPACTION, &today)?;
        Ok(true)
    }
}
