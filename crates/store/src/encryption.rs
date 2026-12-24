//! Encryption at rest: every store file is a SQLCipher database (AES-256, page level, WAL
//! included) opened with a random 256-bit key. Stores from before 0.7.0 are plain SQLite files;
//! [`prepare`] copies them into an encrypted file once and removes the plain copy.

use std::fmt;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::{Error, Result};

/// The first bytes of every plain SQLite file. An encrypted file starts with random bytes.
const PLAIN_HEADER: &[u8; 16] = b"SQLite format 3\0";

/// A 256-bit store key. Its text form is 64 hex digits.
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl Key {
    /// A new key from the OS random source.
    pub fn random() -> Result<Self> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes)
            .map_err(|e| std::io::Error::other(format!("no random source: {e}")))?;
        Ok(Self(bytes))
    }

    /// Reads 64 hex digits. Surrounding whitespace, such as a newline at the end of a key file,
    /// is ignored.
    pub fn from_hex(text: &str) -> Option<Self> {
        let text = text.trim().as_bytes();
        if text.len() != 64 {
            return None;
        }
        let mut bytes = [0; 32];
        for (byte, pair) in bytes.iter_mut().zip(text.chunks(2)) {
            let pair = std::str::from_utf8(pair).ok()?;
            *byte = u8::from_str_radix(pair, 16).ok()?;
        }
        Some(Self(bytes))
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The SQLCipher raw key literal, which skips key derivation.
    fn literal(&self) -> String {
        format!("\"x'{}'\"", self.to_hex())
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(..)")
    }
}

/// What a store file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// No file yet, or an empty one.
    Missing,
    /// A plain SQLite file from before encryption.
    Plain,
    Encrypted,
}

/// Looks at the first bytes of `path` to tell a plain store from an encrypted one.
pub fn kind(path: &Path) -> Result<Kind> {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Kind::Missing),
        Err(e) => return Err(e.into()),
    };
    let mut header = [0; 16];
    let mut read = 0;
    while read < header.len() {
        match file.read(&mut header[read..])? {
            0 => break,
            n => read += n,
        }
    }
    Ok(match read {
        0 => Kind::Missing,
        16 if &header == PLAIN_HEADER => Kind::Plain,
        _ => Kind::Encrypted,
    })
}

/// Opens an encrypted store file, or creates one. Fails with [`Error::WrongKey`] if `key`
/// doesn't open it.
pub(crate) fn open(path: &Path, key: &Key) -> Result<Connection> {
    let conn = Connection::open(path)?;
    // Benchmark builds only: measures what encryption costs. Release builds never enable it.
    if cfg!(feature = "bench-plain") {
        tracing::warn!("This build is for benchmarks: the capture store is not encrypted.");
        return Ok(conn);
    }
    unlock(&conn, "main", key)?;
    Ok(conn)
}

/// Lets the store return free pages to the OS a few at a time. A new store only needs the
/// setting. One made without it is rewritten here once, before it takes captures.
pub(crate) fn use_incremental_vacuum(conn: &Connection) -> Result<()> {
    const INCREMENTAL: i64 = 2;
    let mode: i64 = conn.pragma_query_value(None, "auto_vacuum", |r| r.get(0))?;
    if mode != INCREMENTAL {
        conn.execute_batch("pragma auto_vacuum = incremental; vacuum;")?;
    }
    Ok(())
}

fn unlock(conn: &Connection, schema: &str, key: &Key) -> Result<()> {
    // QueryTap reports a wrong key itself; SQLCipher would also print it to stderr.
    conn.query_row("pragma cipher_log_level = none", [], |_| Ok(()))
        .optional()?;
    conn.execute_batch(&format!("pragma {schema}.key = {};", key.literal()))?;
    // SQLCipher checks the key on the first read.
    match conn.query_row(
        &format!("select count(*) from {schema}.sqlite_master"),
        [],
        |r| r.get::<_, i64>(0),
    ) {
        Ok(_) => Ok(()),
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::NotADatabase =>
        {
            Err(Error::WrongKey)
        }
        Err(e) => Err(e.into()),
    }
}

/// Where an upgrade writes the encrypted copy before it replaces the store.
fn encrypting(path: &Path) -> PathBuf {
    with_suffix(path, ".encrypting")
}

/// Where the plain store waits between the swap and its removal.
fn plain(path: &Path) -> PathBuf {
    with_suffix(path, ".plain")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Gets `path` ready to open with `key`: finishes or undoes an upgrade that stopped halfway,
/// then encrypts a plain store. `progress` gets the percent copied while that runs.
///
/// Returns true if it encrypted a plain store.
pub fn prepare(path: &Path, key: &Key, progress: impl FnMut(u8)) -> Result<bool> {
    if cfg!(feature = "bench-plain") {
        return Ok(false);
    }
    let encrypting = encrypting(path);
    if encrypting.exists() {
        // An upgrade stopped before the swap. The store is still the plain file.
        remove_with_journals(&encrypting)?;
    }
    let plain = plain(path);
    if plain.exists() {
        if kind(path)? == Kind::Encrypted {
            // The swap happened; only the removal of the plain copy is left.
            wipe_with_journals(&plain)?;
        } else {
            // Stopped between the two renames.
            std::fs::rename(&plain, path)?;
        }
    }
    if kind(path)? != Kind::Plain {
        return Ok(false);
    }
    encrypt(path, key, progress)?;
    Ok(true)
}

/// Copies the plain store at `path` into an encrypted file, checks the copy, swaps the two and
/// overwrites the plain one before removing it. Any failure before the swap leaves the plain
/// store in place.
fn encrypt(path: &Path, key: &Key, mut progress: impl FnMut(u8)) -> Result<()> {
    let target = encrypting(path);
    {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        // Fold the WAL into the file and leave no WAL behind, so the plain file is all there is.
        conn.query_row("pragma wal_checkpoint(truncate)", [], |_| Ok(()))?;
        conn.pragma_update(None, "journal_mode", "delete")?;
        let total = std::fs::metadata(path)?.len().max(1);
        let target_text = target.to_str().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the store path is not UTF-8",
            )
        })?;
        conn.execute(
            &format!("attach database ?1 as encrypted key {}", key.literal()),
            [target_text],
        )?;
        conn.execute_batch("pragma encrypted.auto_vacuum = incremental;")?;
        progress(0);
        // The copy runs on its own thread while this one reports how much of it is written.
        let (conn, copied) = std::thread::scope(|scope| {
            let copy = scope.spawn(move || {
                let copied = conn
                    .query_row("select sqlcipher_export('encrypted')", [], |_| Ok(()))
                    .and_then(|()| {
                        let version: i64 =
                            conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
                        conn.pragma_update(Some("encrypted"), "user_version", version)
                    });
                (conn, copied)
            });
            let mut last = 0;
            while !copy.is_finished() {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let written = std::fs::metadata(&target).map_or(0, |m| m.len());
                let percent = (written.saturating_mul(100) / total).min(99) as u8;
                if percent > last {
                    last = percent;
                    progress(percent);
                }
            }
            copy.join().expect("the store copy panicked")
        });
        let checked = copied.map_err(Error::from).and_then(|()| same_rows(&conn));
        conn.execute("detach database encrypted", [])
            .map_err(Error::from)
            .and(checked)
            .inspect_err(|_| {
                let _ = remove_with_journals(&target);
            })?;
    }
    let plain = plain(path);
    std::fs::rename(path, &plain)?;
    std::fs::rename(&target, path)?;
    wipe_with_journals(&plain)?;
    Ok(())
}

/// Checks that every table has as many rows in the encrypted copy as in the plain store.
fn same_rows(conn: &Connection) -> Result<()> {
    let tables: Vec<String> = conn
        .prepare(
            "select name from main.sqlite_master where type = 'table' and name not like 'sqlite_%'",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for table in tables {
        let quoted = table.replace('"', "\"\"");
        let count = |schema: &str| -> rusqlite::Result<i64> {
            conn.query_row(
                &format!("select count(*) from {schema}.\"{quoted}\""),
                [],
                |r| r.get(0),
            )
        };
        let (before, after) = (count("main")?, count("encrypted")?);
        if before != after {
            return Err(Error::Copy(format!(
                "{table} has {before} rows in the store but {after} in the encrypted copy"
            )));
        }
    }
    Ok(())
}

fn journals(path: &Path) -> [PathBuf; 3] {
    [
        path.to_owned(),
        with_suffix(path, "-wal"),
        with_suffix(path, "-shm"),
    ]
}

fn remove_with_journals(path: &Path) -> Result<()> {
    for file in journals(path) {
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

fn wipe_with_journals(path: &Path) -> Result<()> {
    for file in journals(path) {
        wipe(&file)?;
    }
    Ok(())
}

/// Overwrites a file with zeros, flushes it to disk and removes it. On SSDs the old blocks may
/// survive the overwrite; the encrypted store is what keeps those unreadable.
pub fn wipe(path: &Path) -> Result<()> {
    let mut file = match std::fs::OpenOptions::new().write(true).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let len = file.metadata()?.len();
    let zeros = vec![0; 1 << 20];
    file.seek(SeekFrom::Start(0))?;
    let mut left = len;
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        file.write_all(&zeros[..n])?;
        left -= n as u64;
    }
    file.sync_all()?;
    drop(file);
    std::fs::remove_file(path)?;
    Ok(())
}

impl crate::Store {
    /// Re-encrypts the whole store with `key`. The store keeps working with the new key, and
    /// the old one no longer opens it.
    pub fn rekey(&self, key: &Key) -> Result<()> {
        self.conn
            .execute_batch(&format!("pragma rekey = {};", key.literal()))?;
        Ok(())
    }

    /// Whether the store file is encrypted. False only for in-memory stores.
    pub fn encrypted(&self) -> bool {
        self.encrypted
    }
}
