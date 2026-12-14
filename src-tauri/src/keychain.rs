use querytap_core::Secrets;

const SERVICE: &str = "QueryTap";

/// The OS keychain, under the "QueryTap" service.
pub struct Keychain;

impl Secrets for Keychain {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        match keyring::Entry::new(SERVICE, account).and_then(|e| e.get_password()) {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(unavailable(e)),
        }
    }

    fn set(&self, account: &str, value: &str) -> Result<(), String> {
        keyring::Entry::new(SERVICE, account)
            .and_then(|e| e.set_password(value))
            .map_err(unavailable)
    }

    fn place(&self) -> &'static str {
        "the OS keychain"
    }
}

fn unavailable(e: keyring::Error) -> String {
    format!("The OS keychain is not available: {e}")
}
