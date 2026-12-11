use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use querytap_ca::Ca;
use querytap_proxy::{ClientTls, ClientTlsMode};
use serde::Serialize;

const SERVICE: &str = "QueryTap";
const ACCOUNT: &str = "local CA private key";

/// Where the CA private key lives. The OS keychain in the app, memory in tests.
pub trait Keys: Send + Sync {
    fn load(&self) -> Result<Option<String>, String>;
    fn save(&self, key: &str) -> Result<(), String>;
}

pub struct Keychain;

impl Keychain {
    fn entry() -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, ACCOUNT).map_err(keychain_error)
    }
}

impl Keys for Keychain {
    fn load(&self) -> Result<Option<String>, String> {
        match Self::entry()?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error(e)),
        }
    }

    fn save(&self, key: &str) -> Result<(), String> {
        Self::entry()?.set_password(key).map_err(keychain_error)
    }
}

fn keychain_error(e: keyring::Error) -> String {
    format!("The OS keychain is not available: {e}")
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CaStatus {
    pub name: String,
    pub fingerprint: String,
    /// Seconds since the Unix epoch.
    pub expires: i64,
    pub cert_path: String,
    /// Whether the system trust store holds this CA.
    pub trusted: bool,
}

#[derive(Debug, Serialize)]
pub struct Export {
    pub path: String,
    /// Set for a Java truststore, which needs one to open.
    pub password: Option<String>,
}

fn random_password() -> Result<String, String> {
    const ALPHABET: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes
        .iter()
        .map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char)
        .collect())
}

/// The local CA: certificate in the app data folder, private key in the keychain.
pub struct CaStore {
    cert_path: PathBuf,
    keys: Box<dyn Keys>,
    cached: Mutex<Option<Ca>>,
}

impl CaStore {
    pub fn new(dir: &Path, keys: Box<dyn Keys>) -> Self {
        Self {
            cert_path: dir.join("local-ca.pem"),
            keys,
            cached: Mutex::default(),
        }
    }

    fn load(&self) -> Result<Option<Ca>, String> {
        let mut cached = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        if cached.is_none() {
            let Ok(cert) = fs::read_to_string(&self.cert_path) else {
                return Ok(None);
            };
            let key = self
                .keys
                .load()?
                .ok_or("The CA private key is missing from the OS keychain. Regenerate the CA.")?;
            *cached = Some(Ca::from_pem(cert, key).map_err(|e| e.to_string())?);
        }
        Ok(cached.clone())
    }

    /// Replaces the CA. Certificates signed by the old one stop working.
    pub fn regenerate(&self) -> Result<Ca, String> {
        let ca = Ca::generate().map_err(|e| e.to_string())?;
        self.keys.save(ca.key_pem())?;
        if let Some(dir) = self.cert_path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        fs::write(&self.cert_path, ca.cert_pem()).map_err(|e| e.to_string())?;
        *self.cached.lock().unwrap_or_else(|e| e.into_inner()) = Some(ca.clone());
        Ok(ca)
    }

    pub fn ensure(&self) -> Result<Ca, String> {
        match self.load()? {
            Some(ca) => Ok(ca),
            None => self.regenerate(),
        }
    }

    pub fn status(&self) -> Result<Option<CaStatus>, String> {
        let Some(ca) = self.load()? else {
            return Ok(None);
        };
        let info = ca.info().map_err(|e| e.to_string())?;
        Ok(Some(CaStatus {
            trusted: self.is_trusted(&info.serial),
            name: info.name,
            fingerprint: info.fingerprint,
            expires: info.expires,
            cert_path: self.cert_path.display().to_string(),
        }))
    }

    /// A fresh certificate for a listener. Creates the CA on first use.
    pub fn client_tls(&self, mode: ClientTlsMode) -> Result<Option<ClientTls>, String> {
        if mode == ClientTlsMode::Off {
            return Ok(None);
        }
        let leaf = self.ensure()?.issue_loopback().map_err(|e| e.to_string())?;
        ClientTls::new(mode, leaf.cert, leaf.key)
            .map(Some)
            .map_err(|e| e.to_string())
    }

    /// Writes the CA certificate (`pem`) or a Java truststore (`jks`) into `dir`.
    pub fn export(&self, format: &str, dir: &Path) -> Result<Export, String> {
        let ca = self.ensure()?;
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let mut password = None;
        let (name, bytes) = match format {
            "pem" => ("querytap-local-ca.pem", ca.cert_pem().as_bytes().to_vec()),
            "jks" => {
                let secret = random_password()?;
                let bytes = ca.java_truststore(&secret).map_err(|e| e.to_string())?;
                password = Some(secret);
                ("querytap-local-ca.jks", bytes)
            }
            other => return Err(format!("{other} is not an export format.")),
        };
        let path = dir.join(name);
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
        Ok(Export {
            path: path.display().to_string(),
            password,
        })
    }

    /// Adds the CA to the system trust store. The OS asks for administrator rights.
    pub fn trust(&self, how: Elevation) -> Result<(), String> {
        self.ensure()?;
        run(store::trust(&self.cert_path, how), "add the CA")
    }

    /// Removes the CA from the system trust store.
    pub fn untrust(&self, how: Elevation) -> Result<(), String> {
        let serial = self.ensure()?.info().map_err(|e| e.to_string())?.serial;
        run(
            store::untrust(&self.cert_path, &serial, how),
            "remove the CA",
        )
    }

    fn is_trusted(&self, serial: &str) -> bool {
        store::is_trusted(&self.cert_path, serial)
    }
}

/// How a command that needs administrator rights gets them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    /// Ask the user through the OS prompt.
    Prompt,
    /// Use `sudo`. For unattended runs such as CI, on macOS and Linux.
    #[cfg_attr(windows, allow(dead_code))]
    Sudo,
}

fn run(mut command: Command, what: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|e| format!("Could not start the command to {what}: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let text = text.trim();
    Err(if text.is_empty() {
        format!("Could not {what}. Administrator approval was declined or failed.")
    } else {
        format!("Could not {what}: {text}")
    })
}

#[cfg(unix)]
fn quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

#[cfg(unix)]
fn sudo(script: &str) -> Command {
    let mut command = Command::new("sudo");
    command.args(["sh", "-c", script]);
    command
}

#[cfg(target_os = "macos")]
mod store {
    use super::*;

    const KEYCHAIN: &str = "/Library/Keychains/System.keychain";

    fn elevate(script: String, how: Elevation) -> Command {
        if how == Elevation::Sudo {
            return sudo(&script);
        }
        let mut command = Command::new("osascript");
        command.args([
            "-e",
            &format!("do shell script \"{script}\" with administrator privileges"),
        ]);
        command
    }

    pub fn trust(cert: &Path, how: Elevation) -> Command {
        let script = format!(
            "security add-trusted-cert -d -r trustRoot -k {KEYCHAIN} {}",
            quote(cert)
        );
        elevate(script, how)
    }

    pub fn untrust(cert: &Path, _: &str, how: Elevation) -> Command {
        let script = format!(
            "security remove-trusted-cert -d {}; security delete-certificate -c 'QueryTap local CA' {KEYCHAIN}",
            quote(cert)
        );
        elevate(script, how)
    }

    pub fn is_trusted(cert: &Path, _: &str) -> bool {
        let squash = |s: &str| s.split_whitespace().collect::<String>();
        let Ok(ours) = std::fs::read_to_string(cert) else {
            return false;
        };
        Command::new("security")
            .args([
                "find-certificate",
                "-a",
                "-c",
                "QueryTap local CA",
                "-p",
                KEYCHAIN,
            ])
            .output()
            .is_ok_and(|o| squash(&String::from_utf8_lossy(&o.stdout)).contains(&squash(&ours)))
    }
}

#[cfg(windows)]
mod store {
    use super::*;

    fn elevate(arguments: String) -> Command {
        let script = format!(
            "$p = Start-Process certutil -ArgumentList '{}' -Verb RunAs -Wait -PassThru -WindowStyle Hidden; exit $p.ExitCode",
            arguments.replace('\'', "''")
        );
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-Command", &script]);
        command
    }

    pub fn trust(cert: &Path, _: Elevation) -> Command {
        elevate(format!("-addstore -f Root \"{}\"", cert.display()))
    }

    pub fn untrust(_: &Path, serial: &str, _: Elevation) -> Command {
        elevate(format!("-delstore Root {serial}"))
    }

    pub fn is_trusted(_: &Path, serial: &str) -> bool {
        Command::new("certutil")
            .args(["-store", "Root", serial])
            .output()
            .is_ok_and(|o| o.status.success())
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod store {
    use super::*;

    const DEBIAN: &str = "/usr/local/share/ca-certificates/querytap-local-ca.crt";
    const FEDORA: &str = "/etc/pki/ca-trust/source/anchors/querytap-local-ca.pem";

    fn fedora() -> bool {
        Path::new("/etc/pki/ca-trust/source/anchors").is_dir()
    }

    fn elevate(script: String, how: Elevation) -> Command {
        if how == Elevation::Sudo {
            return sudo(&script);
        }
        let mut command = Command::new("pkexec");
        command.args(["sh", "-c", &script]);
        command
    }

    pub fn trust(cert: &Path, how: Elevation) -> Command {
        let cert = quote(cert);
        let script = if fedora() {
            format!("cp {cert} {FEDORA} && update-ca-trust")
        } else {
            format!("cp {cert} {DEBIAN} && update-ca-certificates")
        };
        elevate(script, how)
    }

    pub fn untrust(_: &Path, _: &str, how: Elevation) -> Command {
        let script = if fedora() {
            format!("rm -f {FEDORA} && update-ca-trust")
        } else {
            format!("rm -f {DEBIAN} && update-ca-certificates --fresh")
        };
        elevate(script, how)
    }

    pub fn is_trusted(cert: &Path, _: &str) -> bool {
        [DEBIAN, FEDORA]
            .iter()
            .any(|p| std::fs::read(p).is_ok_and(|b| std::fs::read(cert).is_ok_and(|c| b == c)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Memory(Mutex<Option<String>>);

    impl Keys for Memory {
        fn load(&self) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn save(&self, key: &str) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(key.into());
            Ok(())
        }
    }

    fn store(dir: &Path) -> CaStore {
        CaStore::new(dir, Box::<Memory>::default())
    }

    #[test]
    fn creates_the_ca_on_first_use_and_keeps_it() {
        let dir = tempdir("create");
        let store = store(&dir);
        assert_eq!(store.status().unwrap(), None);
        assert!(store.client_tls(ClientTlsMode::Off).unwrap().is_none());
        assert_eq!(store.status().unwrap(), None);
        assert!(store.client_tls(ClientTlsMode::Allow).unwrap().is_some());
        let first = store.status().unwrap().unwrap();
        assert!(dir.join("local-ca.pem").exists());
        assert_eq!(store.status().unwrap().unwrap(), first);
    }

    #[test]
    fn regenerating_replaces_the_ca() {
        let store = store(&tempdir("regenerate"));
        store.ensure().unwrap();
        let before = store.status().unwrap().unwrap().fingerprint;
        store.regenerate().unwrap();
        assert_ne!(store.status().unwrap().unwrap().fingerprint, before);
    }

    #[test]
    fn reports_a_missing_key() {
        let dir = tempdir("missing-key");
        store(&dir).ensure().unwrap();
        let err = store(&dir).status().unwrap_err();
        assert!(err.contains("missing from the OS keychain"), "{err}");
    }

    #[test]
    fn exports_pem_and_truststore() {
        let dir = tempdir("export");
        let store = store(&dir);
        let pem = store.export("pem", &dir.join("out")).unwrap();
        assert!(
            fs::read_to_string(&pem.path)
                .unwrap()
                .starts_with("-----BEGIN CERTIFICATE")
        );
        assert_eq!(pem.password, None);
        let jks = store.export("jks", &dir.join("out")).unwrap();
        assert_eq!(jks.password.as_ref().map(String::len), Some(12));
        assert_eq!(fs::read(&jks.path).unwrap()[..4], [0xFE, 0xED, 0xFE, 0xED]);
        assert!(store.export("p12", &dir).is_err());
    }

    /// Changes the real system trust store, so CI runs it on throwaway runners only.
    #[test]
    #[ignore = "changes the system trust store and needs administrator rights"]
    fn trusts_and_untrusts_in_the_system_store() {
        let store = store(&tempdir("system-trust"));
        let serial = store.ensure().unwrap().info().unwrap().serial;
        assert!(!store.is_trusted(&serial));
        store.trust(Elevation::Sudo).unwrap();
        assert!(store.is_trusted(&serial), "the CA is not in the store");
        assert!(store.status().unwrap().unwrap().trusted);
        store.untrust(Elevation::Sudo).unwrap();
        assert!(!store.is_trusted(&serial), "the CA is still in the store");
    }

    fn tempdir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("querytap-ca-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }
}
