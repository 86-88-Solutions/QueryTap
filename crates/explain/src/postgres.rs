use std::time::Duration;

use serde_json::Value;
use tokio::net::TcpStream;
use tokio_postgres::{Client, Config, NoTls};

use crate::plan::{Plan, parse_postgres};
use crate::tls::Io;
use crate::{Blocker, Blocking, Error, Target};

const TIMEOUT: Duration = Duration::from_secs(10);
const STATEMENT_TIMEOUT: &str = "30s";

fn fail(context: &str, e: impl std::fmt::Display) -> Error {
    Error::new(format!("{context}: {e}"))
}

async fn connect(target: &Target) -> Result<Client, Error> {
    connect_as(target, "QueryTap EXPLAIN").await
}

/// Logs in with `application_name` set, so the session is easy to spot on the server.
pub(crate) async fn connect_as(target: &Target, application: &str) -> Result<Client, Error> {
    let mut config = Config::new();
    config
        .user(&target.user)
        .password(&target.password)
        .dbname(&target.database)
        .application_name(application);
    let tcp = TcpStream::connect((target.host.as_str(), target.port))
        .await
        .map_err(|e| fail("Could not reach the database", e))?;
    tcp.set_nodelay(true).ok();
    // TLS is negotiated here so the listener's trust settings apply; tokio-postgres then sees a
    // plain stream.
    let stream: Box<dyn Io> = match &target.tls {
        None => Box::new(tcp),
        Some(tls) => crate::tls::upgrade(tls, tcp).await?,
    };
    let (client, conn) = config
        .connect_raw(stream, NoTls)
        .await
        .map_err(|e| fail("Could not log in", e))?;
    tokio::spawn(conn);
    Ok(client)
}

pub async fn explain(
    target: &Target,
    sql: &str,
    analyze: bool,
    buffers: bool,
    writes: bool,
) -> Result<Plan, Error> {
    tokio::time::timeout(
        TIMEOUT + Duration::from_secs(35),
        run(target, sql, analyze, buffers, writes),
    )
    .await
    .map_err(|_| Error::new("The database did not answer in time."))?
}

async fn run(
    target: &Target,
    sql: &str,
    analyze: bool,
    buffers: bool,
    writes: bool,
) -> Result<Plan, Error> {
    let client = tokio::time::timeout(TIMEOUT, connect(target))
        .await
        .map_err(|_| Error::new("The database did not answer in time."))??;
    let begin = if writes { "begin" } else { "begin read only" };
    let options = match (analyze, buffers) {
        (true, true) => "analyze, buffers, format json",
        (true, false) => "analyze, format json",
        (false, _) => "format json",
    };
    let result = async {
        if analyze {
            client
                .batch_execute(&format!(
                    "{begin}; set local statement_timeout = '{STATEMENT_TIMEOUT}'"
                ))
                .await?;
        }
        // The extended protocol takes one statement only, whatever the text holds.
        client
            .query_one(&format!("explain ({options}) {sql}"), &[])
            .await
            .map(|row| row.get::<_, Value>(0))
    }
    .await;
    if analyze {
        let _ = client.batch_execute("rollback").await;
    }
    let value = result.map_err(|e| {
        Error::new(
            e.as_db_error()
                .map_or_else(|| e.to_string(), |d| d.message().to_owned()),
        )
    })?;
    parse_postgres(&value)
        .ok_or_else(|| Error::new("The server returned a plan in an unknown format."))
}

const WAITING: &str =
    "select a.pid, pg_blocking_pids(a.pid), a.wait_event_type, a.wait_event, a.state, a.query,
        (extract(epoch from (now() - a.query_start)) * 1000)::bigint,
        l.locktype, l.mode, l.relation::regclass::text
     from pg_stat_activity a
     left join pg_locks l on l.pid = a.pid and not l.granted
     where a.pid = $1
     limit 1";

const BLOCKERS: &str = "select pid, state, query from pg_stat_activity where pid = any($1)";

pub async fn blocking(target: &Target, pid: i32) -> Result<Option<Blocking>, Error> {
    tokio::time::timeout(TIMEOUT * 2, async {
        let client = tokio::time::timeout(TIMEOUT, connect(target))
            .await
            .map_err(|_| Error::new("The database did not answer in time."))??;
        client
            .batch_execute("set statement_timeout = '5s'")
            .await
            .map_err(|e| fail("Could not look up locks", e))?;
        let Some(row) = client
            .query_opt(WAITING, &[&pid])
            .await
            .map_err(|e| fail("Could not look up locks", e))?
        else {
            return Ok(None);
        };
        let blocking_pids: Vec<i32> = row.get(1);
        if blocking_pids.is_empty() {
            return Ok(None);
        }
        let blockers = client
            .query(BLOCKERS, &[&blocking_pids])
            .await
            .map_err(|e| fail("Could not look up locks", e))?
            .iter()
            .map(|r| Blocker {
                pid: r.get(0),
                state: r.get(1),
                query: r.get(2),
            })
            .collect();
        Ok(Some(Blocking {
            waiting_pid: row.get(0),
            blocking_pids,
            wait_event: row.get(3),
            waited_ms: row.get::<_, Option<i64>>(6).unwrap_or(0).max(0) as u64,
            lock_type: row.get(7),
            lock_mode: row.get(8),
            relation: row.get(9),
            blockers,
        }))
    })
    .await
    .map_err(|_| Error::new("The database did not answer in time."))?
}
