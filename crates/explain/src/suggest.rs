//! Suggests an index for a big sequential scan from the scan's `Filter` text. The text is the
//! deparsed expression Postgres prints in a plan, for example
//! `((status = 'open'::text) AND (customer_id = 42))`.

use sqlparser::ast::{BinaryOperator, Expr, Ident, InTarget};
use sqlparser::dialect::{Dialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::Parser;

use crate::plan::indexed;
use crate::{Engine, PlanNode};

const MAX_COLUMNS: usize = 3;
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
        // OR, NOT, LIKE, functions and everything else cannot be mapped to a column.
        _ => {}
    }
}

/// The columns a filter compares with constants. A top-level OR yields none.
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

/// `CREATE INDEX` for the filter of a big sequential scan, or `None` when the filter holds no
/// plain column. `plan_nodes` is the whole plan, used to skip columns an index scan reaches.
pub fn suggest_index(engine: Engine, scan: &PlanNode, plan_nodes: &[&PlanNode]) -> Option<String> {
    let table = scan.table.as_ref()?;
    let filter = scan.details.iter().find(|d| d.label == "Filter")?;
    let alias = table.alias.as_deref().unwrap_or(&table.name);
    let found = filter_columns(engine, &filter.value, [alias, &table.name]);

    let mut reached = Vec::new();
    for n in plan_nodes {
        if !indexed(&n.kind) {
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

    let mut cols: Vec<String> = found
        .equality
        .into_iter()
        .filter(|c| !reached.contains(c))
        .collect();
    cols.truncate(MAX_COLUMNS);
    if cols.len() < MAX_COLUMNS
        && let Some(r) = found
            .range
            .into_iter()
            .find(|c| !reached.contains(c) && !cols.contains(c))
    {
        cols.push(r);
    }
    if cols.is_empty() {
        return None;
    }
    let q = match engine {
        Engine::Postgres => quote,
        Engine::MySql => quote_mysql,
    };
    let rel = match &table.schema {
        Some(s) => format!("{}.{}", q(s), q(&table.name)),
        None => q(&table.name),
    };
    let list: Vec<_> = cols.iter().map(|c| q(c)).collect();
    Some(match engine {
        Engine::Postgres => format!("CREATE INDEX ON {rel} ({});", list.join(", ")),
        Engine::MySql => format!(
            "CREATE INDEX {} ON {rel} ({});",
            q(&index_name(&table.name, &cols)),
            list.join(", ")
        ),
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
        suggest_index(Engine::Postgres, &n, &[&n])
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
            suggest_index(Engine::Postgres, &n, &[&n]).as_deref(),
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
            suggest_index(Engine::Postgres, &n, &[&n, &idx]).as_deref(),
            Some("CREATE INDEX ON orders (status);")
        );
        idx.details[0].value = "(status = 'open'::text)".into();
        idx.table = None;
        let both = scan(None, "orders", None, "(status = 'open'::text)");
        assert_eq!(suggest_index(Engine::Postgres, &both, &[&both, &idx]), None);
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
            suggest_index(Engine::Postgres, &n, &[&n]).as_deref(),
            Some("CREATE INDEX ON \"Sales\".\"Order Lines\" (\"Order Id\", \"select\", plain);")
        );
        let n = scan(Some("sales"), "orders", Some("o"), "(o.status = 'x'::text)");
        assert_eq!(
            suggest_index(Engine::Postgres, &n, &[&n]).as_deref(),
            Some("CREATE INDEX ON sales.orders (status);")
        );
    }

    #[test]
    fn no_filter_or_unparsable_filter() {
        let mut n = scan(None, "orders", None, "");
        n.details.clear();
        assert_eq!(suggest_index(Engine::Postgres, &n, &[&n]), None);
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
            suggest_index(Engine::MySql, &n, &[&n]).as_deref(),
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
            suggest_index(Engine::MySql, &n, &[&n, &idx]).as_deref(),
            Some("CREATE INDEX idx_orders_note ON orders (note);")
        );
    }
}
