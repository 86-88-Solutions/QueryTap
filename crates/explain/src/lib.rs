//! Runs `EXPLAIN` and `EXPLAIN ANALYZE` against a listener's upstream and returns the plan as an
//! engine-neutral tree. Each engine lives in its own module with the same shape as `postgres`.

mod classify;
mod compare;
mod findings;
mod plan;
mod postgres;
mod suggest;
mod tls;

use std::fmt;

use querytap_proxy::Upstream;

pub use classify::{explainable, writes};
pub use compare::{COST_FACTOR, COST_FLOOR, worse};
pub use findings::{Finding, Kind, findings};
pub use plan::{Detail, Plan, PlanNode, TableRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Postgres,
}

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
}

/// `analyze` runs the statement inside a transaction that is always rolled back. A statement
/// that writes needs `confirm_writes` as well.
pub async fn explain(
    engine: Engine,
    target: &Target,
    sql: &str,
    analyze: bool,
    confirm_writes: bool,
) -> Result<Plan, Error> {
    let sql = sql.trim().trim_end_matches(';').trim_end();
    if sql.is_empty() {
        return Err(Error::new("Enter a statement to explain."));
    }
    let writes = writes(sql);
    if analyze && writes && !confirm_writes {
        return Err(Error::new(
            "This statement writes data. Confirm that it may run inside a rolled-back transaction.",
        ));
    }
    match engine {
        Engine::Postgres => postgres::explain(target, sql, analyze, writes).await,
    }
}
