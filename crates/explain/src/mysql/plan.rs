//! Reads the JSON plans of MySQL and MariaDB into the engine-neutral tree.
//!
//! MySQL 8.3 and newer print a tree (`explain_json_format_version = 2`): each node has an
//! `operation` and its `inputs`. Older MySQL and every MariaDB print nested `query_block`
//! objects with a `table` per row source; [`parse_blocks`] reads both flavours of those.

use std::collections::HashMap;
use std::ops::ControlFlow;

use querytap_proxy::Engine;
use serde_json::{Map, Value};
use sqlparser::ast::{TableFactor, Visit, Visitor};
use sqlparser::dialect::MySqlDialect;
use sqlparser::parser::Parser;

use crate::plan::{Detail, Plan, PlanNode, TableRef};

/// Kinds of a full table read, MySQL's name for a sequential scan.
pub const TABLE_SCAN: &str = "Table scan";
/// How many rows a node reads before its filter, when the database says.
pub const ROWS_EXAMINED: &str = "Rows Examined";
/// Marks a node that uses an internal temporary table without saying so in its kind.
pub const TEMPORARY_TABLE: &str = "Temporary Table";

fn number(v: &Value, key: &str) -> Option<f64> {
    match v.get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(items) => Some(
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
        ),
        _ => None,
    }
}

fn detail(details: &mut Vec<Detail>, label: &str, value: Option<String>) {
    if let Some(value) = value.filter(|v| !v.is_empty()) {
        details.push(Detail {
            label: label.to_owned(),
            value,
        });
    }
}

fn empty(kind: impl Into<String>) -> PlanNode {
    PlanNode {
        kind: kind.into(),
        relation: None,
        table: None,
        details: Vec::new(),
        total_cost: None,
        rows: None,
        actual_ms: None,
        actual_rows: None,
        loops: None,
        buffers: None,
        children: Vec::new(),
    }
}

fn relation(table: &TableRef) -> String {
    match &table.alias {
        Some(a) if *a != table.name => format!("{} {a}", table.name),
        _ => table.name.clone(),
    }
}

/// The node kind from an operation such as `Index lookup on o using customer_id (id=2)` or
/// `Filter: (o.total > 10)`: the words before the first `:`, ` on `, ` (` or ` using `.
fn kind(operation: &str) -> String {
    let cut = [": ", " on ", " (", " using "]
        .iter()
        .filter_map(|sep| operation.find(sep))
        .min()
        .unwrap_or(operation.len());
    operation[..cut].trim_end_matches(':').to_owned()
}

fn tree_node(v: &Value) -> Option<PlanNode> {
    let operation = v.get("operation")?.as_str()?;
    let mut node = empty(kind(operation));
    node.table = v
        .get("table_name")
        .and_then(Value::as_str)
        .map(|name| TableRef {
            schema: v
                .get("schema_name")
                .and_then(Value::as_str)
                .map(str::to_owned),
            name: name.to_owned(),
            alias: v.get("alias").and_then(Value::as_str).map(str::to_owned),
        });
    node.relation = node.table.as_ref().map(relation);
    let d = &mut node.details;
    detail(d, "Index Name", v.get("index_name").and_then(text));
    detail(
        d,
        "Index Cond",
        v.get("lookup_condition")
            .or_else(|| v.get("ranges"))
            .and_then(text),
    );
    detail(d, "Filter", v.get("condition").and_then(text));
    detail(d, "Hash Cond", v.get("hash_condition").and_then(text));
    detail(d, "Sort Key", v.get("sort_fields").and_then(text));
    detail(d, "Group Key", v.get("group_items").and_then(text));
    if operation.to_ascii_lowercase().contains("temporary table") {
        detail(d, TEMPORARY_TABLE, Some("yes".to_owned()));
    }
    node.total_cost = number(v, "estimated_total_cost");
    node.rows = number(v, "estimated_rows");
    node.loops = number(v, "actual_loops");
    node.actual_rows = number(v, "actual_rows");
    node.actual_ms = number(v, "actual_last_row_ms").map(|t| t * node.loops.unwrap_or(1.0));
    node.children = v
        .get("inputs")
        .and_then(Value::as_array)
        .map(|inputs| inputs.iter().filter_map(tree_node).collect())
        .unwrap_or_default();
    Some(fold_filter(node))
}

/// MySQL prints the filter of a scan as its own parent node. Postgres puts it on the scan, and
/// so does the neutral tree: rows and cost become the filter's, the scan's own rows become
/// [`ROWS_EXAMINED`].
fn fold_filter(mut node: PlanNode) -> PlanNode {
    if node.kind != "Filter" || node.children.len() != 1 || node.children[0].table.is_none() {
        return node;
    }
    let mut scan = node.children.remove(0);
    if let Some(rows) = scan.rows {
        detail(&mut scan.details, ROWS_EXAMINED, Some(format!("{rows:.0}")));
    }
    scan.details.append(&mut node.details);
    scan.rows = node.rows.or(scan.rows);
    scan.total_cost = node.total_cost.or(scan.total_cost);
    scan.actual_rows = node.actual_rows.or(scan.actual_rows);
    scan.actual_ms = node.actual_ms.or(scan.actual_ms);
    scan.loops = node.loops.or(scan.loops);
    scan
}

/// Reads `EXPLAIN [ANALYZE] FORMAT=JSON` of MySQL 8.3 or newer with
/// `explain_json_format_version = 2`.
pub fn parse_tree(value: &Value) -> Option<Plan> {
    let root = tree_node(value)?;
    let analyzed = value.get("actual_rows").is_some();
    Some(Plan {
        analyzed,
        planning_ms: None,
        execution_ms: analyzed.then_some(root.actual_ms).flatten(),
        root,
        engine: Engine::MySql,
        server_version: None,
        findings: Vec::new(),
    })
}

/// The tables a statement names, by alias and by name, for plans that only print the alias.
pub fn aliases(sql: &str) -> HashMap<String, (Option<String>, String)> {
    struct Tables(HashMap<String, (Option<String>, String)>);
    impl Visitor for Tables {
        type Break = ();
        fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
            if let TableFactor::Table { name, alias, .. } = factor {
                let parts: Vec<String> = name
                    .0
                    .iter()
                    .filter_map(|p| p.as_ident().map(|i| i.value.clone()))
                    .collect();
                if let Some((table, schema)) = parts.split_last() {
                    let entry = (schema.last().cloned(), table.clone());
                    if let Some(a) = alias {
                        self.0.insert(a.name.value.clone(), entry.clone());
                    }
                    self.0.entry(table.clone()).or_insert(entry);
                }
            }
            ControlFlow::Continue(())
        }
    }
    let mut tables = Tables(HashMap::new());
    if let Ok(statements) = Parser::parse_sql(&MySqlDialect {}, sql) {
        let _ = statements.visit(&mut tables);
    }
    tables.0
}

/// Kinds for `access_type` values of the older JSON format.
fn access_kind(access: &str) -> &str {
    match access {
        "ALL" => TABLE_SCAN,
        "index" => "Index scan",
        "range" => "Index range scan",
        "ref" | "ref_or_null" => "Index lookup",
        "eq_ref" => "Single-row index lookup",
        "const" | "system" => "Constant row",
        "index_merge" => "Index merge",
        "fulltext" => "Fulltext index lookup",
        "hash_ALL" | "hash_index" | "hash_range" => "Hash join scan",
        other => other,
    }
}

/// Containers of the older format and the kind each becomes. Keys not listed are walked
/// through without a node of their own.
fn container_kind(key: &str) -> Option<&'static str> {
    Some(match key {
        "query_block" => "Query block",
        "nested_loop" => "Nested loop",
        "filesort" | "ordering_operation" => "Sort",
        "grouping_operation" => "Group",
        "temporary_table" => "Temporary table",
        "duplicates_removal" => "Remove duplicates",
        "block-nl-join" => "Block nested loop join",
        "materialized" | "materialized_from_subquery" => "Materialize",
        "union_result" => "Union",
        "window_functions_computation" => "Window functions",
        "having" => "Having",
        _ => return None,
    })
}

/// Keys that hold values, not row sources.
const LEAF_KEYS: [&str; 6] = [
    "cost_info",
    "r_engine_stats",
    "query_optimization",
    "used_columns",
    "possible_keys",
    "message",
];

struct Blocks<'a> {
    aliases: &'a HashMap<String, (Option<String>, String)>,
}

impl Blocks<'_> {
    fn children(&self, v: &Value) -> Vec<PlanNode> {
        match v {
            Value::Array(items) => items.iter().flat_map(|i| self.children(i)).collect(),
            Value::Object(map) => map
                .iter()
                .filter(|(k, _)| !LEAF_KEYS.contains(&k.as_str()))
                .flat_map(|(k, child)| self.keyed(k, child))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn keyed(&self, key: &str, v: &Value) -> Vec<PlanNode> {
        if !v.is_object() && !v.is_array() {
            return Vec::new();
        }
        if key == "table" {
            return v.as_object().map(|t| self.table(t)).into_iter().collect();
        }
        let Some(kind) = container_kind(key) else {
            return self.children(v);
        };
        let flag = |name: &str| v.get(name).and_then(Value::as_bool);
        // MySQL prints an ordering step even when an index returns the rows in order.
        if key == "ordering_operation" && flag("using_filesort") == Some(false) {
            return self.children(v);
        }
        let mut node = empty(kind);
        if let Some(map) = v.as_object() {
            let d = &mut node.details;
            detail(d, "Sort Key", map.get("sort_key").and_then(text));
            detail(
                d,
                "Join Filter",
                map.get("attached_condition").and_then(text),
            );
            node.total_cost = number(v, "cost")
                .or_else(|| v.get("cost_info").and_then(|c| number(c, "query_cost")));
            node.loops = number(v, "r_loops");
            node.actual_ms = number(v, "r_total_time_ms");
            if flag("using_temporary_table") == Some(true) && kind != "Temporary table" {
                detail(&mut node.details, TEMPORARY_TABLE, Some("yes".to_owned()));
            }
        }
        node.children = self.children(v);
        // A nested loop over one table says nothing on its own.
        if node.kind == "Nested loop" && node.children.len() == 1 {
            return node.children;
        }
        vec![node]
    }

    fn table(&self, t: &Map<String, Value>) -> PlanNode {
        let v = &Value::Object(t.clone());
        let access = t.get("access_type").and_then(Value::as_str).unwrap_or("");
        let mut node = empty(access_kind(access));
        if let Some(alias) = t.get("table_name").and_then(Value::as_str) {
            let (schema, name) = self
                .aliases
                .get(alias)
                .cloned()
                .unwrap_or((None, alias.to_owned()));
            let table = TableRef {
                schema,
                alias: (name != alias).then(|| alias.to_owned()),
                name,
            };
            node.relation = Some(relation(&table));
            node.table = Some(table);
        }
        let examined = number(v, "rows").or_else(|| number(v, "rows_examined_per_scan"));
        let filtered = number(v, "filtered").unwrap_or(100.0) / 100.0;
        let d = &mut node.details;
        detail(d, "Index Name", t.get("key").and_then(text));
        detail(d, "Key Parts", t.get("used_key_parts").and_then(text));
        detail(d, "Index Filter", t.get("index_condition").and_then(text));
        detail(d, "Filter", t.get("attached_condition").and_then(text));
        detail(d, ROWS_EXAMINED, examined.map(|r| format!("{r:.0}")));
        node.rows = examined.map(|r| r * filtered);
        node.total_cost = number(v, "cost").or_else(|| {
            let c = v.get("cost_info")?;
            number(c, "prefix_cost")
                .or_else(|| Some(number(c, "read_cost")? + number(c, "eval_cost")?))
        });
        node.loops = number(v, "r_loops");
        node.actual_rows =
            number(v, "r_rows").map(|r| r * number(v, "r_filtered").unwrap_or(100.0) / 100.0);
        node.actual_ms = match (number(v, "r_table_time_ms"), number(v, "r_other_time_ms")) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        };
        node.children = t
            .iter()
            .filter(|(k, _)| !LEAF_KEYS.contains(&k.as_str()))
            .flat_map(|(k, child)| self.keyed(k, child))
            .collect();
        node
    }
}

/// Reads the `query_block` JSON of MariaDB (`EXPLAIN` and `ANALYZE FORMAT=JSON`) and of MySQL
/// before 8.3. `sql` maps the aliases these plans print back to table names.
pub fn parse_blocks(value: &Value, sql: &str) -> Option<Plan> {
    let block = value.get("query_block")?;
    let aliases = aliases(sql);
    let mut nodes = Blocks { aliases: &aliases }.keyed("query_block", block);
    let mut root = nodes.pop()?;
    let analyzed = block.get("r_loops").is_some();
    let execution_ms = number(block, "r_total_time_ms");
    // The query block is only a wrapper when it holds one row source.
    if root.kind == "Query block" && root.children.len() == 1 {
        let cost = root.total_cost;
        root = root.children.remove(0);
        root.total_cost = root.total_cost.or(cost);
    }
    Some(Plan {
        root,
        analyzed,
        planning_ms: value
            .get("query_optimization")
            .and_then(|q| number(q, "r_total_time_ms")),
        execution_ms,
        engine: Engine::MySql,
        server_version: None,
        findings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn kinds_from_operations() {
        assert_eq!(kind("Table scan on o"), "Table scan");
        assert_eq!(
            kind("Index lookup on o using customer_id (customer_id=2)"),
            "Index lookup"
        );
        assert_eq!(kind("Filter: (o.total > 10)"), "Filter");
        assert_eq!(
            kind("Inner hash join (o.customer_id = c.id)"),
            "Inner hash join"
        );
        assert_eq!(kind("Aggregate using temporary table"), "Aggregate");
        assert_eq!(kind("Stream results"), "Stream results");
    }

    #[test]
    fn tree_folds_filters_into_scans() {
        let value = json!({
            "operation": "Sort: o.id", "access_type": "sort", "sort_fields": ["o.id"],
            "inputs": [{
                "operation": "Filter: (o.`status` = 'open')", "access_type": "filter",
                "condition": "(o.`status` = 'open')", "estimated_rows": 11.1,
                "estimated_total_cost": 33.0,
                "inputs": [{
                    "operation": "Table scan on o", "access_type": "table", "alias": "o",
                    "table_name": "orders", "schema_name": "shop",
                    "estimated_rows": 1000.0, "estimated_total_cost": 33.0
                }]
            }]
        });
        let plan = parse_tree(&value).unwrap();
        assert!(!plan.analyzed);
        assert_eq!(plan.root.kind, "Sort");
        assert_eq!(plan.root.details[0].value, "o.id");
        let scan = &plan.root.children[0];
        assert_eq!(scan.kind, TABLE_SCAN);
        assert_eq!(scan.relation.as_deref(), Some("orders o"));
        assert_eq!(scan.rows, Some(11.1));
        let labels: Vec<_> = scan.details.iter().map(|d| d.label.as_str()).collect();
        assert_eq!(labels, [ROWS_EXAMINED, "Filter"]);
        assert_eq!(scan.table.as_ref().unwrap().schema.as_deref(), Some("shop"));
    }

    #[test]
    fn analyzed_tree_has_times() {
        let value = json!({
            "operation": "Index lookup on o using customer_id (customer_id=2)",
            "index_name": "customer_id", "table_name": "orders", "alias": "o",
            "lookup_condition": "customer_id=2", "estimated_rows": 333.0,
            "actual_rows": 333.0, "actual_loops": 2, "actual_last_row_ms": 0.5
        });
        let plan = parse_tree(&value).unwrap();
        assert!(plan.analyzed);
        assert_eq!(plan.root.actual_ms, Some(1.0));
        assert_eq!(plan.execution_ms, Some(1.0));
        assert_eq!(plan.root.details[1].value, "customer_id=2");
    }

    #[test]
    fn blocks_map_aliases_and_access_types() {
        let value = json!({"query_block": {
            "select_id": 1, "cost": 1.12,
            "filesort": {"sort_key": "o.`id`", "temporary_table": {"nested_loop": [
                {"table": {"table_name": "c", "access_type": "ALL", "rows": 3, "cost": 0.01}},
                {"block-nl-join": {
                    "table": {"table_name": "o", "access_type": "ALL", "rows": 1000,
                              "filtered": 33.3, "cost": 0.45,
                              "attached_condition": "o.`status` = 'open'"},
                    "attached_condition": "o.customer_id = c.`id`"
                }}
            ]}}
        }});
        let sql = "select * from shop.orders o join customers c on c.id = o.customer_id";
        let plan = parse_blocks(&value, sql).unwrap();
        assert!(!plan.analyzed);
        assert_eq!(plan.root.kind, "Sort");
        let join = &plan.root.children[0].children[0];
        assert_eq!(join.kind, "Nested loop");
        let customers = &join.children[0];
        assert_eq!(customers.kind, TABLE_SCAN);
        assert_eq!(customers.relation.as_deref(), Some("customers c"));
        let bnl = &join.children[1];
        assert_eq!(bnl.kind, "Block nested loop join");
        let orders = &bnl.children[0];
        let table = orders.table.as_ref().unwrap();
        assert_eq!(
            (table.schema.as_deref(), table.name.as_str()),
            (Some("shop"), "orders")
        );
        assert!((orders.rows.unwrap() - 333.0).abs() < 0.5);
    }

    #[test]
    fn analyzed_blocks() {
        let value = json!({
            "query_optimization": {"r_total_time_ms": 0.08},
            "query_block": {"select_id": 1, "cost": 0.17, "r_loops": 1, "r_total_time_ms": 0.25,
                "nested_loop": [{"table": {
                    "table_name": "orders", "access_type": "ref", "key": "customer_id",
                    "used_key_parts": ["customer_id"], "rows": 333, "r_rows": 333,
                    "r_loops": 1, "filtered": 100, "r_filtered": 50,
                    "r_table_time_ms": 0.1, "r_other_time_ms": 0.05
                }}]}
        });
        let plan = parse_blocks(&value, "select * from orders where customer_id = 2").unwrap();
        assert!(plan.analyzed);
        assert_eq!(plan.execution_ms, Some(0.25));
        assert_eq!(plan.planning_ms, Some(0.08));
        assert_eq!(plan.root.kind, "Index lookup");
        assert_eq!(plan.root.total_cost, Some(0.17));
        assert_eq!(plan.root.actual_rows, Some(166.5));
        assert!((plan.root.actual_ms.unwrap() - 0.15).abs() < 1e-9);
        assert_eq!(plan.root.relation.as_deref(), Some("orders"));
    }

    #[test]
    fn older_mysql_blocks() {
        let value = json!({"query_block": {
            "select_id": 1, "cost_info": {"query_cost": "101.25"},
            "table": {"table_name": "orders", "access_type": "ALL",
                      "rows_examined_per_scan": 1000, "filtered": "10.00",
                      "cost_info": {"read_cost": "90.00", "eval_cost": "10.00",
                                    "prefix_cost": "101.25"},
                      "attached_condition": "(`shop`.`orders`.`status` = 'open')"}
        }});
        let plan = parse_blocks(&value, "select * from orders where status = 'open'").unwrap();
        assert_eq!(plan.root.kind, TABLE_SCAN);
        assert_eq!(plan.root.total_cost, Some(101.25));
        assert_eq!(plan.root.rows, Some(100.0));
    }
}
