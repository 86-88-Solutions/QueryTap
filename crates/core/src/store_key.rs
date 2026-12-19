//! The capture store key in the desktop app: a random 256-bit key kept with the other secrets,
//! in the OS keychain.

use std::path::Path;

use querytap_store::{Key, Kind};

use crate::secrets::Secrets;

/// The account that holds the store key, as 64 hex digits.
pub const ACCOUNT: &str = "Capture store key";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The store is encrypted but its key is gone.
    #[error(
        "QueryTap can't find the key to your capture store in {0}. Without it the stored \
         queries can't be read."
    )]
    Lost(&'static str),
    #[error("{0}")]
    Secrets(String),
    #[error(transparent)]
    Store(#[from] querytap_store::Error),
}

/// The key to the store at `path`. Makes and saves one for a new store or a plain one from before
/// encryption, which [`querytap_store::prepare`] then encrypts.
pub fn get(secrets: &dyn Secrets, path: &Path) -> Result<Key, Error> {
    let saved = secrets.get(ACCOUNT).map_err(Error::Secrets)?;
    if let Some(key) = saved.as_deref().and_then(Key::from_hex) {
        return Ok(key);
    }
    match querytap_store::kind(path)? {
        Kind::Encrypted => Err(Error::Lost(secrets.place())),
        Kind::Missing | Kind::Plain => replace(secrets),
    }
}

/// Makes a new key and saves it in place of the old one.
pub fn replace(secrets: &dyn Secrets) -> Result<Key, Error> {
    let key = Key::random()?;
    secrets
        .set(ACCOUNT, &key.to_hex())
        .map_err(Error::Secrets)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Memory;

    #[test]
    fn makes_a_key_once_and_reports_a_lost_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("captures.db");
        let secrets = Memory::default();
        let key = get(&secrets, &path).unwrap();
        assert_eq!(get(&secrets, &path).unwrap(), key);

        querytap_store::Store::open(&path, &key).unwrap();
        let empty = Memory::default();
        assert!(matches!(get(&empty, &path), Err(Error::Lost("memory"))));
    }
}
