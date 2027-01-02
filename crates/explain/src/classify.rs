use std::ops::ControlFlow;

use sqlparser::ast::{Query, SetExpr, Statement, Visit, Visitor};
use sqlparser::dialect::{Dialect, MsSqlDialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, Tokenizer};

use crate::Engine;

struct Writes(bool);

impl Visitor for Writes {
    type Break = ();

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        if !matches!(statement, Statement::Query(_)) {
            self.0 = true;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if matches!(&*query.body, SetExpr::Select(s) if s.into.is_some()) {
            self.0 = true;
        }
        ControlFlow::Continue(())
    }
}

/// T-SQL needs no semicolon between statements, and the parser takes `select 1 delete from t` for
/// one query. Keywords are reserved, so the words of a batch are safer to go by.
fn words(sql: &str) -> Option<Vec<String>> {
    let tokens = Tokenizer::new(&MsSqlDialect {}, sql).tokenize().ok()?;
    Some(
        tokens
            .into_iter()
            .filter_map(|t| match t {
                Token::Word(w) if w.quote_style.is_none() => Some(w.value.to_ascii_lowercase()),
                Token::SemiColon => Some(";".to_owned()),
                _ => None,
            })
            .collect(),
    )
}

const PLANNED: [&str; 7] = [
    "select", "insert", "update", "delete", "merge", "exec", "execute",
];

/// How a T-SQL statement that changes no data starts.
const READS: [&str; 6] = ["select", "with", "set", "declare", "use", "print"];

/// Words that only appear in T-SQL that can change data, or end the transaction around it.
const CHANGES: [&str; 32] = [
    "insert",
    "update",
    "delete",
    "merge",
    "into",
    "truncate",
    "exec",
    "execute",
    "create",
    "alter",
    "drop",
    "grant",
    "revoke",
    "deny",
    "backup",
    "restore",
    "bulk",
    "dbcc",
    "kill",
    "shutdown",
    "reconfigure",
    "checkpoint",
    "writetext",
    "updatetext",
    "openquery",
    "openrowset",
    "opendatasource",
    "begin",
    "commit",
    "rollback",
    "save",
    "receive",
];

/// Whether a T-SQL batch commits, which would keep its changes.
pub(crate) fn commits(sql: &str) -> bool {
    words(sql).is_none_or(|w| w.iter().any(|w| w == "commit"))
}

/// Whether `EXPLAIN` takes the statement: a query or a write, not `BEGIN`, `SET` or `VACUUM`.
pub fn explainable(engine: Engine, sql: &str) -> bool {
    if engine == Engine::SqlServer {
        // SQL Server plans a whole batch, and the procedures it calls, without running it.
        return words(sql).is_some_and(|w| w.iter().any(|w| PLANNED.contains(&w.as_str())));
    }
    let word: String = sql
        .trim_start()
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    [
        "select", "with", "values", "table", "insert", "update", "delete", "merge", "replace",
    ]
    .iter()
    .any(|k| word.eq_ignore_ascii_case(k))
}

/// Whether running the statement could change data. Anything that does not parse counts as a
/// write, so the caller asks for confirmation.
pub fn writes(engine: Engine, sql: &str) -> bool {
    if engine == Engine::SqlServer {
        return words(sql).is_none_or(|words| {
            words.split(|w| w == ";").any(|statement| {
                let first = statement.first().map(String::as_str);
                first.is_some_and(|w| !READS.contains(&w))
                    || statement.iter().any(|w| CHANGES.contains(&w.as_str()))
                    // A rollback does not give back a number of a sequence.
                    || statement.windows(2).any(|w| w[0] == "next" && w[1] == "value")
            })
        });
    }
    let dialect: &dyn Dialect = match engine {
        Engine::MySql => &MySqlDialect {},
        _ => &PostgreSqlDialect {},
    };
    let Ok(statements) = Parser::parse_sql(dialect, sql) else {
        return true;
    };
    let mut visitor = Writes(statements.len() != 1);
    let _ = statements.visit(&mut visitor);
    visitor.0
}

#[cfg(test)]
mod tests {
    use super::{commits, explainable, writes};
    use crate::Engine;

    #[test]
    fn explainable_statements() {
        assert!(explainable(Engine::Postgres, "  SELECT 1"));
        assert!(explainable(Engine::Postgres, "update t set a = 1"));
        assert!(!explainable(Engine::Postgres, "begin"));
        assert!(!explainable(Engine::Postgres, "vacuum t"));
        assert!(!explainable(Engine::Postgres, ""));
    }

    #[test]
    fn reads_do_not_write() {
        assert!(!writes(
            Engine::Postgres,
            "select * from orders where id = 1"
        ));
        assert!(!writes(
            Engine::Postgres,
            "with a as (select 1) select * from a"
        ));
    }

    #[test]
    fn mysql_syntax_reads() {
        assert!(!writes(
            Engine::MySql,
            "select `id` from `orders` where note = \"x\" limit 1"
        ));
        assert!(writes(Engine::MySql, "replace into t values (1)"));
        assert!(writes(Engine::Postgres, "select * into copy from t"));
    }

    #[test]
    fn writes_are_detected() {
        for sql in [
            "insert into t values (1)",
            "update t set a = 1",
            "delete from t",
            "with d as (delete from t returning *) select * from d",
            "create table x (a int)",
            "select 1; select 2",
            "this is not sql",
        ] {
            assert!(writes(Engine::Postgres, sql), "{sql}");
            assert!(writes(Engine::MySql, sql), "{sql}");
        }
    }

    #[test]
    fn t_sql_reads() {
        for sql in [
            "select top 5 [update], 'delete' from [orders] with (nolock) -- drop",
            "SET NOCOUNT ON; with a as (select 1 x) select * from a option (maxdop 1);",
            "declare @p int = 1 select * from t where id = @p",
        ] {
            assert!(!writes(Engine::SqlServer, sql), "{sql}");
            assert!(explainable(Engine::SqlServer, sql), "{sql}");
        }
    }

    #[test]
    fn t_sql_writes() {
        for sql in [
            "select 1 delete from t",
            "SET NOCOUNT ON; update t set a = 1",
            "select * into copy from t",
            "exec dbo.find @id = 1",
            "dbo.find 1",
            "select 1; dbo.find 1",
            "select next value for numbers",
            "select 'open",
        ] {
            assert!(writes(Engine::SqlServer, sql), "{sql}");
        }
        assert!(explainable(Engine::SqlServer, "exec dbo.find 1"));
        assert!(!explainable(Engine::SqlServer, "BEGIN TRANSACTION"));
        assert!(commits("update t set a = 1 COMMIT"));
        assert!(!commits("select [commit] from t"));
    }
}
