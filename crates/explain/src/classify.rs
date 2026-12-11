use std::ops::ControlFlow;

use sqlparser::ast::{Query, SetExpr, Statement, Visit, Visitor};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;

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
        "select", "with", "values", "table", "insert", "update", "delete", "merge",
    ]
    .iter()
    .any(|k| word.eq_ignore_ascii_case(k))
}

/// Whether running the statement could change data. Anything that does not parse counts as a
/// write, so the caller asks for confirmation.
pub fn writes(sql: &str) -> bool {
    let Ok(statements) = Parser::parse_sql(&PostgreSqlDialect {}, sql) else {
        return true;
    };
    let mut visitor = Writes(statements.len() != 1);
    let _ = statements.visit(&mut visitor);
    visitor.0
}

#[cfg(test)]
mod tests {
    use super::{explainable, writes};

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
        assert!(!writes("select * from orders where id = 1"));
        assert!(!writes("with a as (select 1) select * from a"));
    }

    #[test]
    fn writes_are_detected() {
        for sql in [
            "insert into t values (1)",
            "update t set a = 1",
            "delete from t",
            "with d as (delete from t returning *) select * from d",
            "select * into copy from t",
            "create table x (a int)",
            "select 1; select 2",
            "this is not sql",
        ] {
            assert!(writes(sql), "{sql}");
        }
    }
}
