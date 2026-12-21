//! `querytapd`: the QueryTap engine without a window. It runs listeners, stores what they
//! capture and serves it over an HTTP API under `/v1`.

mod api;
mod askai;
pub mod auth;
pub mod certs;
pub mod config;
mod events;
mod mcp;
mod metrics;
pub mod sso;
pub mod store_key;
mod tls;
mod write;

use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use querytap_core::Core;
use querytap_core::secrets::Files;
use tokio::net::TcpListener;
use tracing::{info, warn};

pub use config::Config;

/// A running server. Dropping it does not stop it: call [`Server::shutdown`].
pub struct Server {
    pub addr: SocketAddr,
    /// Whether the API serves HTTPS.
    pub tls: bool,
    state: Arc<App>,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
    housekeeping: tokio::task::JoinHandle<()>,
}

/// How often the server applies retention and drops ended sessions.
const HOUSEKEEPING: std::time::Duration = std::time::Duration::from_secs(60 * 60);

pub(crate) struct App {
    pub core: Core,
    pub data_dir: PathBuf,
    /// Names of the listeners that come from the config file.
    pub from_config: HashSet<String>,
    /// The masking rules come from the config file.
    pub masking_from_config: bool,
    pub hub: Arc<events::Hub>,
    pub sso: Option<sso::Sso>,
    pub ask_ai: Option<askai::TeamKey>,
    pub mcp: bool,
    /// `/metrics` without a token.
    pub metrics_public: bool,
    /// `[api.tokens]`: expiry and rotation.
    pub tokens: config::TokenPolicy,
    /// Turn away requests without a client certificate above TLS. See
    /// [`tls::cert_checked_per_route`].
    pub cert_per_route: bool,
}

impl Server {
    /// Opens the data directory, starts the listeners and serves the API.
    pub async fn start(config: Config) -> Result<Self, String> {
        if !config.api.bind.ip().is_loopback() && config.api.tls.is_none() {
            return Err(format!(
                "The API needs TLS to listen on {}. Add [api.tls] to the config file, or \
                 set QUERYTAP_API_TLS=self-signed.",
                config.api.bind
            ));
        }
        let sso = config.sso.as_ref().map(sso::Sso::new).transpose()?;
        let sso_on = sso.is_some();
        let ask_ai = config
            .ask_ai
            .as_ref()
            .map(askai::TeamKey::new)
            .transpose()?;
        let dir = &config.data_dir;
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        let key = store_key::prepare(&config)?;
        let hub = Arc::new(events::Hub::new());
        let mut core = Core::new(
            dir,
            &key,
            Arc::new(Files::new(dir.join("secrets"))),
            hub.clone(),
            tokio::runtime::Handle::current(),
        )
        .map_err(|e| match e.downcast::<querytap_store::Error>() {
            Ok(e) => store_key::open_error(*e),
            Err(e) => format!("Could not open the store in {}: {e}", dir.display()),
        })?;
        core.ca = Arc::new(certs::ca(dir));
        if let Some(masking) = &config.masking {
            masking.validate().map_err(|e| format!("[masking]: {e}"))?;
            core.store()
                .set_masking(masking)
                .map_err(|e| e.to_string())?;
        }
        let from_config = sync_listeners(&core, &config)?;
        if let Some(path) = auth::bootstrap(
            &core.store(),
            &config.api.tokens,
            dir,
            querytap_core::now_ms(),
        )? {
            info!("Wrote the first admin token to {path}. Keep it safe, then delete the file.");
        }
        let acceptor = match &config.api.tls {
            Some(tls) => Some(tls::acceptor(tls, &core, config.api.bind, sso_on)?),
            None => None,
        };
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
            masking_from_config: config.masking.is_some(),
            hub,
            sso,
            ask_ai,
            mcp: config.api.mcp,
            metrics_public: config.metrics.public,
            tokens: config.api.tokens.clone(),
            cert_per_route: tls::cert_checked_per_route(config.api.tls.as_ref(), sso_on),
        });
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let service = api::router(state.clone()).into_make_service_with_connect_info::<tls::Peer>();
        let stopped = async {
            let _ = stopped.await;
        };
        let tls = acceptor.is_some();
        let task = match acceptor {
            Some(acceptor) => {
                let listener = tls::Listener::new(socket, acceptor).map_err(|e| e.to_string())?;
                tokio::spawn(async move {
                    axum::serve(listener, service)
                        .with_graceful_shutdown(stopped)
                        .await
                })
            }
            None => tokio::spawn(async move {
                axum::serve(socket, service)
                    .with_graceful_shutdown(stopped)
                    .await
            }),
        };
        let housekeeping = tokio::spawn(housekeeping(state.clone()));
        let scheme = if tls { "https" } else { "http" };
        info!("API listening on {scheme}://{addr}");
        Ok(Self {
            addr,
            tls,
            state,
            stop,
            task,
            housekeeping,
        })
    }

    /// Where the store, the CA, the secrets and the first admin token live.
    pub fn data_dir(&self) -> &std::path::Path {
        &self.state.data_dir
    }

    /// Stops the API and every listener.
    pub async fn shutdown(self) {
        self.housekeeping.abort();
        let _ = self.stop.send(());
        let _ = self.task.await;
        self.state.core.stop_all().await;
    }
}

/// Applies the retention settings on a timer, since a server rarely restarts.
async fn housekeeping(app: Arc<App>) {
    let mut tick = tokio::time::interval(HOUSEKEEPING);
    loop {
        tick.tick().await;
        let now = querytap_core::now_ms();
        let store = app.core.store();
        match store.prune(now) {
            Ok(pruned) => tracing::debug!(?pruned, "applied retention"),
            Err(e) => warn!("Could not apply retention: {e}"),
        }
        let _ = store.prune_sessions(now);
        let expiring = auth::expiring(&store, now);
        if !expiring.is_empty() {
            app.hub.tokens_expiring(&expiring);
        }
    }
}

impl App {
    /// Records an action in the audit log. A failure to write it is logged, not returned.
    pub fn audit(&self, actor: &str, action: &str, detail: &str, peer: Option<&tls::Peer>) {
        let address = peer.map(tls::Peer::label);
        let written = self.core.store().audit(
            querytap_core::now_ms(),
            actor,
            action,
            detail,
            address.as_deref(),
        );
        if let Err(e) = written {
            warn!("Could not write the audit log: {e}");
        }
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

/// Copies the store to `to` while a server may still be using it. The copy stays encrypted with
/// the same key.
pub fn backup(config: &Config, to: &std::path::Path) -> Result<(), String> {
    store_key::open(config)?
        .backup(to)
        .map_err(|e| e.to_string())
}

/// Writes a file only its owner can read, replacing any old one.
#[cfg(unix)]
pub(crate) fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(data)
}

#[cfg(not(unix))]
pub(crate) fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, data)
}
