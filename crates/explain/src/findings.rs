use serde::{Deserialize, Serialize};

use crate::mssql::plan as mssql;
use crate::plan::{cost, full_scan, indexed, rows_examined};
use crate::suggest::{IndexSuggestion, suggest_include, suggest_index};
use crate::{Engine, Plan, PlanNode};

/// A sequential scan reads the whole table whatever its filter keeps, so the rows it returns say
/// little about the table. Its cost does: at the default planner settings 500 is roughly 25,000
/// rows. A scan that returns this many rows counts as big as well.
pub const BIG_SCAN_COST: f64 = 500.0;
pub const BIG_SCAN_ROWS: f64 = 10_000.0;
/// How many times more rows than estimated a node must return to count as a bad estimate.
pub const MISESTIMATE_FACTOR: f64 = 10.0;
/// Inner side runs of a nested loop that count as many.
pub const MANY_LOOPS: f64 = 10_000.0;
/// Runs of a subplan that count as once per row.
pub const SUBPLAN_LOOPS: f64 = 1_000.0;
/// Rows an index scan's filter must drop, and the share of what it read, to be flagged.
pub const FILTER_REMOVED_ROWS: f64 = 1_000.0;
pub const FILTER_REMOVED_SHARE: f64 = 0.9;
/// Key lookups in one plan that count as many.
pub const MANY_LOOKUPS: f64 = 1_000.0;
/// Rows below which a MySQL sort or temporary table is too small to matter.
pub const SMALL_ROWS: f64 = 1_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    FullScan,
    BadEstimate,
    /// Postgres: a sort that did not fit in `work_mem`.
    SortSpill,
    /// Postgres: a hash that split into batches on disk.
    HashBatches,
    /// Postgres: a nested loop that ran its inner side many times.
    ManyLoops,
    /// Postgres: an index scan whose filter drops most of what the index returned.
    FilterDropsRows,
    /// Postgres: parallel workers planned but not started.
    WorkersNotLaunched,
    /// Postgres: a subquery run once per outer row.
    SubplanPerRow,
    /// MySQL and MariaDB: a sort the server could not read from an index.
    Filesort,
    /// MySQL and MariaDB: an internal temporary table.
    TemporaryTable,
    /// MySQL and MariaDB: a join that reads the inner table without an index.
    JoinWithoutIndex,
    /// SQL Server: reads a row of the table for each row of an index.
    KeyLookup,
    /// SQL Server: a sort or hash that did not fit in its memory grant.
    TempdbSpill,
    /// SQL Server: a comparison that converts a column, so an index on it cannot be searched.
    ImplicitConversion,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::FullScan => "full_scan",
            Kind::BadEstimate => "bad_estimate",
            Kind::SortSpill => "sort_spill",
            Kind::HashBatches => "hash_batches",
            Kind::ManyLoops => "many_loops",
            Kind::FilterDropsRows => "filter_drops_rows",
            Kind::WorkersNotLaunched => "workers_not_launched",
            Kind::SubplanPerRow => "subplan_per_row",
            Kind::Filesort => "filesort",
            Kind::TemporaryTable => "temporary_table",
            Kind::JoinWithoutIndex => "join_without_index",
            Kind::KeyLookup => "key_lookup",
            Kind::TempdbSpill => "tempdb_spill",
            Kind::ImplicitConversion => "implicit_conversion",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub kind: Kind,
    pub detail: String,
    /// A `CREATE INDEX` statement that would likely help a full scan. Only ever shown, never run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    /// The same index as table and columns, to compare with existing indexes and merge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<IndexSuggestion>,
    /// The node it is about: its position in the tree, root first, then each child in order.
    #[serde(default)]
    pub node: usize,
}

fn walk<'a>(node: &'a PlanNode, out: &mut Vec<&'a PlanNode>) {
    out.push(node);
    for child in &node.children {
        walk(child, out);
    }
}

fn count(n: f64) -> String {
    format!("{n:.0}")
}

fn detail<'a>(node: &'a PlanNode, label: &str) -> Option<&'a str> {
    node.details
        .iter()
        .find(|d| d.label == label)
        .map(|d| d.value.as_str())
}

fn detail_number(node: &PlanNode, label: &str) -> Option<f64> {
    detail(node, label)?.parse().ok()
}

fn name(node: &PlanNode) -> String {
    match &node.relation {
        Some(r) => format!("{} on {r}", node.kind),
        None => node.kind.clone(),
    }
}

/// Rows a node handles per loop: what it returned when analyzed, else the estimate.
fn rows(node: &PlanNode) -> Option<f64> {
    node.actual_rows.or(node.rows)
}

/// What is wrong with a plan: the biggest full scan, the worst underestimate, and each node that
/// does wasteful work, such as a sort that spilled to disk. Some only show in analyzed plans.
pub fn findings(plan: &Plan) -> Vec<Finding> {
    let mut nodes = Vec::new();
    walk(&plan.root, &mut nodes);
    let position = |n: &PlanNode| {
        nodes
            .iter()
            .position(|m| std::ptr::eq(*m, n))
            .unwrap_or_default()
    };
    let mut found = Vec::new();
    let scan = nodes
        .iter()
        .filter(|n| {
            full_scan(plan.engine, &n.kind)
                && (n.rows.is_some_and(|r| r >= BIG_SCAN_ROWS)
                    || rows_examined(n).is_some_and(|r| r >= BIG_SCAN_ROWS)
                    || n.total_cost.is_some_and(|c| c >= BIG_SCAN_COST))
        })
        .max_by(|a, b| {
            a.total_cost
                .partial_cmp(&b.total_cost)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    if let Some(n) = scan {
        let missing = n.table.as_ref().and_then(|t| {
            plan.missing_indexes
                .iter()
                .find(|m| m.index.table == t.name && m.index.schema == t.schema)
        });
        let index = match missing {
            Some(m) => Some(m.index.clone()),
            None => suggest_index(plan.engine, n, &nodes),
        };
        let suggestion = index.as_ref().map(|i| i.sql(plan.engine));
        let mut detail = format!(
            "Full scan of {}, cost {}, about {} rows returned.",
            n.relation.as_deref().unwrap_or("a table"),
            cost(plan.engine, n.total_cost.unwrap_or_default()),
            count(n.rows.unwrap_or_default())
        );
        if let Some(sql) = &suggestion {
            detail.push_str(&format!(" Suggested index: {sql}"));
        }
        if let Some(m) = missing {
            detail.push_str(&format!(
                " SQL Server expects it to cut the cost by {}%.",
                count(m.impact)
            ));
        }
        found.push(Finding {
            kind: Kind::FullScan,
            detail,
            suggestion,
            index,
            node: position(n),
        });
    }
    let off = nodes
        .iter()
        .filter_map(|n| {
            let (est, actual) = (n.rows?, n.actual_rows?);
            (actual >= MISESTIMATE_FACTOR * est.max(1.0)).then_some((*n, actual / est.max(1.0)))
        })
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    if let Some((n, _)) = off {
        found.push(Finding {
            kind: Kind::BadEstimate,
            detail: format!(
                "{} estimated {} rows but returned {}.",
                n.relation.as_deref().unwrap_or(&n.kind),
                count(n.rows.unwrap_or_default()),
                count(n.actual_rows.unwrap_or_default())
            ),
            suggestion: None,
            index: None,
            node: position(n),
        });
    }
    for (i, n) in nodes.iter().enumerate() {
        let problem = match plan.engine {
            Engine::Postgres => postgres_problem(n),
            Engine::MySql => mysql_problem(n),
            Engine::SqlServer => sql_server_problem(n),
        };
        if let Some((kind, mut detail)) = problem {
            let index = (kind == Kind::KeyLookup)
                .then(|| suggest_include(n, &nodes))
                .flatten();
            let suggestion = index.as_ref().map(|i| i.sql(plan.engine));
            if let Some(sql) = &suggestion {
                detail.push_str(&format!(" Suggested index: {sql}"));
            }
            found.push(Finding {
                kind,
                detail,
                suggestion,
                index,
                node: i,
            });
        }
    }
    found
}

fn postgres_problem(n: &PlanNode) -> Option<(Kind, String)> {
    let method = detail(n, "Sort Method").unwrap_or("");
    if detail(n, "Sort Space Type") == Some("Disk") || method.starts_with("external") {
        let space = detail_number(n, "Sort Space Used")
            .map(|kb| format!(", {} kB", count(kb)))
            .unwrap_or_default();
        return Some((
            Kind::SortSpill,
            format!(
                "{} spilled to disk ({method}{space}). Raise work_mem for this query or sort \
                 fewer rows.",
                n.kind
            ),
        ));
    }
    if let Some(batches) = detail_number(n, "Hash Batches").filter(|b| *b > 1.0) {
        let planned = detail_number(n, "Original Hash Batches")
            .filter(|o| *o < batches)
            .map(|o| format!(" ({} planned)", count(o)))
            .unwrap_or_default();
        return Some((
            Kind::HashBatches,
            format!(
                "Hash split into {} batches{planned} and wrote them to temp files. Raise \
                 work_mem or hash fewer rows.",
                count(batches)
            ),
        ));
    }
    if n.kind == "Nested Loop" && n.children.len() == 2 {
        // Only an analyzed plan says how often the inner side ran.
        let inner = &n.children[1];
        if let Some(runs) = inner.loops.filter(|l| *l >= MANY_LOOPS) {
            return Some((
                Kind::ManyLoops,
                format!(
                    "Nested Loop ran {} {} times. Fewer outer rows, an index on the join columns or a \
                     hash join usually does better.",
                    name(inner),
                    count(runs)
                ),
            ));
        }
    }
    if indexed(Engine::Postgres, &n.kind)
        && let Some(removed) = detail_number(n, "Rows Removed by Filter")
    {
        let kept = n.actual_rows.unwrap_or_default();
        let loops = n.loops.unwrap_or(1.0);
        if removed * loops >= FILTER_REMOVED_ROWS
            && removed >= FILTER_REMOVED_SHARE * (removed + kept)
        {
            let share = (removed / (removed + kept) * 100.0).floor();
            return Some((
                Kind::FilterDropsRows,
                format!(
                    "{} read {} rows and its filter dropped {} ({share}%). Add the filter \
                     columns to the index.",
                    name(n),
                    count((removed + kept) * loops),
                    count(removed * loops)
                ),
            ));
        }
    }
    if let (Some(planned), Some(launched)) = (
        detail_number(n, "Workers Planned"),
        detail_number(n, "Workers Launched"),
    ) && launched < planned
    {
        return Some((
            Kind::WorkersNotLaunched,
            format!(
                "{} planned {} parallel workers but launched {}. The server was out of worker \
                 slots: check max_parallel_workers and max_worker_processes.",
                n.kind,
                count(planned),
                count(launched)
            ),
        ));
    }
    if let Some(sub) = detail(n, "Subplan Name").filter(|s| s.starts_with("SubPlan"))
        && let Some(loops) = n.loops.filter(|l| *l >= SUBPLAN_LOOPS)
    {
        return Some((
            Kind::SubplanPerRow,
            format!(
                "{sub} ran once per outer row, {} times. Rewrite the subquery as a join.",
                count(loops)
            ),
        ));
    }
    None
}

fn sql_server_problem(n: &PlanNode) -> Option<(Kind, String)> {
    if let Some(expression) = detail(n, mssql::CONVERSION) {
        return Some((
            Kind::ImplicitConversion,
            format!(
                "{} converts a column to compare it, so an index on that column cannot be \
                 searched: {expression}. Send the parameter with the type of the column.",
                name(n)
            ),
        ));
    }
    if let Some(spill) = detail(n, mssql::SPILL) {
        return Some((
            Kind::TempdbSpill,
            format!(
                "{} spilled to disk ({spill}). Its memory grant was too small, often because of a \
                 low row estimate. Update the statistics or handle fewer rows.",
                name(n)
            ),
        ));
    }
    if mssql::LOOKUPS.contains(&n.kind.as_str()) {
        let runs = n
            .loops
            .or_else(|| detail_number(n, mssql::EXECUTIONS))
            .filter(|r| *r >= MANY_LOOKUPS)?;
        let missing = detail(n, mssql::OUTPUT)
            .map(|c| format!(" The index lacks {c}."))
            .unwrap_or_default();
        return Some((
            Kind::KeyLookup,
            format!("{} ran {} times.{missing}", name(n), count(runs)),
        ));
    }
    None
}

/// Rows a MySQL sort or temporary table holds: the most of the node and its inputs, since the
/// node's own estimate can be the rows left after grouping.
fn input_rows(n: &PlanNode) -> Option<f64> {
    std::iter::once(n)
        .chain(&n.children)
        .filter_map(rows)
        .reduce(f64::max)
}

fn big(n: &PlanNode) -> bool {
    input_rows(n).is_none_or(|r| r >= SMALL_ROWS)
}

fn mysql_problem(n: &PlanNode) -> Option<(Kind, String)> {
    let kind = n.kind.to_ascii_lowercase();
    if kind.contains("hash join")
        || n.kind == "Block nested loop join"
        || n.kind == "Hash join scan"
        || (kind.starts_with("nested loop")
            && n.children
                .iter()
                .skip(1)
                .any(|c| full_scan(Engine::MySql, &c.kind)))
    {
        let inner = if n.kind == "Hash join scan" {
            Some(n)
        } else {
            let mut below = Vec::new();
            for child in n.children.iter().skip(1).chain(n.children.first()) {
                walk(child, &mut below);
            }
            below
                .into_iter()
                .find(|c| full_scan(Engine::MySql, &c.kind) || c.kind == "Hash join scan")
        };
        let table = inner
            .and_then(|c| c.relation.as_deref())
            .map(|r| format!(" reads {r}"))
            .unwrap_or_default();
        return Some((
            Kind::JoinWithoutIndex,
            format!(
                "{}{table} without an index. Add an index on its join columns.",
                n.kind
            ),
        ));
    }
    if n.kind == "Sort" && big(n) {
        let about = input_rows(n)
            .map(|r| format!(" of about {} rows", count(r)))
            .unwrap_or_default();
        return Some((
            Kind::Filesort,
            format!(
                "Filesort{about}. An index whose columns match the ORDER BY returns rows in \
                 order without it."
            ),
        ));
    }
    if (n.kind.starts_with("Temporary table")
        || detail(n, crate::mysql::plan::TEMPORARY_TABLE).is_some())
        && big(n)
    {
        return Some((
            Kind::TemporaryTable,
            format!(
                "{} uses an internal temporary table. An index whose columns match the GROUP BY \
                 or DISTINCT avoids it.",
                n.kind
            ),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(kind: &str, rel: Option<&str>, rows: f64, actual: Option<f64>) -> PlanNode {
        PlanNode {
            kind: kind.into(),
            relation: rel.map(Into::into),
            table: rel.map(|r| crate::TableRef {
                schema: None,
                name: r.split(' ').next().unwrap_or(r).into(),
                alias: r.split(' ').nth(1).map(Into::into),
            }),
            details: vec![],
            total_cost: None,
            rows: Some(rows),
            actual_ms: None,
            actual_rows: actual,
            loops: None,
            buffers: None,
            children: vec![],
        }
    }

    fn plan(root: PlanNode) -> Plan {
        Plan {
            engine: crate::Engine::Postgres,
            server_version: None,
            root,
            analyzed: false,
            planning_ms: None,
            execution_ms: None,
            findings: Vec::new(),
            missing_indexes: Vec::new(),
        }
    }

    fn scan(rel: &str, rows: f64, cost: f64) -> PlanNode {
        PlanNode {
            total_cost: Some(cost),
            ..node("Seq Scan", Some(rel), rows, None)
        }
    }

    #[test]
    fn flags_the_costliest_seq_scan() {
        let mut root = node("Hash Join", None, 5.0, None);
        root.children = vec![
            scan("small", 20_000.0, 400.0),
            scan("orders o", 1.0, 25_000.0),
            scan("tiny", 50.0, 3.0),
        ];
        let found = findings(&plan(root));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, Kind::FullScan);
        assert_eq!(
            found[0].detail,
            "Full scan of orders o, cost 25000, about 1 rows returned."
        );
    }

    #[test]
    fn a_filtered_full_scan_carries_the_suggestion() {
        let mut n = scan("orders", 1.0, 25_000.0);
        n.details = vec![crate::Detail {
            label: "Filter".into(),
            value: "((status = 'open'::text) AND (total > 5))".into(),
        }];
        let found = findings(&plan(n));
        let sql = "CREATE INDEX ON orders (status, total);";
        assert_eq!(found[0].suggestion.as_deref(), Some(sql));
        assert_eq!(
            found[0].detail,
            format!(
                "Full scan of orders, cost 25000, about 1 rows returned. Suggested index: {sql}"
            )
        );
    }

    #[test]
    fn a_scan_that_returns_many_rows_is_big_too() {
        assert_eq!(findings(&plan(scan("t", 10_000.0, 10.0))).len(), 1);
    }

    #[test]
    fn ignores_index_scans_and_small_tables() {
        let mut root = node("Nested Loop", None, 5.0, None);
        root.children = vec![
            PlanNode {
                total_cost: Some(50_000.0),
                ..node("Index Scan", Some("orders"), 1_000_000.0, None)
            },
            scan("lookup", 9_999.0, 499.0),
        ];
        assert!(findings(&plan(root)).is_empty());
    }

    #[test]
    fn flags_the_worst_underestimate() {
        let mut root = node("Sort", None, 10.0, Some(15.0));
        root.children = vec![
            node("Index Scan", Some("a"), 10.0, Some(500.0)),
            node("Index Scan", Some("b"), 1.0, Some(900.0)),
        ];
        let found = findings(&plan(root));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, Kind::BadEstimate);
        assert_eq!(found[0].detail, "b estimated 1 rows but returned 900.");
    }

    #[test]
    fn close_estimates_are_fine() {
        assert!(findings(&plan(node("Seq Scan", Some("t"), 100.0, Some(900.0)))).is_empty());
    }

    #[test]
    fn a_sort_on_disk_and_a_hash_in_batches_point_at_their_nodes() {
        let value = serde_json::json!([{"Plan": {
            "Node Type": "Sort", "Plan Rows": 1000, "Actual Rows": 100000, "Actual Loops": 1,
            "Sort Method": "external merge", "Sort Space Used": 1216, "Sort Space Type": "Disk",
            "Plans": [{"Node Type": "Hash Join", "Plan Rows": 1000, "Actual Rows": 1000,
                "Actual Loops": 1, "Plans": [
                    {"Node Type": "Function Scan", "Plan Rows": 1000, "Actual Rows": 1000,
                     "Actual Loops": 1},
                    {"Node Type": "Hash", "Plan Rows": 1000, "Actual Rows": 1000,
                     "Actual Loops": 1, "Hash Batches": 64, "Original Hash Batches": 4}
                ]}]
        }, "Execution Time": 1.0}]);
        let plan = crate::plan::parse_postgres(&value).unwrap();
        let found: Vec<_> = findings(&plan)
            .into_iter()
            .filter(|f| f.kind != Kind::BadEstimate)
            .map(|f| (f.kind, f.node, f.detail))
            .collect();
        assert_eq!(
            found,
            [
                (
                    Kind::SortSpill,
                    0,
                    "Sort spilled to disk (external merge, 1216 kB). Raise work_mem for this \
                     query or sort fewer rows."
                        .to_owned()
                ),
                (
                    Kind::HashBatches,
                    3,
                    "Hash split into 64 batches (4 planned) and wrote them to temp files. Raise \
                     work_mem or hash fewer rows."
                        .to_owned()
                ),
            ]
        );
    }

    #[test]
    fn mysql_ordering_by_an_index_is_not_a_filesort() {
        let value = serde_json::json!({"query_block": {"select_id": 1,
            "ordering_operation": {"using_filesort": false, "table": {
                "table_name": "orders", "access_type": "index", "key": "PRIMARY", "rows": 5000}}
        }});
        let plan =
            crate::mysql::plan::parse_blocks(&value, "select id from orders order by id").unwrap();
        assert!(findings(&plan).is_empty(), "{plan:#?}");
        let value = serde_json::json!({"query_block": {"select_id": 1,
            "ordering_operation": {"using_filesort": true, "table": {
                "table_name": "orders", "access_type": "ALL", "rows": 50}}
        }});
        let plan = crate::mysql::plan::parse_blocks(&value, "select * from orders order by total")
            .unwrap();
        assert!(
            findings(&plan).is_empty(),
            "a sort of 50 rows is too small to flag"
        );
    }
}
