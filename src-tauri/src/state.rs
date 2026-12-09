use std::sync::{Arc, Mutex, MutexGuard};

use querytap_proxy::EventSink;
use querytap_store::Store;
use tauri::{AppHandle, Emitter, Manager};

pub const EVENT_CAPACITY: usize = 10_000;
pub const QUERIES_EVENT: &str = "queries";

pub struct AppState {
    pub store: Arc<Mutex<Store>>,
    #[expect(dead_code, reason = "listeners send captures through it")]
    pub sink: EventSink,
}

impl AppState {
    pub fn new(app: &AppHandle) -> Result<Self, Box<dyn std::error::Error>> {
        let path = app.path().app_data_dir()?.join("captures.db");
        let store = Store::open(&path)?;
        store.prune(now_ms())?;
        let store = Arc::new(Mutex::new(store));
        let (sink, events) = querytap_proxy::channel(EVENT_CAPACITY);
        let app = app.clone();
        querytap_store::spawn_writer(store.clone(), events, move |records| {
            let _ = app.emit(QUERIES_EVENT, records);
        });
        Ok(Self { store, sink })
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
