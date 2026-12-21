//! `querytapd cert`: client certificates for mutual TLS, signed by the server's CA.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use querytap_core::ca::CaStore;
use querytap_core::secrets::Files;
use querytap_store::Store;

const ACTOR: &str = "querytapd cert";

/// A certificate just written to a PKCS#12 file.
pub struct Issued {
    pub file: PathBuf,
    pub name: String,
    pub serial: String,
    /// Set when the password was made here, to show once.
    pub generated_password: Option<String>,
}

/// The server's CA, the one `self_signed = true` and client certificates use.
pub fn ca(data_dir: &Path) -> CaStore {
    CaStore::new(data_dir, Arc::new(Files::new(data_dir.join("secrets")))).for_server()
}

/// Signs a client certificate for `name` and writes it, its key and the CA to a PKCS#12 file
/// protected by `password`, or by a new random one.
pub fn issue(
    data_dir: &Path,
    store: &Store,
    name: &str,
    days: u32,
    out: Option<PathBuf>,
    password: Option<String>,
    now_ms: u64,
) -> Result<Issued, String> {
    if days == 0 {
        return Err("A certificate must last at least one day.".into());
    }
    let ca = ca(data_dir).ensure()?;
    let cert = ca
        .issue_client(name, i64::from(days))
        .map_err(|e| e.to_string())?;
    let (password, generated) = match password {
        Some(password) => (password, None),
        None => {
            let password = crate::auth::base62()?;
            (password.clone(), Some(password))
        }
    };
    if password.len() < 12 {
        return Err("Use a password of 12 characters or more.".into());
    }
    let file = out.unwrap_or_else(|| PathBuf::from(format!("{}.p12", file_name(&cert.name))));
    let data = querytap_ca::pkcs12(&cert, &ca.cert_der().map_err(|e| e.to_string())?, &password)
        .map_err(|e| e.to_string())?;
    crate::write_private(&file, &data)
        .map_err(|e| format!("Could not write {}: {e}", file.display()))?;
    let expires_ms = u64::try_from(cert.expires).unwrap_or(0) * 1000;
    store
        .add_client_cert(&cert.serial, &cert.name, now_ms, expires_ms)
        .map_err(|e| e.to_string())?;
    let detail = format!("{} (serial {})", cert.name, cert.serial);
    store
        .audit(now_ms, ACTOR, "cert.issue", &detail, None)
        .map_err(|e| e.to_string())?;
    Ok(Issued {
        file,
        name: cert.name,
        serial: cert.serial,
        generated_password: generated,
    })
}

/// Blocks a certificate by serial. Returns its name, empty for one this server did not issue.
pub fn revoke(store: &Store, serial: &str, now_ms: u64) -> Result<String, String> {
    let name = store
        .revoke_client_cert(serial, now_ms)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Certificate {serial} is already revoked."))?;
    let detail = format!(
        "{} (serial {})",
        if name.is_empty() { "unknown" } else { &name },
        serial.trim().replace(':', "").to_uppercase()
    );
    store
        .audit(now_ms, ACTOR, "cert.revoke", &detail, None)
        .map_err(|e| e.to_string())?;
    Ok(name)
}

/// A file name from a certificate name: letters, digits, `-` and `_`.
fn file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.trim_matches('-').is_empty() {
        "client".into()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_and_revokes_with_audit_entries() {
        let dir = std::env::temp_dir().join(format!("querytapd-certs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open_in_memory().unwrap();
        let out = dir.join("laptop.p12");
        let issued = issue(&dir, &store, "alice laptop", 30, Some(out.clone()), None, 5).unwrap();
        let password = issued.generated_password.unwrap();
        let identity = querytap_ca::read_pkcs12(&std::fs::read(&out).unwrap(), &password).unwrap();
        assert_eq!(
            querytap_ca::client_id(&identity.chain[0]).unwrap().serial,
            issued.serial
        );
        assert_eq!(store.client_certs().unwrap()[0].name, "alice laptop");
        assert_eq!(revoke(&store, &issued.serial, 6).unwrap(), "alice laptop");
        assert!(revoke(&store, &issued.serial, 7).is_err());
        let actions: Vec<_> = store
            .audit_log(None, 10, None)
            .unwrap()
            .into_iter()
            .map(|e| e.action)
            .collect();
        assert_eq!(actions, ["cert.revoke", "cert.issue"]);
        assert!(issue(&dir, &store, "x", 30, Some(out), Some("short".into()), 5).is_err());
        assert_eq!(file_name("alice laptop"), "alice-laptop");
        assert_eq!(file_name("//"), "client");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
