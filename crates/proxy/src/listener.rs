use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::capture::Capture;
use crate::event::{ConnectionInfo, Event, EventSink, now_ms};
use crate::pg::Session;
use crate::pg::startup::{self, Startup};

const BUFFER: usize = 64 << 10;

static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct ListenerConfig {
    pub id: u64,
    pub bind: SocketAddr,
    /// `host:port` of the real database.
    pub upstream: String,
    pub capture: Arc<Capture>,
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
        let socket = TcpListener::bind(config.bind).await?;
        let local_addr = socket.local_addr()?;
        let token = CancellationToken::new();
        let connections = Arc::new(AtomicUsize::new(0));
        let shared = Arc::new(Shared {
            config,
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
struct Shared {
    config: ListenerConfig,
    sink: EventSink,
    connections: Arc<AtomicUsize>,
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

async fn handle(mut client: TcpStream, peer: SocketAddr, shared: &Shared) -> io::Result<()> {
    client.set_nodelay(true)?;
    let (packet, params) = loop {
        let packet = read_startup_packet(&mut client).await?;
        match startup::parse(&packet[4..]) {
            Ok(Startup::EncryptionRequest) => client.write_all(b"N").await?,
            Ok(Startup::Cancel) => {
                let mut server = TcpStream::connect(&shared.config.upstream).await?;
                server.write_all(&packet).await?;
                return server.shutdown().await;
            }
            Ok(Startup::Startup(params)) => break (packet, params),
            Err(err) => return Err(io::Error::new(io::ErrorKind::InvalidData, err)),
        }
    };

    let mut server = match TcpStream::connect(&shared.config.upstream).await {
        Ok(server) => server,
        Err(err) => {
            let message = format!("QueryTap could not reach {}: {err}", shared.config.upstream);
            client
                .write_all(&startup::error_response("08001", &message))
                .await?;
            return Err(err);
        }
    };
    server.set_nodelay(true)?;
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

    let (client_read, client_write) = client.into_split();
    let (server_read, server_write) = server.into_split();
    let up = relay(client_read, server_write, |data| decode(true, data));
    let down = relay(server_read, client_write, |data| decode(false, data));
    let result = both(up, down).await;

    shared.sink.send(Event::ConnectionClosed {
        listener,
        connection,
        at_ms: now_ms(),
    });
    result
}

async fn read_startup_packet(client: &mut TcpStream) -> io::Result<Vec<u8>> {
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

/// Copies bytes one way. Each chunk is shown to `inspect` and then forwarded unchanged.
async fn relay(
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
    }
}

/// Waits for both directions to finish, or returns early when either one fails.
async fn both(
    up: impl Future<Output = io::Result<()>>,
    down: impl Future<Output = io::Result<()>>,
) -> io::Result<()> {
    tokio::pin!(up, down);
    tokio::select! {
        r = &mut up => { r?; down.await }
        r = &mut down => { r?; up.await }
    }
}
