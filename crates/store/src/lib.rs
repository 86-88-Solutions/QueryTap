//! Local storage for captured queries and settings, in one SQLite file.

mod access;
mod autoexplain;
mod certs;
mod delete;
mod encryption;
mod export;
mod hourly;
mod issues;
mod listeners;
mod locks;
mod login;
mod masking;
mod nplusone;
mod retention;
mod stats;
mod sweep;
mod timeline;
mod trends;
mod tuning;
mod upkeep;
mod users;
mod writer;
mod zipped;

pub use access::{AuditCheck, AuditEntry, Token};
pub use autoexplain::{AutoExplain, PlanEntry};
pub use certs::ClientCertRecord;
pub use delete::{DeleteScope, Deleted};
pub use encryption::{Key, Kind, kind, prepare, wipe};
pub use export::{Exporter, Format, export_queries, inline_params, iso_time};
pub use issues::{IssueGroup, Rechecked};
pub use listeners::ListenerDef;
pub use locks::{Mapped, Wait};
pub use masking::Rewritten;
pub use querytap_detect::{Exclusion, Issue, Rule, Rules, RulesOverride, Tuning};
pub use querytap_proxy::{CaptureLevel, MaskConfig, MaskMode};
pub use retention::{Pruned, Retention, Usage};
pub use stats::{QueryStats, StatsFilter};
pub use timeline::{
    Bars, Lane, LockWait, Marker, TIMELINE_LIMIT, Timeline, TimelineFilter, TxnSpan, statement_kind,
};
pub use trends::{StatsChange, TagStats, Trend, TrendFilter, TrendPoint, Trends};
pub use upkeep::{compact, count_deletable, delete_captures, prune};
pub use users::{Session, User};
pub use writer::{spawn_writer, spawn_writer_with};
pub use zipped::{MIN_EXPORT_PASSWORD, check_export_password, encrypt_zip, zip_name};

use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

use querytap_detect::{Analysis, Detector, Dialect, Runtime};
use querytap_proxy::{DbError, Event, Protocol, QueryEvent, Response, Tag, parse_tags};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Column(#[from] rusqlite::types::FromSqlError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("the store key does not open the capture store")]
    WrongKey,
    #[error("the encrypted copy of the store did not match: {0}")]
    Copy(String),
    #[error("{0}")]
    Invalid(String),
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
    r"
    alter table queries add column fingerprint text not null default '';
    create table issues (
        query_id integer not null references queries (id) on delete cascade,
        rule text not null,
        detail text not null,
        fingerprint text not null,
        started_at integer not null
    );
    create index issues_query on issues (query_id);
    create index issues_group on issues (rule, fingerprint);
",
    r"
    alter table queries add column response text;
    alter table listeners add column capture text not null default 'parameters';
    alter table listeners add column tls_mode text not null default 'off';
    alter table listeners add column tls_ca_file text not null default '';
    alter table listeners add column tls_client_cert text not null default '';
    alter table listeners add column tls_client_key text not null default '';
",
    r"
    alter table listeners add column client_tls text not null default 'off';
",
    r"
    alter table issues add column first_query integer;
    alter table issues add column last_query integer;
",
    r"
    alter table listeners add column client_tls_source text not null default 'local';
    alter table listeners add column client_tls_cert text not null default '';
    alter table listeners add column client_tls_key text not null default '';
",
    r"
    alter table queries add column tags text not null default '[]';
",
    r"
    create table plans (
        query_id integer primary key references queries (id) on delete cascade,
        plan text not null
    );
",
    r"
    create table plan_history (
        id integer primary key,
        query_id integer not null references queries (id) on delete cascade,
        listener integer not null,
        fingerprint text not null,
        at integer not null,
        cost real,
        worse integer not null default 0,
        reason text,
        plan text not null
    );
    create index plan_history_shape on plan_history (listener, fingerprint, id);
",
    "alter table connections add column backend_pid integer;",
    "alter table listeners add column engine text not null default 'postgres';",
    r"
    create table tokens (
        id integer primary key,
        name text not null,
        role text not null,
        hash text not null unique,
        created_at integer not null,
        last_used_at integer,
        expires_at integer
    );
    create table audit_log (
        id integer primary key,
        at integer not null,
        actor text not null,
        action text not null,
        detail text not null,
        address text
    );
    create index audit_log_at on audit_log (at);
",
    r"
    create table users (
        id integer primary key,
        subject text not null unique,
        email text not null,
        name text not null,
        role text not null,
        created_at integer not null,
        last_sign_in_at integer not null
    );
    create table sessions (
        id integer primary key,
        user_id integer not null references users (id) on delete cascade,
        hash text not null unique,
        refresh_hash text not null unique,
        expires_at integer not null,
        refresh_expires_at integer not null
    );
",
    r"
    create table query_stats_hourly (
        hour integer not null,
        listener integer not null,
        fingerprint text not null,
        calls integer not null,
        total_us integer not null,
        max_us integer not null,
        rows integer not null,
        errors integer not null,
        last_at integer not null,
        hist blob not null,
        primary key (hour, listener, fingerprint)
    ) without rowid;
",
    r"
    alter table audit_log add column prev_hash text;
    alter table audit_log add column hash text;
    create index audit_log_action on audit_log (action);
",
    r"
    alter table tokens add column last_used_from text;
    alter table tokens add column old_hash text;
    alter table tokens add column old_hash_until integer;
    create unique index tokens_old_hash on tokens (old_hash);
",
    r"
    create table client_certs (
        serial text primary key,
        name text not null,
        issued_at integer,
        expires_at integer,
        revoked_at integer
    );
",
    "alter table queries add column param_names text not null default '[]';",
];

/// The migration that adds the hourly totals, filled from the queries already stored.
const HOURLY_MIGRATION: usize = 14;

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
    pub issues_only: bool,
    pub rule: Option<Rule>,
    pub fingerprint: Option<String>,
    /// Only queries with this request tag: `key` or `key=value`.
    pub tag: Option<String>,
    /// Only queries with a smaller id, for paging back.
    pub before: Option<i64>,
    /// Only queries with a larger id, for a cleared log.
    pub after: Option<i64>,
    /// Only queries that started at or after this time.
    pub since_ms: Option<u64>,
    /// Only queries that started before this time.
    pub until_ms: Option<u64>,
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
    /// The name of each parameter, such as `@id`. Empty for engines that number them.
    pub param_names: Vec<String>,
    pub rows: Option<u64>,
    pub response: Option<Response>,
    pub command: Option<String>,
    pub error: Option<DbError>,
    pub protocol: Protocol,
    pub fingerprint: String,
    pub issues: Vec<Issue>,
    pub tags: Vec<Tag>,
}

pub struct Store {
    conn: Connection,
    /// Connection ids restart at 1 each run; stored ids are offset past the ones already kept.
    connection_base: u64,
    detector: Detector,
    /// Queries that passed the waiting threshold, until the writer takes them.
    waits: Vec<Wait>,
    /// The SQL syntax of each listener, from its engine.
    dialects: std::collections::HashMap<u64, Dialect>,
    encrypted: bool,
}

impl Store {
    /// Opens the encrypted store at `path`, or creates it. A plain store from before
    /// encryption needs [`prepare`] first.
    pub fn open(path: &Path, key: &Key) -> Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = encryption::open(path, key)?;
        if let Err(err) = encryption::use_incremental_vacuum(&conn) {
            // Not enough disk space, for example. Free pages then stay in the file for reuse.
            tracing::warn!(%err, "could not set up the store to return free space");
        }
        conn.pragma_update(None, "journal_mode", "wal")?;
        conn.pragma_update(None, "synchronous", "normal")?;
        Self::init(conn, true)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, false)
    }

    fn init(mut conn: Connection, encrypted: bool) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        // Deleted content is overwritten with zeros, not just marked free.
        conn.pragma_update(None, "secure_delete", true)?;
        let version: usize = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            if i == HOURLY_MIGRATION {
                hourly::backfill(&tx)?;
            }
            tx.pragma_update(None, "user_version", i + 1)?;
            tx.commit()?;
        }
        let connection_base =
            conn.query_row("select coalesce(max(id), 0) from connections", [], |r| {
                r.get(0)
            })?;
        let mut store = Self {
            conn,
            connection_base,
            detector: Detector::default(),
            waits: Vec::new(),
            dialects: Default::default(),
            encrypted,
        };
        store.load_dialects()?;
        store.detector.rules = store.rules()?;
        let tuning = store.tuning()?;
        store.detector.set_tuning(tuning);
        Ok(store)
    }

    /// Runs the detection rules on a batch of proxy events, stores them in one transaction and
    /// returns the stored queries.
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
            for event in events {
                match event {
                    Event::ConnectionOpened(c) => {
                        let flagged =
                            self.detector
                                .connection_opened(c.listener, c.connection, &c.client);
                        opened.execute(params![
                            base + c.connection,
                            c.listener,
                            c.at_ms,
                            c.client,
                            c.user,
                            c.database,
                            c.application_name
                        ])?;
                        if let Some(issue) = flagged {
                            let (q, analysis) = marker(
                                CONNECTION_SQL,
                                "connection",
                                c.listener,
                                c.connection,
                                c.at_ms,
                                issue,
                            );
                            records.push(save(&tx, base, &q, analysis)?);
                        }
                    }
                    Event::ConnectionClosed {
                        listener,
                        connection,
                        at_ms,
                    } => {
                        closed.execute(params![at_ms, base + connection])?;
                        if let Some(issue) =
                            self.detector
                                .connection_closed(*listener, *connection, *at_ms)
                        {
                            let (q, analysis) = marker(
                                CONNECTION_SQL,
                                "connection",
                                *listener,
                                *connection,
                                *at_ms,
                                issue,
                            );
                            records.push(save(&tx, base, &q, analysis)?);
                        }
                    }
                    Event::BackendKey {
                        connection, pid, ..
                    } => {
                        tx.prepare_cached("update connections set backend_pid = ? where id = ?")?
                            .execute(params![pid, base + connection])?;
                    }
                    Event::QueryWaiting {
                        listener,
                        connection,
                        started_at_ms,
                        ..
                    } => self.waits.push(Wait {
                        listener: *listener,
                        connection: base + connection,
                        started_at_ms: *started_at_ms,
                        pid: None,
                    }),
                    Event::Query(_) | Event::Passthrough { .. } | Event::DecoderError { .. } => {
                        let (q, analysis) = match event {
                            Event::Query(q) => {
                                let runtime = Runtime {
                                    txn_started_at_ms: q.txn_started_at_ms,
                                    idle_in_txn_ms: q.idle_in_txn_ms,
                                    rows: q.rows,
                                    bytes: q.bytes,
                                    listener: q.listener,
                                    params_hash: q.params_hash,
                                    parsed: q.parsed,
                                    error_code: q.error.as_ref().map(|e| e.code.clone()),
                                    dialect: self
                                        .dialects
                                        .get(&q.listener)
                                        .copied()
                                        .unwrap_or_default(),
                                };
                                let analysis = self.detector.check_with(
                                    q.connection,
                                    q.started_at_ms,
                                    q.duration_us,
                                    &q.sql,
                                    &runtime,
                                );
                                (Cow::Borrowed(q), analysis)
                            }
                            Event::Passthrough {
                                listener,
                                connection,
                                at_ms,
                                message,
                            } => {
                                match unknown_traffic(
                                    &mut self.detector,
                                    *listener,
                                    *connection,
                                    *at_ms,
                                    message,
                                ) {
                                    Some(unknown) => unknown,
                                    None => continue,
                                }
                            }
                            Event::DecoderError {
                                listener,
                                connection,
                                at_ms,
                                message,
                            } => {
                                let message = format!("Could not decode the protocol: {message}");
                                match unknown_traffic(
                                    &mut self.detector,
                                    *listener,
                                    *connection,
                                    *at_ms,
                                    &message,
                                ) {
                                    Some(unknown) => unknown,
                                    None => continue,
                                }
                            }
                            _ => continue,
                        };
                        records.push(save(&tx, base, &q, analysis)?);
                    }
                }
            }
        }
        hourly::add(&tx, &records)?;
        tx.commit()?;
        Ok(records)
    }

    /// Matching queries, newest first.
    /// The `where` conditions of `filter` on `queries`, without paging limits, and their
    /// arguments.
    pub(crate) fn filter_sql(&self, filter: &QueryFilter) -> Result<(String, Vec<Value>)> {
        let mut sql = String::from("id < ? and id > ?");
        let muted = serde_json::to_string(&self.tuning()?.muted)?;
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
        if filter.issues_only || filter.rule.is_some() {
            sql.push_str(
                " and exists (select 1 from issues where query_id = queries.id
                  and fingerprint not in (select value from json_each(?))",
            );
            args.push(muted.into());
            if let Some(rule) = filter.rule {
                sql.push_str(" and rule = ?");
                args.push(rule.as_str().to_owned().into());
            }
            sql.push(')');
        }
        if let Some(fingerprint) = &filter.fingerprint {
            sql.push_str(" and fingerprint = ?");
            args.push(fingerprint.clone().into());
        }
        if let Some(tag) = filter.tag.as_deref().filter(|t| !t.is_empty()) {
            let (key, value) = tag.split_once('=').unzip();
            sql.push_str(
                " and exists (select 1 from json_each(queries.tags)
                  where json_extract(value, '$.key') = ?",
            );
            args.push(key.unwrap_or(tag).to_owned().into());
            if let Some(value) = value {
                sql.push_str(" and json_extract(value, '$.value') = ?");
                args.push(value.to_owned().into());
            }
            sql.push(')');
        }
        if let Some(min) = filter.min_duration_us {
            sql.push_str(" and duration_us >= ?");
            args.push((min as i64).into());
        }
        if let Some(since) = filter.since_ms {
            sql.push_str(" and started_at >= ?");
            args.push((since as i64).into());
        }
        if let Some(until) = filter.until_ms {
            sql.push_str(" and started_at < ?");
            args.push((until as i64).into());
        }
        Ok((sql, args))
    }

    pub fn queries(&self, filter: &QueryFilter) -> Result<Vec<QueryRecord>> {
        let mut sql = String::from(
            "select id, listener, connection, started_at, duration_us, sql, params, rows, command, error, protocol,
               fingerprint,
               (select json_group_array(json_object('rule', rule, 'detail', detail))
                from issues where query_id = queries.id
                 and fingerprint not in (select value from json_each(?))),
               response, tags, param_names
             from queries where ",
        );
        let muted = serde_json::to_string(&self.tuning()?.muted)?;
        let (conditions, filter_args) = self.filter_sql(filter)?;
        sql.push_str(&conditions);
        let mut args: Vec<Value> = vec![muted.into()];
        args.extend(filter_args);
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
                    param_names: Vec::new(),
                    rows: r.get(7)?,
                    response: None,
                    command: r.get(8)?,
                    error: None,
                    protocol: if r.get::<_, String>(10)? == "simple" {
                        Protocol::Simple
                    } else {
                        Protocol::Extended
                    },
                    fingerprint: r.get(11)?,
                    issues: Vec::new(),
                    tags: Vec::new(),
                },
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, String>(12)?,
                r.get::<_, Option<String>>(13)?,
                r.get::<_, String>(14)?,
                r.get::<_, String>(15)?,
            ))
        })?;
        rows.map(|row| {
            let (mut record, params, error, issues, response, tags, names) = row?;
            record.tags = serde_json::from_str(&tags)?;
            record.response = response.as_deref().map(serde_json::from_str).transpose()?;
            record.params = serde_json::from_str(&params)?;
            record.param_names = serde_json::from_str(&names)?;
            record.error = error.as_deref().map(serde_json::from_str).transpose()?;
            record.issues = serde_json::from_str(&issues)?;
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

    /// Deletes every capture and its hourly totals. Settings are kept.
    pub fn clear(&self) -> Result<()> {
        self.delete_captures(&DeleteScope::All)?;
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

fn record(
    id: i64,
    connection: u64,
    q: &QueryEvent,
    analysis: Analysis,
    tags: Vec<Tag>,
) -> QueryRecord {
    QueryRecord {
        id,
        listener: q.listener,
        connection,
        started_at_ms: q.started_at_ms,
        duration_us: q.duration_us,
        sql: q.sql.clone(),
        params: q.params.clone(),
        param_names: q.param_names.clone(),
        rows: q.rows,
        response: q.response.clone(),
        command: q.command.clone(),
        error: q.error.clone(),
        protocol: q.protocol,
        fingerprint: analysis.fingerprint,
        issues: analysis.issues,
        tags,
    }
}

const INSERT_QUERY: &str = "insert into queries
    (listener, connection, started_at, duration_us, sql, params, rows, command, error, protocol, fingerprint, response, tags, param_names)
    values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
const INSERT_ISSUE: &str = "insert into issues (query_id, rule, detail, fingerprint, started_at)
    values (?, ?, ?, ?, ?)";
const UNKNOWN_SQL: &str = "/* unknown traffic */";
const CONNECTION_SQL: &str = "/* connection */";

/// Whether a stored query is a placeholder that only carries a connection or traffic issue.
pub fn is_marker(sql: &str) -> bool {
    sql == UNKNOWN_SQL || sql == CONNECTION_SQL
}

/// A placeholder query that carries an issue about a connection or unrecognised traffic.
fn marker(
    sql: &str,
    fingerprint: &str,
    listener: u64,
    connection: u64,
    at_ms: u64,
    issue: Issue,
) -> (QueryEvent, Analysis) {
    let event = QueryEvent {
        param_names: Vec::new(),
        listener,
        connection,
        started_at_ms: at_ms,
        duration_us: 0,
        sql: sql.into(),
        params: Vec::new(),
        rows: None,
        response: None,
        command: None,
        error: None,
        protocol: Protocol::Simple,
        bytes: 0,
        txn_started_at_ms: None,
        idle_in_txn_ms: None,
        params_hash: 0,
        parsed: false,
    };
    let analysis = Analysis {
        fingerprint: fingerprint.into(),
        issues: vec![issue],
        burst: None,
    };
    (event, analysis)
}

/// The unknown traffic issue, flagged once per connection.
fn unknown_traffic(
    detector: &mut Detector,
    listener: u64,
    connection: u64,
    at_ms: u64,
    message: &str,
) -> Option<(Cow<'static, QueryEvent>, Analysis)> {
    let issue = detector.unknown_traffic(connection, message)?;
    let (event, analysis) = marker(
        UNKNOWN_SQL,
        "unknown traffic",
        listener,
        connection,
        at_ms,
        issue,
    );
    Some((Cow::Owned(event), analysis))
}

/// Stores a query with its issues and returns it.
fn save(tx: &Transaction, base: u64, q: &QueryEvent, analysis: Analysis) -> Result<QueryRecord> {
    let connection = base + q.connection;
    let tags = parse_tags(&q.sql);
    tx.prepare_cached(INSERT_QUERY)?.execute(params![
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
        analysis.fingerprint,
        q.response.as_ref().map(serde_json::to_string).transpose()?,
        serde_json::to_string(&tags)?,
        serde_json::to_string(&q.param_names)?,
    ])?;
    let id = tx.last_insert_rowid();
    for i in &analysis.issues {
        tx.prepare_cached(INSERT_ISSUE)?.execute(params![
            id,
            i.rule.as_str(),
            i.detail,
            analysis.fingerprint,
            q.started_at_ms
        ])?;
    }
    if let Some(burst) = &analysis.burst {
        nplusone::save_burst(tx, connection, &analysis.fingerprint, id, burst)?;
    }
    Ok(record(id, connection, q, analysis, tags))
}

#[cfg(test)]
mod tests;
