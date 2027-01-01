use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Engine;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub root: PlanNode,
    pub analyzed: bool,
    pub planning_ms: Option<f64>,
    pub execution_ms: Option<f64>,
    /// Plans saved before 0.4.0 have no engine; they all came from Postgres.
    #[serde(default)]
    pub engine: Engine,
    /// The version the server reported, when the engine's client sees it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    /// What [`crate::findings`] found when the plan was made. Plans saved before 0.6.0 have none.
    #[serde(default)]
    pub findings: Vec<crate::Finding>,
    /// SQL Server's own report of indexes that would help.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_indexes: Vec<MissingIndex>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MissingIndex {
    pub index: crate::IndexSuggestion,
    /// How much of the cost the server expects it to save, in percent.
    pub impact: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRef {
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanNode {
    pub kind: String,
    pub relation: Option<String>,
    /// The raw name, schema and alias behind `relation`, for building SQL against the table.
    pub table: Option<TableRef>,
    pub details: Vec<Detail>,
    pub total_cost: Option<f64>,
    pub rows: Option<f64>,
    pub actual_ms: Option<f64>,
    pub actual_rows: Option<f64>,
    pub loops: Option<f64>,
    /// Postgres buffer use and I/O timing, when the plan ran with `BUFFERS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffers: Option<Buffers>,
    pub children: Vec<PlanNode>,
}

/// Blocks a Postgres node touched, counting its children, and time spent on I/O when the server
/// has `track_io_timing` on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Buffers {
    pub shared_hit: u64,
    pub shared_read: u64,
    pub shared_dirtied: u64,
    pub shared_written: u64,
    pub temp_read: u64,
    pub temp_written: u64,
    pub io_read_ms: Option<f64>,
    pub io_write_ms: Option<f64>,
}

fn buffers(v: &Value) -> Option<Buffers> {
    let blocks = |key: &str| number(v, key).map(|n| n as u64);
    let hit = blocks("Shared Hit Blocks")?;
    // Postgres 17 splits I/O timing into shared and temp; older servers print one figure.
    let time = |keys: &[&str]| -> Option<f64> {
        let found: Vec<f64> = keys.iter().filter_map(|k| number(v, k)).collect();
        (!found.is_empty()).then(|| found.iter().sum())
    };
    Some(Buffers {
        shared_hit: hit,
        shared_read: blocks("Shared Read Blocks").unwrap_or(0),
        shared_dirtied: blocks("Shared Dirtied Blocks").unwrap_or(0),
        shared_written: blocks("Shared Written Blocks").unwrap_or(0),
        temp_read: blocks("Temp Read Blocks").unwrap_or(0),
        temp_written: blocks("Temp Written Blocks").unwrap_or(0),
        io_read_ms: time(&[
            "I/O Read Time",
            "Shared I/O Read Time",
            "Temp I/O Read Time",
        ]),
        io_write_ms: time(&[
            "I/O Write Time",
            "Shared I/O Write Time",
            "Temp I/O Write Time",
        ]),
    })
}

const DETAILS: [&str; 19] = [
    "Index Name",
    "Index Cond",
    "Recheck Cond",
    "Filter",
    "Join Filter",
    "Hash Cond",
    "Merge Cond",
    "Sort Key",
    "Group Key",
    "Sort Method",
    "Sort Space Used",
    "Sort Space Type",
    "Hash Batches",
    "Original Hash Batches",
    "Rows Removed by Filter",
    "Workers Planned",
    "Workers Launched",
    "Subplan Name",
    "Peak Memory Usage",
];

/// Postgres index scan kinds that name the table they read.
const PG_INDEXED: [&str; 3] = ["Index Scan", "Index Only Scan", "Bitmap Heap Scan"];

/// Rows a node reads before its filter, when the database says.
pub const ROWS_EXAMINED: &str = "Rows Examined";

/// A node that reads every row of a table: Postgres' `Seq Scan`, MySQL's `Table scan`. An
/// `Index Scan` on SQL Server reads the whole index.
pub fn full_scan(engine: Engine, kind: &str) -> bool {
    match engine {
        Engine::Postgres => kind == "Seq Scan",
        Engine::MySql => kind == crate::mysql::plan::TABLE_SCAN,
        Engine::SqlServer => ["Table Scan", "Clustered Index Scan", "Index Scan"].contains(&kind),
    }
}

/// A node that reads a table through an index. MySQL kinds all say so in their name, such as
/// `Index lookup` or `Single-row index lookup`.
pub fn indexed(engine: Engine, kind: &str) -> bool {
    match engine {
        Engine::Postgres => PG_INDEXED.contains(&kind),
        Engine::MySql => kind.to_ascii_lowercase().contains("index"),
        Engine::SqlServer => kind.ends_with("Seek") || crate::mssql::plan::LOOKUPS.contains(&kind),
    }
}

/// A cost as text. SQL Server counts in seconds of an old machine, so most of its costs are small.
pub fn cost(engine: Engine, cost: f64) -> String {
    if engine == Engine::SqlServer && cost < 100.0 {
        format!("{cost:.2}")
    } else {
        format!("{cost:.0}")
    }
}

/// Rows a node reads before its filter, when the database prints them apart from the rows it
/// returns. Postgres does not.
pub fn rows_examined(node: &PlanNode) -> Option<f64> {
    node.details
        .iter()
        .find(|d| d.label == ROWS_EXAMINED)?
        .value
        .parse()
        .ok()
}

fn number(v: &Value, key: &str) -> Option<f64> {
    v.get(key)?.as_f64()
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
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

fn node(v: &Value) -> Option<PlanNode> {
    let loops = number(v, "Actual Loops");
    Some(PlanNode {
        kind: v
            .get("Operation")
            .or_else(|| v.get("Node Type"))?
            .as_str()?
            .to_owned(),
        relation: v.get("Relation Name").and_then(Value::as_str).map(|r| {
            match v.get("Alias").and_then(Value::as_str) {
                Some(a) if a != r => format!("{r} {a}"),
                _ => r.to_owned(),
            }
        }),
        table: v
            .get("Relation Name")
            .and_then(Value::as_str)
            .map(|name| TableRef {
                schema: v.get("Schema").and_then(Value::as_str).map(str::to_owned),
                name: name.to_owned(),
                alias: v.get("Alias").and_then(Value::as_str).map(str::to_owned),
            }),
        details: DETAILS
            .iter()
            .filter_map(|label| {
                let value = text(v.get(*label)?)?;
                Some(Detail {
                    label: (*label).to_owned(),
                    value,
                })
            })
            .collect(),
        total_cost: number(v, "Total Cost"),
        rows: number(v, "Plan Rows"),
        actual_ms: number(v, "Actual Total Time").map(|t| t * loops.unwrap_or(1.0)),
        actual_rows: number(v, "Actual Rows"),
        loops,
        buffers: buffers(v),
        children: v
            .get("Plans")
            .and_then(Value::as_array)
            .map(|plans| plans.iter().filter_map(node).collect())
            .unwrap_or_default(),
    })
}

/// Reads the value of `EXPLAIN (FORMAT JSON)`: a one element array holding the plan.
pub fn parse_postgres(value: &Value) -> Option<Plan> {
    let top = value.as_array()?.first()?;
    Some(Plan {
        root: node(top.get("Plan")?)?,
        analyzed: top.get("Execution Time").is_some(),
        planning_ms: number(top, "Planning Time"),
        execution_ms: number(top, "Execution Time"),
        engine: Engine::Postgres,
        server_version: None,
        findings: Vec::new(),
        missing_indexes: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::parse_postgres;

    #[test]
    fn parses_a_nested_analyzed_plan() {
        let value = json!([{
            "Plan": {
                "Node Type": "Nested Loop", "Total Cost": 12.5, "Plan Rows": 3,
                "Actual Total Time": 0.4, "Actual Rows": 2, "Actual Loops": 1,
                "Plans": [
                    {"Node Type": "Seq Scan", "Relation Name": "orders", "Alias": "o",
                     "Filter": "(total > 10)", "Total Cost": 8.0, "Plan Rows": 5,
                     "Actual Total Time": 0.1, "Actual Rows": 4, "Actual Loops": 1},
                    {"Node Type": "Index Scan", "Relation Name": "customers", "Alias": "customers",
                     "Index Name": "customers_pkey", "Total Cost": 0.3, "Plan Rows": 1,
                     "Actual Total Time": 0.01, "Actual Rows": 1, "Actual Loops": 4}
                ]
            },
            "Planning Time": 0.2, "Execution Time": 0.7
        }]);
        let plan = parse_postgres(&value).unwrap();
        assert!(plan.analyzed);
        assert_eq!(plan.execution_ms, Some(0.7));
        let [scan, index] = &plan.root.children[..] else {
            panic!("two children");
        };
        assert_eq!(scan.relation.as_deref(), Some("orders o"));
        assert_eq!(scan.details[0].value, "(total > 10)");
        assert_eq!(index.relation.as_deref(), Some("customers"));
        assert_eq!(index.actual_ms, Some(0.04));
    }

    #[test]
    fn reads_buffers_and_io_timing() {
        let value = json!([{
            "Plan": {
                "Node Type": "Seq Scan", "Relation Name": "orders",
                "Actual Total Time": 2.0, "Actual Rows": 10, "Actual Loops": 1,
                "Shared Hit Blocks": 12, "Shared Read Blocks": 30, "Temp Written Blocks": 4,
                "Shared I/O Read Time": 1.5, "Temp I/O Read Time": 0.5
            },
            "Execution Time": 2.1
        }]);
        let plan = parse_postgres(&value).unwrap();
        let b = plan.root.buffers.unwrap();
        assert_eq!((b.shared_hit, b.shared_read, b.temp_written), (12, 30, 4));
        assert_eq!((b.io_read_ms, b.io_write_ms), (Some(2.0), None));
        let plain = json!([{"Plan": {"Node Type": "Result"}}]);
        assert!(parse_postgres(&plain).unwrap().root.buffers.is_none());
    }

    #[test]
    fn writes_use_their_operation_as_kind() {
        let value = json!([{"Plan": {"Node Type": "ModifyTable", "Operation": "Insert"}}]);
        assert_eq!(parse_postgres(&value).unwrap().root.kind, "Insert");
    }

    #[test]
    fn plain_explain_has_no_timings() {
        let value = json!([{"Plan": {"Node Type": "Result", "Total Cost": 0.01, "Plan Rows": 1}}]);
        let plan = parse_postgres(&value).unwrap();
        assert!(!plan.analyzed);
        assert_eq!(plan.root.actual_ms, None);
    }

    #[test]
    fn rejects_other_shapes() {
        assert!(parse_postgres(&json!({"Plan": {}})).is_none());
    }
}
