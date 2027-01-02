//! Sends captured statements to a database again and compares the timings.
//!
//! Each captured connection gets its own session on the target and runs its statements in the
//! order they were captured. Unless the target is marked disposable for the run, a statement
//! that could write is skipped and every session is read only, so the server refuses a write
//! that gets past the parser. SQL Server has no read-only session, so there each statement runs
//! in a transaction that is rolled back.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio_postgres::SimpleQueryMessage;

use crate::mysql::client::Client as MySqlClient;
use crate::{Engine, Error, Target, writes};

/// What capture writes in place of a masked value.
pub const MASKED: &str = "***";
/// Sessions open on the target at once. Captured connections past this wait for a free one.
pub const MAX_SESSIONS: usize = 32;
const LOGIN_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const STATEMENT_TIMEOUT_SECS: u64 = 60;

/// A captured statement to send again.
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub connection: u64,
    pub started_at_ms: u64,
    pub duration_us: u64,
    pub sql: String,
    pub params: Vec<Option<String>>,
    /// The `@name` of each parameter on SQL Server, as captured. Empty for other engines.
    pub param_names: Vec<String>,
    pub rows: Option<u64>,
    pub failed: bool,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pace {
    /// Keep the gaps between statements as they were captured.
    #[default]
    Original,
    /// Run each connection's statements back to back.
    Fast,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Settings {
    pub pace: Pace,
    /// The target may be changed: statements that write run too, in sessions that can write.
    pub disposable: bool,
}

/// Shared with the caller while a replay runs, to show progress and to stop it.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub cancel: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// A value was masked at capture time, so the statement can't be sent as it ran.
    Masked,
    /// The statement has placeholders but capture kept no parameters.
    NoParameters,
    /// The statement could write or calls a procedure, and the target is not marked disposable.
    Writes,
    /// `COPY`, `LOAD DATA` and `INSERT BULK` stream data the capture does not hold.
    Copy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skip {
    pub fingerprint: String,
    pub reason: SkipReason,
    pub count: u64,
}

/// One query shape: how it ran when captured and how it ran now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeResult {
    pub fingerprint: String,
    pub calls: u64,
    pub before_us: u64,
    pub after_us: u64,
    pub errors_before: u64,
    pub errors_after: u64,
    /// Statements whose row count differs from the captured one, where both are known.
    pub row_differences: u64,
    /// The first error the target returned for this shape.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub statements: u64,
    pub replayed: u64,
    pub skipped: u64,
    pub cancelled: bool,
    pub elapsed_ms: u64,
    /// Slowest captured total first.
    pub shapes: Vec<ShapeResult>,
    pub skips: Vec<Skip>,
}

/// Why a statement can't be sent, if it can't.
pub fn skip_reason(engine: Engine, statement: &Statement, disposable: bool) -> Option<SkipReason> {
    let sql = statement.sql.trim_start();
    let word: String = sql
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_lowercase();
    let bulk = || {
        let mut words = sql.split_ascii_whitespace().skip(1);
        engine == Engine::SqlServer && words.next().is_some_and(|w| w.eq_ignore_ascii_case("bulk"))
    };
    if word == "copy"
        || (word == "insert" && bulk())
        || (word == "load" && sql.to_ascii_lowercase().contains("local"))
    {
        return Some(SkipReason::Copy);
    }
    if statement.params.iter().flatten().any(|p| p == MASKED)
        || sql.contains(&format!("'{MASKED}'"))
    {
        return Some(SkipReason::Masked);
    }
    if inline(engine, sql, &statement.params, &statement.param_names).is_none() {
        return Some(SkipReason::NoParameters);
    }
    if !disposable && writes(engine, sql) {
        return Some(SkipReason::Writes);
    }
    None
}

/// The statement with its parameters written in as literals, or `None` when a placeholder has
/// no captured value. Postgres placeholders are `$1`, MySQL's are `?`, and SQL Server's are the
/// `names`.
pub fn inline(
    engine: Engine,
    sql: &str,
    params: &[Option<String>],
    names: &[String],
) -> Option<String> {
    if engine == Engine::SqlServer {
        let (sql, complete) = querytap_proxy::inline_named(sql, params, names);
        return complete.then_some(sql);
    }
    let literal = |value: &Option<String>| match value {
        None => "NULL".to_owned(),
        // MySQL compares a quoted number as text and refuses one after LIMIT.
        Some(v) if engine == Engine::MySql && number(v) => v.clone(),
        Some(v) if engine == Engine::MySql => {
            format!("'{}'", v.replace('\\', "\\\\").replace('\'', "''"))
        }
        Some(v) => format!("'{}'", v.replace('\'', "''")),
    };
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut next = 0;
    let mut at = 0;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let rest = &bytes[i..];
        let end = if rest.starts_with(b"--") || (engine == Engine::MySql && b == b'#') {
            find(bytes, i, b"\n").unwrap_or(bytes.len())
        } else if rest.starts_with(b"/*") {
            find(bytes, i + 2, b"*/").map_or(bytes.len(), |e| e + 2)
        } else if b == b'\'' || b == b'"' || (engine == Engine::MySql && b == b'`') {
            quoted(bytes, i, engine == Engine::MySql && b != b'`')
        } else if engine == Engine::Postgres && b == b'$' {
            let digits = rest[1..].iter().take_while(|c| c.is_ascii_digit()).count();
            let word_before =
                i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if digits > 0 && !word_before {
                let n: usize = sql[i + 1..i + 1 + digits].parse().ok()?;
                out.push_str(&sql[at..i]);
                out.push_str(&literal(params.get(n.checked_sub(1)?)?));
                i += 1 + digits;
                at = i;
                continue;
            }
            match dollar_tag(rest) {
                Some(tag) => find(bytes, i + tag.len(), tag).map_or(bytes.len(), |e| e + tag.len()),
                None => i + 1,
            }
        } else if engine == Engine::MySql && b == b'?' {
            out.push_str(&sql[at..i]);
            out.push_str(&literal(params.get(next)?));
            next += 1;
            i += 1;
            at = i;
            continue;
        } else {
            i + 1
        };
        i = end.max(i + 1);
    }
    out.push_str(&sql[at..]);
    Some(out)
}

fn number(v: &str) -> bool {
    let digits = v.strip_prefix('-').unwrap_or(v);
    let mut parts = digits.splitn(2, '.');
    let whole = parts.next().unwrap_or("");
    let fraction = parts.next();
    !whole.is_empty()
        && whole.bytes().all(|c| c.is_ascii_digit())
        && fraction.is_none_or(|f| !f.is_empty() && f.bytes().all(|c| c.is_ascii_digit()))
}

fn find(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// The end of a quoted string or identifier starting at `start`. A doubled quote stays inside;
/// MySQL strings also take backslash escapes.
fn quoted(bytes: &[u8], start: usize, backslash: bool) -> usize {
    let q = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if backslash && bytes[i] == b'\\' {
            i += 2;
        } else if bytes[i] == q {
            if bytes.get(i + 1) == Some(&q) {
                i += 2;
            } else {
                return i + 1;
            }
        } else {
            i += 1;
        }
    }
    bytes.len()
}

/// A Postgres dollar quote such as `$$` or `$body$` at the start of `rest`.
fn dollar_tag(rest: &[u8]) -> Option<&[u8]> {
    let len = rest[1..]
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
        .count();
    (rest.get(len + 1) == Some(&b'$') && !rest.get(1).is_some_and(u8::is_ascii_digit))
        .then(|| &rest[..len + 2])
}

enum Session {
    Postgres(tokio_postgres::Client),
    MySql(MySqlClient),
    SqlServer(Box<crate::mssql::replay::Session>),
}

impl Session {
    async fn open(engine: Engine, target: &Target, disposable: bool) -> Result<Self, Error> {
        let session = tokio::time::timeout(LOGIN_TIMEOUT, async {
            match engine {
                Engine::Postgres => {
                    let client = crate::postgres::connect_as(target, "QueryTap replay").await?;
                    let mut setup = format!("set statement_timeout = '{STATEMENT_TIMEOUT_SECS}s';");
                    if !disposable {
                        setup.push_str("set session characteristics as transaction read only;");
                    }
                    client
                        .batch_execute(&setup)
                        .await
                        .map_err(|e| Error::new(e.to_string()))?;
                    Ok(Session::Postgres(client))
                }
                Engine::SqlServer => crate::mssql::replay::Session::open(target, disposable)
                    .await
                    .map(|s| Session::SqlServer(Box::new(s))),
                Engine::MySql => {
                    let mut client = MySqlClient::connect(target).await?;
                    let limit = if client.mariadb() {
                        format!("SET SESSION max_statement_time = {STATEMENT_TIMEOUT_SECS}")
                    } else {
                        format!(
                            "SET SESSION max_execution_time = {}",
                            STATEMENT_TIMEOUT_SECS * 1000
                        )
                    };
                    client.query(&limit).await?;
                    if !disposable {
                        client.query("SET SESSION TRANSACTION READ ONLY").await?;
                    }
                    Ok(Session::MySql(client))
                }
            }
        })
        .await
        .map_err(|_| Error::new("The database did not answer in time."))??;
        Ok(session)
    }

    /// Runs one statement and returns the rows it returned or changed.
    async fn run(&mut self, sql: &str) -> Result<u64, String> {
        match self {
            Session::Postgres(client) => {
                let messages = client.simple_query(sql).await.map_err(|e| {
                    e.as_db_error()
                        .map_or_else(|| e.to_string(), |d| d.message().to_owned())
                })?;
                let rows = messages
                    .iter()
                    .filter(|m| matches!(m, SimpleQueryMessage::Row(_)))
                    .count() as u64;
                let changed = messages
                    .iter()
                    .filter_map(|m| match m {
                        SimpleQueryMessage::CommandComplete(n) => Some(*n),
                        _ => None,
                    })
                    .sum::<u64>();
                Ok(if rows > 0 { rows } else { changed })
            }
            Session::MySql(client) => client
                .query(sql)
                .await
                .map(|rows| rows.len() as u64)
                .map_err(|e| e.to_string()),
            Session::SqlServer(session) => session.run(sql).await,
        }
    }
}

#[derive(Default)]
struct Tally {
    calls: u64,
    before_us: u64,
    after_us: u64,
    errors_before: u64,
    errors_after: u64,
    row_differences: u64,
    first_error: Option<String>,
}

struct Ran {
    fingerprint: String,
    before_us: u64,
    failed_before: bool,
    rows_before: Option<u64>,
    after_us: u64,
    result: Result<u64, String>,
}

/// Replays `statements` against `target`. Logs in once first, so a wrong login fails the run
/// before anything is sent. Statements are taken in capture order.
pub async fn replay(
    engine: Engine,
    target: Target,
    statements: Vec<Statement>,
    settings: Settings,
    progress: Arc<Progress>,
) -> Result<Report, Error> {
    let started = Instant::now();
    let total = statements.len() as u64;
    let mut skips: HashMap<(String, SkipReason), u64> = HashMap::new();
    let mut by_connection: Vec<(u64, Vec<(Statement, String)>)> = Vec::new();
    let mut index: HashMap<u64, usize> = HashMap::new();
    let first_ms = statements
        .iter()
        .map(|s| s.started_at_ms)
        .min()
        .unwrap_or(0);
    for s in statements {
        if let Some(reason) = skip_reason(engine, &s, settings.disposable) {
            *skips.entry((s.fingerprint.clone(), reason)).or_default() += 1;
            continue;
        }
        let Some(sql) = inline(engine, s.sql.trim(), &s.params, &s.param_names) else {
            continue;
        };
        // Statements with parameters came in a call of this procedure, where `SET` ends with it.
        let sql = if engine == Engine::SqlServer && !s.param_names.is_empty() {
            format!("EXEC sys.sp_executesql N'{}'", sql.replace('\'', "''"))
        } else {
            sql
        };
        let i = *index.entry(s.connection).or_insert_with(|| {
            by_connection.push((s.connection, Vec::new()));
            by_connection.len() - 1
        });
        by_connection[i].1.push((s, sql));
    }
    let to_run: usize = by_connection.iter().map(|(_, s)| s.len()).sum();
    progress.total.store(to_run, Ordering::Relaxed);
    progress.done.store(0, Ordering::Relaxed);

    // One login up front: a wrong password or an unreachable server fails here, once.
    drop(Session::open(engine, &target, settings.disposable).await?);

    let target = Arc::new(target);
    let slots = Arc::new(Semaphore::new(MAX_SESSIONS));
    let clock = Instant::now();
    let mut tasks = Vec::new();
    for (_, list) in by_connection {
        let (target, slots, progress) = (target.clone(), slots.clone(), progress.clone());
        tasks.push(tokio::spawn(async move {
            let _slot = slots.acquire_owned().await.ok();
            let mut session = Session::open(engine, &target, settings.disposable).await;
            let mut out = Vec::with_capacity(list.len());
            for (s, sql) in list {
                if progress.cancel.load(Ordering::Relaxed) {
                    break;
                }
                if settings.pace == Pace::Original {
                    let at = Duration::from_millis(s.started_at_ms.saturating_sub(first_ms));
                    tokio::time::sleep_until((clock + at).into()).await;
                }
                let begin = Instant::now();
                let result = match &mut session {
                    Ok(session) => session.run(&sql).await,
                    Err(e) => Err(e.to_string()),
                };
                let after_us = begin.elapsed().as_micros() as u64;
                if let Ok(Session::SqlServer(session)) = &mut session {
                    session.settle().await;
                }
                out.push(Ran {
                    fingerprint: s.fingerprint,
                    before_us: s.duration_us,
                    failed_before: s.failed,
                    rows_before: s.rows,
                    after_us,
                    result,
                });
                progress.done.fetch_add(1, Ordering::Relaxed);
            }
            out
        }));
    }

    let mut shapes: HashMap<String, Tally> = HashMap::new();
    for task in tasks {
        let ran = task
            .await
            .map_err(|e| Error::new(format!("A replay session stopped: {e}")))?;
        for r in ran {
            let t = shapes.entry(r.fingerprint).or_default();
            t.calls += 1;
            t.before_us += r.before_us;
            t.after_us += r.after_us;
            t.errors_before += u64::from(r.failed_before);
            match r.result {
                Ok(rows) => {
                    if r.rows_before.is_some_and(|before| before != rows) && !r.failed_before {
                        t.row_differences += 1;
                    }
                }
                Err(e) => {
                    t.errors_after += 1;
                    t.first_error.get_or_insert(e);
                }
            }
        }
    }
    let replayed: u64 = shapes.values().map(|t| t.calls).sum();
    let mut shapes: Vec<ShapeResult> = shapes
        .into_iter()
        .map(|(fingerprint, t)| ShapeResult {
            fingerprint,
            calls: t.calls,
            before_us: t.before_us,
            after_us: t.after_us,
            errors_before: t.errors_before,
            errors_after: t.errors_after,
            row_differences: t.row_differences,
            first_error: t.first_error,
        })
        .collect();
    shapes.sort_by(|a, b| {
        b.before_us
            .cmp(&a.before_us)
            .then(a.fingerprint.cmp(&b.fingerprint))
    });
    let mut skips: Vec<Skip> = skips
        .into_iter()
        .map(|((fingerprint, reason), count)| Skip {
            fingerprint,
            reason,
            count,
        })
        .collect();
    skips.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then(a.reason.cmp(&b.reason))
            .then(a.fingerprint.cmp(&b.fingerprint))
    });
    let skipped = skips.iter().map(|s| s.count).sum();
    Ok(Report {
        statements: total,
        replayed,
        skipped,
        cancelled: progress.cancel.load(Ordering::Relaxed),
        elapsed_ms: started.elapsed().as_millis() as u64,
        shapes,
        skips,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(values: &[&str]) -> Vec<Option<String>> {
        values.iter().map(|v| Some((*v).to_owned())).collect()
    }

    fn statement(sql: &str, values: &[&str]) -> Statement {
        Statement {
            connection: 1,
            started_at_ms: 0,
            duration_us: 10,
            sql: sql.into(),
            params: params(values),
            param_names: Vec::new(),
            rows: None,
            failed: false,
            fingerprint: sql.into(),
        }
    }

    #[test]
    fn postgres_placeholders_become_quoted_literals() {
        let sql = "select '$1', \"$2\" -- $1\n from t where a = $1 and b = $2 and c = $$ $1 $$";
        assert_eq!(
            inline(Engine::Postgres, sql, &[Some("it's".into()), None], &[]).unwrap(),
            "select '$1', \"$2\" -- $1\n from t where a = 'it''s' and b = NULL and c = $$ $1 $$"
        );
        assert_eq!(
            inline(Engine::Postgres, "select $2", &params(&["a"]), &[]),
            None
        );
        assert_eq!(
            inline(
                Engine::Postgres,
                "select $tag$ $1 $tag$, $1",
                &params(&["x"]),
                &[]
            )
            .unwrap(),
            "select $tag$ $1 $tag$, 'x'"
        );
    }

    #[test]
    fn mysql_placeholders_keep_numbers_bare() {
        let sql = "select '?', `?` from t where a = ? and b = ? # ?\n limit ?";
        assert_eq!(
            inline(Engine::MySql, sql, &params(&["x\\'y", "-1.5", "10"]), &[]).unwrap(),
            "select '?', `?` from t where a = 'x\\\\''y' and b = -1.5 # ?\n limit 10"
        );
        assert_eq!(inline(Engine::MySql, "select ?", &[], &[]), None);
        assert!(!number("1e5") && !number("1.") && !number("") && number("007"));
    }

    #[test]
    fn skips_masked_writes_copies_and_missing_parameters() {
        let e = Engine::Postgres;
        let reason = |s: &Statement, disposable| skip_reason(e, s, disposable);
        assert_eq!(
            reason(&statement("select $1", &["***"]), true),
            Some(SkipReason::Masked)
        );
        assert_eq!(
            reason(&statement("select * from t where a = '***'", &[]), true),
            Some(SkipReason::Masked)
        );
        assert_eq!(
            reason(&statement("select $1", &[]), true),
            Some(SkipReason::NoParameters)
        );
        let update = statement("update t set a = 1", &[]);
        assert_eq!(reason(&update, false), Some(SkipReason::Writes));
        assert_eq!(reason(&update, true), None);
        assert_eq!(
            reason(&statement("set work_mem = '1GB'", &[]), false),
            Some(SkipReason::Writes)
        );
        assert_eq!(
            reason(&statement("copy t to stdout", &[]), true),
            Some(SkipReason::Copy)
        );
        assert_eq!(reason(&statement("select $1", &["1"]), false), None);
    }

    #[test]
    fn t_sql_parameters_go_by_name() {
        let reason = |sql: &str, values: &[&str], disposable| {
            let mut s = statement(sql, values);
            s.param_names = vec!["@id nvarchar".into(); values.len()];
            skip_reason(Engine::SqlServer, &s, disposable)
        };
        assert_eq!(reason("select * from t where a = @id", &["x"], false), None);
        assert_eq!(
            reason("select * from t where a = @id", &[], false),
            Some(SkipReason::NoParameters)
        );
        for sql in [
            "EXEC dbo.find @id = @id",
            "select next value for dbo.numbers where 'x' = @id",
            "BEGIN TRANSACTION",
        ] {
            assert_eq!(
                reason(sql, &["x"], false),
                Some(SkipReason::Writes),
                "{sql}"
            );
            assert_eq!(reason(sql, &["x"], true), None, "{sql}");
        }
        assert_eq!(
            reason("INSERT BULK t (a int)", &[], true),
            Some(SkipReason::Copy)
        );
    }
}
