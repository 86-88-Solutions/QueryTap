//! `querytapd`: the QueryTap engine without a window. It runs listeners, stores what they
//! capture and serves it over an HTTP API under `/v1`.

mod api;
pub mod config;

use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use querytap_core::secrets::Files;
use querytap_core::{Core, Notify};
use querytap_store::QueryRecord;
use tokio::net::TcpListener;
use tracing::{info, warn};

pub use config::Config;

/// A running server. Dropping it does not stop it: call [`Server::shutdown`].
pub struct Server {
    pub addr: SocketAddr,
    state: Arc<App>,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}

pub(crate) struct App {
    pub core: Core,
    pub data_dir: PathBuf,
    /// Names of the listeners that come from the config file.
    pub from_config: HashSet<String>,
}

/// Nothing to tell yet: remote clients read through the API.
struct Quiet;

impl Notify for Quiet {
    fn queries(&self, _: Vec<QueryRecord>) {}
    fn listeners_changed(&self) {}
}

impl Server {
    /// Opens the data directory, starts the listeners and serves the API.
    pub async fn start(config: Config) -> Result<Self, String> {
        if !config.api.bind.ip().is_loopback() {
            return Err(format!(
                "The API can only listen on a loopback address for now, not {}.",
                config.api.bind
            ));
        }
        let dir = &config.data_dir;
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        let core = Core::new(
            dir,
            Arc::new(Files::new(dir.join("secrets"))),
            Arc::new(Quiet),
            tokio::runtime::Handle::current(),
        )
        .map_err(|e| format!("Could not open the store in {}: {e}", dir.display()))?;
        let from_config = sync_listeners(&core, &config)?;
        core.start_all(true).await;
        for status in core.statuses() {
            if let Some(error) = status.error {
                warn!(listener = status.def.name, "{error}");
            }
        }
        let socket = TcpListener::bind(config.api.bind)
            .await
            .map_err(|e| format!("Could not listen on {}: {e}", config.api.bind))?;
        let addr = socket.local_addr().map_err(|e| e.to_string())?;
        let state = Arc::new(App {
            core,
            data_dir: dir.clone(),
            from_config,
        });
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let router = api::router(state.clone());
        let task = tokio::spawn(async move {
            axum::serve(socket, router)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
        });
        info!("API listening on http://{addr}");
        Ok(Self {
            addr,
            state,
            stop,
            task,
        })
    }

    /// Stops the API and every listener.
    pub async fn shutdown(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
        self.state.core.stop_all().await;
    }
}

/// Saves the config file's listeners, matched by name, and returns their names.
fn sync_listeners(core: &Core, config: &Config) -> Result<HashSet<String>, String> {
    let saved = core.defs();
    let mut names = HashSet::new();
    for listener in &config.listeners {
        if !names.insert(listener.name.clone()) {
            return Err(format!("Two listeners are named {}.", listener.name));
        }
        let id = saved
            .iter()
            .find(|d| d.name == listener.name)
            .map_or(0, |d| d.id);
        let def = listener.def(id)?;
        querytap_core::listeners::validate(&def).map_err(|e| format!("{}: {e}", def.name))?;
        core.store()
            .save_listener(&def)
            .map_err(|e| e.to_string())?;
    }
    Ok(names)
}

/// Copies the store in `data_dir` to `to` while a server may still be using it.
pub fn backup(data_dir: &std::path::Path, to: &std::path::Path) -> Result<(), String> {
    let store =
        querytap_store::Store::open(&data_dir.join("captures.db")).map_err(|e| e.to_string())?;
    store.backup(to).map_err(|e| e.to_string())
}
