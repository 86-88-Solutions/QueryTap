//! Reads the XML plans of SQL Server.

use roxmltree::{Document, Node};

use crate::plan::MissingIndex;
use crate::suggest::{MAX_COLUMNS, MAX_INCLUDE};
use crate::{Detail, Engine, IndexSuggestion, Plan, PlanNode, TableRef};

pub const SEEK: &str = "Seek Predicate";
pub const PREDICATE: &str = "Predicate";
pub const EXECUTIONS: &str = "Estimated Executions";
pub const SPILL: &str = "Spill";
pub const CONVERSION: &str = "Implicit Conversion";
pub const OUTPUT: &str = "Output Columns";
pub const LOOKUPS: [&str; 2] = ["Key Lookup", "RID Lookup"];

/// A sort that keeps the first rows only.
pub const TOP_SORT: &str = "Sort (TopN Sort)";

/// Operators whose logical operation says what they are for, such as the type of join.
const NAMED_BY_LOGIC: [&str; 6] = [
    "Hash Match",
    "Nested Loops",
    "Merge Join",
    "Adaptive Join",
    "Parallelism",
    "Sort",
];

/// Compares element names whatever their namespace.
fn is(n: Node, name: &str) -> bool {
    n.tag_name().name() == name
}

fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|c| is(*c, name))
}

fn number(n: Node, attribute: &str) -> Option<f64> {
    n.attribute(attribute)?.parse().ok()
}

fn unquote(name: &str) -> String {
    match name.strip_prefix('[').and_then(|n| n.strip_suffix(']')) {
        Some(inner) => inner.replace("]]", "]"),
        None => name.to_owned(),
    }
}

/// The length of the bracketed name at the start of `text`.
fn bracketed(text: &str) -> Option<usize> {
    let b = text.as_bytes();
    if b.first() != Some(&b'[') {
        return None;
    }
    let mut i = 1;
    loop {
        i += text.get(i..)?.find(']')? + 1;
        if b.get(i) != Some(&b']') {
            return Some(i);
        }
        i += 1;
    }
}

/// Shortens the column names of an expression from `[db].[dbo].[orders].[id] as [o].[id]` to
/// `[o].[id]`.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '\'' {
            // A doubled quote reads as two strings, side by side.
            let end = rest[1..].find('\'').map_or(rest.len(), |n| n + 2);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let mut parts = Vec::new();
        let mut at = 0;
        while let Some(n) = bracketed(&rest[at..]) {
            parts.push(&rest[at..at + n]);
            at += n;
            if parts.len() == 4 || !rest[at..].starts_with(".[") {
                break;
            }
            at += 1;
        }
        if parts.is_empty() {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        rest = &rest[at..];
        if parts.len() > 2 && rest.starts_with(" as [") {
            rest = &rest[" as ".len()..];
        } else {
            out.push_str(&parts[parts.len().saturating_sub(2)..].join("."));
        }
    }
    out
}

fn column(n: Node) -> Option<String> {
    let name = n.attribute("Column")?;
    let quoted = format!("[{}]", unquote(name));
    Some(
        match n.attribute("Alias").or_else(|| n.attribute("Table")) {
            Some(table) => format!("{table}.{quoted}"),
            None => quoted,
        },
    )
}

fn columns(n: Node) -> String {
    n.descendants()
        .filter(|c| is(*c, "ColumnReference"))
        .filter_map(column)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The operators right below `n`, and every other element that belongs to `n` itself.
fn split<'a, 'b>(n: Node<'a, 'b>, inputs: &mut Vec<Node<'a, 'b>>, own: &mut Vec<Node<'a, 'b>>) {
    for c in n.children().filter(Node::is_element) {
        if is(c, "RelOp") {
            inputs.push(c);
        } else {
            own.push(c);
            split(c, inputs, own);
        }
    }
}

/// An expression's text, from the first `ScalarOperator` in it.
fn expression(n: Node) -> Option<String> {
    n.descendants()
        .find_map(|c| c.attribute("ScalarString"))
        .map(tidy)
}

fn seek(n: Node) -> String {
    let mut out = Vec::new();
    for range in n.descendants() {
        let Some(operator) = range.attribute("ScanType") else {
            continue;
        };
        let operator = match operator {
            "EQ" => "=",
            "GT" => ">",
            "GE" => ">=",
            "LT" => "<",
            "LE" => "<=",
            "NE" => "<>",
            other => other,
        };
        let of = |name| child(range, name).into_iter().flat_map(|c| c.children());
        let values = of("RangeExpressions").filter_map(expression);
        let columns = of("RangeColumns").filter_map(column);
        out.extend(
            columns
                .zip(values)
                .map(|(c, v)| format!("{c} {operator} {v}")),
        );
    }
    out.join(" AND ")
}

fn sort_key(n: Node) -> String {
    n.children()
        .filter_map(|c| {
            let name = c.children().find_map(column)?;
            let down = matches!(c.attribute("Ascending"), Some("0" | "false"));
            Some(format!("{name}{}", if down { " DESC" } else { "" }))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What an operator wrote to tempdb because its memory grant was too small.
fn spill(warnings: Node) -> Option<String> {
    let level = child(warnings, "SpillToTempDb").and_then(|s| s.attribute("SpillLevel"));
    let pages = warnings
        .children()
        .find(|c| c.tag_name().name().ends_with("SpillDetails"))
        .and_then(|d| d.attribute("WritesToTempDb"));
    match (pages, level) {
        (Some(pages), _) => Some(format!("{pages} pages written to tempdb")),
        (None, Some(level)) => Some(format!("level {level}")),
        (None, None) => None,
    }
}

/// What the operator did, added up over its threads.
struct Actual {
    rows: f64,
    read: Option<f64>,
    executions: f64,
    ms: Option<f64>,
    batch: bool,
}

fn actual(op: Node) -> Option<Actual> {
    let threads: Vec<_> = child(op, "RunTimeInformation")?
        .children()
        .filter(|c| is(*c, "RunTimeCountersPerThread"))
        .collect();
    let values = |name| threads.iter().filter_map(move |t| number(*t, name));
    let sum = |name| values(name).sum::<f64>();
    Some(Actual {
        rows: sum("ActualRows"),
        read: values("ActualRowsRead").reduce(|a, b| a + b),
        executions: sum("ActualExecutions"),
        ms: values("ActualElapsedms").reduce(f64::max),
        batch: threads
            .iter()
            .any(|t| t.attribute("ActualExecutionMode") == Some("Batch")),
    })
}

/// `repeated` is set below the inner side of a nested loop, which runs once per outer row.
/// Elsewhere more than one execution means more than one thread.
fn node(op: Node, repeated: bool) -> Option<PlanNode> {
    let physical = op.attribute("PhysicalOp")?;
    let logical = op.attribute("LogicalOp").unwrap_or(physical);
    let (mut inputs, mut own) = (Vec::new(), Vec::new());
    split(op, &mut inputs, &mut own);
    let find = |name: &str| own.iter().copied().find(|n| is(*n, name));
    let object = find("Object").filter(|o| o.has_attribute("Table"));
    let lookup = own
        .iter()
        .any(|n| matches!(n.attribute("Lookup"), Some("1" | "true")));

    let kind = if lookup {
        LOOKUPS[0].to_owned()
    } else if object.is_some_and(|o| o.attribute("Storage") == Some("ColumnStore"))
        && physical.ends_with("Index Scan")
    {
        "Columnstore Index Scan".to_owned()
    } else if NAMED_BY_LOGIC.contains(&physical) && logical != physical {
        format!("{physical} ({logical})")
    } else {
        physical.to_owned()
    };
    let name = |a: &str| object.and_then(|o| o.attribute(a)).map(unquote);
    let table = name("Table").map(|table| TableRef {
        schema: name("Schema"),
        alias: name("Alias").filter(|a| *a != table),
        name: table,
    });

    let actual = actual(op);
    let executions = 1.0
        + number(op, "EstimateRebinds").unwrap_or(0.0)
        + number(op, "EstimateRewinds").unwrap_or(0.0);
    let loops = actual.as_ref().map(|a| {
        if repeated {
            a.executions
        } else {
            a.executions.min(1.0)
        }
    });
    let children: Vec<_> = inputs
        .iter()
        .enumerate()
        .filter_map(|(i, c)| node(*c, repeated || (physical == "Nested Loops" && i > 0)))
        .collect();
    let below = children
        .iter()
        .filter_map(|c| c.actual_ms)
        .reduce(|a, b| a + b);
    // Row mode times count the inputs, batch mode times do not. Operators such as Compute
    // Scalar are not measured at all.
    let actual_ms = match &actual {
        Some(a) if a.batch => a.ms.map(|ms| ms + below.unwrap_or(0.0)),
        Some(a) => a.ms,
        None => below,
    };
    let (actual_rows, loops) = match (&actual, &children[..]) {
        (Some(a), _) => (Some(a.rows / loops.unwrap_or(1.0).max(1.0)), loops),
        (None, [only]) => (only.actual_rows, only.loops),
        _ => (None, None),
    };

    let read = match &actual {
        Some(a) => a.read,
        None => number(op, "EstimatedRowsRead").or_else(|| number(op, "TableCardinality")),
    };
    let text =
        |name: &str, read: fn(Node) -> String| find(name).map(read).filter(|t| !t.is_empty());
    let plain = |n: f64| format!("{n:.0}");
    let details = [
        ("Index Name", name("Index")),
        (SEEK, text("SeekPredicates", seek)),
        (PREDICATE, find("Predicate").and_then(expression)),
        (crate::plan::ROWS_EXAMINED, read.map(plain)),
        ("Sort Key", text("OrderBy", sort_key)),
        ("Group Key", text("GroupBy", columns)),
        ("Hash Keys Build", text("HashKeysBuild", columns)),
        ("Hash Keys Probe", text("HashKeysProbe", columns)),
        (
            "Residual",
            find("ProbeResidual")
                .or_else(|| find("Residual"))
                .and_then(expression),
        ),
        ("Outer References", text("OuterReferences", columns)),
        ("Top", find("TopExpression").and_then(expression)),
        (OUTPUT, text("OutputList", columns).filter(|_| lookup)),
        (EXECUTIONS, (executions > 1.0).then(|| plain(executions))),
        (
            "Execution Mode",
            actual
                .as_ref()
                .is_some_and(|a| a.batch)
                .then(|| "Batch".to_owned()),
        ),
        (SPILL, child(op, "Warnings").and_then(spill)),
    ];
    Some(PlanNode {
        kind,
        relation: table.as_ref().map(|t| match &t.alias {
            Some(alias) => format!("{} {alias}", t.name),
            None => t.name.clone(),
        }),
        table,
        details: details
            .into_iter()
            .filter_map(|(label, value)| {
                Some(Detail {
                    label: label.to_owned(),
                    value: value?,
                })
            })
            .collect(),
        total_cost: number(op, "EstimatedTotalSubtreeCost"),
        rows: number(op, "EstimateRows"),
        actual_ms,
        actual_rows,
        loops,
        buffers: None,
        children,
    })
}

/// Files a conversion that keeps the server from seeking with the operator that filters on it.
fn mark_conversion(root: &mut PlanNode, text: &str) {
    fn holder<'a>(n: &'a mut PlanNode, column: &str) -> Option<&'a mut PlanNode> {
        let here = n.details.iter().any(|d| {
            matches!(d.label.as_str(), PREDICATE | "Residual") && d.value.contains(column)
        });
        if here {
            return Some(n);
        }
        n.children.iter_mut().find_map(|c| holder(c, column))
    }
    let column = text.split(['=', '<', '>']).next().unwrap_or(text);
    let at = if holder(root, column).is_some() {
        holder(root, column)
    } else {
        Some(root)
    };
    if let Some(n) = at.filter(|n| n.details.iter().all(|d| d.label != CONVERSION)) {
        n.details.push(Detail {
            label: CONVERSION.to_owned(),
            value: text.to_owned(),
        });
    }
}

/// The server lists every column to compare with `=`, then those of ranges, then the rest the
/// query reads. An index can search one range only.
fn missing_indexes(query: Node) -> Vec<MissingIndex> {
    let mut out = Vec::new();
    for group in query.descendants().filter(|n| is(*n, "MissingIndexGroup")) {
        let impact = number(group, "Impact").unwrap_or_default();
        for index in group.children().filter(|n| is(*n, "MissingIndex")) {
            let of = |usage: &str| -> Vec<String> {
                index
                    .children()
                    .filter(|g| g.attribute("Usage") == Some(usage))
                    .flat_map(|g| g.children())
                    .filter_map(|c| c.attribute("Name").map(unquote))
                    .collect()
            };
            let Some(table) = index.attribute("Table").map(unquote) else {
                continue;
            };
            let mut columns = of("EQUALITY");
            let mut include = columns.split_off(columns.len().min(MAX_COLUMNS));
            let mut ranges = of("INEQUALITY");
            if columns.len() < MAX_COLUMNS && !ranges.is_empty() {
                columns.push(ranges.remove(0));
            }
            include.extend(ranges);
            include.extend(of("INCLUDE"));
            if include.len() > MAX_INCLUDE {
                include.clear();
            }
            out.push(MissingIndex {
                index: IndexSuggestion {
                    schema: index.attribute("Schema").map(unquote),
                    table,
                    columns,
                    include,
                },
                impact,
            });
        }
    }
    out
}

struct Statement {
    missing_indexes: Vec<MissingIndex>,
    root: PlanNode,
    planning_ms: Option<f64>,
    execution_ms: Option<f64>,
}

fn statement(query: Node) -> Option<Statement> {
    let mut root = node(child(query, "RelOp")?, false)?;
    if let Some(warnings) = child(query, "Warnings") {
        for w in warnings.children() {
            if w.attribute("ConvertIssue") == Some("Seek Plan")
                && let Some(e) = w.attribute("Expression")
            {
                mark_conversion(&mut root, &tidy(e));
            }
        }
    }
    let mut detail = |label: &str, value: Option<String>| {
        root.details.extend(value.map(|value| Detail {
            label: label.to_owned(),
            value,
        }));
    };
    detail(
        "Degree of Parallelism",
        query
            .attribute("DegreeOfParallelism")
            .filter(|d| !matches!(*d, "0" | "1"))
            .map(str::to_owned),
    );
    let memory = child(query, "MemoryGrantInfo");
    detail(
        "Memory Grant",
        memory
            .and_then(|m| Some((m.attribute("GrantedMemory")?, m.attribute("MaxUsedMemory")?)))
            .filter(|(granted, _)| *granted != "0")
            .map(|(granted, used)| format!("{granted} kB, {used} kB used")),
    );
    let execution_ms = child(query, "QueryTimeStats")
        .and_then(|t| number(t, "ElapsedTime"))
        .or(root.actual_ms);
    Some(Statement {
        missing_indexes: missing_indexes(query),
        planning_ms: number(query, "CompileTime"),
        execution_ms,
        root,
    })
}

/// The plans of each statement in a batch, of the procedures it calls, but not of functions:
/// their cost is part of the statement that calls them.
fn statements(n: Node, out: &mut Vec<Statement>) {
    for c in n.children() {
        match c.tag_name().name() {
            "QueryPlan" => out.extend(statement(c)),
            "UDF" => {}
            _ => statements(c, out),
        }
    }
}

fn total(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    values.flatten().reduce(|a, b| a + b)
}

/// Reads one plan document per batch, or per statement when the batch ran. More than one
/// statement becomes a `Batch` with a child for each.
pub fn parse(documents: &[&str]) -> Option<Plan> {
    let mut found = Vec::new();
    let mut version = None;
    for text in documents {
        let document = Document::parse(text).ok()?;
        let root = document.root_element();
        version = version.or_else(|| root.attribute("Build").map(str::to_owned));
        statements(root, &mut found);
    }
    let analyzed = found.iter().any(|s| s.root.actual_rows.is_some());
    let planning_ms = total(found.iter().map(|s| s.planning_ms));
    let execution_ms = total(found.iter().map(|s| s.execution_ms));
    let missing_indexes = found
        .iter_mut()
        .flat_map(|s| std::mem::take(&mut s.missing_indexes))
        .collect();
    let root = if found.len() > 1 {
        PlanNode {
            kind: "Batch".into(),
            relation: None,
            table: None,
            details: Vec::new(),
            total_cost: total(found.iter().map(|s| s.root.total_cost)),
            rows: None,
            actual_ms: total(found.iter().map(|s| s.root.actual_ms)),
            actual_rows: None,
            loops: None,
            buffers: None,
            children: found.into_iter().map(|s| s.root).collect(),
        }
    } else {
        found.pop()?.root
    };
    Some(Plan {
        root,
        analyzed,
        planning_ms,
        execution_ms,
        engine: Engine::SqlServer,
        server_version: version,
        findings: Vec::new(),
        missing_indexes,
    })
}

#[cfg(test)]
mod tests {
    use super::{parse, tidy};

    fn thread(rows: u32, ms: u32, more: &str) -> String {
        format!(
            r#"<RunTimeCountersPerThread ActualRows="{rows}" ActualExecutions="1" ActualElapsedms="{ms}" {more}/>"#
        )
    }

    fn document(plan: &str) -> String {
        format!(
            r#"<ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan" Build="16.0.1"><BatchSequence><Batch><Statements><StmtSimple><QueryPlan CompileTime="3">{plan}</QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#
        )
    }

    #[test]
    fn shortens_names_outside_strings() {
        assert_eq!(
            tidy(
                "[shop].[dbo].[orders].[id] as [o].[id]=[@id] AND [shop].[dbo].[a].[b]]c]>'[x].[y].[z] ''as'"
            ),
            "[o].[id]=[@id] AND [a].[b]]c]>'[x].[y].[z] ''as'"
        );
        assert_eq!(tidy("[a] 'é [open"), "[a] 'é [open");
    }

    #[test]
    fn adds_up_threads_and_times() {
        let scan = format!(
            r#"<RelOp PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan" EstimateRows="9" EstimatedTotalSubtreeCost="0.2"><RunTimeInformation>{}{}</RunTimeInformation><IndexScan><Object Schema="[dbo]" Table="[orders]" Index="[pk]" Alias="[o]"/></IndexScan></RelOp>"#,
            thread(6, 20, r#"ActualRowsRead="40""#),
            thread(4, 30, r#"ActualRowsRead="60""#),
        );
        let hash = format!(
            r#"<RelOp PhysicalOp="Hash Match" LogicalOp="Aggregate"><RunTimeInformation>{}</RunTimeInformation><Hash>{scan}</Hash></RelOp>"#,
            thread(2, 5, r#"ActualExecutionMode="Batch""#),
        );
        let compute = format!(
            r#"<RelOp PhysicalOp="Compute Scalar" LogicalOp="Compute Scalar"><ComputeScalar>{hash}</ComputeScalar></RelOp>"#
        );
        let plan = parse(&[&document(&compute)]).unwrap();
        assert!(plan.analyzed);
        assert_eq!(
            (plan.planning_ms, plan.execution_ms),
            (Some(3.0), Some(35.0))
        );
        assert_eq!(plan.server_version.as_deref(), Some("16.0.1"));

        // Not measured by the server, so it takes over from its input.
        assert_eq!(plan.root.actual_ms, Some(35.0));
        assert_eq!(plan.root.actual_rows, Some(2.0));
        let hash = &plan.root.children[0];
        assert_eq!(hash.kind, "Hash Match (Aggregate)");
        let scan = &hash.children[0];
        assert_eq!(scan.relation.as_deref(), Some("orders o"));
        assert_eq!((scan.actual_rows, scan.loops), (Some(10.0), Some(1.0)));
        assert_eq!(scan.actual_ms, Some(30.0));
        assert_eq!(scan.details[1].value, "100");
    }

    #[test]
    fn rejects_other_shapes() {
        assert!(parse(&["not xml"]).is_none());
        assert!(parse(&[&document("")]).is_none());
        assert!(parse(&[]).is_none());
    }
}
