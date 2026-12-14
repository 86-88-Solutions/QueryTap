//! Where passwords and private keys are kept: the OS keychain in the desktop app, other stores
//! elsewhere. Values are looked up by account name, so every store keeps the same names.

use std::collections::HashMap;
use std::sync::Mutex;

pub trait Secrets: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, value: &str) -> Result<(), String>;
    /// Where the values live, for error messages, such as "the OS keychain".
    fn place(&self) -> &'static str;
}

/// Keeps values in memory only, for tests and short runs.
#[derive(Default)]
pub struct Memory(Mutex<HashMap<String, String>>);

impl Secrets for Memory {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(lock(&self.0).get(account).cloned())
    }

    fn set(&self, account: &str, value: &str) -> Result<(), String> {
        lock(&self.0).insert(account.into(), value.into());
        Ok(())
    }

    fn place(&self) -> &'static str {
        "memory"
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The account that holds the EXPLAIN login password of a listener.
pub fn explain_account(listener: u64) -> String {
    format!("EXPLAIN login, listener {listener}")
}

/// One file per value in a folder that only the owner can read, for servers without a keychain.
pub struct Files {
    dir: std::path::PathBuf,
}

impl Files {
    pub fn new(dir: impl Into<std::path::PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, account: &str) -> std::path::PathBuf {
        let name: String = account
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let name = name
            .split('-')
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        self.dir.join(name)
    }
}

impl Secrets for Files {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        match std::fs::read_to_string(self.path(account)) {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!(
                "Could not read a secret from {}: {e}",
                self.dir.display()
            )),
        }
    }

    fn set(&self, account: &str, value: &str) -> Result<(), String> {
        let fail =
            |e: std::io::Error| format!("Could not save a secret in {}: {e}", self.dir.display());
        private_dir(&self.dir).map_err(fail)?;
        let path = self.path(account);
        let tmp = path.with_extension("tmp");
        write_private(&tmp, value).map_err(fail)?;
        std::fs::rename(&tmp, &path).map_err(fail)
    }

    fn place(&self) -> &'static str {
        "the secrets folder"
    }
}

#[cfg(unix)]
fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

#[cfg(unix)]
fn write_private(path: &std::path::Path, value: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?
        .write_all(value.as_bytes())
}

#[cfg(not(unix))]
fn write_private(path: &std::path::Path, value: &str) -> std::io::Result<()> {
    std::fs::write(path, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_keep_values_by_account() {
        let dir = std::env::temp_dir().join(format!("querytap-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = Files::new(&dir);
        let account = explain_account(3);
        assert_eq!(files.get(&account).unwrap(), None);
        files.set(&account, "first").unwrap();
        files.set(&account, "second").unwrap();
        assert_eq!(files.get(&account).unwrap().as_deref(), Some("second"));
        assert!(dir.join("explain-login-listener-3").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&dir.join("explain-login-listener-3")), 0o600);
        }
    }
}
