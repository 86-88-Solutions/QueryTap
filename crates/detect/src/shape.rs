use std::ops::ControlFlow;

use sqlparser::ast::{
    BinaryOperator, Expr, FromTable, FunctionArg, FunctionArgExpr, FunctionArguments, GroupByExpr,
    InTarget, JoinConstraint, JoinOperator, LimitClause, ObjectNamePart, OrderBy, OrderByKind,
    Query, Select, SelectItem, SetExpr, Statement, TableFactor, TableWithJoins,
    UpdateTableFromKind, Value, Visit, Visitor,
};

use crate::{Dialect, tsql};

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
    /// The number of bind parameters: the highest `$n`, the count of `?`, or the
    /// different `@name`s.
    pub params: usize,
    pub order_by_random: bool,
    pub cartesian_join: bool,
    pub not_in_subquery: bool,
    /// A column compared with a number or string written into the SQL.
    pub literal_filter: bool,
    question_marks: usize,
    dialect: Dialect,
    /// The statement writes only some rows by other means than a `WHERE`.
    limited_write: bool,
}

pub fn shapes(sql: &str, dialect: Dialect) -> Shapes {
    let mut found = Shapes {
        dialect,
        ..Shapes::default()
    };
    if dialect == Dialect::SqlServer {
        found.limited_write = tsql::limits_write(sql);
        found.params = tsql::parameters(sql);
    }
    for statement in &dialect.parse(sql) {
        let _ = statement.visit(&mut found);
    }
    found.params = found.params.max(found.question_marks);
    found
}

/// The table of a `SELECT count(*) FROM table` with no filter, joins or grouping.
pub fn count_table(sql: &str, dialect: Dialect) -> Option<String> {
    let statements = dialect.parse(sql);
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
    let function = f.name.to_string().to_lowercase();
    let plain = matches!(function.as_str(), "count" | "count_big")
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
        let (selection, from) = match statement {
            Statement::Update(update) => (
                &update.selection,
                match &update.from {
                    Some(
                        UpdateTableFromKind::BeforeSet(from) | UpdateTableFromKind::AfterSet(from),
                    ) => from.as_slice(),
                    None => &[],
                },
            ),
            Statement::Delete(delete) => (
                &delete.selection,
                match &delete.from {
                    FromTable::WithFromKeyword(from) | FromTable::WithoutKeyword(from) => {
                        from.as_slice()
                    }
                },
            ),
            _ => return ControlFlow::Continue(()),
        };
        let limited = self.dialect == Dialect::SqlServer
            && (self.limited_write || from.iter().any(is_filtered_by_join));
        if !limited && selection.as_ref().is_none_or(is_always_true) {
            self.write_without_where = true;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        let top = matches!(query.body.as_ref(), SetExpr::Select(s) if s.top.is_some());
        if (query.limit_clause.is_some()
            || query.fetch.is_some() && self.dialect == Dialect::SqlServer
            || top)
            && !query.order_by.as_ref().is_some_and(orders_rows)
        {
            self.limit_without_order = true;
        }
        // `WITH batch AS (SELECT TOP (100) ...) DELETE FROM batch`
        if query.with.is_some()
            && matches!(query.body.as_ref(), SetExpr::Update(_) | SetExpr::Delete(_))
        {
            self.limited_write = true;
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
            && items.iter().any(|i| is_random(&i.expr, self.dialect))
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

/// Whether an `ORDER BY` sorts by anything. SQL Server needs one for `OFFSET`, so ORMs write
/// `ORDER BY (SELECT 1)` when the query has none.
fn orders_rows(order: &OrderBy) -> bool {
    let OrderByKind::Expressions(items) = &order.kind else {
        return true;
    };
    !items.iter().all(|i| {
        matches!(&i.expr, Expr::Subquery(q)
            if matches!(q.body.as_ref(), SetExpr::Select(s) if s.from.is_empty()))
    })
}

/// `UPDATE o SET ... FROM orders o JOIN batch b ON ...` writes only the rows that match.
fn is_filtered_by_join(from: &TableWithJoins) -> bool {
    from.joins.iter().any(|j| {
        matches!(
            &j.join_operator,
            JoinOperator::Join(JoinConstraint::On(_)) | JoinOperator::Inner(JoinConstraint::On(_))
        )
    })
}

fn is_random(expr: &Expr, dialect: Dialect) -> bool {
    let names: &[&str] = match dialect {
        // RAND() gives one value for the whole query there.
        Dialect::SqlServer => &["newid"],
        _ => &["random", "rand"],
    };
    matches!(expr, Expr::Function(f) if f.name.0.last()
        .and_then(ObjectNamePart::as_ident)
        .is_some_and(|i| names.contains(&i.value.to_lowercase().as_str())))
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
        Value::Number(..)
            | Value::SingleQuotedString(_)
            | Value::EscapedStringLiteral(_)
            | Value::NationalStringLiteral(_)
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

/// A pattern that starts with `%` or `_`, as a literal or as the first part of a `||` or `+` chain.
/// Bound parameters are not known from the SQL text, so they are never flagged.
fn starts_with_wildcard(pattern: &Expr) -> bool {
    match pattern {
        Expr::Value(v) => match &v.value {
            Value::SingleQuotedString(s)
            | Value::EscapedStringLiteral(s)
            | Value::NationalStringLiteral(s) => s.starts_with(['%', '_']),
            _ => false,
        },
        Expr::Nested(inner) => starts_with_wildcard(inner),
        Expr::BinaryOp {
            left,
            op: BinaryOperator::StringConcat | BinaryOperator::Plus,
            ..
        } => starts_with_wildcard(left),
        _ => false,
    }
}
