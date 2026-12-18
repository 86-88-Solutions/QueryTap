//! The read-only tools. Each one reads the store and masks what it returns the way a viewer
//! sees it.

use std::collections::HashMap;

use querytap_core::Core;
use querytap_core::mask::{ViewerMask, viewer_queries};
use querytap_explain::Plan;
use querytap_store::{
    QueryFilter, QueryRecord, QueryStats, Rule, StatsFilter, TrendFilter, iso_time,
};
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
        tool(
            "query_trends",
            "Query trends",
            "How the busiest query shapes changed over time: calls, total and 95th percentile \
             milliseconds per time bucket, oldest first. Use it to see when a shape got slower \
             or busier.",
            json!({
                "listener": listener,
                "sinceMinutes": { "type": "integer", "minimum": 1, "default": 1440, "description": "The last this many minutes." },
                "fingerprint": { "type": "string", "description": "Only this query shape. Default: the busiest shapes." },
                "points": { "type": "integer", "minimum": 2, "maximum": 96, "default": 24, "description": "About how many time buckets." },
                "limit": limit(5, 20),
            }),
        ),
        tool(
            "compare_ranges",
            "Compare time ranges",
            "Each query shape in two time ranges, biggest regression first: calls, mean and 95th \
             percentile in both, and the extra time the change cost. Shapes only in one range \
             are new or gone. Give both ranges as ISO 8601 times, or `minutes` to compare the \
             last that many minutes with the same span before it.",
            json!({
                "listener": listener,
                "minutes": { "type": "integer", "minimum": 1, "default": 60, "description": "Compare the last this many minutes with the same span before." },
                "beforeFrom": { "type": "string", "description": "Start of the first range, such as 2026-12-18T09:00:00Z." },
                "beforeTo": { "type": "string", "description": "End of the first range." },
                "afterFrom": { "type": "string", "description": "Start of the second range." },
                "afterTo": { "type": "string", "description": "End of the second range." },
                "slowerOnly": { "type": "boolean", "default": false, "description": "Only shapes whose mean time went up." },
                "limit": limit(25, 200),
            }),
        ),
        tool(
            "index_suggestions",
            "Index suggestions",
            "Indexes that would help the full scans in kept plans on a listener, by table, with \
             the query shapes each one helps and their total time. Says when an existing index \
             already covers a suggestion, and the planner's cost with the index when the \
             database has HypoPG. QueryTap never creates an index.",
            json!({ "listener": { "type": "integer", "description": "The listener id, from list_listeners." } }),
        ),
        tool(
            "replay_results",
            "Replay results",
            "The latest replay of captured statements against a database: progress, statements \
             sent and skipped and why, and each query shape's mean time when captured and when \
             replayed, with errors and row count changes.",
            json!({}),
        ),
    ]})
}

/// Runs a tool. `Err` is a protocol error, for an unknown tool. A tool that fails returns a
/// result with `isError`, so the model sees why.
pub async fn call(core: &Core, params: &Map<String, Value>) -> Result<Value, String> {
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
        "query_trends" => query_trends,
        "compare_ranges" => compare_ranges,
        "replay_results" => replay_results,
        "index_suggestions" => {
            return Ok(reply(index_suggestions(core, args).await));
        }
        other => return Err(format!("Unknown tool: {other}")),
    };
    Ok(reply(
        ViewerMask::new(core).and_then(|mask| run(core, &mask, args)),
    ))
}

fn reply(out: Result<Value, String>) -> Value {
    match out {
        Ok(value) => json!({
            "content": [{ "type": "text", "text": value.to_string() }],
            "structuredContent": value,
            "isError": false,
        }),
        Err(e) => json!({
            "content": [{ "type": "text", "text": e }],
            "isError": true,
        }),
    }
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
                "kind": f.kind.as_str(),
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

/// Milliseconds since the Unix epoch for an ISO 8601 time: a date, or a date and time with
/// `Z`, an offset such as `+02:00`, or neither (read as UTC).
fn parse_time(text: &str) -> Option<u64> {
    let text = text.trim();
    let (date, rest) = text.split_once(['T', ' ']).unwrap_or((text, "00:00:00Z"));
    let mut d = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (year, month, day) = (d.next()??, d.next()??, d.next()??);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (clock, offset_s) = if let Some(c) = rest.strip_suffix(['Z', 'z']) {
        (c, 0)
    } else if let Some(i) = rest.rfind(['+', '-']) {
        let (c, o) = rest.split_at(i);
        let sign = if o.starts_with('-') { -1 } else { 1 };
        let o = &o[1..];
        let (h, m) = o
            .split_once(':')
            .unwrap_or((o.get(..2)?, o.get(2..).unwrap_or("0")));
        let m = if m.is_empty() { "0" } else { m };
        (
            c,
            sign * (h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60),
        )
    } else {
        (rest, 0)
    };
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, "0"));
    let mut c = clock.splitn(3, ':').map(|p| p.parse::<i64>().ok());
    let h = c.next()??;
    let m = c.next().unwrap_or(Some(0))?;
    let s = c.next().unwrap_or(Some(0))?;
    if h > 23 || m > 59 || s > 60 {
        return None;
    }
    let digits: String = fraction.chars().take(3).collect();
    let ms = format!("{digits:0<3}").parse::<i64>().ok()?;
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    u64::try_from((days * 86_400 + h * 3600 + m * 60 + s - offset_s) * 1000 + ms).ok()
}

fn time_arg(name: &str, value: Option<String>) -> Result<Option<u64>, String> {
    value
        .map(|v| {
            parse_time(&v).ok_or_else(|| {
                format!("{name} is not an ISO 8601 time, such as 2026-12-18T09:00:00Z: {v}")
            })
        })
        .transpose()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TrendsArgs {
    listener: Option<u64>,
    since_minutes: Option<u64>,
    fingerprint: Option<String>,
    points: Option<usize>,
    limit: Option<usize>,
}

fn query_trends(core: &Core, mask: &ViewerMask, args: Map<String, Value>) -> Result<Value, String> {
    let args: TrendsArgs = parse(args)?;
    let now = querytap_core::now_ms();
    let from = now.saturating_sub(
        args.since_minutes
            .unwrap_or(1440)
            .max(1)
            .saturating_mul(60_000),
    );
    let store = core.store();
    // The busiest shapes over the range, unless the caller named one.
    let fingerprints = match args.fingerprint {
        Some(f) => vec![f],
        None => store
            .query_stats(&StatsFilter {
                listener: args.listener,
                from_ms: Some(from),
                to_ms: Some(now),
            })
            .map_err(|e| e.to_string())?
            .into_iter()
            .take(args.limit.unwrap_or(5).clamp(1, 20))
            .map(|s| s.fingerprint)
            .collect(),
    };
    if fingerprints.is_empty() {
        return Ok(json!({ "shapes": [] }));
    }
    let trends = store
        .query_trends(&TrendFilter {
            listener: args.listener,
            from_ms: Some(from),
            to_ms: Some(now),
            fingerprints,
            points: args.points.unwrap_or(24).clamp(2, 96),
        })
        .map_err(|e| e.to_string())?;
    let shapes: Vec<Value> = trends
        .shapes
        .into_iter()
        .map(|t| {
            let points: Vec<Value> = t
                .points
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    json!({
                        "from": iso_time(trends.from_ms + i as u64 * trends.bucket_ms),
                        "calls": p.calls,
                        "totalMs": ms(p.total_us),
                        "p95Ms": ms(p.p95_us),
                    })
                })
                .collect();
            json!({ "fingerprint": mask.text(&t.fingerprint), "points": points })
        })
        .collect();
    Ok(json!({
        "bucketMinutes": trends.bucket_ms / 60_000,
        "shapes": shapes,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CompareArgs {
    listener: Option<u64>,
    minutes: Option<u64>,
    before_from: Option<String>,
    before_to: Option<String>,
    after_from: Option<String>,
    after_to: Option<String>,
    #[serde(default)]
    slower_only: bool,
    limit: Option<usize>,
}

fn stats_json(s: &Option<QueryStats>) -> Value {
    match s {
        Some(s) => json!({
            "calls": s.calls,
            "meanMs": ms(s.mean_us),
            "p95Ms": ms(s.p95_us),
            "totalMs": ms(s.total_us),
            "errors": s.errors,
        }),
        None => Value::Null,
    }
}

fn compare_ranges(
    core: &Core,
    mask: &ViewerMask,
    args: Map<String, Value>,
) -> Result<Value, String> {
    let args: CompareArgs = parse(args)?;
    let now = querytap_core::now_ms();
    let span = args.minutes.unwrap_or(60).max(1).saturating_mul(60_000);
    let given = [
        time_arg("beforeFrom", args.before_from)?,
        time_arg("beforeTo", args.before_to)?,
        time_arg("afterFrom", args.after_from)?,
        time_arg("afterTo", args.after_to)?,
    ];
    let [before_from, before_to, after_from, after_to] = match given {
        [Some(a), Some(b), Some(c), Some(d)] => [a, b, c, d],
        [None, None, None, None] => [
            now.saturating_sub(2 * span),
            now.saturating_sub(span),
            now.saturating_sub(span),
            now,
        ],
        _ => return Err("Give all four of beforeFrom, beforeTo, afterFrom and afterTo, or none of them and minutes.".into()),
    };
    if before_from >= before_to || after_from >= after_to {
        return Err("Each range must start before it ends.".into());
    }
    let range = |from, to| StatsFilter {
        listener: args.listener,
        from_ms: Some(from),
        to_ms: Some(to),
    };
    let changes = core
        .store()
        .compare_stats(&range(before_from, before_to), &range(after_from, after_to))
        .map_err(|e| e.to_string())?;
    let shapes: Vec<Value> = changes
        .into_iter()
        .filter(|c| {
            !args.slower_only
                || matches!((&c.before, &c.after), (Some(b), Some(a)) if a.mean_us > b.mean_us)
        })
        .take(args.limit.unwrap_or(25).clamp(1, 200))
        .map(|c| {
            let change_percent = match (&c.before, &c.after) {
                (Some(b), Some(a)) if b.mean_us > 0 => Some(
                    ((a.mean_us as f64 - b.mean_us as f64) / b.mean_us as f64 * 1000.0).round()
                        / 10.0,
                ),
                _ => None,
            };
            json!({
                "fingerprint": mask.text(&c.fingerprint),
                "before": stats_json(&c.before),
                "after": stats_json(&c.after),
                "meanChangePercent": change_percent,
                "extraMs": c.extra_us as f64 / 1000.0,
                "status": match (&c.before, &c.after) {
                    (None, _) => "new",
                    (_, None) => "gone",
                    _ => "in both",
                },
            })
        })
        .collect();
    Ok(json!({
        "before": { "from": iso_time(before_from), "to": iso_time(before_to) },
        "after": { "from": iso_time(after_from), "to": iso_time(after_to) },
        "shapes": shapes,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListenerArgs {
    listener: u64,
}

async fn index_suggestions(core: &Core, args: Map<String, Value>) -> Result<Value, String> {
    let ListenerArgs { listener } = parse(args)?;
    let report = core.index_suggestions(listener).await?;
    let mask = ViewerMask::new(core)?;
    let advice = |a: querytap_core::indexes::IndexAdvice| {
        let what_if = a.what_if.map(|w| {
            json!({
                "costBefore": w.before,
                "costAfter": w.after,
                "shapes": w.shapes.iter().map(|s| json!({
                    "fingerprint": mask.text(&s.fingerprint),
                    "costBefore": s.before,
                    "costAfter": s.after,
                    "usesIndex": s.uses_index,
                    "error": s.error.as_ref().map(|_| "The planner returned an error."),
                })).collect::<Vec<_>>(),
            })
        });
        json!({
            "table": match &a.schema { Some(s) => format!("{s}.{}", a.table), None => a.table.clone() },
            "columns": a.columns,
            "sql": a.sql,
            "totalMs": ms(a.total_us),
            "shapes": a.shapes.iter().map(|s| json!({
                "fingerprint": mask.text(&s.fingerprint),
                "calls": s.calls,
                "totalMs": ms(s.total_us),
            })).collect::<Vec<_>>(),
            "overlappingIndex": a.overlapping.map(|i| i.name),
            "coveredBy": a.covered_by.map(|i| i.name),
            "whatIf": what_if,
        })
    };
    let what_if = match report.what_if {
        querytap_core::indexes::WhatIfState::NotChecked => "not checked: auto-EXPLAIN has no login",
        querytap_core::indexes::WhatIfState::NotPostgres => "not available for MySQL or MariaDB",
        querytap_core::indexes::WhatIfState::Unavailable => {
            "HypoPG is not installed in the database: CREATE EXTENSION hypopg"
        }
        querytap_core::indexes::WhatIfState::Checked => "checked with HypoPG",
    };
    Ok(json!({
        "existingIndexesChecked": report.checked,
        "checkError": report.check_error,
        "whatIf": what_if,
        "suggestions": report.suggestions.into_iter().map(advice).collect::<Vec<_>>(),
        "alreadyCovered": report.covered.into_iter().map(advice).collect::<Vec<_>>(),
    }))
}

fn replay_results(core: &Core, mask: &ViewerMask, _: Map<String, Value>) -> Result<Value, String> {
    let status = core.replay_status();
    if status.total == 0 && status.report.is_none() && status.error.is_none() {
        return Ok(json!({ "replay": null, "note": "No replay has run since QueryTap started." }));
    }
    let report = status.report.map(|r| {
        let mean = |us: u64, calls: u64| us.checked_div(calls).map_or(0.0, ms);
        json!({
            "statements": r.statements,
            "replayed": r.replayed,
            "skipped": r.skipped,
            "cancelled": r.cancelled,
            "elapsedMs": r.elapsed_ms,
            "shapes": r.shapes.iter().map(|s| json!({
                "fingerprint": mask.text(&s.fingerprint),
                "calls": s.calls,
                "capturedMeanMs": mean(s.before_us, s.calls),
                "replayedMeanMs": mean(s.after_us, s.calls),
                "errorsCaptured": s.errors_before,
                "errorsReplayed": s.errors_after,
                "rowCountChanges": s.row_differences,
                "firstError": s.first_error.as_ref().map(|e| mask.text(e)),
            })).collect::<Vec<_>>(),
            "skips": r.skips.iter().map(|k| json!({
                "fingerprint": mask.text(&k.fingerprint),
                "reason": k.reason,
                "count": k.count,
            })).collect::<Vec<_>>(),
        })
    });
    Ok(json!({
        "running": status.running,
        "done": status.done,
        "total": status.total,
        "target": status.target,
        "startedAt": iso_time(status.started_at_ms),
        "startedBy": status.started_by,
        "error": status.error.map(|e| mask.text(&e)),
        "report": report,
    }))
}

#[cfg(test)]
mod tests {
    use super::parse_time;

    #[test]
    fn iso_times() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2026-12-18T10:00:00Z"), Some(1_797_588_000_000));
        assert_eq!(
            parse_time("2026-12-18T10:00:00.250Z"),
            Some(1_797_588_000_250)
        );
        assert_eq!(
            parse_time("2026-12-18T12:00:00+02:00"),
            Some(1_797_588_000_000)
        );
        assert_eq!(
            parse_time("2026-12-18T05:00-05:00"),
            Some(1_797_588_000_000)
        );
        assert_eq!(parse_time("2026-12-18 10:00:00"), Some(1_797_588_000_000));
        assert_eq!(parse_time("2026-12-18"), Some(1_797_552_000_000));
        assert_eq!(parse_time("yesterday"), None);
        assert_eq!(parse_time("2026-13-01T00:00:00Z"), None);
    }
}
