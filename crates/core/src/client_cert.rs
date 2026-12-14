//! The certificate a listener shows to clients: QueryTap's local CA (see `ca.rs`), a CA the user
//! supplies that signs it, or a ready-made certificate used as is. The user's files stay where
//! they are. Only their paths are saved, so no private key lands in the settings.

use std::fs;
use std::net::IpAddr;

use querytap_ca::{Ca, check_server_cert};
use querytap_proxy::{ClientTls, ClientTlsMode};
use querytap_store::ListenerDef;

use crate::ca::CaStore;
use crate::listeners::client_tls_mode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Local,
    Ca,
    Certificate,
}

fn source(def: &ListenerDef) -> Result<Source, String> {
    match def.client_tls_source.as_str() {
        "local" => Ok(Source::Local),
        "ca" => Ok(Source::Ca),
        "certificate" => Ok(Source::Certificate),
        other => Err(format!("{other} is not a certificate source.")),
    }
}

fn read(path: &str, what: &str) -> Result<String, String> {
    if path.trim().is_empty() {
        return Err(format!("Choose the {what} file."));
    }
    fs::read_to_string(path.trim()).map_err(|e| format!("Could not read {path}: {e}"))
}

/// The certificate settings of a listener, for a new listener or a restart.
pub fn client_tls(local: &CaStore, def: &ListenerDef) -> Result<Option<ClientTls>, String> {
    let mode = client_tls_mode(def)?;
    if mode == ClientTlsMode::Off {
        return Ok(None);
    }
    match source(def)? {
        Source::Local => local.client_tls(mode),
        _ => custom(def, mode).map(Some),
    }
}

/// Checks the files of a listener that uses its own CA or certificate, so a bad file shows an
/// error when the listener is saved.
pub fn validate(def: &ListenerDef) -> Result<(), String> {
    let mode = client_tls_mode(def)?;
    if mode != ClientTlsMode::Off && source(def)? != Source::Local {
        custom(def, mode)?;
    } else {
        source(def)?;
    }
    Ok(())
}

fn custom(def: &ListenerDef, mode: ClientTlsMode) -> Result<ClientTls, String> {
    let cert = read(&def.client_tls_cert, "certificate")?;
    let key = read(&def.client_tls_key, "private key")?;
    let host: Option<IpAddr> = def.bind_host.parse().ok();
    if source(def)? == Source::Ca {
        let ca = Ca::from_pem(cert, key).map_err(|e| e.to_string())?;
        let leaf = ca.issue_for(host).map_err(|e| e.to_string())?;
        ClientTls::new(mode, leaf.cert, leaf.key)
    } else {
        check_server_cert(&cert, host).map_err(|e| e.to_string())?;
        ClientTls::from_pem(mode, cert.as_bytes(), key.as_bytes())
    }
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use rcgen::{CertificateParams, KeyPair};
    use time::{Duration, OffsetDateTime};

    use super::*;

    fn def(source: &str, cert: &Path, key: &Path) -> ListenerDef {
        ListenerDef {
            id: 1,
            name: "t".into(),
            engine: querytap_proxy::Engine::Postgres,
            bind_host: "127.0.0.1".into(),
            bind_port: 6543,
            upstream_host: "localhost".into(),
            upstream_port: 5432,
            auto_start: false,
            tls_mode: "off".into(),
            tls_ca_file: String::new(),
            tls_client_cert: String::new(),
            tls_client_key: String::new(),
            capture: Default::default(),
            client_tls: "require".into(),
            client_tls_source: source.into(),
            client_tls_cert: cert.display().to_string(),
            client_tls_key: key.display().to_string(),
        }
    }

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("querytap-cert-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    /// A self-signed certificate for `db.test` and its key, valid for `days` from now.
    fn server_cert(days: i64) -> (String, String) {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(vec!["db.test".into()]).unwrap();
        params.not_before = OffsetDateTime::now_utc() - Duration::days(30);
        params.not_after = OffsetDateTime::now_utc() + Duration::days(days);
        (params.self_signed(&key).unwrap().pem(), key.serialize_pem())
    }

    #[test]
    fn accepts_a_ca_and_a_certificate_from_files() {
        let dir = dir("ok");
        let ca = Ca::generate().unwrap();
        let (ca_cert, ca_key) = (
            write(&dir, "ca.pem", ca.cert_pem()),
            write(&dir, "ca.key", ca.key_pem()),
        );
        assert!(validate(&def("ca", &ca_cert, &ca_key)).is_ok());
        let (pem, key) = server_cert(30);
        let (cert, key) = (write(&dir, "s.pem", &pem), write(&dir, "s.key", &key));
        assert!(validate(&def("certificate", &cert, &key)).is_ok());
        // Not asked to use TLS, so the files are not read.
        let off = ListenerDef {
            client_tls: "off".into(),
            ..def("certificate", &dir.join("none"), &dir.join("none"))
        };
        assert!(validate(&off).is_ok());
    }

    #[test]
    fn explains_what_is_wrong_with_the_files() {
        let dir = dir("bad");
        let (pem, key) = server_cert(30);
        let (_, other_key) = server_cert(30);
        let cert = write(&dir, "s.pem", &pem);
        let check =
            |source, cert: &Path, key: &Path| validate(&def(source, cert, key)).unwrap_err();

        let mismatch = write(&dir, "other.key", &other_key);
        assert!(check("certificate", &cert, &mismatch).contains("does not match"));
        let missing = dir.join("missing.key");
        assert!(check("certificate", &cert, &missing).contains("Could not read"));
        assert!(check("certificate", &cert, Path::new("")).contains("Choose the private key"));
        let junk = write(&dir, "junk.pem", "not a certificate");
        assert!(!check("certificate", &junk, &write(&dir, "s.key", &key)).is_empty());

        let (old, old_key) = server_cert(-1);
        let (old, old_key) = (
            write(&dir, "old.pem", &old),
            write(&dir, "old.key", &old_key),
        );
        assert!(check("certificate", &old, &old_key).contains("expired"));

        let ca = Ca::generate().unwrap();
        let ca_cert = write(&dir, "ca.pem", ca.cert_pem());
        assert!(check("ca", &ca_cert, &mismatch).contains("does not belong"));
        assert!(check("ca", &ca_cert, &ca_cert).contains("Could not read the private key"));
        assert!(
            check("ca", &cert, &write(&dir, "s.key", &key)).contains("not a certificate authority")
        );
        assert!(check("pfx", &cert, &mismatch).contains("not a certificate source"));
    }

    #[test]
    fn ca_signed_certificates_cover_the_bind_address() {
        let dir = dir("ca-san");
        let ca = Ca::generate().unwrap();
        let (cert, key) = (
            write(&dir, "ca.pem", ca.cert_pem()),
            write(&dir, "ca.key", ca.key_pem()),
        );
        let lan = ListenerDef {
            bind_host: "0.0.0.0".into(),
            ..def("ca", &cert, &key)
        };
        assert!(
            client_tls(&CaStore::new(&dir, std::sync::Arc::new(NoKeys)), &lan)
                .unwrap()
                .is_some()
        );
    }

    struct NoKeys;

    impl crate::secrets::Secrets for NoKeys {
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            Err("not used".into())
        }

        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Err("not used".into())
        }

        fn place(&self) -> &'static str {
            "nowhere"
        }
    }
}
