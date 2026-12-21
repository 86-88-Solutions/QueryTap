//! HTTPS for the API: a certificate pair from the config, or one signed by the server's own CA.
//! With `client_auth`, clients also show a certificate signed by the client CA that the store
//! has not revoked.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use querytap_core::Core;
use querytap_proxy::{ClientTls, ClientTlsMode};
use querytap_store::Store;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls;
use tokio_rustls::rustls::crypto::CryptoProvider;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, UnixTime};
use tokio_rustls::rustls::server::WebPkiClientVerifier;
use tokio_rustls::rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use tokio_rustls::rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use tokio_rustls::server::TlsStream;
use tracing::{debug, info, warn};

use crate::config::{ClientAuth, Tls};

/// How many finished handshakes may wait for the server to take them.
const BACKLOG: usize = 64;

/// `sso`: whether browser sign-in is on. A browser has no client certificate, so with
/// `required` the handshake then lets clients without one in, and [`crate::api`] turns them
/// away from every route but the browser sign-in ones.
pub fn acceptor(
    tls: &Tls,
    core: &Core,
    bind: SocketAddr,
    sso: bool,
) -> Result<TlsAcceptor, String> {
    let made = match (&tls.cert, &tls.key, tls.self_signed) {
        (Some(cert), Some(key), false) => {
            let read = |p: &std::path::Path| {
                std::fs::read(p).map_err(|e| format!("Could not read {}: {e}", p.display()))
            };
            ClientTls::from_pem(ClientTlsMode::Require, &read(cert)?, &read(key)?)
        }
        (None, None, true) => {
            let mut ca = core.ca.ensure()?;
            let mut names = tls.names.clone();
            names.push(bind.ip().to_string());
            if names.iter().any(|n| beyond_loopback(n)) && ca.is_loopback_only().unwrap_or(false) {
                // Servers before 0.7.0 made their CA like the desktop app's, limited to
                // loopback, so clients refused a certificate for any other name.
                ca = core.ca.regenerate()?;
                warn!(
                    "Replaced the server CA, which could only sign loopback names. Its \
                     fingerprint changed: trust it again in the desktop app, and issue client \
                     certificates again."
                );
            }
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
    if tls.client_auth != ClientAuth::Off {
        let provider = config.crypto_provider().clone();
        let verifier = client_verifier(tls, core, sso, provider.clone())?;
        let resolver = config.cert_resolver.clone();
        config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_client_cert_verifier(verifier)
            .with_cert_resolver(resolver);
        info!(
            "Client certificates {}",
            match tls.client_auth {
                ClientAuth::Required => "required",
                _ => "accepted, not required",
            }
        );
    }
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// Whether requests without a client certificate must be turned away above TLS: `required`
/// with browser sign-in on.
pub fn cert_checked_per_route(tls: Option<&Tls>, sso: bool) -> bool {
    sso && tls.is_some_and(|t| t.client_auth == ClientAuth::Required)
}

fn client_verifier(
    tls: &Tls,
    core: &Core,
    sso: bool,
    provider: Arc<CryptoProvider>,
) -> Result<Arc<dyn ClientCertVerifier>, String> {
    let mut roots = rustls::RootCertStore::empty();
    match &tls.client_ca {
        Some(path) => {
            let pem = std::fs::read(path)
                .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
            for cert in CertificateDer::pem_slice_iter(&pem) {
                let cert = cert.map_err(|e| format!("{}: {e}", path.display()))?;
                roots
                    .add(cert)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
            }
            if roots.is_empty() {
                return Err(format!("{} holds no certificate.", path.display()));
            }
        }
        None => {
            let ca = core.ca.ensure()?;
            roots
                .add(CertificateDer::from(
                    ca.cert_der().map_err(|e| e.to_string())?,
                ))
                .map_err(|e| e.to_string())?;
        }
    }
    let mut builder = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider);
    if tls.client_auth == ClientAuth::Optional || sso {
        builder = builder.allow_unauthenticated();
    }
    let inner = builder.build().map_err(|e| e.to_string())?;
    Ok(Arc::new(Revocable {
        inner,
        store: core.store.clone(),
    }))
}

/// Checks a client certificate with webpki, then against the store's revoked serials. The
/// store is read on each handshake, so `querytapd cert revoke` works on a running server.
struct Revocable {
    inner: Arc<dyn ClientCertVerifier>,
    store: Arc<Mutex<Store>>,
}

impl std::fmt::Debug for Revocable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Revocable").finish_non_exhaustive()
    }
}

impl ClientCertVerifier for Revocable {
    fn offer_client_auth(&self) -> bool {
        self.inner.offer_client_auth()
    }

    fn client_auth_mandatory(&self) -> bool {
        self.inner.client_auth_mandatory()
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        self.inner.root_hint_subjects()
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        let verified = self
            .inner
            .verify_client_cert(end_entity, intermediates, now)?;
        let id = querytap_ca::client_id(end_entity).map_err(|_| {
            rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding)
        })?;
        let revoked = self
            .store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .client_cert_revoked(&id.serial)
            // Fail closed if the store can't say.
            .unwrap_or(true);
        if revoked {
            debug!(serial = id.serial, "Refused a revoked client certificate");
            return Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::Revoked,
            ));
        }
        Ok(verified)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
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

/// The client's address, over plain TCP or TLS, and the client certificate it showed.
#[derive(Debug, Clone)]
pub struct Peer {
    pub addr: SocketAddr,
    pub cert: Option<Arc<querytap_ca::ClientId>>,
}

impl Peer {
    /// The address, with the certificate's name and serial when there is one, for the audit
    /// log.
    pub fn label(&self) -> String {
        match &self.cert {
            Some(c) => format!("{} (cert {}, serial {})", self.addr.ip(), c.name, c.serial),
            None => self.addr.ip().to_string(),
        }
    }
}

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, TcpListener>> for Peer {
    fn connect_info(stream: axum::serve::IncomingStream<'_, TcpListener>) -> Self {
        Self {
            addr: *stream.remote_addr(),
            cert: None,
        }
    }
}

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, Listener>> for Peer {
    fn connect_info(stream: axum::serve::IncomingStream<'_, Listener>) -> Self {
        let cert = stream
            .io()
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|chain| chain.first())
            .and_then(|der| querytap_ca::client_id(der).ok())
            .map(Arc::new);
        Self {
            addr: *stream.remote_addr(),
            cert,
        }
    }
}

/// A host name or address the loopback-only CA can't sign for.
fn beyond_loopback(name: &str) -> bool {
    match name.parse::<std::net::IpAddr>() {
        Ok(ip) => !ip.is_loopback() && !ip.is_unspecified(),
        Err(_) => !name.eq_ignore_ascii_case("localhost"),
    }
}
