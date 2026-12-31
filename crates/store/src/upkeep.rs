//! Retention, deletes and compaction in short steps. The writer needs the store to keep up with traffic,
//! and it drops captures when it can't, so nothing here holds the store for more than one step.

use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use tracing::warn;

use crate::sweep::{Count, Deletion};
use crate::{DeleteScope, Deleted, Pruned, Result, Store};

const EVERY: Duration = Duration::from_secs(60);
/// Pages of 4 KB that one compaction step returns to the OS.
const STEP_PAGES: u32 = 256;
/// The shortest pause between steps. A mutex is not fair: without a pause the next step can
/// take the store again before the writer does.
const MIN_PAUSE: Duration = Duration::from_millis(2);

fn lock(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs `step` until it returns false. Leaves the store free between steps for at least as
/// long as the step took, so the writer gets half of the time or more.
fn in_steps(store: &Mutex<Store>, mut step: impl FnMut(&Store) -> Result<bool>) -> Result<()> {
    loop {
        let (more, took) = {
            let store = lock(store);
            let start = Instant::now();
            (step(&store)?, start.elapsed())
        };
        if !more {
            return Ok(());
        }
        std::thread::sleep(took.max(MIN_PAUSE));
    }
}

/// Applies the retention settings while captures keep coming in. See [`Store::prune`].
pub fn prune(store: &Mutex<Store>, now_ms: u64) -> Result<Pruned> {
    let mut pruned = Pruned::default();
    in_steps(store, |store| {
        let (queries, more) = store.prune_step(now_ms)?;
        pruned.queries += queries;
        Ok(more)
    })?;
    if pruned.queries > 0 {
        lock(store).truncate_wal()?;
    }
    Ok(pruned)
}

/// Deletes captures while new ones keep coming in. See [`Store::delete_captures`]. If a step
/// fails, what the steps before it deleted stays deleted.
pub fn delete_captures(store: &Mutex<Store>, scope: &DeleteScope) -> Result<Deleted> {
    let mut deletion = Deletion::new(&lock(store), scope)?;
    in_steps(store, |store| deletion.step(store))?;
    lock(store).truncate_wal()?;
    Ok(Deleted {
        queries: deletion.queries,
    })
}

/// How many queries a delete would remove, for the confirm step.
pub fn count_deletable(store: &Mutex<Store>, scope: &DeleteScope) -> Result<u64> {
    let mut count = Count::new(&lock(store), scope)?;
    in_steps(store, |store| count.step(store))?;
    Ok(count.queries)
}

/// Returns the space of deleted captures to the OS while captures keep coming in.
pub fn compact(store: &Mutex<Store>) -> Result<()> {
    in_steps(store, |store| store.return_pages(STEP_PAGES))?;
    lock(store).truncate_wal()
}

/// Prunes once a minute and compacts once a day, until `writer` hangs up or the store is gone.
pub(crate) fn run(store: &Weak<Mutex<Store>>, writer: &Receiver<()>) {
    while writer.recv_timeout(EVERY) == Err(RecvTimeoutError::Timeout) {
        let Some(store) = store.upgrade() else { return };
        match prune(&store, crate::now_ms()) {
            Ok(pruned) if pruned.queries > 0 => {
                if let Err(err) = compact(&store) {
                    warn!(%err, "could not clean up after pruning");
                }
            }
            Ok(_) => {}
            Err(err) => warn!(%err, "could not prune captures"),
        }
        if writer.try_recv() == Err(TryRecvError::Disconnected) {
            return;
        }
        let due = lock(&store).compaction_due(&jiff::ZonedDateTime::now());
        if let Err(err) = due.and_then(|due| if due { compact(&store) } else { Ok(()) }) {
            warn!(%err, "could not compact the store");
        }
    }
}
