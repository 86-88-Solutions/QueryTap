use std::collections::HashSet;

use crate::plan::{full_scan, indexed};
use crate::{Plan, PlanNode};

/// A plan is worse when its total cost grows by this factor...
pub const COST_FACTOR: f64 = 2.0;
/// ...and by at least this much, so a tiny plan does not flap on small changes.
pub const COST_FLOOR: f64 = 100.0;

fn walk<'a>(node: &'a PlanNode, out: &mut Vec<&'a PlanNode>) {
    out.push(node);
    for child in &node.children {
        walk(child, out);
    }
}

fn table(node: &PlanNode) -> Option<String> {
    let t = node.table.as_ref()?;
    Some(match &t.schema {
        Some(s) => format!("{s}.{}", t.name),
        None => t.name.clone(),
    })
}

fn tables(nodes: &[&PlanNode], kinds: impl Fn(&str) -> bool) -> Vec<String> {
    let mut seen = HashSet::new();
    nodes
        .iter()
        .filter(|n| kinds(&n.kind))
        .filter_map(|n| table(n))
        .filter(|t| seen.insert(t.clone()))
        .collect()
}

/// Why `new` is worse than `old` for the same query shape, or `None` when it is not.
pub fn worse(old: &Plan, new: &Plan) -> Option<String> {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    walk(&old.root, &mut before);
    walk(&new.root, &mut after);
    let was_indexed = tables(&before, indexed);
    let still_indexed = tables(&after, indexed);
    let scanned = tables(&after, full_scan);
    if let Some(t) = was_indexed
        .iter()
        .find(|t| scanned.contains(t) && !still_indexed.contains(t))
    {
        return Some(format!(
            "{t} is now read with a full scan instead of an index."
        ));
    }
    let (a, b) = (old.root.total_cost?, new.root.total_cost?);
    (b >= a * COST_FACTOR && b - a >= COST_FLOOR).then(|| {
        format!(
            "Total cost grew from {a:.0} to {b:.0}, {:.1} times as much.",
            b / a.max(f64::MIN_POSITIVE)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TableRef;

    fn node(kind: &str, rel: Option<&str>, cost: f64, children: Vec<PlanNode>) -> PlanNode {
        PlanNode {
            kind: kind.into(),
            relation: rel.map(Into::into),
            table: rel.map(|r| TableRef {
                schema: None,
                name: r.into(),
                alias: None,
            }),
            details: vec![],
            total_cost: Some(cost),
            rows: None,
            actual_ms: None,
            actual_rows: None,
            loops: None,
            buffers: None,
            children,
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
        }
    }

    #[test]
    fn cost_past_the_factor_is_worse() {
        let old = plan(node("Sort", None, 400.0, vec![]));
        let new = plan(node("Sort", None, 900.0, vec![]));
        assert_eq!(
            worse(&old, &new).unwrap(),
            "Total cost grew from 400 to 900, 2.2 times as much."
        );
    }

    #[test]
    fn a_smaller_growth_is_not() {
        let old = plan(node("Sort", None, 400.0, vec![]));
        assert_eq!(worse(&old, &plan(node("Sort", None, 790.0, vec![]))), None);
        assert_eq!(worse(&old, &old), None);
    }

    #[test]
    fn tiny_plans_do_not_flap() {
        let old = plan(node("Result", None, 0.5, vec![]));
        assert_eq!(worse(&old, &plan(node("Result", None, 40.0, vec![]))), None);
    }

    #[test]
    fn an_index_turned_scan_is_worse_even_when_cheap() {
        for kind in [
            "Index Scan",
            "Index Only Scan",
            "Bitmap Heap Scan",
            "Index lookup",
        ] {
            let old = plan(node(
                "Nested Loop",
                None,
                10.0,
                vec![node(kind, Some("orders"), 8.0, vec![])],
            ));
            let new = plan(node(
                "Nested Loop",
                None,
                12.0,
                vec![node("Seq Scan", Some("orders"), 11.0, vec![])],
            ));
            assert_eq!(
                worse(&old, &new).unwrap(),
                "orders is now read with a full scan instead of an index."
            );
        }
    }

    #[test]
    fn a_scan_that_was_never_indexed_is_not() {
        let old = plan(node("Seq Scan", Some("orders"), 10.0, vec![]));
        let new = plan(node("Seq Scan", Some("orders"), 12.0, vec![]));
        assert_eq!(worse(&old, &new), None);
        let new = plan(node("Index Scan", Some("orders"), 12.0, vec![]));
        assert_eq!(worse(&old, &new), None);
    }

    #[test]
    fn another_table_does_not_count() {
        let old = plan(node("Index Scan", Some("orders"), 10.0, vec![]));
        let new = plan(node("Seq Scan", Some("users"), 10.0, vec![]));
        assert_eq!(worse(&old, &new), None);
    }
}
