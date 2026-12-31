use sqlparser::ast::Statement;
use sqlparser::dialect::{MsSqlDialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::Parser;

use crate::tsql;

/// The SQL syntax a query is written in, from its listener's engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Dialect {
    #[default]
    Postgres,
    /// MySQL and MariaDB.
    MySql,
    /// Transact-SQL.
    SqlServer,
}

impl Dialect {
    pub(crate) fn parser(self) -> &'static dyn sqlparser::dialect::Dialect {
        match self {
            Self::Postgres => &PostgreSqlDialect {},
            Self::MySql => &MySqlDialect {},
            Self::SqlServer => &MsSqlDialect {},
        }
    }

    /// The statements in `sql`. Empty when the parser does not understand it.
    pub(crate) fn parse(self, sql: &str) -> Vec<Statement> {
        match self {
            Self::SqlServer => tsql::parse(sql),
            _ => Parser::parse_sql(self.parser(), sql).unwrap_or_default(),
        }
    }

    /// Whether a query with this fingerprint only reads.
    pub(crate) fn is_read(self, fingerprint: &str) -> bool {
        let verb = match self {
            Self::SqlServer => tsql::verb(fingerprint),
            _ => fingerprint,
        };
        verb.starts_with("select") || verb.starts_with("with")
    }

    /// What bounds a result in this dialect, for issue texts.
    pub(crate) fn limit(self) -> &'static str {
        match self {
            Self::SqlServer => "TOP or FETCH",
            _ => "LIMIT or FETCH",
        }
    }
}
