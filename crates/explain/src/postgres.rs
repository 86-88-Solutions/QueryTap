use std::time::Duration;

use serde_json::Value;
use tokio::net::TcpStream;
use tokio_postgres::{Client, Config, NoTls};

use crate::plan::{Plan, parse_postgres};
use crate::tls::Io;
use crate::{Error, Target};

const TIMEOUT: Duration = Duration::from_secs(10);
const STATEMENT_TIMEOUT: &str = "30s";

fn fail(context: &str, e: impl std::fmt::Display) -> Error {
    Error::new(format!("{context}: {e}"))
}

async fn connect(target: &Target) -> Result<Client, Error> {
    let mut config = Config::new();
    config
        .user(&target.user)
        .password(&target.password)
        .dbname(&target.database)
        .application_name("QueryTap EXPLAIN");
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
    writes: bool,
) -> Result<Plan, Error> {
    tokio::time::timeout(
        TIMEOUT + Duration::from_secs(35),
        run(target, sql, analyze, writes),
    )
    .await
    .map_err(|_| Error::new("The database did not answer in time."))?
}

async fn run(target: &Target, sql: &str, analyze: bool, writes: bool) -> Result<Plan, Error> {
    let client = tokio::time::timeout(TIMEOUT, connect(target))
        .await
        .map_err(|_| Error::new("The database did not answer in time."))??;
    let begin = if writes { "begin" } else { "begin read only" };
    let options = if analyze {
        "analyze, format json"
    } else {
        "format json"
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
