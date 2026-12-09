//! Local storage for captured queries and settings, in one SQLite file.

mod listeners;
mod retention;
mod writer;

pub use listeners::ListenerDef;
pub use retention::{Pruned, Retention, Usage};
pub use writer::spawn_writer;

use std::path::Path;
use std::sync::Arc;

use querytap_proxy::{DbError, Event, Protocol, QueryEvent};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

const MIGRATIONS: &[&str] = &[
    r"
    create table settings (key text primary key, value text not null);
    create table connections (
        id integer primary key,
        listener integer not null,
        opened_at integer not null,
        closed_at integer,
        client text not null,
        user text,
        database text,
        application_name text
    );
    create table queries (
        id integer primary key,
        listener integer not null,
        connection integer not null,
        started_at integer not null,
        duration_us integer not null,
        sql text not null,
        params text not null,
        rows integer,
        command text,
        error text,
        protocol text not null
    );
    create index queries_started_at on queries (started_at);
",
    r"
    create table listeners (
        id integer primary key,
        name text not null,
        bind_host text not null,
        bind_port integer not null,
        upstream_host text not null,
        upstream_port integer not null,
        auto_start integer not null
    );
",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Error,
}

/// What to show in the query log. Empty fields match everything.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QueryFilter {
    pub text: Option<String>,
    pub listener: Option<u64>,
    pub connection: Option<u64>,
    pub status: Option<Status>,
    pub min_duration_us: Option<u64>,
    /// Only queries with a smaller id, for paging back.
    pub before: Option<i64>,
    /// Only queries with a larger id, for a cleared log.
    pub after: Option<i64>,
    /// At most this many; 0 means 1,000.
    pub limit: usize,
}

/// A stored query, as the app shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryRecord {
    pub id: i64,
    pub listener: u64,
    pub connection: u64,
    pub started_at_ms: u64,
    pub duration_us: u64,
    pub sql: Arc<str>,
    pub params: Vec<Option<String>>,
    pub rows: Option<u64>,
    pub command: Option<String>,
    pub error: Option<DbError>,
    pub protocol: Protocol,
}

pub struct Store {
    conn: Connection,
    /// Connection ids restart at 1 each run; stored ids are offset past the ones already kept.
    connection_base: u64,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "wal")?;
        conn.pragma_update(None, "synchronous", "normal")?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        let version: usize = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i + 1)?;
            tx.commit()?;
        }
        let connection_base =
            conn.query_row("select coalesce(max(id), 0) from connections", [], |r| {
                r.get(0)
            })?;
        Ok(Self {
            conn,
            connection_base,
        })
    }

    /// Stores a batch of proxy events in one transaction and returns the stored queries.
    pub fn insert(&mut self, events: &[Event]) -> Result<Vec<QueryRecord>> {
        let base = self.connection_base;
        let tx = self.conn.transaction()?;
        let mut records = Vec::new();
        {
            let mut opened = tx.prepare_cached(
                "insert or ignore into connections
                 (id, listener, opened_at, client, user, database, application_name)
                 values (?, ?, ?, ?, ?, ?, ?)",
            )?;
            let mut closed =
                tx.prepare_cached("update connections set closed_at = ? where id = ?")?;
            let mut query = tx.prepare_cached(
                "insert into queries
                 (listener, connection, started_at, duration_us, sql, params, rows, command, error, protocol)
                 values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )?;
            for event in events {
                match event {
                    Event::ConnectionOpened(c) => {
                        opened.execute(params![
                            base + c.connection,
                            c.listener,
                            c.at_ms,
                            c.client,
                            c.user,
                            c.database,
                            c.application_name
                        ])?;
                    }
                    Event::ConnectionClosed {
                        connection, at_ms, ..
                    } => {
                        closed.execute(params![at_ms, base + connection])?;
                    }
                    Event::Query(q) => {
                        let connection = base + q.connection;
                        query.execute(params![
                            q.listener,
                            connection,
                            q.started_at_ms,
                            q.duration_us,
                            &*q.sql,
                            serde_json::to_string(&q.params)?,
                            q.rows,
                            q.command,
                            q.error.as_ref().map(serde_json::to_string).transpose()?,
                            protocol_name(q.protocol),
                        ])?;
                        records.push(record(tx.last_insert_rowid(), connection, q));
                    }
                    Event::DecoderError { .. } => {}
                }
            }
        }
        tx.commit()?;
        Ok(records)
    }

    /// Matching queries, newest first.
    pub fn queries(&self, filter: &QueryFilter) -> Result<Vec<QueryRecord>> {
        let mut sql = String::from(
            "select id, listener, connection, started_at, duration_us, sql, params, rows, command, error, protocol
             from queries where id < ? and id > ?",
        );
        let mut args: Vec<Value> = vec![
            filter.before.unwrap_or(i64::MAX).into(),
            filter.after.unwrap_or(0).into(),
        ];
        if let Some(text) = filter.text.as_deref().filter(|t| !t.is_empty()) {
            sql.push_str(" and sql like ? escape '\\'");
            let escaped = text
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            args.push(format!("%{escaped}%").into());
        }
        if let Some(listener) = filter.listener {
            sql.push_str(" and listener = ?");
            args.push((listener as i64).into());
        }
        if let Some(connection) = filter.connection {
            sql.push_str(" and connection = ?");
            args.push((connection as i64).into());
        }
        match filter.status {
            Some(Status::Ok) => sql.push_str(" and error is null"),
            Some(Status::Error) => sql.push_str(" and error is not null"),
            None => {}
        }
        if let Some(min) = filter.min_duration_us {
            sql.push_str(" and duration_us >= ?");
            args.push((min as i64).into());
        }
        sql.push_str(" order by id desc limit ?");
        args.push(
            (if filter.limit == 0 {
                1000
            } else {
                filter.limit
            } as i64)
                .into(),
        );

        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), |r| {
            Ok((
                QueryRecord {
                    id: r.get(0)?,
                    listener: r.get(1)?,
                    connection: r.get(2)?,
                    started_at_ms: r.get(3)?,
                    duration_us: r.get(4)?,
                    sql: r.get::<_, String>(5)?.into(),
                    params: Vec::new(),
                    rows: r.get(7)?,
                    command: r.get(8)?,
                    error: None,
                    protocol: if r.get::<_, String>(10)? == "simple" {
                        Protocol::Simple
                    } else {
                        Protocol::Extended
                    },
                },
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(9)?,
            ))
        })?;
        rows.map(|row| {
            let (mut record, params, error) = row?;
            record.params = serde_json::from_str(&params)?;
            record.error = error.as_deref().map(serde_json::from_str).transpose()?;
            Ok(record)
        })
        .collect()
    }

    pub fn setting<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let value: Option<String> = self
            .conn
            .query_row("select value from settings where key = ?", [key], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(match value {
            Some(v) => serde_json::from_str(&v).unwrap_or_default(),
            None => T::default(),
        })
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.conn.execute(
            "insert into settings (key, value) values (?1, ?2)
             on conflict (key) do update set value = ?2",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    /// Deletes every capture and returns the space to the OS. Settings are kept.
    pub fn clear(&self) -> Result<()> {
        self.conn
            .execute_batch("delete from queries; delete from connections; vacuum;")?;
        Ok(())
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn protocol_name(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Simple => "simple",
        Protocol::Extended => "extended",
    }
}

fn record(id: i64, connection: u64, q: &QueryEvent) -> QueryRecord {
    QueryRecord {
        id,
        listener: q.listener,
        connection,
        started_at_ms: q.started_at_ms,
        duration_us: q.duration_us,
        sql: q.sql.clone(),
        params: q.params.clone(),
        rows: q.rows,
        command: q.command.clone(),
        error: q.error.clone(),
        protocol: q.protocol,
    }
}

#[cfg(test)]
mod tests;
