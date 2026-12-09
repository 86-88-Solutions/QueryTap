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
    mut events: Receiver<Event>,
    on_insert: impl Fn(Vec<QueryRecord>) + Send + 'static,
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
            let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
            match store.insert(&batch) {
                Ok(records) if !records.is_empty() => on_insert(records),
                Ok(_) => {}
                Err(err) => warn!(%err, dropped = batch.len(), "could not store captures"),
            }
            batch.clear();
            if last_prune.elapsed() >= PRUNE_EVERY {
                last_prune = Instant::now();
                if let Err(err) = store.prune(crate::now_ms()) {
                    warn!(%err, "could not prune captures");
                }
            }
        }
    })
}
