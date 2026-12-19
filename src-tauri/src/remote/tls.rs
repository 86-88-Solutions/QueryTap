//! TLS to a QueryTap server: the system's trusted CAs, or one server CA the person pinned,
//! and a client certificate when the server asks for one.

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

#[allow(deprecated)] // see querytap_proxy::tls::Upstream::new
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// A client certificate chain and its key.
pub struct ClientIdentity {
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
}

impl ClientIdentity {
    /// From the PEM text kept in the keychain: the key, then the chain.
    pub fn from_pem(pem: &str) -> Result<Self, String> {
        let chain = CertificateDer::pem_slice_iter(pem.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("The client certificate is not valid: {e}"))?;
        if chain.is_empty() {
            return Err("The client certificate is missing.".into());
        }
        let key = PrivateKeyDer::from_pem_slice(pem.as_bytes())
            .map_err(|e| format!("The client certificate's key is not valid: {e}"))?;
        Ok(Self { chain, key })
    }
}

/// A client config that trusts the pinned CA (base64 DER) or else the system's CAs, and shows
/// `identity` when the server asks for a client certificate.
pub fn client_config(
    pinned: Option<&str>,
    identity: Option<&ClientIdentity>,
) -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore::empty();
    match pinned {
        Some(ca) => {
            let der = STANDARD.decode(ca).map_err(|e| e.to_string())?;
            roots
                .add(CertificateDer::from(der))
                .map_err(|e| format!("The pinned server CA is not valid: {e}"))?;
        }
        None => {
            roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        }
    }
    let builder = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots);
    let mut config = match identity {
        Some(id) => builder
            .with_client_auth_cert(id.chain.clone(), id.key.clone_key())
            .map_err(|e| format!("The client certificate can't be used: {e}"))?,
        None => builder.with_no_client_auth(),
    };
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// The CA a server presented, for the person to compare with the one in the server's log.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresentedCa {
    /// SHA-256, upper-case hex pairs joined by colons, as querytapd logs it.
    pub fingerprint: String,
    /// Base64 DER, saved with the server once the person trusts it.
    pub der: String,
}

pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Connects without checking the certificate, only to read the chain. Nothing is sent over
/// this connection. The last certificate of the chain is the CA querytapd signs with.
pub async fn presented_ca(host: &str, port: u16) -> Result<PresentedCa, String> {
    let provider = provider();
    let verifier = Arc::new(AcceptAny {
        provider: provider.clone(),
        seen: Mutex::new(None),
    });
    let config = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();
    let tcp = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        TcpStream::connect((host, port)),
    )
    .await
    .map_err(|_| format!("{host}:{port} did not answer."))?
    .map_err(|e| format!("Could not reach {host}:{port}: {e}"))?;
    let name = ServerName::try_from(host.to_owned()).map_err(|e| e.to_string())?;
    // A server that requires a client certificate ends the handshake after sending its own,
    // so the chain is read from the verifier, whatever the handshake's result.
    let handshake = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await;
    let seen = verifier
        .seen
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    let ca = match (seen, handshake) {
        (Some(ca), _) => ca,
        (None, Err(e)) => return Err(format!("TLS with {host}:{port} failed: {e}")),
        (None, Ok(_)) => return Err("The server sent no certificate.".into()),
    };
    let ca = &ca;
    Ok(PresentedCa {
        fingerprint: fingerprint(ca),
        der: STANDARD.encode(ca),
    })
}

/// Accepts any server certificate and keeps the last one of the chain it saw.
#[derive(Debug)]
struct AcceptAny {
    provider: Arc<rustls::crypto::CryptoProvider>,
    seen: Mutex<Option<CertificateDer<'static>>>,
}

impl ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let last = intermediates.last().unwrap_or(end_entity);
        *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = Some(last.clone().into_owned());
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
