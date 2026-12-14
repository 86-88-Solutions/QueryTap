//! HTTPS for the API: a certificate pair from the config, or one signed by the server's own CA.

use std::net::SocketAddr;

use querytap_core::Core;
use querytap_proxy::{ClientTls, ClientTlsMode};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tracing::{debug, info};

use crate::config::Tls;

/// How many finished handshakes may wait for the server to take them.
const BACKLOG: usize = 64;

pub fn acceptor(tls: &Tls, core: &Core, bind: SocketAddr) -> Result<TlsAcceptor, String> {
    let made = match (&tls.cert, &tls.key, tls.self_signed) {
        (Some(cert), Some(key), false) => {
            let read = |p: &std::path::Path| {
                std::fs::read(p).map_err(|e| format!("Could not read {}: {e}", p.display()))
            };
            ClientTls::from_pem(ClientTlsMode::Require, &read(cert)?, &read(key)?)
        }
        (None, None, true) => {
            let ca = core.ca.ensure()?;
            let mut names = tls.names.clone();
            names.push(bind.ip().to_string());
            let leaf = ca.issue_for_names(&names).map_err(|e| e.to_string())?;
            if let Ok(info) = ca.info() {
                info!(
                    "API certificate signed by the server CA, fingerprint {}",
                    info.fingerprint
                );
            }
            // The CA goes in the chain, so the desktop app can show its fingerprint and pin it.
            let chain = vec![leaf.cert, ca.cert_der().map_err(|e| e.to_string())?];
            ClientTls::from_der_chain(ClientTlsMode::Require, chain, leaf.key)
        }
        _ => return Err("[api.tls] needs either cert and key, or self_signed = true.".into()),
    };
    // The proxy's TLS offers the PostgreSQL protocol name. The API speaks HTTP/1.1.
    let mut config = (**made.map_err(|e| e.to_string())?.acceptor().config()).clone();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(std::sync::Arc::new(config)))
}

/// Accepts TCP connections and finishes their TLS handshakes in the background, so one slow
/// client can't hold up the others.
pub struct Listener {
    ready: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
    addr: SocketAddr,
}

impl Listener {
    pub fn new(tcp: TcpListener, acceptor: TlsAcceptor) -> std::io::Result<Self> {
        let addr = tcp.local_addr()?;
        let (tx, ready) = mpsc::channel(BACKLOG);
        tokio::spawn(async move {
            loop {
                let Ok((stream, peer)) = tcp.accept().await else {
                    continue;
                };
                let (acceptor, done) = (acceptor.clone(), tx.clone());
                tokio::spawn(async move {
                    let handshake = tokio::time::timeout(
                        std::time::Duration::from_secs(10),
                        acceptor.accept(stream),
                    );
                    match handshake.await {
                        Ok(Ok(tls)) => {
                            let _ = done.send((tls, peer)).await;
                        }
                        Ok(Err(e)) => debug!(%peer, "TLS handshake failed: {e}"),
                        Err(_) => debug!(%peer, "TLS handshake timed out"),
                    }
                });
                if tx.is_closed() {
                    return;
                }
            }
        });
        Ok(Self { ready, addr })
    }
}

impl axum::serve::Listener for Listener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.ready.recv().await {
            Some(conn) => conn,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(self.addr)
    }
}

/// The client's address, over plain TCP or TLS.
#[derive(Debug, Clone, Copy)]
pub struct Peer(pub SocketAddr);

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, TcpListener>> for Peer {
    fn connect_info(stream: axum::serve::IncomingStream<'_, TcpListener>) -> Self {
        Self(*stream.remote_addr())
    }
}

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, Listener>> for Peer {
    fn connect_info(stream: axum::serve::IncomingStream<'_, Listener>) -> Self {
        Self(*stream.remote_addr())
    }
}
