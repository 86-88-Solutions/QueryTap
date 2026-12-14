//! The read-only tools. Each one reads the store and masks what it returns the way a viewer
//! sees it.

use std::collections::HashMap;

use querytap_core::Core;
use querytap_core::mask::{ViewerMask, viewer_queries};
use querytap_explain::Plan;
use querytap_store::{QueryFilter, QueryRecord, Rule, StatsFilter, iso_time};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

/// Rows of a captured result set that `get_query` shows.
const RESPONSE_ROWS: usize = 20;

fn tool(name: &str, title: &str, description: &str, properties: Value) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": { "type": "object", "properties": properties, "additionalProperties": false },
        "annotations": {
            "title": title,
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false,
        },
    })
}

fn limit(default: u64, max: u64) -> Value {
    json!({
        "type": "integer",
        "minimum": 1,
        "maximum": max,
        "default": default,
        "description": "Most results to return.",
    })
}

pub fn list() -> Value {
    let rule = json!({
        "type": "string",
        "enum": Rule::ALL,
        "description": "Only this detection rule, such as n_plus_one or slow_query.",
    });
    let listener =
        json!({ "type": "integer", "description": "Only this listener id, from list_listeners." });
    json!({ "tools": [
        tool(
            "list_listeners",
            "List listeners",
            "The proxy listeners: name, id, database engine, where apps connect, the database \
             behind each one, whether it runs and how many connections it has.",
            json!({}),
        ),
        tool(
            "list_issues",
            "List issues",
            "Problems the detection rules found, one group per rule and query shape, newest \
             first: how often each happened, when last, and the latest query id.",
            json!({ "rule": rule, "limit": limit(50, 500) }),
        ),
        tool(
            "query_stats",
            "Query stats",
            "Time spent per query shape, busiest first: calls, total, mean, 95th percentile \
             and max duration in milliseconds, rows and errors.",
            json!({
                "listener": listener,
                "sinceMinutes": { "type": "integer", "minimum": 1, "description": "Only queries from the last this many minutes." },
                "limit": limit(25, 200),
            }),
        ),
        tool(
            "search_queries",
            "Search queries",
            "Captured queries, newest first, with duration, rows, error and issues. Filter by \
             text in the SQL, listener, rule, query shape or a minimum duration. Page back with \
             beforeId.",
            json!({
                "text": { "type": "string", "description": "Text the SQL contains." },
                "listener": listener,
                "rule": rule,
                "issuesOnly": { "type": "boolean", "description": "Only queries with an issue." },
                "fingerprint": { "type": "string", "description": "Only this query shape, as query_stats and list_issues show it." },
                "minDurationMs": { "type": "number", "minimum": 0, "description": "Only queries that took at least this long." },
                "beforeId": { "type": "integer", "description": "Only queries older than this id." },
                "limit": limit(25, 100),
            }),
        ),
        tool(
            "get_query",
            "Get query",
            "One captured query in full: SQL, parameters, the first result rows if captured, \
             error, issues and request tags.",
            json!({ "id": { "type": "integer", "description": "The query id." } }),
        ),
        tool(
            "get_plan",
            "Get plan",
            "The saved execution plan of a query, from auto-EXPLAIN or a manual EXPLAIN: the \
             plan tree, findings such as full scans with an index suggestion, and the plan \
             history of the query's shape.",
            json!({ "queryId": { "type": "integer", "description": "The query id." } }),
        ),
    ]})
}

/// Runs a tool. `Err` is a protocol error, for an unknown tool. A tool that fails returns a
/// result with `isError`, so the model sees why.
pub fn call(core: &Core, params: &Map<String, Value>) -> Result<Value, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or("tools/call needs a tool name.")?;
    let args = match params.get("arguments") {
        Some(Value::Object(a)) => a.clone(),
        _ => Map::new(),
    };
    let run = match name {
        "list_listeners" => list_listeners,
        "list_issues" => list_issues,
        "query_stats" => query_stats,
        "search_queries" => search_queries,
        "get_query" => get_query,
        "get_plan" => get_plan,
        other => return Err(format!("Unknown tool: {other}")),
    };
    let out = ViewerMask::new(core).and_then(|mask| run(core, &mask, args));
    Ok(match out {
        Ok(value) => json!({
            "content": [{ "type": "text", "text": value.to_string() }],
            "structuredContent": value,
            "isError": false,
        }),
        Err(e) => json!({
            "content": [{ "type": "text", "text": e }],
            "isError": true,
        }),
    })
}

fn parse<T: DeserializeOwned>(args: Map<String, Value>) -> Result<T, String> {
    serde_json::from_value(Value::Object(args)).map_err(|e| format!("Bad arguments: {e}"))
}

fn names(core: &Core) -> HashMap<u64, String> {
    core.defs().into_iter().map(|d| (d.id, d.name)).collect()
}

fn list_listeners(core: &Core, _: &ViewerMask, _: Map<String, Value>) -> Result<Value, String> {
    let listeners: Vec<Value> = core
        .statuses()
        .into_iter()
        .map(|s| {
            json!({
                "id": s.def.id,
                "name": s.def.name,
                "engine": s.def.engine,
                "listen": format!("{}:{}", s.def.bind_host, s.def.bind_port),
                "upstream": format!("{}:{}", s.def.upstream_host, s.def.upstream_port),
                "state": s.state,
                "error": s.error,
                "connections": s.connections,
            })
        })
        .collect();
    Ok(json!({ "listeners": listeners }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IssuesArgs {
    rule: Option<Rule>,
    limit: Option<usize>,
}

fn list_issues(core: &Core, mask: &ViewerMask, args: Map<String, Value>) -> Result<Value, String> {
    let args: IssuesArgs = parse(args)?;
    let groups = core.store().issue_groups().map_err(|e| e.to_string())?;
    let issues: Vec<Value> = groups
        .into_iter()
        .filter(|g| args.rule.is_none_or(|r| r == g.rule))
        .take(args.limit.unwrap_or(50).clamp(1, 500))
        .map(|g| {
            json!({
                "rule": g.rule,
                "fingerprint": mask.text(&g.fingerprint),
                "count": g.count,
                "lastSeen": iso_time(g.last_seen_ms),
                "latestQueryId": g.latest_query,
                "detail": mask.text(&g.detail),
                "firstQueryId": g.first_query,
                "lastQueryId": g.last_query,
            })
        })
        .collect();
    Ok(json!({ "issues": issues }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StatsArgs {
    listener: Option<u64>,
    since_minutes: Option<u64>,
    limit: Option<usize>,
}

fn ms(us: u64) -> f64 {
    (us as f64 / 1000.0 * 1000.0).round() / 1000.0
}

fn query_stats(core: &Core, mask: &ViewerMask, args: Map<String, Value>) -> Result<Value, String> {
    let args: StatsArgs = parse(args)?;
    let filter = StatsFilter {
        listener: args.listener,
        from_ms: args
            .since_minutes
            .map(|m| querytap_core::now_ms().saturating_sub(m.saturating_mul(60_000))),
        to_ms: None,
    };
    let stats = core
        .store()
        .query_stats(&filter)
        .map_err(|e| e.to_string())?;
    let shapes: Vec<Value> = stats
        .into_iter()
        .take(args.limit.unwrap_or(25).clamp(1, 200))
        .map(|s| {
            json!({
                "fingerprint": mask.text(&s.fingerprint),
                "calls": s.calls,
                "totalMs": ms(s.total_us),
                "meanMs": ms(s.mean_us),
                "p95Ms": ms(s.p95_us),
                "maxMs": ms(s.max_us),
                "rows": s.rows,
                "errors": s.errors,
                "lastSeen": iso_time(s.last_seen_ms),
            })
        })
        .collect();
    Ok(json!({ "shapes": shapes }))
}

fn summary(r: &QueryRecord, names: &HashMap<u64, String>) -> Value {
    json!({
        "id": r.id,
        "listener": names.get(&r.listener).cloned().unwrap_or_else(|| r.listener.to_string()),
        "connection": r.connection,
        "startedAt": iso_time(r.started_at_ms),
        "durationMs": ms(r.duration_us),
        "sql": &*r.sql,
        "params": r.params,
        "rows": r.rows,
        "command": r.command,
        "error": r.error.as_ref().map(|e| json!({ "code": e.code, "message": e.message })),
        "issues": r.issues.iter().map(|i| json!({ "rule": i.rule, "detail": i.detail })).collect::<Vec<_>>(),
        "tags": r.tags.iter().map(|t| json!({ "key": t.key, "value": t.value })).collect::<Vec<_>>(),
        "fingerprint": r.fingerprint,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SearchArgs {
    text: Option<String>,
    listener: Option<u64>,
    rule: Option<Rule>,
    #[serde(default)]
    issues_only: bool,
    fingerprint: Option<String>,
    min_duration_ms: Option<f64>,
    before_id: Option<i64>,
    limit: Option<usize>,
}

fn search_queries(
    core: &Core,
    mask: &ViewerMask,
    args: Map<String, Value>,
) -> Result<Value, String> {
    let args: SearchArgs = parse(args)?;
    let filter = QueryFilter {
        text: args.text,
        listener: args.listener,
        issues_only: args.issues_only,
        rule: args.rule,
        fingerprint: args.fingerprint,
        min_duration_us: args.min_duration_ms.map(|m| (m.max(0.0) * 1000.0) as u64),
        before: args.before_id,
        limit: args.limit.unwrap_or(25).clamp(1, 100),
        ..QueryFilter::default()
    };
    // A text search matches the masked text, so masked values can't be found by guessing.
    let records = viewer_queries(core, mask, filter).map_err(|e| e.to_string())?;
    let names = names(core);
    let queries: Vec<Value> = records.iter().map(|r| summary(r, &names)).collect();
    Ok(json!({ "queries": queries }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdArgs {
    id: i64,
}

/// One stored query, masked.
fn record(core: &Core, mask: &ViewerMask, id: i64) -> Result<QueryRecord, String> {
    let filter = QueryFilter {
        before: Some(id.saturating_add(1)),
        limit: 1,
        ..QueryFilter::default()
    };
    core.store()
        .queries(&filter)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.id == id)
        .map(|r| mask.record(r))
        .ok_or_else(|| format!("No query has id {id}. It may have been pruned."))
}

fn get_query(core: &Core, mask: &ViewerMask, args: Map<String, Value>) -> Result<Value, String> {
    let IdArgs { id } = parse(args)?;
    let r = record(core, mask, id)?;
    let mut out = summary(&r, &names(core));
    if let Some(response) = &r.response {
        out["result"] = json!({
            "columns": response.columns,
            "rows": response.rows.iter().take(RESPONSE_ROWS).collect::<Vec<_>>(),
            "truncated": response.truncated || response.rows.len() > RESPONSE_ROWS,
        });
    }
    out["hasPlan"] = core
        .store()
        .plan(id)
        .map_err(|e| e.to_string())?
        .is_some()
        .into();
    Ok(out)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanArgs {
    query_id: i64,
}

fn get_plan(core: &Core, mask: &ViewerMask, args: Map<String, Value>) -> Result<Value, String> {
    let PlanArgs { query_id } = parse(args)?;
    // The query must exist, so a pruned query's plan id says so plainly.
    record(core, mask, query_id)?;
    let (plan, history) = {
        let store = core.store();
        (
            store.plan(query_id).map_err(|e| e.to_string())?,
            store.plan_history(query_id).map_err(|e| e.to_string())?,
        )
    };
    let Some(plan) = plan else {
        return Err(format!(
            "Query {query_id} has no saved plan. Turn on auto-EXPLAIN for its listener, or \
             run EXPLAIN on it in QueryTap."
        ));
    };
    let findings: Vec<Value> = serde_json::from_value::<Plan>(plan.clone())
        .map(|p| querytap_explain::findings(&p))
        .unwrap_or_default()
        .into_iter()
        .map(|f| {
            json!({
                "kind": match f.kind {
                    querytap_explain::Kind::FullScan => "full_scan",
                    querytap_explain::Kind::BadEstimate => "bad_estimate",
                },
                "detail": mask.text(&f.detail),
                "indexSuggestion": f.suggestion,
            })
        })
        .collect();
    let history: Vec<Value> = history
        .into_iter()
        .map(|h| {
            json!({
                "at": iso_time(h.at_ms),
                "cost": h.cost,
                "worse": h.worse,
                "reason": h.reason.map(|r| mask.text(&r)),
            })
        })
        .collect();
    Ok(json!({
        "queryId": query_id,
        "plan": mask.json(plan),
        "findings": findings,
        "history": history,
    }))
}
