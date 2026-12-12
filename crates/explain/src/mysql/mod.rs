//! `EXPLAIN` for MySQL and MariaDB.

mod client;
pub mod plan;

use std::time::Duration;

use serde_json::Value;

use crate::{Error, Plan, Target};
use client::Client;

const TIMEOUT: Duration = Duration::from_secs(10);
const STATEMENT_TIMEOUT_SECS: u64 = 30;

pub async fn explain(
    target: &Target,
    sql: &str,
    analyze: bool,
    writes: bool,
) -> Result<Plan, Error> {
    tokio::time::timeout(
        TIMEOUT + Duration::from_secs(STATEMENT_TIMEOUT_SECS + 5),
        run(target, sql, analyze, writes),
    )
    .await
    .map_err(|_| Error::new("The database did not answer in time."))?
}

async fn run(target: &Target, sql: &str, analyze: bool, writes: bool) -> Result<Plan, Error> {
    let mut client = tokio::time::timeout(TIMEOUT, Client::connect(target))
        .await
        .map_err(|_| Error::new("The database did not answer in time."))??;
    let mariadb = client.mariadb();
    // MySQL 8.3 and newer print a tree with timings; older servers do not know the setting.
    let tree = !mariadb
        && client
            .query("SET SESSION explain_json_format_version = 2")
            .await
            .is_ok();
    if analyze && !mariadb && !tree {
        return Err(Error::new(
            "EXPLAIN ANALYZE needs MySQL 8.3 or newer. Run EXPLAIN without ANALYZE instead.",
        ));
    }
    let statement = match (analyze, mariadb) {
        (true, true) => format!("ANALYZE FORMAT=JSON {sql}"),
        (true, false) => format!("EXPLAIN ANALYZE FORMAT=JSON {sql}"),
        (false, _) => format!("EXPLAIN FORMAT=JSON {sql}"),
    };
    let result = async {
        if analyze {
            let limit = if mariadb {
                format!("SET SESSION max_statement_time = {STATEMENT_TIMEOUT_SECS}")
            } else {
                format!(
                    "SET SESSION max_execution_time = {}",
                    STATEMENT_TIMEOUT_SECS * 1000
                )
            };
            client.query(&limit).await?;
            let begin = if writes {
                "START TRANSACTION"
            } else {
                "START TRANSACTION READ ONLY"
            };
            client.query(begin).await?;
        }
        client.query(&statement).await
    }
    .await;
    if analyze {
        let _ = client.query("ROLLBACK").await;
    }
    let rows = result?;
    let text = rows
        .first()
        .and_then(|row| row.first().cloned().flatten())
        .ok_or_else(|| Error::new("The server returned no plan."))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| Error::new("The server returned a plan in an unknown format."))?;
    let parsed = if value.get("query_block").is_some() {
        plan::parse_blocks(&value, sql)
    } else {
        plan::parse_tree(&value)
    };
    parsed.ok_or_else(|| Error::new("The server returned a plan in an unknown format."))
}
