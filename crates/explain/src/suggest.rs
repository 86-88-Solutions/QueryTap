//! Suggests an index for a big sequential scan from the scan's `Filter` text. The text is the
//! deparsed expression Postgres prints in a plan, for example
//! `((status = 'open'::text) AND (customer_id = 42))`.

use sqlparser::ast::{
    BinaryOperator, Expr, FunctionArg, FunctionArgExpr, FunctionArguments, Ident, InTarget,
};
use sqlparser::dialect::{Dialect, MsSqlDialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::Parser;

use serde::{Deserialize, Serialize};

use crate::mssql::plan as mssql;
use crate::plan::indexed;
use crate::{Engine, PlanNode};

pub(crate) const MAX_COLUMNS: usize = 3;
/// A longer list would copy much of the table, so it is left out.
pub(crate) const MAX_INCLUDE: usize = 5;
/// Casts that Postgres prints when a column is compared with a text constant. They do not stop
/// an index on the column from being used.
const RELABEL: [&str; 6] = [
    "text",
    "varchar",
    "character varying",
    "char",
    "bpchar",
    "name",
];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Columns {
    pub equality: Vec<String>,
    pub range: Vec<String>,
}

/// Where a column sits in a filter: matched to the scanned relation by name or alias.
struct Scope<'a> {
    names: [&'a str; 2],
}

impl Scope<'_> {
    fn owns(&self, qualifier: &Ident) -> bool {
        self.names.iter().any(|n| *n == qualifier.value)
    }
}

fn dialect(engine: Engine) -> &'static dyn Dialect {
    match engine {
        Engine::Postgres => &PostgreSqlDialect {},
        Engine::MySql => &MySqlDialect {},
        Engine::SqlServer => &MsSqlDialect {},
    }
}

fn parse(engine: Engine, text: &str) -> Option<Expr> {
    let mut parser = Parser::new(dialect(engine)).try_with_sql(text).ok()?;
    let expr = parser.parse_expr().ok()?;
    parser
        .peek_token_ref()
        .eq(&sqlparser::tokenizer::Token::EOF)
        .then_some(expr)
}

/// The name of a plain column, or `None` for anything else: a function, an arithmetic
/// expression, a cast that changes the type, a column of another relation.
fn column(expr: &Expr, scope: &Scope) -> Option<String> {
    match expr {
        Expr::Identifier(id) if id.value.starts_with('@') => None,
        Expr::Identifier(id) => Some(id.value.clone()),
        Expr::CompoundIdentifier(parts) => match parts.as_slice() {
            [q, id] if scope.owns(q) => Some(id.value.clone()),
            [_, q, id] if scope.owns(q) => Some(id.value.clone()),
            _ => None,
        },
        Expr::Nested(inner) => column(inner, scope),
        Expr::Cast {
            expr, data_type, ..
        } if RELABEL.contains(&data_type.to_string().to_lowercase().as_str()) => {
            column(expr, scope)
        }
        _ => None,
    }
}

/// True when the expression holds no column, so it is a constant or a parameter.
fn constant(expr: &Expr) -> bool {
    match expr {
        // SQL Server prints parameters as `[@id]`, and conversions of them as functions.
        Expr::Identifier(id) => id.value.starts_with('@'),
        Expr::Function(f) => matches!(&f.args, FunctionArguments::List(list)
            if list.args.iter().all(|a| matches!(a,
                FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) if constant(e)))),
        Expr::Value(_) | Expr::TypedString(_) => true,
        Expr::Nested(e) | Expr::UnaryOp { expr: e, .. } | Expr::Cast { expr: e, .. } => constant(e),
        Expr::BinaryOp { left, right, .. } => constant(left) && constant(right),
        _ => false,
    }
}

fn flip(op: &BinaryOperator) -> Option<BinaryOperator> {
    Some(match op {
        BinaryOperator::Eq => BinaryOperator::Eq,
        BinaryOperator::Lt => BinaryOperator::Gt,
        BinaryOperator::Gt => BinaryOperator::Lt,
        BinaryOperator::LtEq => BinaryOperator::GtEq,
        BinaryOperator::GtEq => BinaryOperator::LtEq,
        _ => return None,
    })
}

fn push(list: &mut Vec<String>, name: String) {
    if !list.contains(&name) {
        list.push(name);
    }
}

fn collect(expr: &Expr, scope: &Scope, out: &mut Columns) {
    match expr {
        Expr::Nested(e) => collect(e, scope, out),
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => {
            collect(left, scope, out);
            collect(right, scope, out);
        }
        // SQL Server prints `IN (...)` as comparisons of one column, joined by OR.
        Expr::BinaryOp {
            left,
            op: BinaryOperator::Or,
            right,
        } => {
            let (mut a, mut b) = (Columns::default(), Columns::default());
            collect(left, scope, &mut a);
            collect(right, scope, &mut b);
            if a == b && a.equality.len() == 1 && a.range.is_empty() {
                push(&mut out.equality, a.equality.remove(0));
            }
        }
        Expr::BinaryOp { left, op, right } => {
            let (col, op) = if let (Some(c), true) = (column(left, scope), constant(right)) {
                (c, op.clone())
            } else if let (Some(c), true, Some(f)) =
                (column(right, scope), constant(left), flip(op))
            {
                (c, f)
            } else {
                return;
            };
            match op {
                BinaryOperator::Eq => push(&mut out.equality, col),
                BinaryOperator::Lt
                | BinaryOperator::Gt
                | BinaryOperator::LtEq
                | BinaryOperator::GtEq => push(&mut out.range, col),
                _ => {}
            }
        }
        Expr::Between {
            expr,
            negated: false,
            low,
            high,
        } if constant(low) && constant(high) => {
            if let Some(c) = column(expr, scope) {
                push(&mut out.range, c);
            }
        }
        Expr::In {
            expr,
            target: InTarget::List(list),
            negated: false,
            ..
        } if list.iter().all(constant) => {
            if let Some(c) = column(expr, scope) {
                push(&mut out.equality, c);
            }
        }
        // Postgres prints `IN (...)` as `= ANY ('{...}'::type[])`.
        Expr::AnyOp {
            left,
            compare_op: BinaryOperator::Eq,
            right,
            ..
        } if constant(right) => {
            if let Some(c) = column(left, scope) {
                push(&mut out.equality, c);
            }
        }
        Expr::IsNull(e) => {
            if let Some(c) = column(e, scope) {
                push(&mut out.equality, c);
            }
        }
        // NOT, LIKE, functions and everything else cannot be mapped to a column.
        _ => {}
    }
}

/// The columns a filter compares with constants. An OR yields none, unless it compares one
/// column with several values.
pub fn filter_columns(engine: Engine, filter: &str, scope_names: [&str; 2]) -> Columns {
    let mut out = Columns::default();
    if let Some(expr) = parse(engine, filter) {
        collect(&expr, &Scope { names: scope_names }, &mut out);
    }
    out
}

/// Words Postgres will not take as a bare column or table name.
const RESERVED: [&str; 24] = [
    "all", "and", "any", "as", "asc", "between", "case", "check", "column", "default", "desc",
    "end", "from", "group", "in", "limit", "not", "null", "or", "order", "select", "table", "user",
    "where",
];

pub(crate) fn quote_mssql(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

/// MySQL identifiers need backticks unless they are plain lowercase words.
fn quote_mysql(name: &str) -> String {
    let simple = !RESERVED.contains(&name)
        && name.chars().next().is_some_and(|c| !c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if simple {
        name.to_owned()
    } else {
        format!("`{}`", name.replace('`', "``"))
    }
}

/// MySQL wants a name for every index. Identifiers stop at 64 characters.
fn index_name(table: &str, cols: &[String]) -> String {
    let mut name = format!("idx_{table}_{}", cols.join("_"));
    while name.len() > 64 {
        name.pop();
    }
    name
}

fn quote(name: &str) -> String {
    let simple = !RESERVED.contains(&name)
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if simple {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

/// An index QueryTap would create, before it is written as SQL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSuggestion {
    pub schema: Option<String>,
    pub table: String,
    pub columns: Vec<String>,
    /// Columns to store in the index without searching by them. SQL Server only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
}

impl IndexSuggestion {
    /// ` INCLUDE (...)`, or nothing without such columns.
    pub(crate) fn include_sql(&self) -> String {
        if self.include.is_empty() {
            return String::new();
        }
        let list: Vec<_> = self.include.iter().map(|c| quote_mssql(c)).collect();
        format!(" INCLUDE ({})", list.join(", "))
    }

    /// `CREATE INDEX` in the engine's syntax. Only ever shown, never run.
    pub fn sql(&self, engine: Engine) -> String {
        let q = match engine {
            Engine::Postgres => quote,
            Engine::MySql => quote_mysql,
            Engine::SqlServer => quote_mssql,
        };
        let rel = match &self.schema {
            Some(s) => format!("{}.{}", q(s), q(&self.table)),
            None => q(&self.table),
        };
        let list: Vec<_> = self.columns.iter().map(|c| q(c)).collect();
        match engine {
            Engine::Postgres => format!("CREATE INDEX ON {rel} ({});", list.join(", ")),
            Engine::MySql | Engine::SqlServer => format!(
                "CREATE INDEX {} ON {rel} ({}){};",
                q(&index_name(&self.table, &self.columns)),
                list.join(", "),
                self.include_sql()
            ),
        }
    }
}

/// Columns of the scanned table that a join condition compares with another table's column.
fn join_columns(engine: Engine, text: &str, scope: &Scope) -> Vec<String> {
    fn walk(expr: &Expr, scope: &Scope, out: &mut Vec<String>) {
        match expr {
            Expr::Nested(e) => walk(e, scope, out),
            Expr::BinaryOp {
                left,
                op: BinaryOperator::And,
                right,
            } => {
                walk(left, scope, out);
                walk(right, scope, out);
            }
            Expr::BinaryOp {
                left,
                op: BinaryOperator::Eq,
                right,
            } => {
                let other = |e: &Expr| matches!(strip(e), Expr::CompoundIdentifier(p) if p.len() >= 2 && !scope.owns(&p[p.len() - 2]));
                let ours = |e: &Expr| match strip(e) {
                    Expr::CompoundIdentifier(_) => column(e, scope),
                    _ => None,
                };
                if let (Some(c), true) = (ours(left), other(right)) {
                    push(out, c);
                } else if let (Some(c), true) = (ours(right), other(left)) {
                    push(out, c);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(expr) = parse(engine, text) {
        walk(&expr, scope, &mut out);
    }
    out
}

fn strip(expr: &Expr) -> &Expr {
    match expr {
        Expr::Nested(e) => strip(e),
        Expr::Cast { expr, .. } => strip(expr),
        e => e,
    }
}

/// Plain columns of the scanned table in a sort or group key list such as
/// `o.created_at DESC, o.id`. `None` when any item is not one: the index could not serve it.
fn key_columns(engine: Engine, text: &str, scope: &Scope) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for item in text.split(", ") {
        let mut words: Vec<&str> = item.split_whitespace().collect();
        while words.last().is_some_and(|w| {
            ["ASC", "DESC", "NULLS", "FIRST", "LAST"].contains(&w.to_ascii_uppercase().as_str())
        }) {
            words.pop();
        }
        let expr = parse(engine, &words.join(" "))?;
        push(&mut out, column(&expr, scope)?);
    }
    (!out.is_empty()).then_some(out)
}

fn walk_nodes<'a>(node: &'a PlanNode, out: &mut Vec<&'a PlanNode>) {
    out.push(node);
    for c in &node.children {
        walk_nodes(c, out);
    }
}

/// The index that would help a big full scan: equality columns of its filter and of the joins
/// that read it, then one range column, or else the `ORDER BY` of a `LIMIT` or the `GROUP BY`
/// when they are plain columns of the table. `plan_nodes` is the whole plan, used to find the
/// joins and sorts and to skip columns an index scan already reaches. `None` when no column fits.
pub fn suggest_index(
    engine: Engine,
    scan: &PlanNode,
    plan_nodes: &[&PlanNode],
) -> Option<IndexSuggestion> {
    let table = scan.table.as_ref()?;
    if engine == Engine::SqlServer && table.name.starts_with(['@', '#']) {
        return None;
    }
    let alias = table.alias.as_deref().unwrap_or(&table.name);
    let scope = Scope {
        names: [alias, &table.name],
    };
    let found = scan
        .details
        .iter()
        .find(|d| d.label == "Filter" || d.label == mssql::PREDICATE)
        .map(|f| filter_columns(engine, &f.value, [alias, &table.name]))
        .unwrap_or_default();

    let mut reached = Vec::new();
    let mut joined = Vec::new();
    let mut sorted: Option<Vec<String>> = None;
    let mut grouped: Option<Vec<String>> = None;
    for n in plan_nodes {
        for d in &n.details {
            match d.label.as_str() {
                "Hash Cond" | "Merge Cond" | "Join Filter" => {
                    for c in join_columns(engine, &d.value, &scope) {
                        push(&mut joined, c);
                    }
                }
                // Without the columns it adds up, SQL Server would rather scan the table.
                "Group Key" if grouped.is_none() && engine != Engine::SqlServer => {
                    grouped = key_columns(engine, &d.value, &scope)
                }
                _ => {}
            }
        }
        // Only a sort under a LIMIT is worth an index: the rest read every row anyway.
        if (n.kind == "Limit" || n.kind == mssql::TOP_SORT) && sorted.is_none() {
            let mut below = Vec::new();
            walk_nodes(n, &mut below);
            sorted = below
                .iter()
                .find(|b| b.kind.contains("Sort"))
                .and_then(|b| b.details.iter().find(|d| d.label == "Sort Key"))
                .and_then(|d| key_columns(engine, &d.value, &scope));
        }
        if !indexed(engine, &n.kind) {
            continue;
        }
        if n.table.as_ref().is_some_and(|t| t.name != table.name) {
            continue;
        }
        for d in &n.details {
            match d.label.as_str() {
                "Index Cond" | "Recheck Cond" => {
                    let c = filter_columns(engine, &d.value, [alias, &table.name]);
                    reached.extend(c.equality.into_iter().chain(c.range));
                }
                // MariaDB lists the index columns it uses instead of a condition.
                "Key Parts" => reached.extend(d.value.split(", ").map(str::to_owned)),
                _ => {}
            }
        }
    }

    let mut cols: Vec<String> = Vec::new();
    for c in found.equality.into_iter().chain(joined) {
        if !reached.contains(&c) && !cols.contains(&c) {
            cols.push(c);
        }
    }
    cols.truncate(MAX_COLUMNS);
    let range = found
        .range
        .into_iter()
        .find(|c| !reached.contains(c) && !cols.contains(c));
    if let Some(r) = range {
        if cols.len() < MAX_COLUMNS {
            cols.push(r);
        }
    } else if let Some(keys) = sorted.or(grouped) {
        // Rows come out of the index in key order after the equality columns.
        for k in keys {
            if cols.len() > MAX_COLUMNS {
                break;
            }
            if !cols.contains(&k) && !reached.contains(&k) {
                cols.push(k);
            }
        }
    }
    if cols.is_empty() {
        return None;
    }
    Some(IndexSuggestion {
        schema: table.schema.clone(),
        table: table.name.clone(),
        columns: cols,
        include: Vec::new(),
    })
}

/// The index that would save a SQL Server plan its key lookups: what the seek in front of them
/// searches by, with the columns they fetch.
pub fn suggest_include(lookup: &PlanNode, plan_nodes: &[&PlanNode]) -> Option<IndexSuggestion> {
    let engine = Engine::SqlServer;
    let table = lookup
        .table
        .as_ref()
        .filter(|t| !t.name.starts_with(['@', '#']))?;
    let alias = table.alias.as_deref().unwrap_or(&table.name);
    let scope = Scope {
        names: [alias, &table.name],
    };
    let text = |n: &PlanNode, label: &str| {
        n.details
            .iter()
            .find(|d| d.label == label)
            .map(|d| d.value.clone())
    };
    let include = key_columns(engine, &text(lookup, mssql::OUTPUT)?, &scope)?;
    let seek = plan_nodes
        .iter()
        .filter(|n| n.kind == "Index Seek" && n.table.as_ref() == Some(table))
        .find_map(|n| text(n, mssql::SEEK))?;
    let (mut columns, mut ranges) = (Vec::new(), Vec::new());
    let expr = parse(engine, &seek)?;
    let mut open = vec![&expr];
    while let Some(e) = open.pop() {
        let Expr::BinaryOp { left, op, right } = e else {
            return None;
        };
        match op {
            BinaryOperator::And => open.extend([&**right, &**left]),
            BinaryOperator::Eq => push(&mut columns, column(left, &scope)?),
            _ => push(&mut ranges, column(left, &scope)?),
        }
    }
    columns.extend(ranges);
    (include.len() <= MAX_INCLUDE).then(|| IndexSuggestion {
        schema: table.schema.clone(),
        table: table.name.clone(),
        include: include
            .into_iter()
            .filter(|c| !columns.contains(c))
            .collect(),
        columns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Detail, TableRef};

    fn scan(schema: Option<&str>, name: &str, alias: Option<&str>, filter: &str) -> PlanNode {
        PlanNode {
            kind: "Seq Scan".into(),
            relation: Some(name.into()),
            table: Some(TableRef {
                schema: schema.map(Into::into),
                name: name.into(),
                alias: alias.map(Into::into),
            }),
            details: vec![Detail {
                label: "Filter".into(),
                value: filter.into(),
            }],
            total_cost: Some(50_000.0),
            rows: Some(10.0),
            actual_ms: None,
            actual_rows: None,
            loops: None,
            buffers: None,
            children: vec![],
        }
    }

    fn suggest(filter: &str) -> Option<String> {
        let n = scan(None, "orders", None, filter);
        sql(Engine::Postgres, &n, &[&n])
    }

    fn sql(engine: Engine, scan: &PlanNode, nodes: &[&PlanNode]) -> Option<String> {
        suggest_index(engine, scan, nodes).map(|s| s.sql(engine))
    }

    #[test]
    fn equality_columns() {
        assert_eq!(
            suggest("((status = 'open'::text) AND (customer_id = 42))").as_deref(),
            Some("CREATE INDEX ON orders (status, customer_id);")
        );
    }

    #[test]
    fn a_range_column() {
        assert_eq!(
            suggest("(total > 100)").as_deref(),
            Some("CREATE INDEX ON orders (total);")
        );
        assert_eq!(
            suggest("((created_at >= '2024-01-01'::date) AND (created_at < '2024-02-01'::date))")
                .as_deref(),
            Some("CREATE INDEX ON orders (created_at);")
        );
        assert_eq!(
            suggest("((total >= 1) AND (total <= 5))").as_deref(),
            Some("CREATE INDEX ON orders (total);")
        );
        assert_eq!(
            suggest("(100 < total)").as_deref(),
            Some("CREATE INDEX ON orders (total);")
        );
    }

    #[test]
    fn equality_first_then_one_range_column() {
        assert_eq!(
            suggest("((total > 100) AND (status = 'open'::text) AND (created_at > updated_at))")
                .as_deref(),
            Some("CREATE INDEX ON orders (status, total);")
        );
        assert_eq!(
            suggest(
                "((total > 100) AND (status = 'open'::text) AND (created_at > '2024-01-01'::date))"
            )
            .as_deref(),
            Some("CREATE INDEX ON orders (status, total);")
        );
        assert_eq!(
            suggest("((total BETWEEN 1 AND 9) AND ((status)::text = 'open'::text))").as_deref(),
            Some("CREATE INDEX ON orders (status, total);")
        );
    }

    #[test]
    fn at_most_three_columns() {
        assert_eq!(
            suggest("((a = 1) AND (b = 2) AND (c = 3) AND (d = 4) AND (e > 5))").as_deref(),
            Some("CREATE INDEX ON orders (a, b, c);")
        );
        assert_eq!(
            suggest("((a = 1) AND (b = 2) AND (e > 5))").as_deref(),
            Some("CREATE INDEX ON orders (a, b, e);")
        );
    }

    #[test]
    fn in_lists_and_null_checks_count_as_equality() {
        assert_eq!(
            suggest("((status = ANY ('{open,new}'::text[])) AND (shipped_at IS NULL))").as_deref(),
            Some("CREATE INDEX ON orders (status, shipped_at);")
        );
    }

    #[test]
    fn or_filters_are_skipped() {
        assert_eq!(suggest("((status = 'a'::text) OR (customer_id = 1))"), None);
        // Only the AND branch that is a plain comparison counts.
        assert_eq!(
            suggest("(((a = 1) OR (b = 2)) AND (c = 3))").as_deref(),
            Some("CREATE INDEX ON orders (c);")
        );
    }

    #[test]
    fn functions_and_expressions_are_skipped() {
        assert_eq!(suggest("(lower((email)::text) = 'a@b.c'::text)"), None);
        assert_eq!(suggest("((total + 1) > 5)"), None);
        assert_eq!(suggest("((created_at)::date = '2024-01-01'::date)"), None);
        assert_eq!(
            suggest("((lower((email)::text) = 'x'::text) AND (customer_id = 7))").as_deref(),
            Some("CREATE INDEX ON orders (customer_id);")
        );
    }

    #[test]
    fn like_is_skipped() {
        assert_eq!(suggest("((name)::text ~~ '%smith'::text)"), None);
        assert_eq!(suggest("(name LIKE '%smith')"), None);
        assert_eq!(suggest("((name)::text ~~ 'smith%'::text)"), None);
    }

    #[test]
    fn columns_of_other_relations_and_non_constants_are_skipped() {
        let n = scan(
            None,
            "orders",
            Some("o"),
            "((o.status = 'a'::text) AND (c.region = 'x'::text) AND (o.a = o.b))",
        );
        assert_eq!(
            sql(Engine::Postgres, &n, &[&n]).as_deref(),
            Some("CREATE INDEX ON orders (status);")
        );
    }

    #[test]
    fn columns_reached_by_an_index_are_skipped() {
        let n = scan(
            None,
            "orders",
            None,
            "((status = 'open'::text) AND (customer_id = 42))",
        );
        let mut idx = scan(None, "orders", None, "");
        idx.kind = "Index Scan".into();
        idx.details = vec![Detail {
            label: "Index Cond".into(),
            value: "(customer_id = 42)".into(),
        }];
        assert_eq!(
            sql(Engine::Postgres, &n, &[&n, &idx]).as_deref(),
            Some("CREATE INDEX ON orders (status);")
        );
        idx.details[0].value = "(status = 'open'::text)".into();
        idx.table = None;
        let both = scan(None, "orders", None, "(status = 'open'::text)");
        assert_eq!(sql(Engine::Postgres, &both, &[&both, &idx]), None);
    }

    #[test]
    fn quoted_identifiers_and_schema() {
        let n = scan(
            Some("Sales"),
            "Order Lines",
            None,
            "((\"Order Id\" = 5) AND (\"select\" = 1) AND (plain = 2))",
        );
        assert_eq!(
            sql(Engine::Postgres, &n, &[&n]).as_deref(),
            Some("CREATE INDEX ON \"Sales\".\"Order Lines\" (\"Order Id\", \"select\", plain);")
        );
        let n = scan(Some("sales"), "orders", Some("o"), "(o.status = 'x'::text)");
        assert_eq!(
            sql(Engine::Postgres, &n, &[&n]).as_deref(),
            Some("CREATE INDEX ON sales.orders (status);")
        );
    }

    #[test]
    fn no_filter_or_unparsable_filter() {
        let mut n = scan(None, "orders", None, "");
        n.details.clear();
        assert_eq!(sql(Engine::Postgres, &n, &[&n]), None);
        assert_eq!(suggest("(((("), None);
        assert_eq!(suggest("(a = 1) garbage here"), None);
    }

    #[test]
    fn mysql_suggestions_are_named_and_backticked() {
        let mut n = scan(
            Some("shop"),
            "orders",
            Some("o"),
            "((o.`status` = 'open') and (o.total > 10.00))",
        );
        n.kind = crate::mysql::plan::TABLE_SCAN.into();
        assert_eq!(
            sql(Engine::MySql, &n, &[&n]).as_deref(),
            Some("CREATE INDEX idx_orders_status_total ON shop.orders (status, total);")
        );
    }

    #[test]
    fn mysql_key_parts_count_as_reached() {
        let mut n = scan(
            None,
            "orders",
            None,
            "orders.customer_id = 2 and orders.note = 'x'",
        );
        n.kind = crate::mysql::plan::TABLE_SCAN.into();
        let mut idx = scan(None, "orders", None, "");
        idx.kind = "Index lookup".into();
        idx.details = vec![Detail {
            label: "Key Parts".into(),
            value: "customer_id".into(),
        }];
        assert_eq!(
            sql(Engine::MySql, &n, &[&n, &idx]).as_deref(),
            Some("CREATE INDEX idx_orders_note ON orders (note);")
        );
    }

    fn parent(kind: &str, details: &[(&str, &str)], children: Vec<PlanNode>) -> PlanNode {
        PlanNode {
            kind: kind.into(),
            relation: None,
            table: None,
            details: details
                .iter()
                .map(|(l, v)| Detail {
                    label: (*l).into(),
                    value: (*v).into(),
                })
                .collect(),
            total_cost: None,
            rows: None,
            actual_ms: None,
            actual_rows: None,
            loops: None,
            buffers: None,
            children,
        }
    }

    fn suggest_in(root: &PlanNode, table: &str) -> Option<String> {
        let mut nodes = Vec::new();
        walk_nodes(root, &mut nodes);
        let scan = nodes
            .iter()
            .find(|n| n.table.as_ref().is_some_and(|t| t.name == table))?;
        sql(Engine::Postgres, scan, &nodes)
    }

    #[test]
    fn join_columns_of_the_scanned_table() {
        let mut orders = scan(None, "orders", Some("o"), "");
        orders.details.clear();
        let customers = scan(None, "customers", Some("c"), "(c.country = 'NL'::text)");
        let root = parent(
            "Hash Join",
            &[("Hash Cond", "(o.customer_id = c.id)")],
            vec![orders, parent("Hash", &[], vec![customers])],
        );
        assert_eq!(
            suggest_in(&root, "orders").as_deref(),
            Some("CREATE INDEX ON orders (customer_id);")
        );
        assert_eq!(
            suggest_in(&root, "customers").as_deref(),
            Some("CREATE INDEX ON customers (country, id);")
        );
    }

    #[test]
    fn order_by_under_a_limit_follows_the_equality_columns() {
        let root = parent(
            "Limit",
            &[],
            vec![parent(
                "Sort",
                &[("Sort Key", "o.created_at DESC")],
                vec![scan(None, "orders", Some("o"), "(o.status = 'open'::text)")],
            )],
        );
        assert_eq!(
            suggest_in(&root, "orders").as_deref(),
            Some("CREATE INDEX ON orders (status, created_at);")
        );
        // Without the LIMIT every row is read anyway, and a range column wins over the sort.
        let sort = parent(
            "Sort",
            &[("Sort Key", "o.created_at")],
            vec![scan(None, "orders", Some("o"), "(o.status = 'open'::text)")],
        );
        assert_eq!(
            suggest_in(&sort, "orders").as_deref(),
            Some("CREATE INDEX ON orders (status);")
        );
        let ranged = parent(
            "Limit",
            &[],
            vec![parent(
                "Sort",
                &[("Sort Key", "o.created_at")],
                vec![scan(
                    None,
                    "orders",
                    Some("o"),
                    "((o.status = 'a'::text) AND (o.total > 5))",
                )],
            )],
        );
        assert_eq!(
            suggest_in(&ranged, "orders").as_deref(),
            Some("CREATE INDEX ON orders (status, total);")
        );
    }

    #[test]
    fn group_by_columns_when_nothing_else_fits() {
        let mut orders = scan(None, "orders", None, "");
        orders.details.clear();
        let root = parent(
            "HashAggregate",
            &[("Group Key", "orders.status")],
            vec![orders],
        );
        assert_eq!(
            suggest_in(&root, "orders").as_deref(),
            Some("CREATE INDEX ON orders (status);")
        );
        let mut orders = scan(None, "orders", None, "");
        orders.details.clear();
        let root = parent(
            "HashAggregate",
            &[("Group Key", "lower(orders.status)")],
            vec![orders],
        );
        assert_eq!(suggest_in(&root, "orders"), None);
    }

    #[test]
    fn t_sql_filters() {
        for (filter, expected) in [
            (
                "[o].[status]=N'open' AND [o].[total]>CONVERT_IMPLICIT(numeric(10,2),[@1],0)",
                Some("([status], [total])"),
            ),
            (
                "[o].[id]=(1) OR [o].[id]=(2) OR [o].[id]=(3)",
                Some("([id])"),
            ),
            ("[o].[id]=(1) OR [o].[total]=(2)", None),
            ("CONVERT_IMPLICIT(nvarchar(20),[o].[code],0)=[@p]", None),
        ] {
            let n = scan(Some("dbo"), "orders", Some("o"), filter);
            let found = sql(Engine::SqlServer, &n, &[&n]);
            assert_eq!(
                found.as_deref().and_then(|s| s.split("[orders] ").nth(1)),
                expected.map(|e| format!("{e};")).as_deref(),
                "{filter}"
            );
        }
        let n = scan(None, "@rows", None, "[@rows].[id]=(1)");
        assert_eq!(sql(Engine::SqlServer, &n, &[&n]), None);
    }
}
