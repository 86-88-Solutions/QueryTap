//! The capture store key on a server: `QUERYTAP_STORE_KEY`, or a key file that only the server
//! user can read. A new or plain store gets a key file made for it; an encrypted store without a
//! key stops the server.

use std::path::{Path, PathBuf};

use querytap_store::{Key, Kind, Store};
use tracing::{info, warn};

use crate::Config;

pub const ENV: &str = "QUERYTAP_STORE_KEY";

/// Where a store key comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Env,
    File(PathBuf),
}

/// The key file named in the config, or `store.key` in the data folder.
pub fn key_file(config: &Config) -> PathBuf {
    config
        .store
        .key_file
        .clone()
        .unwrap_or_else(|| config.data_dir.join("store.key"))
}

fn new_file(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".new");
    name.into()
}

fn parse(text: &str, from: &str) -> Result<Key, String> {
    Key::from_hex(text).ok_or_else(|| {
        format!("{from} must hold 64 hex digits, such as the output of `openssl rand -hex 32`.")
    })
}

/// Finds the key for the store in `config.data_dir`, or makes a key file for a new or plain
/// store.
pub fn load(config: &Config, env: Option<String>) -> Result<(Key, Source), String> {
    if let Some(text) = env {
        return Ok((parse(&text, ENV)?, Source::Env));
    }
    let path = key_file(config);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            warn_if_shared(&path);
            return Ok((
                parse(&text, &path.display().to_string())?,
                Source::File(path),
            ));
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("Could not read {}: {e}", path.display()));
        }
        Err(_) => {}
    }
    let store = querytap_core::store_path(&config.data_dir);
    if querytap_store::kind(&store).map_err(|e| e.to_string())? == Kind::Encrypted {
        return Err(format!(
            "The capture store in {} is encrypted, and no key was given. Set {ENV}, or put the \
             key file at {} or name it in [store] key_file.",
            config.data_dir.display(),
            path.display(),
        ));
    }
    let key = Key::random().map_err(|e| e.to_string())?;
    write_key(&path, &key)?;
    warn!(
        "Wrote a new capture store key to {}. Back it up and keep it apart from store backups: \
         without it the store can't be read.",
        path.display()
    );
    Ok((key, Source::File(path)))
}

/// Writes a key file that only the owner can read.
fn write_key(path: &Path, key: &Key) -> Result<(), String> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(path)
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    writeln!(file, "{}", key.to_hex())
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}

#[cfg(unix)]
fn warn_if_shared(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::metadata(path)
        && meta.permissions().mode() & 0o077 != 0
    {
        warn!(
            "{} can be read by other users. Run chmod 600 on it.",
            path.display()
        );
    }
}

#[cfg(not(unix))]
fn warn_if_shared(_: &Path) {}

/// Loads the key and gets the store ready to open: finishes a key change that stopped halfway,
/// then encrypts a plain store from before 0.7.0.
pub fn prepare(config: &Config) -> Result<Key, String> {
    let (key, source) = load(config, std::env::var(ENV).ok())?;
    let path = querytap_core::store_path(&config.data_dir);
    let key = finish_rekey(&path, key, &source)?;
    let mut shown = None;
    let encrypted = querytap_store::prepare(&path, &key, |percent| {
        let step = percent / 10;
        if shown != Some(step) {
            shown = Some(step);
            info!("Encrypting the capture store: {percent}%");
        }
    })
    .map_err(|e| {
        format!(
            "Could not encrypt the store in {}: {e}",
            config.data_dir.display()
        )
    })?;
    if encrypted {
        info!("Encrypted the capture store and removed the plain copy.");
    }
    Ok(key)
}

/// If `querytapd store rekey` stopped after the store took the new key but before the key file
/// moved into place, the new key is in `<key file>.new`.
fn finish_rekey(path: &Path, key: Key, source: &Source) -> Result<Key, String> {
    let Source::File(file) = source else {
        return Ok(key);
    };
    let pending = new_file(file);
    if !pending.exists() {
        return Ok(key);
    }
    match Store::open(path, &key) {
        Ok(_) => {
            let _ = std::fs::remove_file(&pending);
            Ok(key)
        }
        Err(querytap_store::Error::WrongKey) => {
            let text = std::fs::read_to_string(&pending)
                .map_err(|e| format!("Could not read {}: {e}", pending.display()))?;
            let new = parse(&text, &pending.display().to_string())?;
            std::fs::rename(&pending, file)
                .map_err(|e| format!("Could not replace {}: {e}", file.display()))?;
            Ok(new)
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Opens the store for a command that runs next to the server, such as `querytapd backup`.
pub fn open(config: &Config) -> Result<Store, String> {
    let key = prepare(config)?;
    Store::open(&querytap_core::store_path(&config.data_dir), &key).map_err(open_error)
}

pub fn open_error(e: querytap_store::Error) -> String {
    match e {
        querytap_store::Error::WrongKey => {
            format!("The store key does not open the capture store. Check {ENV} or the key file.")
        }
        e => e.to_string(),
    }
}

/// What `querytapd store rekey` did.
pub enum Rekeyed {
    /// The new key is in this file.
    File(PathBuf),
    /// The key came from the environment, so the new one is for the caller to put there.
    Env(Key),
}

/// Re-encrypts the store with a new random key. The server must be stopped.
pub fn rekey(config: &Config) -> Result<Rekeyed, String> {
    let (key, source) = load(config, std::env::var(ENV).ok())?;
    let path = querytap_core::store_path(&config.data_dir);
    let key = finish_rekey(&path, key, &source)?;
    let store = Store::open(&path, &key).map_err(open_error)?;
    let new = Key::random().map_err(|e| e.to_string())?;
    let audit = |store: &Store| {
        store
            .audit(
                querytap_core::now_ms(),
                "querytapd store",
                "store.rekey",
                "",
                None,
            )
            .map_err(|e| e.to_string())
    };
    match source {
        Source::Env => {
            store.rekey(&new).map_err(|e| e.to_string())?;
            audit(&store)?;
            Ok(Rekeyed::Env(new))
        }
        Source::File(file) => {
            // The new key goes next to the old one first, so a stop at any point leaves a key
            // that opens the store.
            let pending = new_file(&file);
            write_key(&pending, &new)?;
            store.rekey(&new).map_err(|e| e.to_string())?;
            audit(&store)?;
            drop(store);
            std::fs::rename(&pending, &file)
                .map_err(|e| format!("Could not replace {}: {e}", file.display()))?;
            Ok(Rekeyed::File(file))
        }
    }
}

/// Overwrites the store, its journals and the key file. The server must be stopped. The next
/// start makes a new, empty store with a new key. Returns whether the key came from the
/// environment, where the caller must replace it.
pub fn wipe(config: &Config) -> Result<bool, String> {
    let path = querytap_core::store_path(&config.data_dir);
    for suffix in ["", "-wal", "-shm", ".plain", ".encrypting"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let file = PathBuf::from(name);
        querytap_store::wipe(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    let file = key_file(config);
    for key in [new_file(&file), file] {
        querytap_store::wipe(&key).map_err(|e| format!("{}: {e}", key.display()))?;
    }
    Ok(std::env::var(ENV).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(dir: &Path) -> Config {
        Config {
            data_dir: dir.to_owned(),
            ..Config::default()
        }
    }

    #[test]
    fn makes_a_key_file_for_a_new_store() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let (key, source) = load(&config, None).unwrap();
        assert_eq!(source, Source::File(dir.path().join("store.key")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("store.key"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(load(&config, None).unwrap().0, key);
    }

    #[test]
    fn env_key_wins_and_must_be_hex() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let hex = "ab".repeat(32);
        let (key, source) = load(&config, Some(hex.clone())).unwrap();
        assert_eq!((key.to_hex(), source), (hex, Source::Env));
        assert!(load(&config, Some("secret".into())).is_err());
        assert!(!dir.path().join("store.key").exists());
    }

    #[test]
    fn refuses_an_encrypted_store_without_a_key() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        open(&config).unwrap();
        std::fs::remove_file(dir.path().join("store.key")).unwrap();
        let error = load(&config, None).unwrap_err();
        assert!(error.contains("encrypted, and no key was given"), "{error}");
    }

    #[test]
    fn rekey_replaces_the_key_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let old = prepare(&config).unwrap();
        open(&config).unwrap();
        let Rekeyed::File(file) = rekey(&config).unwrap() else {
            panic!("expected a key file");
        };
        let new = load(&config, None).unwrap().0;
        assert_ne!(new, old);
        assert_eq!(file, dir.path().join("store.key"));
        assert!(!new_file(&file).exists());
        open(&config).unwrap();
    }

    #[test]
    fn finishes_a_rekey_that_stopped_before_the_key_file_moved() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let old = prepare(&config).unwrap();
        let path = querytap_core::store_path(dir.path());
        let new = Key::random().unwrap();
        Store::open(&path, &old).unwrap().rekey(&new).unwrap();
        write_key(&new_file(&key_file(&config)), &new).unwrap();
        assert_eq!(prepare(&config).unwrap(), new);
        assert_eq!(load(&config, None).unwrap().0, new);
    }

    #[test]
    fn wipe_removes_the_store_and_its_key_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let (key, _) = load(&config, None).unwrap();
        let path = querytap_core::store_path(dir.path());
        Store::open(&path, &key).unwrap();
        assert!(path.exists());
        wipe(&config).unwrap();
        assert!(!path.exists());
        assert!(!dir.path().join("store.key").exists());
        let (fresh, _) = load(&config, None).unwrap();
        assert_ne!(fresh, key, "a new store gets a new key");
    }
}
