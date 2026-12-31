use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme, SupportedProtocolVersion,
};
use serde::{Deserialize, Serialize};
use tokio_rustls::{TlsAcceptor, TlsConnector};

/// The protocol name of SQL Server's strict encryption, which starts with TLS.
pub(crate) const TDS8: &[u8] = b"tds/8.0";

/// How QueryTap connects to the database, named after the matching libpq `sslmode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TlsMode {
    /// `disable`: plain TCP.
    Off,
    /// `require`: encrypted, certificate not checked.
    NoVerify,
    /// `verify-full`: encrypted, certificate and host name checked.
    #[default]
    Verify,
}

impl TlsMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::NoVerify => "no-verify",
            Self::Verify => "verify",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TlsConfig {
    pub mode: TlsMode,
    /// PEM file with extra trusted CA certificates, added to the system trust store.
    pub ca_file: Option<PathBuf>,
    /// PEM files for mutual TLS.
    pub client_cert: Option<PathBuf>,
    pub client_key: Option<PathBuf>,
}

/// Ready to use upstream TLS settings, built once when a listener starts.
#[derive(Clone)]
pub struct Upstream {
    pub connector: TlsConnector,
    pub server_name: ServerName<'static>,
    /// For SQL Server, whose classic encryption works up to TLS 1.2.
    pub(crate) tls12: TlsConnector,
}

impl fmt::Debug for Upstream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Upstream").finish_non_exhaustive()
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn read_certs(path: &PathBuf) -> io::Result<Vec<CertificateDer<'static>>> {
    CertificateDer::pem_file_iter(path)
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| {
            invalid(format!(
                "Could not read certificates from {}: {e}",
                path.display()
            ))
        })
}

impl Upstream {
    /// Returns `None` when TLS is off.
    pub fn new(host: &str, config: &TlsConfig) -> io::Result<Option<Self>> {
        if config.mode == TlsMode::Off {
            return Ok(None);
        }
        let connector =
            |versions| client_config(config, versions).map(|c| TlsConnector::from(Arc::new(c)));
        Ok(Some(Self {
            connector: connector(rustls::DEFAULT_VERSIONS)?,
            tls12: connector(&[&rustls::version::TLS12])?,
            server_name: server_name(host)?,
        }))
    }

    /// The same settings for another server.
    pub(crate) fn for_host(&self, host: &str) -> io::Result<Self> {
        Ok(Self {
            server_name: server_name(host)?,
            ..self.clone()
        })
    }
}

fn server_name(host: &str) -> io::Result<ServerName<'static>> {
    ServerName::try_from(host.to_owned())
        .map_err(|_| invalid(format!("{host} is not a valid server name.")))
}

fn client_config(
    config: &TlsConfig,
    versions: &[&'static SupportedProtocolVersion],
) -> io::Result<ClientConfig> {
    #[allow(deprecated)]
    // the only deprecation is the missing post-quantum groups, which Postgres servers do not offer
    let provider = Arc::new(ring::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(versions)
        .map_err(|e| invalid(e.to_string()))?;
    let builder = if config.mode == TlsMode::Verify {
        builder.with_root_certificates(roots(config)?)
    } else {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoVerify(provider)))
    };
    match (&config.client_cert, &config.client_key) {
        (Some(cert), Some(key)) => {
            let key = PrivateKeyDer::from_pem_file(key).map_err(|e| {
                invalid(format!(
                    "Could not read the client key {}: {e}",
                    key.display()
                ))
            })?;
            builder
                .with_client_auth_cert(read_certs(cert)?, key)
                .map_err(|e| invalid(format!("The client certificate and key do not match: {e}")))
        }
        (None, None) => Ok(builder.with_no_client_auth()),
        _ => Err(invalid(
            "Set both the client certificate and the client key.",
        )),
    }
}

fn roots(config: &TlsConfig) -> io::Result<RootCertStore> {
    let mut store = RootCertStore::empty();
    store.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if let Some(path) = &config.ca_file {
        let certs = read_certs(path)?;
        if certs.is_empty() {
            return Err(invalid(format!(
                "{} holds no certificates.",
                path.display()
            )));
        }
        for cert in certs {
            store
                .add(cert)
                .map_err(|e| invalid(format!("Bad certificate in {}: {e}", path.display())))?;
        }
    }
    Ok(store)
}

#[derive(Debug)]
struct NoVerify(Arc<CryptoProvider>);

/// SQL Server makes itself an X.509 version 1 certificate, which rustls does not read. Without
/// a trusted certificate the signature proves nothing, so accept it unchecked.
fn allow_v1(
    result: Result<HandshakeSignatureValid, rustls::Error>,
) -> Result<HandshakeSignatureValid, rustls::Error> {
    use rustls::{CertificateError::Other, Error::InvalidCertificate};
    match result {
        Err(InvalidCertificate(Other(e)))
            if e.0.downcast_ref() == Some(&webpki::Error::UnsupportedCertVersion) =>
        {
            Ok(HandshakeSignatureValid::assertion())
        }
        result => result,
    }
}

impl ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        allow_v1(rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        allow_v1(rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        ))
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Whether clients may or must use TLS when they connect to QueryTap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClientTlsMode {
    #[default]
    Off,
    /// Accept TLS when the client asks for it, plain text otherwise.
    Allow,
    /// Refuse clients that do not use TLS.
    Require,
}

impl ClientTlsMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Allow => "allow",
            Self::Require => "require",
        }
    }
}

/// The certificate QueryTap shows to clients, and what to do with clients that skip TLS.
#[derive(Clone)]
pub struct ClientTls {
    pub(crate) mode: ClientTlsMode,
    pub(crate) acceptor: TlsAcceptor,
    /// See [`Upstream::tls12`].
    pub(crate) tls12: TlsAcceptor,
}

impl fmt::Debug for ClientTls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientTls")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl ClientTls {
    /// `cert` and `key` are DER encoded. Clients that offer ALPN must offer `postgresql` or `tds/8.0`.
    pub fn new(mode: ClientTlsMode, cert: Vec<u8>, key: Vec<u8>) -> io::Result<Self> {
        let key = PrivateKeyDer::try_from(key).map_err(|e| invalid(e.to_string()))?;
        Self::with_chain(mode, vec![CertificateDer::from(cert)], key)
    }

    /// A DER certificate chain, server certificate first, and its DER key.
    pub fn from_der_chain(
        mode: ClientTlsMode,
        chain: Vec<Vec<u8>>,
        key: Vec<u8>,
    ) -> io::Result<Self> {
        let key = PrivateKeyDer::try_from(key).map_err(|e| invalid(e.to_string()))?;
        Self::with_chain(
            mode,
            chain.into_iter().map(CertificateDer::from).collect(),
            key,
        )
    }

    /// Accepts TLS connections with this certificate, for other servers that reuse it.
    pub fn acceptor(&self) -> &TlsAcceptor {
        &self.acceptor
    }

    /// A ready-made certificate and key as PEM. The certificate text may hold the whole chain,
    /// server certificate first. Fails when the key does not match the certificate.
    pub fn from_pem(mode: ClientTlsMode, cert_pem: &[u8], key_pem: &[u8]) -> io::Result<Self> {
        let chain = CertificateDer::pem_slice_iter(cert_pem)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| invalid(format!("Could not read the certificate: {e}")))?;
        if chain.is_empty() {
            return Err(invalid("The certificate file holds no certificate."));
        }
        let key = PrivateKeyDer::from_pem_slice(key_pem)
            .map_err(|e| invalid(format!("Could not read the private key: {e}")))?;
        Self::with_chain(mode, chain, key)
    }

    fn with_chain(
        mode: ClientTlsMode,
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
    ) -> io::Result<Self> {
        #[allow(deprecated)] // see Upstream::new
        let provider = Arc::new(ring::default_provider());
        let config = |versions| {
            rustls::ServerConfig::builder_with_provider(provider.clone())
                .with_protocol_versions(versions)
                .map_err(|e| invalid(e.to_string()))?
                .with_no_client_auth()
                .with_single_cert(chain.clone(), key.clone_key())
                .map_err(|e| {
                    invalid(format!(
                        "The private key does not match the certificate: {e}"
                    ))
                })
        };
        let mut main = config(rustls::DEFAULT_VERSIONS)?;
        main.alpn_protocols = vec![b"postgresql".to_vec(), TDS8.to_vec()];
        Ok(Self {
            mode,
            acceptor: TlsAcceptor::from(Arc::new(main)),
            tls12: TlsAcceptor::from(Arc::new(config(&[&rustls::version::TLS12])?)),
        })
    }
}
