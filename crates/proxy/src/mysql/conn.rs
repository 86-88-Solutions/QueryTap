use std::io;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::warn;

use super::Session;
use super::handshake::{self, CLIENT_SSL, STRIPPED};
use super::packet::{MAX_PAYLOAD, encode};
use crate::event::{ConnectionInfo, Event, now_ms};
use crate::listener::{NEXT_CONNECTION, Shared, both, relay, report_waiting};

/// Capabilities hidden from both sides.
const HIDDEN: u32 = STRIPPED | CLIENT_SSL;

/// Handles one client connection. MySQL servers speak first, so the proxy connects upstream
/// before it reads anything from the client.
pub(crate) async fn handle(
    mut client: TcpStream,
    peer: SocketAddr,
    shared: &Shared,
) -> io::Result<()> {
    let mut server = match TcpStream::connect(&shared.config.upstream).await {
        Ok(server) => server,
        Err(err) => {
            let message = format!("QueryTap could not reach {}: {err}", shared.config.upstream);
            warn!(%peer, "{message}");
            client
                .write_all(&handshake::error_packet(0, 2003, "HY000", &message))
                .await?;
            return Err(err);
        }
    };
    server.set_nodelay(true)?;

    let (seq, mut greeting) = read_packet(&mut server).await?;
    let edited = handshake::edit_greeting(&mut greeting, HIDDEN)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    client.write_all(&encode(seq, &greeting)).await?;
    let Some(greeting) = edited else {
        return Ok(());
    };

    let (seq, mut login_packet) = read_packet(&mut client).await?;
    let login = handshake::parse_login(&login_packet).unwrap_or_default();
    handshake::edit_login(&mut login_packet, HIDDEN);
    if login.ssl_request {
        let message = "QueryTap does not support TLS on MySQL listeners yet. Connect without TLS";
        client
            .write_all(&handshake::error_packet(seq + 1, 2026, "HY000", message))
            .await?;
        return Err(io::Error::other("client asked for TLS"));
    }
    server.write_all(&encode(seq, &login_packet)).await?;

    let listener = shared.config.id;
    let connection = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
    shared.sink.send(Event::ConnectionOpened(ConnectionInfo {
        listener,
        connection,
        at_ms: now_ms(),
        client: peer.to_string(),
        user: login.user.clone(),
        database: login.database.clone(),
        application_name: login.attribute("program_name"),
    }));
    shared.sink.send(Event::BackendKey {
        listener,
        connection,
        pid: greeting.connection_id,
    });

    let session = Mutex::new(Session::new(
        listener,
        connection,
        shared.config.capture.clone(),
        greeting.capabilities & login.capabilities,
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
    let in_flight = || {
        session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight()
    };

    let (client_read, client_write) = tokio::io::split(client);
    let (server_read, server_write) = tokio::io::split(server);
    let up = relay(client_read, server_write, |data| decode(true, data));
    let down = relay(server_read, client_write, |data| decode(false, data));
    let result = tokio::select! {
        r = both(up, down) => r,
        () = report_waiting(in_flight, shared, listener, connection) => unreachable!(),
    };

    shared.sink.send(Event::ConnectionClosed {
        listener,
        connection,
        at_ms: now_ms(),
    });
    result
}

/// Reads one physical packet of the connection phase.
async fn read_packet(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<(u8, Vec<u8>)> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).await?;
    let len = u32::from_le_bytes([header[0], header[1], header[2], 0]) as usize;
    if len >= MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "connection packet too large",
        ));
    }
    let mut payload = vec![0; len];
    stream.read_exact(&mut payload).await?;
    Ok((header[3], payload))
}
