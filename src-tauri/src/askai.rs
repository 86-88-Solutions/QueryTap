//! The desktop app's Ask AI key, in the OS keychain. The rest of Ask AI lives in querytap-askai.

pub use querytap_askai::*;

const SERVICE: &str = "QueryTap";
const ACCOUNT: &str = "Ask AI API key";

fn entry() -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new(SERVICE, ACCOUNT)
}

pub const KEYCHAIN_HINT: &str = "The OS keychain is not available, so the API key was not saved. \
On Linux, install and start a Secret Service such as GNOME Keyring or KWallet, then try again.";

fn keychain_error(e: &keyring::Error) -> String {
    format!("{KEYCHAIN_HINT} ({e})")
}

/// `Ok(None)` when no key is saved; `Err` carries the message to show when the keychain is down.
pub fn api_key() -> Result<Option<String>, String> {
    match entry().and_then(|e| e.get_password()) {
        Ok(key) => Ok(Some(key)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(keychain_error(&e)),
    }
}

pub fn set_api_key(key: &str) -> Result<(), String> {
    entry()
        .and_then(|e| e.set_password(key))
        .map_err(|e| keychain_error(&e))
}
