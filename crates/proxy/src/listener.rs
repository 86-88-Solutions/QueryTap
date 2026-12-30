use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::capture::Capture;
use crate::event::{ConnectionInfo, Event, EventSink, now_ms};
use crate::pg::Session;
use crate::pg::startup::{self, Startup};
use crate::tls::{ClientTls, ClientTlsMode, TlsConfig, Upstream};

const BUFFER: usize = 64 << 10;

pub(crate) static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

/// The wire protocol a listener speaks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Postgres,
    /// MySQL and MariaDB.
    #[serde(rename = "mysql")]
    MySql,
    #[serde(rename = "sqlserver")]
    SqlServer,
}

impl Engine {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::MySql => "mysql",
            Self::SqlServer => "sqlserver",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Self::Postgres, Self::MySql, Self::SqlServer]
            .into_iter()
            .find(|engine| engine.as_str() == name)
    }
}

#[derive(Debug, Clone)]
pub struct ListenerConfig {
    pub id: u64,
    pub engine: Engine,
    pub bind: SocketAddr,
    /// `host:port` of the real database.
    pub upstream: String,
    pub capture: Arc<Capture>,
    pub tls: TlsConfig,
    pub client_tls: Option<ClientTls>,
    /// Reports a query that is still running after this long, once. `None` reports nothing.
    pub waiting_after: Option<Duration>,
}

/// A running listener. Dropping it stops the listener and closes its connections.
#[derive(Debug)]
pub struct Listener {
    local_addr: SocketAddr,
    connections: Arc<AtomicUsize>,
    token: CancellationToken,
    task: Option<JoinHandle<()>>,
}

impl Listener {
    pub async fn start(config: ListenerConfig, sink: EventSink) -> io::Result<Self> {
        let host = config.upstream.rsplit_once(':').map_or("", |(h, _)| h);
        let tls = Upstream::new(host.trim_matches(['[', ']']), &config.tls)?;
        let socket = TcpListener::bind(config.bind).await?;
        let local_addr = socket.local_addr()?;
        let token = CancellationToken::new();
        let connections = Arc::new(AtomicUsize::new(0));
        let shared = Arc::new(Shared {
            config,
            tls,
            sink,
            connections: connections.clone(),
        });
        let task = tokio::spawn(accept_loop(socket, shared, token.clone()));
        Ok(Self {
            local_addr,
            connections,
            token,
            task: Some(task),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.token.cancel();
    }

    /// Stops the listener and waits until its port is free again.
    pub async fn shutdown(mut self) {
        self.stop();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug)]
pub(crate) struct Shared {
    pub config: ListenerConfig,
    pub tls: Option<Upstream>,
    pub sink: EventSink,
    pub connections: Arc<AtomicUsize>,
}

async fn accept_loop(socket: TcpListener, shared: Arc<Shared>, token: CancellationToken) {
    loop {
        let (client, peer) = tokio::select! {
            accepted = socket.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(err) => {
                    warn!(%err, "accept failed");
                    continue;
                }
            },
            () = token.cancelled() => return,
        };
        let shared = shared.clone();
        let token = token.child_token();
        tokio::spawn(async move {
            shared.connections.fetch_add(1, Ordering::Relaxed);
            tokio::select! {
                result = handle(client, peer, &shared) => {
                    if let Err(err) = result {
                        debug!(%err, %peer, "connection ended with an error");
                    }
                }
                () = token.cancelled() => {}
            }
            shared.connections.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

async fn handle(client: TcpStream, peer: SocketAddr, shared: &Shared) -> io::Result<()> {
    client.set_nodelay(true)?;
    match shared.config.engine {
        Engine::Postgres => {}
        Engine::MySql => return crate::mysql::conn::handle(client, peer, shared).await,
        Engine::SqlServer => return crate::mssql::conn::handle(client, peer, shared).await,
    }
    let tls = shared
        .config
        .client_tls
        .as_ref()
        .filter(|t| t.mode != ClientTlsMode::Off);
    let mut secure = false;
    let mut client: Box<dyn Io> = match tls {
        Some(tls) if is_client_hello(&client).await? => {
            secure = true;
            Box::new(accept(&tls.acceptor, client).await?)
        }
        _ => Box::new(client),
    };
    let (packet, params) = loop {
        let packet = read_startup_packet(&mut client).await?;
        match startup::parse(&packet[4..]) {
            Ok(Startup::SslRequest) => match tls {
                Some(tls) if !secure => {
                    client.write_all(b"S").await?;
                    client = Box::new(accept(&tls.acceptor, client).await?);
                    secure = true;
                }
                _ => client.write_all(b"N").await?,
            },
            Ok(Startup::GssRequest) => client.write_all(b"N").await?,
            Ok(Startup::Cancel) => {
                let mut server = connect_upstream(shared).await?;
                server.write_all(&packet).await?;
                return server.shutdown().await;
            }
            Ok(Startup::Startup(params)) => {
                if tls.is_some_and(|t| t.mode == ClientTlsMode::Require) && !secure {
                    let message =
                        "QueryTap requires TLS on this listener. Connect with sslmode=require";
                    client
                        .write_all(&startup::error_response("28000", message))
                        .await?;
                    return Err(io::Error::other("client did not use TLS"));
                }
                break (packet, params);
            }
            Err(err) => return Err(io::Error::new(io::ErrorKind::InvalidData, err)),
        }
    };

    let mut server = match connect_upstream(shared).await {
        Ok(server) => server,
        Err(err) => {
            let message = format!("QueryTap could not reach {}: {err}", shared.config.upstream);
            warn!(%peer, "{message}");
            client
                .write_all(&startup::error_response("08001", &message))
                .await?;
            return Err(err);
        }
    };
    server.write_all(&packet).await?;

    let listener = shared.config.id;
    let connection = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
    let param = |key: &str| {
        params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    shared.sink.send(Event::ConnectionOpened(ConnectionInfo {
        listener,
        connection,
        at_ms: now_ms(),
        client: peer.to_string(),
        user: param("user"),
        database: param("database"),
        application_name: param("application_name"),
    }));

    let session = Mutex::new(Session::new(
        listener,
        connection,
        shared.config.capture.clone(),
    ));
    let decode = |from_client: bool, data: &[u8]| {
        let mut emit = |event| shared.sink.send(event);
        let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
        if from_client {
            session.frontend(data, &mut emit);
        } else {
            session.backend(data, &mut emit);
        }
    };

    let (client_read, mut client_write) = tokio::io::split(client);
    let (mut server_read, server_write) = tokio::io::split(server);
    let first = if shared.tls.is_some() {
        hide_channel_binding(&mut server_read, &mut client_write, |data| {
            decode(false, data)
        })
        .await
    } else {
        Ok(())
    };
    let in_flight = || {
        session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight()
    };
    let result = match first {
        Ok(()) => {
            let up = relay(client_read, server_write, |data| decode(true, data));
            let down = relay(server_read, client_write, |data| decode(false, data));
            tokio::select! {
                r = both(up, down) => r,
                () = report_waiting(in_flight, shared, listener, connection) => unreachable!(),
            }
        }
        Err(err) => Err(err),
    };

    shared.sink.send(Event::ConnectionClosed {
        listener,
        connection,
        at_ms: now_ms(),
    });
    result
}

pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

const SSL_REQUEST: [u8; 8] = [0, 0, 0, 8, 4, 210, 22, 47];
const PLUS: &[u8] = b"SCRAM-SHA-256-PLUS\0";

/// Connects to the database and, unless TLS is off, upgrades the connection to TLS.
async fn connect_upstream(shared: &Shared) -> io::Result<Box<dyn Io>> {
    let tcp = TcpStream::connect(&shared.config.upstream).await?;
    tcp.set_nodelay(true)?;
    let Some(tls) = &shared.tls else {
        return Ok(Box::new(tcp));
    };
    let mut tcp = tcp;
    tcp.write_all(&SSL_REQUEST).await?;
    match tcp.read_u8().await? {
        b'S' => {}
        b'N' => {
            return Err(io::Error::other(
                "the server does not accept TLS. Turn TLS off for this listener or enable ssl on the server",
            ));
        }
        _ => {
            return Err(io::Error::other(
                "the server answered the TLS request with an error",
            ));
        }
    }
    let stream = tls
        .connector
        .connect(tls.server_name.clone(), tcp)
        .await
        .map_err(|err| io::Error::other(format!("TLS handshake failed: {}", describe_tls(&err))))?;
    Ok(Box::new(stream))
}

pub(crate) fn describe_tls(err: &io::Error) -> String {
    let Some(rustls::Error::InvalidCertificate(cert)) = err
        .get_ref()
        .and_then(|e| e.downcast_ref::<rustls::Error>())
    else {
        return err.to_string();
    };
    use rustls::CertificateError as C;
    match cert {
        C::UnknownIssuer => "the server certificate is not signed by a trusted CA. Add its CA bundle to the listener".into(),
        C::NotValidForName | C::NotValidForNameContext { .. } => {
            "the server certificate does not match the upstream host name".into()
        }
        C::Expired | C::ExpiredContext { .. } => "the server certificate has expired".into(),
        other => format!("the server certificate was rejected ({other:?})"),
    }
}

/// Reads the server's first reply and, when it offers `SCRAM-SHA-256-PLUS`, removes that
/// mechanism. Channel binding cannot hold across two separate TLS connections.
async fn hide_channel_binding(
    server: &mut (impl AsyncRead + Unpin),
    client: &mut (impl AsyncWrite + Unpin),
    mut inspect: impl FnMut(&[u8]),
) -> io::Result<()> {
    let tag = server.read_u8().await?;
    let len = server.read_u32().await? as usize;
    if tag != b'R' || !(8..=1024).contains(&len) {
        let mut msg = vec![tag];
        msg.extend_from_slice(&(len as u32).to_be_bytes());
        inspect(&msg);
        return client.write_all(&msg).await;
    }
    let mut body = vec![0; len - 4];
    server.read_exact(&mut body).await?;
    if body[..4] == [0, 0, 0, 10]
        && let Some(at) = body.windows(PLUS.len()).position(|w| w == PLUS)
    {
        body.drain(at..at + PLUS.len());
    }
    let mut msg = vec![tag];
    msg.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
    msg.extend(body);
    inspect(&msg);
    client.write_all(&msg).await
}

/// A TLS record starts with 0x16. A Postgres startup packet starts with a length, whose first
/// byte is 0, and a SQL Server prelogin packet with 0x12.
pub(crate) async fn is_client_hello(client: &TcpStream) -> io::Result<bool> {
    let mut first = [0u8];
    if client.peek(&mut first).await? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(first[0] == 0x16)
}

pub(crate) async fn accept<S: Io>(
    tls: &TlsAcceptor,
    stream: S,
) -> io::Result<tokio_rustls::server::TlsStream<S>> {
    tls.accept(stream)
        .await
        .map_err(|err| io::Error::other(format!("client TLS handshake failed: {err}")))
}

async fn read_startup_packet(client: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let len = client.read_u32().await? as usize;
    if !(8..=startup::MAX_LEN).contains(&len) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid startup packet length",
        ));
    }
    let mut packet = vec![0; len];
    packet[..4].copy_from_slice(&(len as u32).to_be_bytes());
    client.read_exact(&mut packet[4..]).await?;
    Ok(packet)
}

/// Reports a statement that is still unanswered after the listener's waiting threshold, once
/// per statement. Never finishes; the caller drops it with the connection.
pub(crate) async fn report_waiting(
    in_flight: impl Fn() -> Option<(SystemTime, Duration)>,
    shared: &Shared,
    listener: u64,
    connection: u64,
) {
    let Some(after) = shared.config.waiting_after else {
        return std::future::pending().await;
    };
    let mut reported = None;
    loop {
        tokio::time::sleep((after / 4).clamp(Duration::from_millis(50), Duration::from_secs(1)))
            .await;
        let running = in_flight();
        if let Some((started, elapsed)) = running
            && elapsed >= after
            && reported != Some(started)
        {
            reported = Some(started);
            shared.sink.send(Event::QueryWaiting {
                listener,
                connection,
                started_at_ms: crate::event::to_ms(started),
                waited_ms: elapsed.as_millis() as u64,
            });
        }
    }
}

/// Copies bytes one way. Each chunk is shown to `inspect` and then forwarded unchanged.
pub(crate) async fn relay(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    mut inspect: impl FnMut(&[u8]),
) -> io::Result<()> {
    let mut buf = vec![0; BUFFER];
    loop {
        let n = from.read(&mut buf).await?;
        if n == 0 {
            return to.shutdown().await;
        }
        inspect(&buf[..n]);
        to.write_all(&buf[..n]).await?;
        // TLS keeps bytes the connection could not take yet.
        to.flush().await?;
    }
}

/// Waits for both directions to finish, or returns early when either one fails.
pub(crate) async fn both(
    up: impl Future<Output = io::Result<()>>,
    down: impl Future<Output = io::Result<()>>,
) -> io::Result<()> {
    tokio::pin!(up, down);
    tokio::select! {
        r = &mut up => { r?; down.await }
        r = &mut down => { r?; up.await }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sasl(mechanisms: &[&str]) -> Vec<u8> {
        let mut body = 10u32.to_be_bytes().to_vec();
        for m in mechanisms {
            body.extend_from_slice(m.as_bytes());
            body.push(0);
        }
        body.push(0);
        let mut msg = vec![b'R'];
        msg.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
        msg.extend(body);
        msg
    }

    async fn filter(input: Vec<u8>) -> Vec<u8> {
        let mut out = Vec::new();
        hide_channel_binding(&mut input.as_slice(), &mut out, |_| {})
            .await
            .unwrap();
        out
    }

    #[tokio::test]
    async fn removes_the_channel_binding_mechanism() {
        let both = sasl(&["SCRAM-SHA-256-PLUS", "SCRAM-SHA-256"]);
        assert_eq!(filter(both).await, sasl(&["SCRAM-SHA-256"]));
    }

    #[tokio::test]
    async fn leaves_other_replies_alone() {
        let plain = sasl(&["SCRAM-SHA-256"]);
        assert_eq!(filter(plain.clone()).await, plain);
        let ok = vec![b'R', 0, 0, 0, 8, 0, 0, 0, 0];
        assert_eq!(filter(ok.clone()).await, ok);
        let error = vec![b'E', 0, 0, 0, 5, 0];
        assert_eq!(filter(error.clone()).await[..5], error[..5]);
    }

    /// Holds what it is given until a flush, as TLS does when the connection is full.
    #[tokio::test]
    async fn relay_flushes_what_it_wrote() {
        let (mut client, from) = tokio::io::duplex(16);
        let (to, mut server) = tokio::io::duplex(16);
        let relayed = tokio::spawn(relay(from, tokio::io::BufWriter::new(to), |_| {}));
        client.write_all(b"hello").await.unwrap();
        let mut seen = [0; 5];
        let read = server.read_exact(&mut seen);
        tokio::time::timeout(Duration::from_secs(5), read)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&seen, b"hello");
        relayed.abort();
    }
}
