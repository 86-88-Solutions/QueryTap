//! Runs `EXPLAIN` and `EXPLAIN ANALYZE` against a listener's upstream and returns the plan as an
//! engine-neutral tree. Each engine lives in its own module with the same shape as `postgres`.

mod classify;
mod compare;
mod findings;
pub mod indexes;
mod locks;
mod mssql;
mod mysql;
mod plan;
mod postgres;
pub mod replay;
mod suggest;
mod tls;
pub mod whatif;

use std::fmt;

use querytap_proxy::Upstream;

pub use classify::{explainable, writes};
pub use compare::{COST_FACTOR, COST_FLOOR, worse};
pub use findings::{Finding, Kind, findings};
pub use locks::{BlockerView, blocked_detail};
pub use plan::{Buffers, Detail, MissingIndex, Plan, PlanNode, TableRef};
pub use suggest::IndexSuggestion;

/// The listener's engine decides how to connect and which `EXPLAIN` to run.
pub use querytap_proxy::Engine;

/// Where to connect and how to log in. The password is only used for this call.
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub database: String,
    pub password: String,
    pub tls: Option<Upstream>,
}

#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl Error {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub(crate) fn sql_server() -> Self {
        Self::new("Not available for SQL Server yet.")
    }
}

/// What a database says about a session that is waiting on a lock.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blocking {
    pub waiting_pid: i32,
    pub blocking_pids: Vec<i32>,
    pub lock_type: Option<String>,
    pub lock_mode: Option<String>,
    pub relation: Option<String>,
    pub wait_event: Option<String>,
    /// How long the waiting statement has been running.
    pub waited_ms: u64,
    /// The sessions in `blocking_pids` that the database still lists, with their query text.
    pub blockers: Vec<Blocker>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocker {
    pub pid: i32,
    pub state: Option<String>,
    /// The session's current or last query, as the database holds it. Not masked.
    pub query: Option<String>,
}

/// Asks the database which sessions block the backend `pid`. `None` when it is not waiting on
/// another session. Only reads; never cancels or terminates anything.
pub async fn blocking(
    engine: Engine,
    target: &Target,
    pid: i32,
) -> Result<Option<Blocking>, Error> {
    match engine {
        Engine::Postgres => postgres::blocking(target, pid).await,
        Engine::MySql => mysql::blocking(target, pid).await,
        Engine::SqlServer => mssql::blocking(target, pid).await,
    }
}

/// How to run `EXPLAIN`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Run the statement inside a transaction that is always rolled back.
    pub analyze: bool,
    /// With `analyze`, also report buffer use and I/O timing. Postgres only; MySQL ignores it.
    pub buffers: bool,
    /// Needed for `analyze` on a statement that writes.
    pub confirm_writes: bool,
}

/// Explains `sql` against the target. See [`Options`].
pub async fn explain(
    engine: Engine,
    target: &Target,
    sql: &str,
    options: Options,
) -> Result<Plan, Error> {
    let Options {
        analyze,
        buffers,
        confirm_writes,
    } = options;
    let sql = sql.trim().trim_end_matches(';').trim_end();
    if sql.is_empty() {
        return Err(Error::new("Enter a statement to explain."));
    }
    let writes = writes(engine, sql);
    if analyze && writes && !confirm_writes {
        return Err(Error::new(
            "This statement writes data. Confirm that it may run inside a rolled-back transaction.",
        ));
    }
    let mut plan = match engine {
        Engine::Postgres => postgres::explain(target, sql, analyze, buffers, writes).await,
        Engine::MySql => mysql::explain(target, sql, analyze, writes).await,
        Engine::SqlServer => mssql::explain(target, sql, analyze).await,
    }?;
    plan.findings = findings(&plan);
    indexes::check_findings(engine, target, &mut plan.findings).await;
    Ok(plan)
}
