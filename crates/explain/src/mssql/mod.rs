//! `EXPLAIN` for SQL Server, from the XML plans of `SHOWPLAN_XML` and `STATISTICS XML`.

mod locks;
pub mod plan;
pub(crate) mod replay;

pub use locks::blocking;

use std::time::Duration;

use querytap_proxy::DbError;
use querytap_proxy::mssql::{Client, Credentials, ResultSet};

use crate::{Error, Plan, Target};

const TIMEOUT: Duration = Duration::from_secs(10);
const STATEMENT_TIMEOUT: Duration = Duration::from_secs(30);
const NO_ANSWER: &str = "The database did not answer in time.";

/// "SHOWPLAN permission denied in database".
const SHOWPLAN_DENIED: &str = "262";
const PLAN_COLUMN: &str = "Microsoft SQL Server 2005 XML Showplan";

/// Logs in with `application` set, so the session is easy to spot on the server.
pub(crate) async fn connect(target: &Target, application: &str) -> Result<Client, Error> {
    let credentials = Credentials {
        user: &target.user,
        password: &target.password,
        database: &target.database,
        application,
    };
    let connect = Client::connect(&target.host, target.port, target.tls.as_ref(), credentials);
    tokio::time::timeout(TIMEOUT, connect)
        .await
        .map_err(|_| Error::new(NO_ANSWER))?
        .map_err(|e| Error::new(format!("Could not log in: {e}")))
}

pub async fn explain(target: &Target, sql: &str, analyze: bool) -> Result<Plan, Error> {
    if analyze && crate::classify::commits(sql) {
        return Err(Error::new(
            "This statement has a COMMIT, so QueryTap cannot roll it back. Run EXPLAIN without \
             ANALYZE instead.",
        ));
    }
    let mut client = connect(target, "QueryTap EXPLAIN").await?;
    // Closing the connection rolls back whatever is still open.
    let Ok(sets) = tokio::time::timeout(STATEMENT_TIMEOUT, run(&mut client, sql, analyze)).await
    else {
        client.cancel().await;
        return Err(Error::new(NO_ANSWER));
    };
    let sets = sets.map_err(|e| denied(target, e))?;
    let documents: Vec<&str> = sets
        .iter()
        .flat_map(|s| &s.rows)
        .filter_map(|r| r.first()?.as_deref())
        .collect();
    if documents.is_empty() {
        return Err(Error::new("The server returned no plan."));
    }
    plan::parse(&documents)
        .ok_or_else(|| Error::new("The server returned a plan in an unknown format."))
}

async fn run(client: &mut Client, sql: &str, analyze: bool) -> Result<Vec<ResultSet>, DbError> {
    let is_plan = |columns: &[String]| columns.first().is_some_and(|c| c == PLAN_COLUMN);
    if !analyze {
        client.query("SET SHOWPLAN_XML ON", is_plan).await?;
        return client.query(sql, is_plan).await;
    }
    client
        .query("SET STATISTICS XML ON; BEGIN TRANSACTION", is_plan)
        .await?;
    let sets = client.query(sql, is_plan).await?;
    client
        .query("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION", |_| false)
        .await?;
    Ok(sets)
}

/// A name as T-SQL writes it, whatever characters it has.
fn quote(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

fn denied(target: &Target, e: DbError) -> Error {
    if e.code != SHOWPLAN_DENIED {
        return Error::new(e.message);
    }
    let database = if target.database.is_empty() {
        String::new()
    } else {
        format!("USE {}; ", quote(&target.database))
    };
    Error::new(format!(
        "{} An administrator can allow it with: {database}GRANT SHOWPLAN TO {};",
        e.message,
        quote(&target.user)
    ))
}
