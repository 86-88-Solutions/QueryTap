use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use querytap_proxy::EventSink;
use querytap_store::{Key, ListenerDef, QueryRecord, Store};
use tokio::runtime::Handle;

use crate::ca::CaStore;
use crate::listeners::{ListenerStatus, Listeners};
use crate::secrets::Secrets;

pub const EVENT_CAPACITY: usize = 10_000;

/// Tells whoever shows the data that something changed: the window in the app.
pub trait Notify: Send + Sync + 'static {
    /// Queries that were just stored, with their issues.
    fn queries(&self, records: Vec<QueryRecord>);
    fn listeners_changed(&self);
    /// A replay started, made progress or finished.
    fn replay(&self, _status: &crate::replay::ReplayStatus) {}
}

/// Everything QueryTap runs: the store, the listeners, the local CA and the background lookups.
pub struct Core {
    pub store: Arc<Mutex<Store>>,
    pub sink: EventSink,
    pub listeners: Listeners,
    pub ca: Arc<CaStore>,
    pub secrets: Arc<dyn Secrets>,
    /// The replay that runs or ran last. One at a time.
    pub replays: crate::replay::Replays,
    pub(crate) notify: Arc<dyn Notify>,
    rt: Handle,
}

/// The capture store file in a data folder.
pub fn store_path(dir: &Path) -> std::path::PathBuf {
    dir.join("captures.db")
}

impl Core {
    /// Opens the encrypted store in `dir` with `key` and starts the writer. Lookups run on `rt`.
    /// A plain store from before encryption needs [`querytap_store::prepare`] first.
    pub fn new(
        dir: &Path,
        key: &Key,
        secrets: Arc<dyn Secrets>,
        notify: Arc<dyn Notify>,
        rt: Handle,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let store = Store::open(&store_path(dir), key)?;
        store.prune(now_ms())?;
        let store = Arc::new(Mutex::new(store));
        let (sink, events) = querytap_proxy::channel(EVENT_CAPACITY);
        let auto = store.clone();
        let waiting = store.clone();
        let (auto_secrets, waiting_secrets) = (secrets.clone(), secrets.clone());
        let auto_rt = rt.clone();
        let on_queries = notify.clone();
        querytap_store::spawn_writer_with(
            store.clone(),
            events,
            move |mut records| {
                crate::locks::file(&auto, &mut records);
                crate::autoexplain::schedule(&auto_rt, &auto, &auto_secrets, &records);
                on_queries.queries(records);
            },
            {
                let rt = rt.clone();
                move |waits| crate::locks::schedule(&rt, &waiting, &waiting_secrets, waits)
            },
        );
        Ok(Self {
            store,
            sink,
            listeners: Listeners::default(),
            ca: Arc::new(CaStore::new(dir, secrets.clone())),
            secrets,
            replays: crate::replay::Replays::default(),
            notify,
            rt,
        })
    }

    /// The runtime background work is spawned on.
    pub fn runtime(&self) -> &Handle {
        &self.rt
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Deletes captures and cleans up after them. A finished replay's report goes too, since
    /// it holds captured statements.
    pub async fn delete_captures(
        &self,
        scope: &querytap_store::DeleteScope,
    ) -> Result<querytap_store::Deleted, String> {
        let scope = scope.clone();
        let deleted = self
            .with_store(move |store| querytap_store::delete_captures(store, &scope))
            .await?;
        self.compact().await?;
        self.forget_finished_replay();
        Ok(deleted)
    }

    /// How many queries a delete would remove, for its confirm step.
    pub async fn count_deletable(&self, scope: querytap_store::DeleteScope) -> Result<u64, String> {
        self.with_store(move |store| querytap_store::count_deletable(store, &scope))
            .await
    }

    /// Applies the retention settings now, while captures keep coming in.
    pub async fn prune(&self) -> Result<querytap_store::Pruned, String> {
        self.with_store(|store| querytap_store::prune(store, now_ms()))
            .await
    }

    /// Returns the space of deleted captures to the OS, while captures keep coming in.
    pub async fn compact(&self) -> Result<(), String> {
        self.with_store(querytap_store::compact).await
    }

    /// Runs `work` where it can take a while without holding up API requests.
    async fn with_store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Mutex<Store>) -> querytap_store::Result<T> + Send + 'static,
    ) -> Result<T, String> {
        let store = self.store.clone();
        self.rt
            .spawn_blocking(move || work(&store))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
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

    pub fn listeners_changed(&self) {
        self.notify.listeners_changed();
    }

    /// The saved EXPLAIN login password of a listener.
    pub fn explain_password(&self, listener: u64) -> Result<Option<String>, String> {
        crate::autoexplain::password(self.secrets.as_ref(), listener)
    }

    pub fn set_explain_password(&self, listener: u64, password: &str) -> Result<(), String> {
        crate::autoexplain::set_password(self.secrets.as_ref(), listener, password)
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
