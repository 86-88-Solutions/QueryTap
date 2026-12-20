//! Client certificates for mutual TLS with querytapd, and the PKCS#12 files that carry them.

use p12_keystore::{
    Certificate, KeyStore, KeyStoreEntry, Pkcs12ImportPolicy, PrivateKey, PrivateKeyChain,
};
use rcgen::{CertificateParams, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose};
use time::{Duration, OffsetDateTime};

use crate::{Ca, Error, Result, name, parse, serial};

/// A client certificate and its key, as DER.
pub struct ClientCert {
    pub name: String,
    /// Upper-case hex, as `querytapd cert list` shows it.
    pub serial: String,
    pub cert: Vec<u8>,
    /// PKCS#8.
    pub key: Vec<u8>,
    /// Seconds since the Unix epoch.
    pub expires: i64,
}

/// Who a client certificate names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientId {
    pub name: String,
    pub serial: String,
    /// Seconds since the Unix epoch.
    pub expires: i64,
}

/// A certificate chain and key read from a PKCS#12 file. The leaf comes first.
pub struct Identity {
    pub chain: Vec<Vec<u8>>,
    /// PKCS#8.
    pub key: Vec<u8>,
}

impl Ca {
    /// Signs a client certificate for `name` (a device or a person) that lasts `days`.
    pub fn issue_client(&self, name_: &str, days: i64) -> Result<ClientCert> {
        let name_ = name_.trim();
        if name_.is_empty() {
            return Err(Error("Give the certificate a name.".into()));
        }
        let key = KeyPair::generate()?;
        let mut params = CertificateParams::default();
        params.distinguished_name = name(name_);
        params.serial_number = Some(serial()?);
        params.is_ca = IsCa::ExplicitNoCa;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        params.not_before = OffsetDateTime::now_utc() - Duration::days(1);
        params.not_after = OffsetDateTime::now_utc() + Duration::days(days);
        let cert = params.signed_by(&key, &self.issuer()?)?;
        let id = client_id(cert.der())?;
        Ok(ClientCert {
            name: id.name,
            serial: id.serial,
            cert: cert.der().to_vec(),
            key: key.serialize_der(),
            expires: params.not_after.unix_timestamp(),
        })
    }
}

/// The common name and serial of a certificate.
pub fn client_id(der: &[u8]) -> Result<ClientId> {
    let cert = parse(der)?;
    let name = cert
        .subject()
        .iter_common_name()
        .next()
        .and_then(|cn| cn.as_str().ok())
        .unwrap_or("")
        .to_owned();
    let serial = cert
        .tbs_certificate
        .raw_serial()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    Ok(ClientId {
        name,
        serial,
        expires: cert.validity().not_after.timestamp(),
    })
}

/// A PKCS#12 file (AES-256, SHA-256 MAC) holding the certificate, its key and the CA.
pub fn pkcs12(cert: &ClientCert, ca: &[u8], password: &str) -> Result<Vec<u8>> {
    let err = |e: p12_keystore::error::Error| Error(format!("Could not write PKCS#12: {e}"));
    let chain = PrivateKeyChain::new(
        cert.serial.as_bytes().to_vec(),
        PrivateKey::from_der(&cert.key).map_err(err)?,
        [
            Certificate::from_der(&cert.cert).map_err(err)?,
            Certificate::from_der(ca).map_err(err)?,
        ],
    );
    let mut store = KeyStore::new();
    store.add_entry(&cert.name, KeyStoreEntry::PrivateKeyChain(chain));
    store.writer(password).write().map_err(err)
}

/// Reads the first certificate chain and key from a PKCS#12 file.
pub fn read_pkcs12(data: &[u8], password: &str) -> Result<Identity> {
    let store =
        KeyStore::from_pkcs12(data, password, Pkcs12ImportPolicy::Relaxed).map_err(|e| {
            Error(format!(
                "Could not open the certificate file. Check the password: {e}"
            ))
        })?;
    let (_, chain) = store
        .private_key_chain()
        .ok_or_else(|| Error("The file holds no private key.".into()))?;
    if chain.certs().is_empty() {
        return Err(Error("The file holds no certificate for its key.".into()));
    }
    Ok(Identity {
        chain: chain.certs().iter().map(|c| c.as_der().to_vec()).collect(),
        key: chain.key().as_der().to_vec(),
    })
}

impl Identity {
    /// The key and the chain as one PEM text, as TLS clients such as reqwest take it.
    pub fn to_pem(&self) -> String {
        let mut blocks = vec![pem::Pem::new("PRIVATE KEY", self.key.clone())];
        blocks.extend(
            self.chain
                .iter()
                .map(|c| pem::Pem::new("CERTIFICATE", c.clone())),
        );
        pem::encode_many(&blocks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_client_certs_and_round_trips_pkcs12() {
        let ca = Ca::generate().unwrap();
        let cert = ca.issue_client(" alice laptop ", 30).unwrap();
        assert_eq!(cert.name, "alice laptop");
        assert_eq!(cert.serial.len(), 32);
        assert_eq!(client_id(&cert.cert).unwrap().serial, cert.serial);
        let other = ca.issue_client("ci", 30).unwrap();
        assert_ne!(other.serial, cert.serial);

        let file = pkcs12(&cert, &ca.cert_der().unwrap(), "pass phrase").unwrap();
        let identity = read_pkcs12(&file, "pass phrase").unwrap();
        assert_eq!(identity.chain[0], cert.cert);
        assert_eq!(identity.chain.len(), 2);
        assert_eq!(identity.key, cert.key);
        assert!(read_pkcs12(&file, "wrong").is_err());
        let text = identity.to_pem();
        assert!(text.starts_with("-----BEGIN PRIVATE KEY-----"));
        assert_eq!(text.matches("BEGIN CERTIFICATE").count(), 2);
        assert!(ca.issue_client(" ", 30).is_err());
    }
}
