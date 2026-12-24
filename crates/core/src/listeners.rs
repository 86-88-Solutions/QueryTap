use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, OnceLock};

use querytap_proxy::{
    Capture, ClientTls, ClientTlsMode, EventSink, Listener, ListenerConfig, MaskConfig, TlsConfig,
    TlsMode,
};
use querytap_store::ListenerDef;
use serde::Serialize;
use tokio::runtime::Runtime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    Stopped,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenerStatus {
    #[serde(flatten)]
    pub def: ListenerDef,
    pub state: State,
    pub error: Option<String>,
    pub connections: usize,
}

/// The threads that forward traffic. Listeners get their own, because API requests and lookups
/// wait for the store on theirs, and a compaction can hold the store for a while. Forwarding
/// never touches the store. Lives as long as the process.
fn traffic() -> Result<&'static Runtime, String> {
    static TRAFFIC: OnceLock<Runtime> = OnceLock::new();
    if let Some(rt) = TRAFFIC.get() {
        return Ok(rt);
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .thread_name("querytap-proxy")
        .enable_all()
        .build()
        .map_err(|e| format!("Could not start the listener threads: {e}"))?;
    if let Err(unused) = TRAFFIC.set(rt) {
        // Another listener started them first. A runtime can't be dropped in async code.
        unused.shutdown_background();
    }
    TRAFFIC
        .get()
        .ok_or_else(|| "The listener threads did not start.".into())
}

/// The listeners that are running now, and the last start error of those that failed.
#[derive(Default)]
pub struct Listeners {
    running: Mutex<HashMap<u64, Listener>>,
    errors: Mutex<HashMap<u64, String>>,
}

impl Listeners {
    pub async fn start(
        &self,
        def: &ListenerDef,
        masking: &MaskConfig,
        sink: EventSink,
        client_tls: Result<Option<ClientTls>, String>,
        waiting_after: Option<std::time::Duration>,
    ) -> Result<(), String> {
        self.stop(def.id).await;
        let result = async {
            let bind = bind_addr(def)?;
            let config = ListenerConfig {
                id: def.id,
                engine: def.engine,
                bind,
                upstream: upstream_addr(def),
                capture: Capture::for_listener(def.capture, masking, Some(def.id))?,
                tls: tls_config(def)?,
                client_tls: client_tls?,
                waiting_after,
            };
            traffic()?
                .spawn(Listener::start(config, sink))
                .await
                .map_err(|e| format!("The listener did not start: {e}"))?
                .map_err(|e| describe(&e, bind))
        }
        .await;
        match result {
            Ok(listener) => {
                lock(&self.running).insert(def.id, listener);
                Ok(())
            }
            Err(message) => {
                lock(&self.errors).insert(def.id, message.clone());
                Err(message)
            }
        }
    }

    /// Stops the listener and closes its client connections.
    pub async fn stop(&self, id: u64) {
        lock(&self.errors).remove(&id);
        let listener = lock(&self.running).remove(&id);
        if let Some(listener) = listener {
            listener.shutdown().await;
        }
    }

    pub fn is_running(&self, id: u64) -> bool {
        lock(&self.running).contains_key(&id)
    }

    pub fn status(&self, defs: Vec<ListenerDef>) -> Vec<ListenerStatus> {
        let running = lock(&self.running);
        let errors = lock(&self.errors);
        defs.into_iter()
            .map(|def| {
                let listener = running.get(&def.id);
                let error = errors.get(&def.id).cloned();
                let state = match (listener, &error) {
                    (Some(_), _) => State::Running,
                    (None, Some(_)) => State::Error,
                    (None, None) => State::Stopped,
                };
                let connections = listener.map_or(0, Listener::connections);
                ListenerStatus {
                    def,
                    state,
                    error,
                    connections,
                }
            })
            .collect()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn validate(def: &ListenerDef) -> Result<(), String> {
    if def.name.trim().is_empty() {
        return Err("Give the listener a name.".into());
    }
    bind_addr(def)?;
    tls_config(def)?;
    crate::client_cert::validate(def)?;
    if def.upstream_host.trim().is_empty() {
        return Err("Enter the upstream host.".into());
    }
    if def.bind_port == 0 || def.upstream_port == 0 {
        return Err("Ports must be between 1 and 65535.".into());
    }
    Ok(())
}

pub fn client_tls_mode(def: &ListenerDef) -> Result<ClientTlsMode, String> {
    match def.client_tls.as_str() {
        "off" => Ok(ClientTlsMode::Off),
        "allow" => Ok(ClientTlsMode::Allow),
        "require" => Ok(ClientTlsMode::Require),
        other => Err(format!("{other} is not a client TLS mode.")),
    }
}

pub(crate) fn tls_config(def: &ListenerDef) -> Result<TlsConfig, String> {
    let mode = match def.tls_mode.as_str() {
        "off" => TlsMode::Off,
        "no-verify" => TlsMode::NoVerify,
        "verify" => TlsMode::Verify,
        other => return Err(format!("{other} is not a TLS mode.")),
    };
    let path = |p: &str| (!p.trim().is_empty()).then(|| p.trim().into());
    let (cert, key) = (path(&def.tls_client_cert), path(&def.tls_client_key));
    if cert.is_some() != key.is_some() {
        return Err("Set both the client certificate and the client key.".into());
    }
    Ok(TlsConfig {
        mode,
        ca_file: path(&def.tls_ca_file),
        client_cert: cert,
        client_key: key,
    })
}

fn bind_addr(def: &ListenerDef) -> Result<SocketAddr, String> {
    let ip: IpAddr = def
        .bind_host
        .parse()
        .map_err(|_| format!("{} is not an IP address.", def.bind_host))?;
    Ok(SocketAddr::new(ip, def.bind_port))
}

fn upstream_addr(def: &ListenerDef) -> String {
    let host = def.upstream_host.trim();
    if host.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{host}]:{}", def.upstream_port)
    } else {
        format!("{host}:{}", def.upstream_port)
    }
}

fn describe(err: &io::Error, bind: SocketAddr) -> String {
    match err.kind() {
        io::ErrorKind::AddrInUse => {
            format!(
                "Port {} is already in use. Pick another local port.",
                bind.port()
            )
        }
        io::ErrorKind::AddrNotAvailable => {
            format!("{} is not an address on this computer.", bind.ip())
        }
        io::ErrorKind::PermissionDenied => {
            format!(
                "No permission to listen on port {}. Use a port above 1023.",
                bind.port()
            )
        }
        io::ErrorKind::InvalidInput => err.to_string(),
        _ => format!("Could not listen on {bind}: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(bind_port: u16) -> ListenerDef {
        ListenerDef {
            id: 1,
            name: "orders-db".into(),
            engine: querytap_proxy::Engine::Postgres,
            bind_host: "127.0.0.1".into(),
            bind_port,
            upstream_host: "localhost".into(),
            upstream_port: 5432,
            auto_start: false,
            tls_mode: "off".into(),
            tls_ca_file: String::new(),
            tls_client_cert: String::new(),
            tls_client_key: String::new(),
            capture: Default::default(),
            client_tls: "off".into(),
            client_tls_source: "local".into(),
            client_tls_cert: String::new(),
            client_tls_key: String::new(),
        }
    }

    #[test]
    fn validates_definitions() {
        assert!(validate(&def(6543)).is_ok());
        assert!(
            validate(&ListenerDef {
                name: " ".into(),
                ..def(6543)
            })
            .is_err()
        );
        assert!(
            validate(&ListenerDef {
                bind_host: "localhost".into(),
                ..def(6543)
            })
            .is_err()
        );
        assert!(
            validate(&ListenerDef {
                upstream_host: "".into(),
                ..def(6543)
            })
            .is_err()
        );
        assert!(validate(&def(0)).is_err());
        let tls = |mode: &str, cert: &str, key: &str| ListenerDef {
            tls_mode: mode.into(),
            tls_client_cert: cert.into(),
            tls_client_key: key.into(),
            ..def(6543)
        };
        assert!(validate(&tls("verify", "c.pem", "k.pem")).is_ok());
        assert!(validate(&tls("verify", "c.pem", "")).is_err());
        assert!(validate(&tls("strict", "", "")).is_err());
        for (mode, ok) in [("allow", true), ("require", true), ("strict", false)] {
            let def = ListenerDef {
                client_tls: mode.into(),
                ..def(6543)
            };
            assert_eq!(validate(&def).is_ok(), ok, "{mode}");
        }
    }

    #[test]
    fn brackets_ipv6_upstreams() {
        let v6 = ListenerDef {
            upstream_host: "::1".into(),
            ..def(1)
        };
        assert_eq!(upstream_addr(&v6), "[::1]:5432");
        assert_eq!(upstream_addr(&def(1)), "localhost:5432");
    }

    #[tokio::test]
    async fn starts_stops_and_reports_port_in_use() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let (sink, _rx) = querytap_proxy::channel(8);
        let listeners = Listeners::default();

        let err = listeners
            .start(
                &def(port),
                &Default::default(),
                sink.clone(),
                Ok(None),
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(
            err,
            format!("Port {port} is already in use. Pick another local port.")
        );
        assert_eq!(listeners.status(vec![def(port)])[0].state, State::Error);

        drop(taken);
        listeners
            .start(&def(port), &Default::default(), sink, Ok(None), None)
            .await
            .unwrap();
        let status = &listeners.status(vec![def(port)])[0];
        assert_eq!(
            (status.state, status.error.as_deref()),
            (State::Running, None)
        );

        listeners.stop(1).await;
        assert_eq!(listeners.status(vec![def(port)])[0].state, State::Stopped);
        assert!(
            port_frees_up(port).await,
            "port {port} still in use after stop"
        );
    }

    /// The test runtime has one thread, and the blocking read below holds it, like an API
    /// request that waits for the store.
    #[tokio::test]
    async fn forwards_while_the_callers_runtime_is_blocked() {
        use std::io::{Read, Write};
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        let (sink, _rx) = querytap_proxy::channel(8);
        let listeners = Listeners::default();
        listeners
            .start(&def(port), &Default::default(), sink, Ok(None), None)
            .await
            .unwrap();

        let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        client
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        // SSLRequest. A listener without client TLS answers N.
        client.write_all(&[0, 0, 0, 8, 4, 210, 22, 47]).unwrap();
        let mut answer = [0];
        client.read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"N");
        listeners.stop(1).await;
    }

    /// Whether the port can be bound again within two seconds. Other tests open sockets in
    /// parallel, and on macOS one of them can briefly hold this port as its own ephemeral
    /// port right after the listener lets go of it, so one bind attempt is not enough.
    async fn port_frees_up(port: u16) -> bool {
        for _ in 0..40 {
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        false
    }
}
