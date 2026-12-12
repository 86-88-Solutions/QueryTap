use std::ops::ControlFlow;

use sqlparser::ast::{
    BinaryOperator, Expr, FunctionArg, FunctionArgExpr, FunctionArguments, GroupByExpr, InTarget,
    JoinConstraint, JoinOperator, LimitClause, ObjectNamePart, OrderByKind, Query, Select,
    SelectItem, SetExpr, Statement, TableFactor, Value, Visit, Visitor,
};
use sqlparser::parser::Parser;

use crate::Dialect;

/// Risky query shapes found in the SQL text, including inside subqueries and CTEs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Shapes {
    pub write_without_where: bool,
    pub leading_wildcard_like: bool,
    pub limit_without_order: bool,
    /// The largest literal `OFFSET`.
    pub max_offset: u64,
    /// The longest `IN` list.
    pub max_in_list: usize,
    /// The number of bind parameters: the highest `$n`, or the count of `?`.
    pub params: usize,
    pub order_by_random: bool,
    pub cartesian_join: bool,
    pub not_in_subquery: bool,
    /// A column compared with a number or string written into the SQL.
    pub literal_filter: bool,
    question_marks: usize,
}

pub fn shapes(sql: &str, dialect: Dialect) -> Shapes {
    let mut found = Shapes::default();
    if let Ok(statements) = Parser::parse_sql(dialect.parser(), sql) {
        for statement in &statements {
            let _ = statement.visit(&mut found);
        }
    }
    found.params = found.params.max(found.question_marks);
    found
}

/// The table of a `SELECT count(*) FROM table` with no filter, joins or grouping.
pub fn count_table(sql: &str, dialect: Dialect) -> Option<String> {
    let statements = Parser::parse_sql(dialect.parser(), sql).ok()?;
    let [Statement::Query(query)] = statements.as_slice() else {
        return None;
    };
    let SetExpr::Select(select) = query.body.as_ref() else {
        return None;
    };
    let [
        SelectItem::UnnamedExpr(Expr::Function(f))
        | SelectItem::ExprWithAlias {
            expr: Expr::Function(f),
            ..
        },
    ] = select.projection.as_slice()
    else {
        return None;
    };
    let counts_rows = match &f.args {
        FunctionArguments::List(list) => matches!(
            list.args.as_slice(),
            [FunctionArg::Unnamed(FunctionArgExpr::Wildcard)]
                | [FunctionArg::Unnamed(FunctionArgExpr::Expr(Expr::Value(_)))]
        ),
        _ => false,
    };
    let [from] = select.from.as_slice() else {
        return None;
    };
    let TableFactor::Table { name, .. } = &from.relation else {
        return None;
    };
    let plain = f.name.to_string().eq_ignore_ascii_case("count")
        && counts_rows
        && from.joins.is_empty()
        && select.selection.is_none()
        && matches!(&select.group_by, GroupByExpr::Expressions(e, _) if e.is_empty());
    plain.then(|| {
        name.0
            .iter()
            .filter_map(ObjectNamePart::as_ident)
            .map(|i| i.value.to_lowercase())
            .collect::<Vec<_>>()
            .join(".")
    })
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
        let offset = match &query.limit_clause {
            Some(LimitClause::LimitOffset { offset, .. }) => offset.as_ref().map(|o| &o.value),
            Some(LimitClause::OffsetCommaLimit { offset, .. }) => Some(offset),
            None => None,
        };
        if let Some(Expr::Value(v)) = offset
            && let Value::Number(n, _) = &v.value
        {
            self.max_offset = self.max_offset.max(n.parse().unwrap_or(0));
        }
        if let Some(order) = &query.order_by
            && let OrderByKind::Expressions(items) = &order.kind
            && items.iter().any(|i| is_random(&i.expr))
        {
            self.order_by_random = true;
        }
        self.visit_selects(&query.body);
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        match expr {
            Expr::In {
                target, negated, ..
            } => match target {
                InTarget::List(list) => self.max_in_list = self.max_in_list.max(list.len()),
                InTarget::Subquery(_) if *negated => self.not_in_subquery = true,
                _ => {}
            },
            Expr::Value(v) => {
                if let Value::Placeholder(p) = &v.value {
                    match p.strip_prefix('$').map(str::parse::<usize>) {
                        Some(Ok(n)) => self.params = self.params.max(n),
                        _ => self.question_marks += 1,
                    }
                }
            }
            Expr::BinaryOp { left, op, right }
                if is_comparison(op)
                    && ((is_column(left) && is_literal(right))
                        || (is_literal(left) && is_column(right))) =>
            {
                self.literal_filter = true;
            }
            _ => {}
        }
        if let Expr::Like { pattern, .. } | Expr::ILike { pattern, .. } = expr
            && starts_with_wildcard(pattern)
        {
            self.leading_wildcard_like = true;
        }
        ControlFlow::Continue(())
    }
}

impl Shapes {
    fn visit_selects(&mut self, body: &SetExpr) {
        match body {
            SetExpr::Select(select) => self.visit_select(select),
            SetExpr::SetOperation { left, right, .. } => {
                self.visit_selects(left);
                self.visit_selects(right);
            }
            _ => {}
        }
    }

    fn visit_select(&mut self, select: &Select) {
        let plain = |t: &TableFactor| matches!(t, TableFactor::Table { .. });
        for from in &select.from {
            for join in &from.joins {
                let constraint = match &join.join_operator {
                    JoinOperator::CrossJoin(c)
                    | JoinOperator::Join(c)
                    | JoinOperator::Inner(c)
                    | JoinOperator::Left(c)
                    | JoinOperator::LeftOuter(c)
                    | JoinOperator::Right(c)
                    | JoinOperator::RightOuter(c)
                    | JoinOperator::FullOuter(c) => c,
                    _ => continue,
                };
                if matches!(constraint, JoinConstraint::None)
                    && plain(&join.relation)
                    && plain(&from.relation)
                {
                    self.cartesian_join = true;
                }
            }
        }
        if select.from.len() > 1
            && select.selection.is_none()
            && select.from.iter().all(|f| plain(&f.relation))
        {
            self.cartesian_join = true;
        }
    }
}

fn is_random(expr: &Expr) -> bool {
    matches!(expr, Expr::Function(f) if f.name.0.last()
        .and_then(ObjectNamePart::as_ident)
        .is_some_and(|i| ["random", "rand"].contains(&i.value.to_lowercase().as_str())))
}

fn is_comparison(op: &BinaryOperator) -> bool {
    use BinaryOperator::*;
    matches!(op, Eq | NotEq | Lt | LtEq | Gt | GtEq)
}

fn is_column(expr: &Expr) -> bool {
    matches!(expr, Expr::Identifier(_) | Expr::CompoundIdentifier(_))
}

fn is_literal(expr: &Expr) -> bool {
    matches!(expr, Expr::Value(v) if matches!(
        v.value,
        Value::Number(..) | Value::SingleQuotedString(_) | Value::EscapedStringLiteral(_)
    ))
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
