//! What-if checks with the HypoPG extension: a hypothetical index lives in one session's memory
//! only, so `EXPLAIN` can show the plan with the index without building it. QueryTap never
//! creates a real index.

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio_postgres::Client;

use crate::{Engine, Error, IndexSuggestion, Target};

const TIMEOUT: Duration = Duration::from_secs(10);
const STATEMENT_TIMEOUT: &str = "10s";
/// HypoPG names its indexes `<oid>btree_table_column`.
const HYPOTHETICAL: char = '<';

/// The planner's cost for one query without and with the hypothetical index.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryCost {
    pub before: f64,
    pub after: f64,
    /// The plan with the index uses it.
    pub uses_index: bool,
}

/// What a check found for one suggestion. Each query gets its own result, in the order given.
#[derive(Debug, Clone, PartialEq)]
pub enum WhatIf {
    /// HypoPG is not installed in the target database, or the engine is not PostgreSQL.
    Unavailable,
    Checked(Vec<Result<QueryCost, String>>),
}

/// Plans each of `queries` without and with `index` as a hypothetical index. The session is read
/// only, and plain `EXPLAIN` never runs a query.
pub async fn what_if(
    engine: Engine,
    target: &Target,
    index: &IndexSuggestion,
    queries: &[String],
) -> Result<WhatIf, Error> {
    if engine != Engine::Postgres {
        return Ok(WhatIf::Unavailable);
    }
    tokio::time::timeout(TIMEOUT * 4, run(target, index, queries))
        .await
        .map_err(|_| Error::new("The database did not answer in time."))?
}

fn message(e: tokio_postgres::Error) -> String {
    e.as_db_error()
        .map_or_else(|| e.to_string(), |d| d.message().to_owned())
}

async fn run(
    target: &Target,
    index: &IndexSuggestion,
    queries: &[String],
) -> Result<WhatIf, Error> {
    let client = tokio::time::timeout(
        TIMEOUT,
        crate::postgres::connect_as(target, "QueryTap what-if"),
    )
    .await
    .map_err(|_| Error::new("The database did not answer in time."))??;
    let installed = client
        .query_opt("select 1 from pg_extension where extname = 'hypopg'", &[])
        .await
        .map_err(|e| Error::new(message(e)))?
        .is_some();
    if !installed {
        return Ok(WhatIf::Unavailable);
    }
    client
        .batch_execute(&format!(
            "set default_transaction_read_only = on; set statement_timeout = '{STATEMENT_TIMEOUT}'"
        ))
        .await
        .map_err(|e| Error::new(message(e)))?;
    let result = check(&client, index, queries).await;
    // Hypothetical indexes live until the session ends, which is now. Drop them anyway.
    let _ = client.batch_execute("select hypopg_reset()").await;
    result.map(WhatIf::Checked)
}

async fn check(
    client: &Client,
    index: &IndexSuggestion,
    queries: &[String],
) -> Result<Vec<Result<QueryCost, String>>, Error> {
    let mut before = Vec::with_capacity(queries.len());
    for sql in queries {
        before.push(plan(client, sql).await);
    }
    client
        .query_one(
            "select indexrelid from hypopg_create_index($1)",
            &[&index.sql(Engine::Postgres)],
        )
        .await
        .map_err(|e| Error::new(format!("HypoPG could not create the index: {}", message(e))))?;
    let mut out = Vec::with_capacity(queries.len());
    for (sql, before) in queries.iter().zip(before) {
        out.push(match (before, plan(client, sql).await) {
            (Ok(b), Ok(a)) => Ok(QueryCost {
                before: b.0,
                after: a.0,
                uses_index: a.1,
            }),
            (Err(e), _) | (_, Err(e)) => Err(e),
        });
    }
    Ok(out)
}

/// The plan's total cost, and whether it uses a hypothetical index.
async fn plan(client: &Client, sql: &str) -> Result<(f64, bool), String> {
    let value: Value = client
        .query_one(&format!("explain (format json) {sql}"), &[])
        .await
        .map(|row| row.get(0))
        .map_err(message)?;
    let top = &value[0]["Plan"];
    let cost = top["Total Cost"]
        .as_f64()
        .ok_or("The server returned a plan in an unknown format.")?;
    Ok((cost, uses_hypothetical(top)))
}

fn uses_hypothetical(node: &Value) -> bool {
    node["Index Name"]
        .as_str()
        .is_some_and(|n| n.starts_with(HYPOTHETICAL))
        || node["Plans"]
            .as_array()
            .is_some_and(|c| c.iter().any(uses_hypothetical))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn finds_a_hypothetical_index_anywhere_in_the_plan() {
        let plan = json!({
            "Node Type": "Nested Loop",
            "Plans": [
                { "Node Type": "Seq Scan" },
                { "Node Type": "Index Scan", "Index Name": "<13543>btree_orders_customer_id" },
            ],
        });
        assert!(super::uses_hypothetical(&plan));
        let real = json!({ "Node Type": "Index Scan", "Index Name": "orders_pkey" });
        assert!(!super::uses_hypothetical(&real));
    }
}
