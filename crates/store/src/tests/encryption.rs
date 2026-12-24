use std::path::Path;

use super::*;

const SECRET: &str = "select * from payroll where name = 'marker-7f3a'";

fn other_key() -> Key {
    Key::from_hex(&"cd".repeat(32)).unwrap()
}

fn contains(path: &Path, needle: &str) -> bool {
    std::fs::read(path)
        .map(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes()))
        .unwrap_or(false)
}

fn suffixed(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// A store as 0.6.0 and earlier wrote it: plain SQLite, WAL mode.
fn plain_store(path: &Path, queries: u64) {
    let conn = Connection::open(path).unwrap();
    conn.pragma_update(None, "journal_mode", "wal").unwrap();
    let mut store = Store::init(conn, false).unwrap();
    let mut events = vec![opened(1)];
    events.extend((0..queries).map(|i| query(1, i, SECRET)));
    store.insert(&events).unwrap();
}

#[test]
fn key_round_trips_through_hex() {
    let key = Key::random().unwrap();
    assert_eq!(Key::from_hex(&format!("{}\n", key.to_hex())), Some(key));
    assert_eq!(Key::from_hex("not a key"), None);
    assert_eq!(Key::from_hex(&"zz".repeat(32)), None);
    assert_ne!(Key::random().unwrap(), Key::random().unwrap());
}

#[test]
fn store_and_wal_hold_no_sql_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    let mut store = Store::open(&path, &test_key()).unwrap();
    store.insert(&[opened(1), query(1, 1, SECRET)]).unwrap();
    assert!(store.encrypted());
    // While the store is open the new rows sit in the WAL.
    assert!(suffixed(&path, "-wal").exists());
    assert!(!contains(&suffixed(&path, "-wal"), "marker-7f3a"));
    assert!(!contains(&path, "marker-7f3a"));
    drop(store);
    assert!(!contains(&path, "marker-7f3a"));
    assert_eq!(kind(&path).unwrap(), Kind::Encrypted);
}

#[test]
fn wrong_key_does_not_open_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    Store::open(&path, &test_key()).unwrap();
    assert!(matches!(
        Store::open(&path, &other_key()),
        Err(Error::WrongKey)
    ));
}

#[test]
fn encrypts_a_plain_store_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    plain_store(&path, 500);
    assert_eq!(kind(&path).unwrap(), Kind::Plain);

    let mut seen = Vec::new();
    assert!(prepare(&path, &test_key(), |p| seen.push(p)).unwrap());
    assert_eq!(seen.first(), Some(&0));
    assert_eq!(kind(&path).unwrap(), Kind::Encrypted);
    for leftover in [".plain", ".encrypting", "-wal", "-shm", ".plain-wal"] {
        assert!(
            !suffixed(&path, leftover).exists(),
            "{leftover} left behind"
        );
    }
    assert!(!contains(&path, "marker-7f3a"));

    let copied: i64 = crate::encryption::open(&path, &test_key())
        .unwrap()
        .pragma_query_value(None, "auto_vacuum", |r| r.get(0))
        .unwrap();
    assert_eq!(
        copied, 2,
        "the copy can return space without another rewrite"
    );
    let store = Store::open(&path, &test_key()).unwrap();
    assert_eq!(store.usage().unwrap().queries, 500);
    assert_eq!(store.queries(&latest(1)).unwrap()[0].sql.as_ref(), SECRET);
    drop(store);
    assert!(!prepare(&path, &test_key(), |_| {}).unwrap());
}

#[test]
fn finishes_an_upgrade_that_stopped_after_the_swap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    let plain = suffixed(&path, ".plain");
    plain_store(&plain, 3);
    Store::open(&path, &test_key()).unwrap();
    assert!(!prepare(&path, &test_key(), |_| {}).unwrap());
    assert!(!plain.exists());
}

#[test]
fn redoes_an_upgrade_that_stopped_before_the_swap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    plain_store(&path, 3);
    std::fs::write(suffixed(&path, ".encrypting"), b"half a copy").unwrap();
    assert!(prepare(&path, &test_key(), |_| {}).unwrap());
    let store = Store::open(&path, &test_key()).unwrap();
    assert_eq!(store.usage().unwrap().queries, 3);
}

#[test]
fn redoes_an_upgrade_that_stopped_between_the_renames() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    plain_store(&suffixed(&path, ".plain"), 3);
    assert!(prepare(&path, &test_key(), |_| {}).unwrap());
    let store = Store::open(&path, &test_key()).unwrap();
    assert_eq!(store.usage().unwrap().queries, 3);
}

#[test]
fn rekey_swaps_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    let mut store = Store::open(&path, &test_key()).unwrap();
    store.insert(&[opened(1), query(1, 1, SECRET)]).unwrap();
    store.rekey(&other_key()).unwrap();
    store.insert(&[query(1, 2, SECRET)]).unwrap();
    drop(store);
    assert!(matches!(
        Store::open(&path, &test_key()),
        Err(Error::WrongKey)
    ));
    let store = Store::open(&path, &other_key()).unwrap();
    assert_eq!(store.usage().unwrap().queries, 2);
    assert!(!contains(&path, "marker-7f3a"));
}

#[test]
fn backups_stay_encrypted_with_the_same_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    let copy = dir.path().join("backup.db");
    let mut store = Store::open(&path, &test_key()).unwrap();
    store.insert(&[opened(1), query(1, 1, SECRET)]).unwrap();
    store.backup(&copy).unwrap();
    assert_eq!(kind(&copy).unwrap(), Kind::Encrypted);
    assert!(!contains(&copy, "marker-7f3a"));
    let restored = Store::open(&copy, &test_key()).unwrap();
    assert_eq!(restored.usage().unwrap().queries, 1);
}

#[test]
fn wipe_removes_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    std::fs::write(&path, SECRET).unwrap();
    wipe(&path).unwrap();
    assert!(!path.exists());
    wipe(&path).unwrap();
}
