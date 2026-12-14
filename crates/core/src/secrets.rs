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
