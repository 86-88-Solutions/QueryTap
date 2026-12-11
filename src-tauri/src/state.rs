use std::sync::{Arc, Mutex, MutexGuard};

use querytap_proxy::EventSink;
use querytap_store::{ListenerDef, Store};
use tauri::{AppHandle, Emitter, Manager};

use crate::ca::{CaStore, Keychain};
use crate::listeners::{ListenerStatus, Listeners};

pub const EVENT_CAPACITY: usize = 10_000;
pub const QUERIES_EVENT: &str = "queries";
pub const LISTENERS_EVENT: &str = "listeners-changed";

pub struct AppState {
    pub store: Arc<Mutex<Store>>,
    pub sink: EventSink,
    pub listeners: Listeners,
    pub ca: Arc<CaStore>,
}

impl AppState {
    pub fn new(app: &AppHandle) -> Result<Self, Box<dyn std::error::Error>> {
        let app_dir = app.path().app_data_dir()?;
        let path = app_dir.join("captures.db");
        let store = Store::open(&path)?;
        store.prune(now_ms())?;
        let store = Arc::new(Mutex::new(store));
        let (sink, events) = querytap_proxy::channel(EVENT_CAPACITY);
        let app = app.clone();
        let auto = store.clone();
        let waiting = store.clone();
        querytap_store::spawn_writer_with(
            store.clone(),
            events,
            move |mut records| {
                crate::locks::file(&auto, &mut records);
                crate::autoexplain::schedule(&auto, &records);
                let _ = app.emit(QUERIES_EVENT, records);
            },
            move |waits| crate::locks::schedule(&waiting, waits),
        );
        Ok(Self {
            store,
            sink,
            listeners: Listeners::default(),
            ca: Arc::new(CaStore::new(&app_dir, Box::new(Keychain))),
        })
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn defs(&self) -> Vec<ListenerDef> {
        self.store().listeners().unwrap_or_default()
    }

    pub fn statuses(&self) -> Vec<ListenerStatus> {
        self.listeners.status(self.defs())
    }

    pub async fn start(&self, def: &ListenerDef) -> Result<(), String> {
        let masking = self.store().masking().map_err(|e| e.to_string())?;
        let client_tls = crate::client_cert::client_tls(&self.ca, def);
        // A query that runs past the slow threshold is looked up for locks while it still runs.
        let rules = self.store().rules().map_err(|e| e.to_string())?;
        let waiting_after = rules
            .slow_query
            .then(|| std::time::Duration::from_millis(rules.slow_query_ms));
        self.listeners
            .start(def, &masking, self.sink.clone(), client_tls, waiting_after)
            .await
    }

    pub async fn start_all(&self, auto_start_only: bool) {
        for def in self.defs() {
            if !auto_start_only || def.auto_start {
                let _ = self.start(&def).await;
            }
        }
    }

    pub async fn stop_all(&self) {
        for def in self.defs() {
            self.listeners.stop(def.id).await;
        }
    }
}

/// Tells the window and the tray that listeners changed.
pub fn listeners_changed(app: &AppHandle) {
    crate::tray::refresh(app);
    let _ = app.emit(LISTENERS_EVENT, ());
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
