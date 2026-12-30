use std::ops::ControlFlow;

use sqlparser::ast::{Query, SetExpr, Statement, Visit, Visitor};
use sqlparser::dialect::{Dialect, MsSqlDialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::Parser;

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

/// Whether `EXPLAIN` takes the statement: a query or a write, not `BEGIN`, `SET` or `VACUUM`.
pub fn explainable(sql: &str) -> bool {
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
    let dialect: &dyn Dialect = match engine {
        Engine::Postgres => &PostgreSqlDialect {},
        Engine::MySql => &MySqlDialect {},
        Engine::SqlServer => &MsSqlDialect {},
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
    use super::{explainable, writes};
    use crate::Engine;

    #[test]
    fn explainable_statements() {
        assert!(explainable("  SELECT 1"));
        assert!(explainable("update t set a = 1"));
        assert!(!explainable("begin"));
        assert!(!explainable("vacuum t"));
        assert!(!explainable(""));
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
}
