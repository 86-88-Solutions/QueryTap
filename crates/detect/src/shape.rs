use std::ops::ControlFlow;

use sqlparser::ast::{BinaryOperator, Expr, Query, Statement, Value, Visit, Visitor};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;

/// Risky query shapes found in the SQL text, including inside subqueries and CTEs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Shapes {
    pub write_without_where: bool,
    pub leading_wildcard_like: bool,
    pub limit_without_order: bool,
}

pub fn shapes(sql: &str) -> Shapes {
    let mut found = Shapes::default();
    if let Ok(statements) = Parser::parse_sql(&PostgreSqlDialect {}, sql) {
        for statement in &statements {
            let _ = statement.visit(&mut found);
        }
    }
    found
}

impl Visitor for Shapes {
    type Break = ();

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        let selection = match statement {
            Statement::Update(update) => &update.selection,
            Statement::Delete(delete) => &delete.selection,
            _ => return ControlFlow::Continue(()),
        };
        if selection.as_ref().is_none_or(is_always_true) {
            self.write_without_where = true;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if query.limit_clause.is_some() && query.order_by.is_none() {
            self.limit_without_order = true;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        if let Expr::Like { pattern, .. } | Expr::ILike { pattern, .. } = expr
            && starts_with_wildcard(pattern)
        {
            self.leading_wildcard_like = true;
        }
        ControlFlow::Continue(())
    }
}

fn is_always_true(expr: &Expr) -> bool {
    match expr {
        Expr::Nested(inner) => is_always_true(inner),
        Expr::Value(v) => matches!(v.value, Value::Boolean(true)),
        Expr::BinaryOp { left, op, right } => match (op, left.as_ref(), right.as_ref()) {
            (BinaryOperator::Eq, Expr::Value(a), Expr::Value(b)) => {
                matches!((&a.value, &b.value), (Value::Number(x, _), Value::Number(y, _)) if x == y)
            }
            (BinaryOperator::And, a, b) => is_always_true(a) && is_always_true(b),
            _ => false,
        },
        _ => false,
    }
}

/// A pattern that starts with `%` or `_`, as a literal or as the first part of a `||` chain.
/// Bound parameters are not known from the SQL text, so they are never flagged.
fn starts_with_wildcard(pattern: &Expr) -> bool {
    match pattern {
        Expr::Value(v) => match &v.value {
            Value::SingleQuotedString(s) | Value::EscapedStringLiteral(s) => {
                s.starts_with(['%', '_'])
            }
            _ => false,
        },
        Expr::Nested(inner) => starts_with_wildcard(inner),
        Expr::BinaryOp {
            left,
            op: BinaryOperator::StringConcat,
            ..
        } => starts_with_wildcard(left),
        _ => false,
    }
}
