use crate::plan::{full_scan, rows_examined};
use crate::suggest::suggest_index;
use crate::{Plan, PlanNode};

/// A sequential scan reads the whole table whatever its filter keeps, so the rows it returns say
/// little about the table. Its cost does: at the default planner settings 500 is roughly 25,000
/// rows. A scan that returns this many rows counts as big as well.
pub const BIG_SCAN_COST: f64 = 500.0;
pub const BIG_SCAN_ROWS: f64 = 10_000.0;
/// How many times more rows than estimated a node must return to count as a bad estimate.
pub const MISESTIMATE_FACTOR: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    FullScan,
    BadEstimate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub kind: Kind,
    pub detail: String,
    /// A `CREATE INDEX` statement that would likely help a full scan. Only ever shown, never run.
    pub suggestion: Option<String>,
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

/// What is wrong with a plan: the biggest sequential scan and the worst underestimate, if any.
/// Estimates only show up in analyzed plans, so a plain `EXPLAIN` finds scans only.
pub fn findings(plan: &Plan) -> Vec<Finding> {
    let mut nodes = Vec::new();
    walk(&plan.root, &mut nodes);
    let mut found = Vec::new();
    let scan = nodes
        .iter()
        .filter(|n| {
            full_scan(&n.kind)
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
        let suggestion = suggest_index(plan.engine, n, &nodes);
        let mut detail = format!(
            "Full scan of {}, cost {}, about {} rows returned.",
            n.relation.as_deref().unwrap_or("a table"),
            count(n.total_cost.unwrap_or_default()),
            count(n.rows.unwrap_or_default())
        );
        if let Some(sql) = &suggestion {
            detail.push_str(&format!(" Suggested index: {sql}"));
        }
        found.push(Finding {
            kind: Kind::FullScan,
            detail,
            suggestion,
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
        });
    }
    found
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
}
