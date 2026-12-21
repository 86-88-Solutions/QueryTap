//! A local certificate authority. It signs short-lived certificates for `localhost`, so clients
//! that trust the CA can connect to QueryTap with full certificate checks.

mod client;
mod jks;

pub use client::{ClientCert, ClientId, Identity, client_id, pkcs12, read_pkcs12};

use std::fmt;
use std::net::IpAddr;

use rcgen::PublicKeyData;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose,
    GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose, NameConstraints, SanType, SerialNumber,
};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};

const CA_NAME: &str = "QueryTap local CA";
const CA_YEARS: i64 = 10;
const LEAF_DAYS: i64 = 365;
const NAMES: [&str; 1] = ["localhost"];

#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<rcgen::Error> for Error {
    fn from(e: rcgen::Error) -> Self {
        Self(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn loopback() -> [SanType; 3] {
    [
        SanType::DnsName("localhost".try_into().expect("valid name")),
        SanType::IpAddress([127, 0, 0, 1].into()),
        SanType::IpAddress(std::net::Ipv6Addr::LOCALHOST.into()),
    ]
}

/// The CA certificate and its private key, both PEM encoded.
#[derive(Clone)]
pub struct Ca {
    cert_pem: String,
    key_pem: String,
}

impl fmt::Debug for Ca {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ca").finish_non_exhaustive()
    }
}

/// A certificate for the loopback addresses, as DER bytes ready for rustls.
pub struct Leaf {
    pub cert: Vec<u8>,
    pub key: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    pub fingerprint: String,
    /// Serial number in upper case hex. Windows finds a certificate in its store by it.
    pub serial: String,
    /// Seconds since the Unix epoch.
    pub expires: i64,
}

impl Ca {
    /// Creates a new CA that may only sign `localhost`, `127.0.0.1` and `::1`.
    pub fn generate() -> Result<Self> {
        Self::make(true)
    }

    /// Creates a new CA for a server, with no limit on the names it signs. A server's API
    /// certificate names the hosts people reach it by, and clients pin this CA for that server
    /// only, rather than trusting it system wide as they do the local CA.
    pub fn generate_unconstrained() -> Result<Self> {
        Self::make(false)
    }

    fn make(loopback_only: bool) -> Result<Self> {
        let key = KeyPair::generate()?;
        let mut params = CertificateParams::default();
        params.distinguished_name = name(CA_NAME);
        params.serial_number = Some(serial()?);
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params.not_before = OffsetDateTime::now_utc() - Duration::days(1);
        params.not_after = OffsetDateTime::now_utc() + Duration::days(365 * CA_YEARS);
        if loopback_only {
            params.name_constraints = Some(NameConstraints {
                permitted_subtrees: vec![
                    GeneralSubtree::DnsName(NAMES[0].into()),
                    GeneralSubtree::IpAddress(cidr([127, 0, 0, 1], 32)),
                    GeneralSubtree::IpAddress(cidr_v6_loopback()),
                ],
                excluded_subtrees: Vec::new(),
            });
        }
        let cert = params.self_signed(&key)?;
        Ok(Self {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
        })
    }

    /// Loads a CA, for the local one or one the user supplies. Fails when the key is not the
    /// certificate's key, the certificate is not a CA or it has expired.
    pub fn from_pem(cert_pem: String, key_pem: String) -> Result<Self> {
        let ca = Self { cert_pem, key_pem };
        let key = KeyPair::from_pem(&ca.key_pem).map_err(|e| {
            Error(format!(
                "Could not read the private key. Use a PEM file: {e}"
            ))
        })?;
        let der = ca.cert_der()?;
        let cert = parse(&der)?;
        if !cert.is_ca() {
            return Err(Error(
                "This certificate is not a certificate authority.".into(),
            ));
        }
        if !cert.validity().is_valid() {
            return Err(Error(
                "The CA certificate has expired or is not valid yet.".into(),
            ));
        }
        if key.subject_public_key_info() != cert.public_key().raw {
            return Err(Error(
                "The private key does not belong to the CA certificate.".into(),
            ));
        }
        Ok(ca)
    }

    pub fn cert_pem(&self) -> &str {
        &self.cert_pem
    }

    pub fn key_pem(&self) -> &str {
        &self.key_pem
    }

    fn issuer(&self) -> Result<Issuer<'static, KeyPair>> {
        let key = KeyPair::from_pem(&self.key_pem)?;
        Ok(Issuer::from_ca_cert_pem(&self.cert_pem, key)?)
    }

    /// Signs a fresh certificate for `localhost`, `127.0.0.1` and `::1`.
    pub fn issue_loopback(&self) -> Result<Leaf> {
        self.issue_for(None)
    }

    /// Like [`Self::issue_loopback`], plus `extra` when it is a specific address.
    pub fn issue_for(&self, extra: Option<IpAddr>) -> Result<Leaf> {
        let names: Vec<String> = extra.iter().map(ToString::to_string).collect();
        self.issue_for_names(&names)
    }

    /// A server certificate for loopback plus `names`, each a host name or an IP address.
    pub fn issue_for_names(&self, names: &[String]) -> Result<Leaf> {
        let key = KeyPair::generate()?;
        let mut params = CertificateParams::default();
        params.distinguished_name = name("localhost");
        params.subject_alt_names = loopback().into();
        for name in names {
            let san = match name.parse::<IpAddr>() {
                Ok(ip) if ip.is_loopback() || ip.is_unspecified() => continue,
                Ok(ip) => SanType::IpAddress(ip),
                Err(_) => SanType::DnsName(name.as_str().try_into()?),
            };
            if !params.subject_alt_names.contains(&san) {
                params.subject_alt_names.push(san);
            }
        }
        params.is_ca = IsCa::ExplicitNoCa;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.not_before = OffsetDateTime::now_utc() - Duration::days(1);
        params.not_after = OffsetDateTime::now_utc() + Duration::days(LEAF_DAYS);
        let cert = params.signed_by(&key, &self.issuer()?)?;
        Ok(Leaf {
            cert: cert.der().to_vec(),
            key: key.serialize_der(),
        })
    }

    /// Whether the CA may only sign loopback names, as [`Self::generate`] makes it. Clients
    /// refuse a certificate it signs for any other name.
    pub fn is_loopback_only(&self) -> Result<bool> {
        let der = self.cert_der()?;
        let cert = parse(&der)?;
        Ok(cert
            .name_constraints()
            .map_err(|e| Error(format!("Could not read the CA's name constraints: {e}")))?
            .is_some())
    }

    pub fn cert_der(&self) -> Result<Vec<u8>> {
        der(&self.cert_pem)
    }

    pub fn info(&self) -> Result<Info> {
        let der = self.cert_der()?;
        let (_, cert) = x509_parser::parse_x509_certificate(&der)
            .map_err(|e| Error(format!("Could not read the CA certificate: {e}")))?;
        let digest = Sha256::digest(&der);
        let fingerprint = digest
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        Ok(Info {
            name: CA_NAME.into(),
            fingerprint,
            serial: cert
                .tbs_certificate
                .raw_serial()
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect(),
            expires: cert.validity().not_after.timestamp(),
        })
    }

    /// A Java keystore that trusts this CA only, for `-Djavax.net.ssl.trustStore`.
    pub fn java_truststore(&self, password: &str) -> Result<Vec<u8>> {
        Ok(jks::truststore(
            &self.cert_der()?,
            "querytap-local-ca",
            password,
        ))
    }
}

fn parse(der: &[u8]) -> Result<x509_parser::certificate::X509Certificate<'_>> {
    x509_parser::parse_x509_certificate(der)
        .map(|(_, cert)| cert)
        .map_err(|e| Error(format!("Could not read the certificate: {e}")))
}

/// Checks the first certificate of a PEM file that clients will see as the server certificate:
/// it must be valid now, and when `host` is a specific address the certificate must name it,
/// or name hosts by DNS name, which clients reach through a hosts file or a local DNS entry.
pub fn check_server_cert(cert_pem: &str, host: Option<IpAddr>) -> Result<()> {
    let der = der(cert_pem)?;
    let cert = parse(&der)?;
    if !cert.validity().is_valid() {
        return Err(Error(
            "The certificate has expired or is not valid yet.".into(),
        ));
    }
    let names = match cert.subject_alternative_name() {
        Ok(Some(san)) => san.value.general_names.clone(),
        _ => Vec::new(),
    };
    let ips: Vec<IpAddr> = names
        .iter()
        .filter_map(|n| match n {
            x509_parser::extensions::GeneralName::IPAddress(b) => match b.len() {
                4 => <[u8; 4]>::try_from(*b).ok().map(IpAddr::from),
                16 => <[u8; 16]>::try_from(*b).ok().map(IpAddr::from),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let has_dns = names
        .iter()
        .any(|n| matches!(n, x509_parser::extensions::GeneralName::DNSName(_)));
    match host.filter(|h| !h.is_unspecified()) {
        Some(h) if !ips.contains(&h) && !has_dns => Err(Error(format!(
            "The certificate has no subject alternative name for {h}, so clients that check it will refuse it."
        ))),
        _ => Ok(()),
    }
}

/// 16 random bytes, positive and without a leading zero, so the hex text is the same everywhere.
fn serial() -> Result<SerialNumber> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error(e.to_string()))?;
    bytes[0] = bytes[0] & 0x3f | 0x40;
    Ok(SerialNumber::from_slice(&bytes))
}

fn name(common: &str) -> DistinguishedName {
    let mut dn = DistinguishedName::new();
    dn.push(DnType::OrganizationName, "QueryTap");
    dn.push(DnType::CommonName, common);
    dn
}

fn cidr(ip: [u8; 4], bits: u8) -> rcgen::CidrSubnet {
    rcgen::CidrSubnet::from_addr_prefix(ip.into(), bits)
}

fn cidr_v6_loopback() -> rcgen::CidrSubnet {
    rcgen::CidrSubnet::from_addr_prefix(std::net::Ipv6Addr::LOCALHOST.into(), 128)
}

fn der(pem: &str) -> Result<Vec<u8>> {
    // Only the first certificate, for files that hold a chain.
    let body: String = pem
        .lines()
        .skip_while(|l| !l.starts_with("-----BEGIN"))
        .skip(1)
        .take_while(|l| !l.starts_with("-----"))
        .collect();
    base64_decode(&body).ok_or_else(|| Error("The certificate is not valid PEM.".into()))
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|&c| c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = acc << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_pem_and_reports_info() {
        let ca = Ca::generate().unwrap();
        let again = Ca::from_pem(ca.cert_pem().into(), ca.key_pem().into()).unwrap();
        assert_eq!(ca.info().unwrap(), again.info().unwrap());
        let info = ca.info().unwrap();
        assert_eq!(info.name, "QueryTap local CA");
        assert_eq!(info.fingerprint.split(':').count(), 32);
        assert_eq!(info.serial.len(), 32);
        assert!(info.expires > OffsetDateTime::now_utc().unix_timestamp() + 86_400 * 3_000);
        assert!(again.issue_loopback().is_ok());
    }

    #[test]
    fn rejects_a_key_that_is_not_the_cas() {
        let (a, b) = (Ca::generate().unwrap(), Ca::generate().unwrap());
        let err = Ca::from_pem(a.cert_pem().into(), b.key_pem().into()).unwrap_err();
        assert!(err.to_string().contains("does not belong"), "{err}");
    }

    #[test]
    fn issues_for_a_listen_address_and_checks_server_certs() {
        let lan: IpAddr = "192.168.1.20".parse().unwrap();
        let ca = Ca::generate().unwrap();
        let leaf = ca.issue_for(Some(lan)).unwrap();
        let pem = pem_of(&leaf.cert);
        assert!(check_server_cert(&pem, Some(lan)).is_ok());
        // `localhost` is a DNS name, so any address passes.
        assert!(check_server_cert(&pem, Some("10.0.0.1".parse().unwrap())).is_ok());
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::default();
        params.subject_alt_names = vec![SanType::IpAddress(lan)];
        let ip_only = params.self_signed(&key).unwrap().pem();
        assert!(check_server_cert(&ip_only, Some(lan)).is_ok());
        let err = check_server_cert(&ip_only, Some("10.0.0.1".parse().unwrap())).unwrap_err();
        assert!(err.to_string().contains("10.0.0.1"), "{err}");
    }

    #[test]
    fn issues_for_host_names_and_addresses() {
        let ca = Ca::generate().unwrap();
        let names = [
            "querytap.internal".to_owned(),
            "10.0.0.5".to_owned(),
            "0.0.0.0".to_owned(),
        ];
        let leaf = ca.issue_for_names(&names).unwrap();
        let pem = pem_of(&leaf.cert);
        assert!(check_server_cert(&pem, Some("10.0.0.5".parse().unwrap())).is_ok());
    }

    #[test]
    fn only_the_local_ca_is_limited_to_loopback() {
        assert!(Ca::generate().unwrap().is_loopback_only().unwrap());
        let server = Ca::generate_unconstrained().unwrap();
        assert!(!server.is_loopback_only().unwrap());
        let reloaded = Ca::from_pem(server.cert_pem().into(), server.key_pem().into()).unwrap();
        assert!(!reloaded.is_loopback_only().unwrap());
    }

    #[test]
    fn rejects_expired_server_certs() {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(vec!["db.test".into()]).unwrap();
        params.not_before = OffsetDateTime::now_utc() - Duration::days(30);
        params.not_after = OffsetDateTime::now_utc() - Duration::days(1);
        let cert = params.self_signed(&key).unwrap();
        let err = check_server_cert(&cert.pem(), None).unwrap_err();
        assert!(err.to_string().contains("expired"), "{err}");
    }

    fn pem_of(der: &[u8]) -> String {
        pem::encode(&pem::Pem::new("CERTIFICATE", der.to_vec()))
    }

    #[test]
    fn writes_a_java_truststore_that_keytool_accepts() {
        let password = format!("pw-{}", std::process::id());
        let jks = Ca::generate().unwrap().java_truststore(&password).unwrap();
        assert_eq!(jks[..8], [0xFE, 0xED, 0xFE, 0xED, 0, 0, 0, 2]);
        let path = std::env::temp_dir().join(format!("querytap-{}.jks", std::process::id()));
        std::fs::write(&path, jks).unwrap();
        let out = std::process::Command::new("keytool")
            .args(["-list", "-storepass", &password, "-keystore"])
            .arg(&path)
            .output();
        std::fs::remove_file(&path).unwrap();
        if let Ok(out) = out {
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(text.contains("trustedCertEntry"), "{text}");
        }
    }
}
