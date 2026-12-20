use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use querytap_proxy::Event;
use tokio::sync::mpsc::Receiver;
use tracing::warn;

use crate::{QueryRecord, Store};

const MAX_BATCH: usize = 1000;
const PRUNE_EVERY: Duration = Duration::from_secs(60);

/// Writes proxy events to the store on its own thread, in batches, and prunes once a minute.
/// `on_insert` receives each batch of stored queries. The thread ends when the channel closes.
pub fn spawn_writer(
    store: Arc<Mutex<Store>>,
    events: Receiver<Event>,
    on_insert: impl Fn(Vec<QueryRecord>) + Send + 'static,
) -> JoinHandle<()> {
    spawn_writer_with(store, events, on_insert, |_| {})
}

/// Like [`spawn_writer`], and `on_wait` receives the queries that were still running after the
/// listener's waiting threshold. Neither callback runs with the store locked.
pub fn spawn_writer_with(
    store: Arc<Mutex<Store>>,
    mut events: Receiver<Event>,
    on_insert: impl Fn(Vec<QueryRecord>) + Send + 'static,
    on_wait: impl Fn(Vec<crate::Wait>) + Send + 'static,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut last_prune = Instant::now();
        let mut batch = Vec::with_capacity(MAX_BATCH);
        while let Some(first) = events.blocking_recv() {
            batch.push(first);
            while batch.len() < MAX_BATCH {
                match events.try_recv() {
                    Ok(event) => batch.push(event),
                    Err(_) => break,
                }
            }
            let (stored, waits) = {
                let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
                (store.insert(&batch), store.take_waits())
            };
            match stored {
                Ok(records) if !records.is_empty() => on_insert(records),
                Ok(_) => {}
                Err(err) => warn!(%err, dropped = batch.len(), "could not store captures"),
            }
            if !waits.is_empty() {
                on_wait(waits);
            }
            batch.clear();
            if last_prune.elapsed() >= PRUNE_EVERY {
                last_prune = Instant::now();
                let store = store.lock().unwrap_or_else(|e| e.into_inner());
                match store.prune(crate::now_ms()) {
                    Ok(pruned) if pruned.queries > 0 => {
                        if let Err(err) = store.secure_cleanup() {
                            warn!(%err, "could not clean up after pruning");
                        }
                    }
                    Ok(_) => {}
                    Err(err) => warn!(%err, "could not prune captures"),
                }
                if let Err(err) = store.compact_if_due(&jiff::Zoned::now()) {
                    warn!(%err, "could not compact the store");
                }
            }
        }
    })
}
