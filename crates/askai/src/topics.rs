//! Ask AI on the analysis views: an index suggestion, a stretch of the timeline or a lock wait,
//! and a replay's results. Each topic gathers its facts from the store, already masked, then
//! builds a prompt from them. The builders are pure, so tests pin each prompt down exactly.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use querytap_core::Core;
use querytap_core::indexes::IndexAdvice;
use querytap_explain::replay::{Report, ShapeResult};
use querytap_proxy::Engine;
use querytap_store::{QueryFilter, QueryRecord, TimelineFilter, iso_time};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Prompt, clip, database, plan_text};

/// About this many tokens of facts at most, so a busy window can't blow the model's limit.
pub const CONTEXT_TOKENS: usize = 4_000;
/// Characters per token, roughly, for SQL and English.
const CHARS_PER_TOKEN: usize = 4;
const BUDGET: usize = CONTEXT_TOKENS * CHARS_PER_TOKEN;
/// Queries read from a timeline window, newest first.
const WINDOW_QUERIES: usize = 2_000;
const TOP_SHAPES: usize = 10;
const SLOWEST: usize = 5;
const REGRESSIONS: usize = 5;
/// A replay shape counts as slower past this ratio.
const SLOWER: f64 = 1.2;
const ERROR_CHARS: usize = 200;

/// What the person asks about. A query is the default, as before topics existed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Topic {
    #[default]
    Query,
    /// One index suggestion, by its table and columns.
    Index {
        listener: u64,
        schema: Option<String>,
        table: String,
        columns: Vec<String>,
    },
    /// A window of the timeline. `lock_wait` names the waiting query to ask about.
    Timeline {
        listener: Option<u64>,
        from_ms: u64,
        until_ms: u64,
        lock_wait: Option<i64>,
    },
    /// The results of the latest replay.
    Replay,
}

impl Topic {
    /// A short name for the audit log.
    pub fn label(&self) -> &'static str {
        match self {
            Topic::Query => "query",
            Topic::Index { .. } => "index suggestion",
            Topic::Timeline {
                lock_wait: Some(_), ..
            } => "lock wait",
            Topic::Timeline { .. } => "timeline window",
            Topic::Replay => "replay results",
        }
    }
}

const INDEX_SYSTEM: &str = "You are a database performance expert reviewing an index that \
QueryTap suggests from the plans of captured queries. Answer in Markdown under three short \
headings: why the index helps these queries, what it costs to keep (write overhead, disk, how \
building it locks the table), and a migration script. The script creates the index without \
blocking writes where the database allows it and includes the statement that drops it again. \
Put every SQL statement in a fenced ```sql block. Query shapes have their values replaced by \
placeholders; do not guess them. Write SQL for the database the message names. Be concrete and \
brief.";

const TIMELINE_SYSTEM: &str = "You are a database performance expert looking at a stretch of \
traffic between an application and its SQL database, as QueryTap captured it. Answer in Markdown \
under short headings: what happened in this window, the most likely cause of the slow queries, \
errors or lock waits, and what to change. Put every SQL statement in a fenced ```sql block. \
Values may be masked as placeholders; do not guess them. Write SQL for the database the message \
names. Be concrete and brief.";

const REPLAY_SYSTEM: &str = "You are a database performance expert comparing a replay of \
captured queries against how they ran when captured, for example before and after a migration. \
Answer in Markdown under short headings: which queries got slower or started failing, the most \
likely reason for each, using the plans where given, and what to change. Put every SQL statement \
in a fenced ```sql block. Query shapes have their values replaced by placeholders; do not guess \
them. Write SQL for the database the message names. Be concrete and brief.";

/// Everything an index prompt needs.
#[derive(Debug, Clone)]
pub struct IndexFacts {
    pub engine: Engine,
    pub advice: IndexAdvice,
}

pub fn index_prompt(facts: &IndexFacts) -> Prompt {
    let a = &facts.advice;
    let mut user = format!("Database: {}\n\n", database(facts.engine, None));
    let table = match &a.schema {
        Some(schema) => format!("{schema}.{}", a.table),
        None => a.table.clone(),
    };
    let _ = writeln!(user, "Table: {table}");
    let _ = writeln!(user, "Columns: {}", a.columns.join(", "));
    let _ = writeln!(user, "\nSuggested index:\n```sql\n{}\n```", a.sql.trim());
    if let Some(existing) = &a.overlapping {
        let _ = writeln!(
            user,
            "\nAn existing index starts with the same column: {} ({}).",
            existing.name,
            existing.columns.join(", ")
        );
    }
    if let Some(existing) = &a.covered_by {
        let _ = writeln!(
            user,
            "\nThe existing index {} ({}) already covers it.",
            existing.name,
            existing.columns.join(", ")
        );
    }
    let _ = writeln!(
        user,
        "\nQuery shapes it would help, {:.1} ms in total:",
        ms(a.total_us)
    );
    for shape in a.shapes.iter().take(TOP_SHAPES) {
        let _ = writeln!(
            user,
            "- {} calls, {:.1} ms in total:\n```sql\n{}\n```",
            shape.calls,
            ms(shape.total_us),
            clip(shape.fingerprint.trim())
        );
    }
    if a.shapes.len() > TOP_SHAPES {
        let _ = writeln!(user, "- and {} more shapes", a.shapes.len() - TOP_SHAPES);
    }
    if let Some(what_if) = &a.what_if {
        let _ = writeln!(
            user,
            "\nThe planner's cost with the index as a hypothetical index: {:.1} before, {:.1} after.",
            what_if.before, what_if.after
        );
    }
    user.push_str(
        "\nExplain why this index helps, what it costs to keep, and give a migration script.",
    );
    Prompt {
        system: INDEX_SYSTEM.to_owned(),
        user,
    }
}

/// One query shape in a timeline window.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeLine {
    pub fingerprint: String,
    pub calls: u64,
    pub total_us: u64,
    pub max_us: u64,
    pub errors: u64,
}

/// One captured query, already masked.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryLine {
    pub at_ms: u64,
    pub connection: u64,
    pub duration_us: u64,
    pub sql: String,
    pub error: Option<String>,
}

/// A query that waited on another captured connection's lock.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitLine {
    pub waiting: QueryLine,
    pub wait_ms: u64,
    pub blocking_connection: u64,
    /// The blocking connection's statements before the wait ended, newest last.
    pub blocking: Vec<QueryLine>,
}

/// Everything a timeline prompt needs.
#[derive(Debug, Clone)]
pub struct TimelineFacts {
    pub engine: Engine,
    pub listener: Option<String>,
    pub from_ms: u64,
    pub until_ms: u64,
    pub queries: u64,
    pub errors: u64,
    /// More queries ran than the window read.
    pub truncated: bool,
    pub shapes: Vec<ShapeLine>,
    pub slowest: Vec<QueryLine>,
    pub waits: Vec<WaitLine>,
    /// The lock wait the person picked.
    pub focus: Option<WaitLine>,
}

fn ms(us: u64) -> f64 {
    us as f64 / 1000.0
}

fn query_line(q: &QueryLine) -> String {
    let mut line = format!(
        "{} connection {}, {:.1} ms:\n```sql\n{}\n```\n",
        iso_time(q.at_ms),
        q.connection,
        ms(q.duration_us),
        clip(q.sql.trim())
    );
    if let Some(error) = &q.error {
        let _ = writeln!(line, "Error: {error}");
    }
    line
}

fn wait_text(w: &WaitLine) -> String {
    let mut text = format!(
        "Waited {} ms for connection {}:\n{}",
        w.wait_ms,
        w.blocking_connection,
        query_line(&w.waiting)
    );
    if w.blocking.is_empty() {
        text.push_str("Connection's statements before the wait ended: none captured.\n");
    } else {
        let _ = writeln!(
            text,
            "Connection {}'s statements before the wait ended:",
            w.blocking_connection
        );
        for q in &w.blocking {
            text.push_str(&query_line(q));
        }
    }
    text
}

/// Adds sections in order until the budget runs out, then says how many were left out.
struct Budget {
    text: String,
    left: usize,
}

impl Budget {
    fn add(&mut self, section: &str) -> bool {
        if section.len() > self.left {
            return false;
        }
        self.left -= section.len();
        self.text.push_str(section);
        true
    }

    fn add_all(&mut self, items: impl IntoIterator<Item = String>, what: &str) {
        let items: Vec<String> = items.into_iter().collect();
        let total = items.len();
        for (i, item) in items.into_iter().enumerate() {
            if !self.add(&item) {
                let _ = writeln!(
                    self.text,
                    "({} more {what} left out to stay within {CONTEXT_TOKENS} tokens)",
                    total - i
                );
                return;
            }
        }
    }
}

pub fn timeline_prompt(facts: &TimelineFacts) -> Prompt {
    let mut user = format!("Database: {}\n", database(facts.engine, None));
    if let Some(name) = &facts.listener {
        let _ = writeln!(user, "Listener: {name}");
    }
    let _ = writeln!(
        user,
        "Window: {} to {}",
        iso_time(facts.from_ms),
        iso_time(facts.until_ms)
    );
    let more = if facts.truncated {
        " (the newest read)"
    } else {
        ""
    };
    let _ = writeln!(
        user,
        "Queries: {}{more}, errors: {}, lock waits: {}\n",
        facts.queries,
        facts.errors,
        facts.waits.len()
    );
    let mut budget = Budget {
        text: String::new(),
        left: BUDGET,
    };
    if let Some(focus) = &facts.focus {
        budget.add(&format!(
            "The lock wait to explain:\n{}\n",
            wait_text(focus)
        ));
    }
    if !facts.shapes.is_empty() {
        budget.add("Query shapes by total time:\n");
        budget.add_all(
            facts.shapes.iter().map(|s| {
                format!(
                    "- {} calls, {:.1} ms in total, slowest {:.1} ms, {} errors:\n```sql\n{}\n```\n",
                    s.calls,
                    ms(s.total_us),
                    ms(s.max_us),
                    s.errors,
                    clip(s.fingerprint.trim())
                )
            }),
            "shapes",
        );
    }
    if !facts.slowest.is_empty() {
        budget.add("\nSlowest queries:\n");
        budget.add_all(facts.slowest.iter().map(query_line), "queries");
    }
    let others: Vec<&WaitLine> = facts
        .waits
        .iter()
        .filter(|w| Some(*w) != facts.focus.as_ref())
        .collect();
    if !others.is_empty() {
        budget.add("\nLock waits:\n");
        budget.add_all(others.into_iter().map(wait_text), "lock waits");
    }
    user.push_str(&budget.text);
    user.push_str(match facts.focus {
        Some(_) => "\nExplain why this query waited and how to avoid the wait.",
        None => "\nExplain what went wrong in this window and what to change.",
    });
    Prompt {
        system: TIMELINE_SYSTEM.to_owned(),
        user,
    }
}

/// Everything a replay prompt needs.
#[derive(Debug, Clone)]
pub struct ReplayFacts {
    pub engine: Engine,
    pub target: String,
    pub report: Report,
    /// Plans by fingerprint: as captured, and from the target.
    pub plans: HashMap<String, (Option<Value>, Option<Value>)>,
}

/// Shapes that got slower or started failing, worst first.
pub fn regressions(report: &Report) -> Vec<&ShapeResult> {
    let mut found: Vec<&ShapeResult> = report
        .shapes
        .iter()
        .filter(|s| {
            s.errors_after > s.errors_before || (s.after_us as f64) > (s.before_us as f64) * SLOWER
        })
        .collect();
    found.sort_by_key(|s| {
        (
            std::cmp::Reverse(s.errors_after.saturating_sub(s.errors_before)),
            std::cmp::Reverse(s.after_us.saturating_sub(s.before_us)),
        )
    });
    found
}

fn plan_block(label: &str, plan: Option<&Value>) -> String {
    match plan {
        Some(plan) => {
            let mut text = String::new();
            plan_text(plan.get("root").unwrap_or(plan), 0, &mut text);
            format!("{label}:\n```\n{}```\n", clip(&text))
        }
        None => format!("{label}: none stored.\n"),
    }
}

pub fn replay_prompt(facts: &ReplayFacts) -> Prompt {
    let r = &facts.report;
    let mut user = format!("Database: {}\n", database(facts.engine, None));
    let _ = writeln!(user, "Replayed against: {}", facts.target);
    let _ = writeln!(
        user,
        "Statements: {} replayed, {} skipped{}\n",
        r.replayed,
        r.skipped,
        if r.cancelled { ", stopped early" } else { "" }
    );
    let found = regressions(r);
    let mut budget = Budget {
        text: String::new(),
        left: BUDGET,
    };
    if found.is_empty() {
        budget.add("No query shape got slower by more than 20% or started failing.\n");
    } else {
        budget.add("Shapes that got slower or started failing, worst first:\n");
        let sections = found.iter().enumerate().map(|(i, s)| {
            let mut section = format!(
                "\n{}. {} calls, {:.1} ms captured, {:.1} ms replayed, errors {} then {}:\n```sql\n{}\n```\n",
                i + 1,
                s.calls,
                ms(s.before_us),
                ms(s.after_us),
                s.errors_before,
                s.errors_after,
                clip(s.fingerprint.trim())
            );
            if let Some(error) = &s.first_error {
                let first: String = error.lines().next().unwrap_or("").chars().take(ERROR_CHARS).collect();
                let _ = writeln!(section, "First error: {first}");
            }
            if i < REGRESSIONS {
                let (before, after) = facts.plans.get(&s.fingerprint).cloned().unwrap_or_default();
                section.push_str(&plan_block("Plan as captured", before.as_ref()));
                section.push_str(&plan_block("Plan on the target", after.as_ref()));
            }
            section
        });
        budget.add_all(sections, "shapes");
    }
    user.push_str(&budget.text);
    user.push_str("\nExplain why these queries got slower or failed, and what to change.");
    Prompt {
        system: REPLAY_SYSTEM.to_owned(),
        user,
    }
}

/// Gathers the facts for a topic from the store and builds its prompt. `view` and `view_plan`
/// let a server mask values again for a viewer; the app passes them through.
pub async fn topic_prompt(
    core: &Core,
    request: super::Request,
    view: impl Fn(QueryRecord) -> QueryRecord,
    view_plan: impl Fn(Value) -> Value,
) -> Result<Prompt, String> {
    let defs = core.defs();
    let engine_of = |id: u64| {
        defs.iter()
            .find(|d| d.id == id)
            .map(|d| d.engine)
            .unwrap_or_default()
    };
    match request.topic.clone() {
        Topic::Query => {
            let context = super::context(&core.store(), engine_of, request, view, view_plan)?;
            Ok(super::build_prompt(&context))
        }
        Topic::Index {
            listener,
            schema,
            table,
            columns,
        } => {
            let report = core.index_suggestions(listener).await?;
            let advice = report
                .suggestions
                .into_iter()
                .chain(report.covered)
                .find(|a| a.table == table && a.schema == schema && a.columns == columns)
                .ok_or("QueryTap no longer suggests this index.")?;
            Ok(index_prompt(&IndexFacts {
                engine: engine_of(listener),
                advice,
            }))
        }
        Topic::Timeline {
            listener,
            from_ms,
            until_ms,
            lock_wait,
        } => {
            if until_ms <= from_ms {
                return Err("Pick a window that ends after it starts.".into());
            }
            let facts = timeline_facts(core, listener, from_ms, until_ms, lock_wait, &view)?;
            let engine = listener
                .map(engine_of)
                .unwrap_or_else(|| defs.first().map(|d| d.engine).unwrap_or_default());
            Ok(timeline_prompt(&TimelineFacts {
                engine,
                listener: listener
                    .and_then(|id| defs.iter().find(|d| d.id == id))
                    .map(|d| d.name.clone()),
                ..facts
            }))
        }
        Topic::Replay => {
            let status = core.replay_status();
            let report = status
                .report
                .ok_or("There are no replay results to ask about.")?;
            let (before, after) = {
                let store = core.store();
                let read = |id| -> Result<HashMap<String, Value>, String> {
                    Ok(store
                        .latest_plans(id)
                        .map_err(|e| e.to_string())?
                        .into_iter()
                        .collect())
                };
                (read(status.listener)?, read(status.target_listener)?)
            };
            let plans = regressions(&report)
                .into_iter()
                .take(REGRESSIONS)
                .map(|s| {
                    let plan = |plans: &HashMap<String, Value>| {
                        plans.get(&s.fingerprint).cloned().map(&view_plan)
                    };
                    (s.fingerprint.clone(), (plan(&before), plan(&after)))
                })
                .collect();
            Ok(replay_prompt(&ReplayFacts {
                engine: engine_of(status.listener),
                target: status.target,
                report,
                plans,
            }))
        }
    }
}

fn line(q: &QueryRecord) -> QueryLine {
    QueryLine {
        at_ms: q.started_at_ms,
        connection: q.connection,
        duration_us: q.duration_us,
        sql: q.sql.to_string(),
        error: q.error.as_ref().map(|e| {
            e.message
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(ERROR_CHARS)
                .collect()
        }),
    }
}

fn timeline_facts(
    core: &Core,
    listener: Option<u64>,
    from_ms: u64,
    until_ms: u64,
    lock_wait: Option<i64>,
    view: &impl Fn(QueryRecord) -> QueryRecord,
) -> Result<TimelineFacts, String> {
    let err = |e: querytap_store::Error| e.to_string();
    let (records, waits) = {
        let store = core.store();
        let records = store
            .queries(&QueryFilter {
                listener,
                since_ms: Some(from_ms),
                until_ms: Some(until_ms),
                limit: WINDOW_QUERIES + 1,
                ..QueryFilter::default()
            })
            .map_err(err)?;
        let timeline = store
            .timeline(&TimelineFilter {
                listener,
                from_ms,
                to_ms: until_ms,
                ..TimelineFilter::default()
            })
            .map_err(err)?;
        (records, timeline.waits)
    };
    let truncated = records.len() > WINDOW_QUERIES;
    let records: Vec<QueryRecord> = records.into_iter().take(WINDOW_QUERIES).map(view).collect();
    let mut shapes: BTreeMap<&str, ShapeLine> = BTreeMap::new();
    for q in &records {
        let shape = shapes.entry(&q.fingerprint).or_insert_with(|| ShapeLine {
            fingerprint: q.fingerprint.clone(),
            calls: 0,
            total_us: 0,
            max_us: 0,
            errors: 0,
        });
        shape.calls += 1;
        shape.total_us += q.duration_us;
        shape.max_us = shape.max_us.max(q.duration_us);
        shape.errors += u64::from(q.error.is_some());
    }
    let mut shapes: Vec<ShapeLine> = shapes.into_values().collect();
    shapes.sort_by_key(|s| std::cmp::Reverse(s.total_us));
    shapes.truncate(TOP_SHAPES);
    let mut slowest: Vec<&QueryRecord> = records.iter().collect();
    slowest.sort_by_key(|q| std::cmp::Reverse(q.duration_us));
    let slowest = slowest.into_iter().take(SLOWEST).map(line).collect();

    let by_id: HashMap<i64, &QueryRecord> = records.iter().map(|q| (q.id, q)).collect();
    let wait_lines: Vec<(i64, WaitLine)> = waits
        .iter()
        .filter_map(|w| {
            let waiting = by_id.get(&w.query)?;
            let mut blocking: Vec<&QueryRecord> = records
                .iter()
                .filter(|q| q.connection == w.blocking_connection && q.started_at_ms <= w.end_ms)
                .collect();
            // Newest first in the store; keep the last few, oldest first.
            blocking.truncate(3);
            blocking.reverse();
            Some((
                w.query,
                WaitLine {
                    waiting: line(waiting),
                    wait_ms: w.end_ms.saturating_sub(w.start_ms),
                    blocking_connection: w.blocking_connection,
                    blocking: blocking.into_iter().map(line).collect(),
                },
            ))
        })
        .collect();
    let focus = match lock_wait {
        Some(id) => Some(
            wait_lines
                .iter()
                .find(|(q, _)| *q == id)
                .map(|(_, w)| w.clone())
                .ok_or("That lock wait is not in this window any more.")?,
        ),
        None => None,
    };
    Ok(TimelineFacts {
        engine: Engine::default(),
        listener: None,
        from_ms,
        until_ms,
        queries: records.len() as u64,
        errors: records.iter().filter(|q| q.error.is_some()).count() as u64,
        truncated,
        shapes,
        slowest,
        waits: wait_lines.into_iter().map(|(_, w)| w).collect(),
        focus,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use querytap_core::indexes::{AdviceShape, AdviceWhatIf};
    use querytap_explain::indexes::ExistingIndex;
    use serde_json::json;

    use super::*;

    /// Compares a prompt with its snapshot in tests/snapshots. Run with
    /// QUERYTAP_UPDATE_SNAPSHOTS=1 to write the snapshots after a deliberate change.
    pub(crate) fn snapshot(name: &str, prompt: &Prompt) {
        let text = format!("--- system\n{}\n--- user\n{}\n", prompt.system, prompt.user);
        let path = format!("{}/tests/snapshots/{name}.txt", env!("CARGO_MANIFEST_DIR"));
        if std::env::var_os("QUERYTAP_UPDATE_SNAPSHOTS").is_some() {
            std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
            std::fs::write(&path, &text).unwrap();
        }
        let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!("no snapshot at {path}; run with QUERYTAP_UPDATE_SNAPSHOTS=1")
        });
        assert_eq!(text, expected, "the {name} prompt changed");
    }

    fn query(at_ms: u64, connection: u64, duration_us: u64, sql: &str) -> QueryLine {
        QueryLine {
            at_ms,
            connection,
            duration_us,
            sql: sql.into(),
            error: None,
        }
    }

    #[test]
    fn index_prompt_snapshot() {
        let advice = IndexAdvice {
            schema: Some("public".into()),
            table: "orders".into(),
            columns: vec!["customer_id".into(), "created_at".into()],
            include: Vec::new(),
            sql: "create index on public.orders (customer_id, created_at);".into(),
            shapes: vec![
                AdviceShape {
                    fingerprint:
                        "select * from orders where customer_id = ? order by created_at desc".into(),
                    calls: 1200,
                    total_us: 3_600_000,
                },
                AdviceShape {
                    fingerprint: "select count(*) from orders where customer_id = ?".into(),
                    calls: 300,
                    total_us: 450_000,
                },
            ],
            total_us: 4_050_000,
            overlapping: Some(ExistingIndex {
                name: "orders_customer_id_idx".into(),
                columns: vec!["customer_id".into()],
                include: Vec::new(),
            }),
            covered_by: None,
            what_if: Some(AdviceWhatIf {
                before: 1840.5,
                after: 12.3,
                shapes: vec![],
            }),
        };
        snapshot(
            "index",
            &index_prompt(&IndexFacts {
                engine: Engine::Postgres,
                advice,
            }),
        );
    }

    fn window() -> TimelineFacts {
        let mut slow = query(
            1_766_000_000_000,
            4,
            2_500_000,
            "update accounts set balance = balance - '***' where id = '***'",
        );
        slow.error = Some("canceling statement due to lock timeout".into());
        let wait = WaitLine {
            waiting: slow.clone(),
            wait_ms: 2_400,
            blocking_connection: 7,
            blocking: vec![
                query(1_765_999_999_000, 7, 900, "begin"),
                query(
                    1_765_999_999_100,
                    7,
                    1_200,
                    "select * from accounts where id = '***' for update",
                ),
            ],
        };
        TimelineFacts {
            engine: Engine::Postgres,
            listener: Some("billing".into()),
            from_ms: 1_765_999_940_000,
            until_ms: 1_766_000_060_000,
            queries: 812,
            errors: 3,
            truncated: false,
            shapes: vec![ShapeLine {
                fingerprint: "update accounts set balance = balance - ? where id = ?".into(),
                calls: 40,
                total_us: 9_100_000,
                max_us: 2_500_000,
                errors: 3,
            }],
            slowest: vec![slow],
            waits: vec![wait],
            focus: None,
        }
    }

    #[test]
    fn timeline_prompt_snapshot() {
        snapshot("timeline", &timeline_prompt(&window()));
    }

    #[test]
    fn lock_wait_prompt_snapshot() {
        let mut facts = window();
        facts.focus = facts.waits.first().cloned();
        snapshot("lock-wait", &timeline_prompt(&facts));
    }

    #[test]
    fn a_busy_window_stays_within_the_token_budget() {
        let mut facts = window();
        facts.slowest = (0..500)
            .map(|i| query(i, 1, 1_000, &format!("select {} from t", "x, ".repeat(40))))
            .collect();
        let user = timeline_prompt(&facts).user;
        assert!(user.len() < BUDGET + 1_000, "{}", user.len());
        assert!(user.contains("more queries left out to stay within 4000 tokens"));
    }

    #[test]
    fn replay_prompt_snapshot() {
        let shape = |fingerprint: &str, before_us, after_us, errors_after| ShapeResult {
            fingerprint: fingerprint.into(),
            calls: 50,
            before_us,
            after_us,
            errors_before: 0,
            errors_after,
            row_differences: 0,
            first_error: (errors_after > 0)
                .then(|| "column \"status\" does not exist\nLINE 1: ...".into()),
        };
        let report = Report {
            statements: 120,
            replayed: 110,
            skipped: 10,
            cancelled: false,
            elapsed_ms: 900,
            shapes: vec![
                shape(
                    "select * from orders where customer_id = ?",
                    50_000,
                    2_050_000,
                    0,
                ),
                shape("select id from orders where status = ?", 40_000, 0, 50),
                shape("select 1", 1_000, 1_100, 0),
            ],
            skips: vec![],
        };
        let plan = |kind: &str, cost: f64| json!({"root": {"kind": kind, "relation": "orders", "totalCost": cost, "children": []}});
        let plans = HashMap::from([(
            "select * from orders where customer_id = ?".to_owned(),
            (
                Some(plan("Index Scan", 8.3)),
                Some(plan("Seq Scan", 1840.0)),
            ),
        )]);
        let facts = ReplayFacts {
            engine: Engine::Postgres,
            target: "staging (db.internal:5432)".into(),
            report,
            plans,
        };
        assert_eq!(
            regressions(&facts.report).len(),
            2,
            "select 1 is within 20%"
        );
        snapshot("replay", &replay_prompt(&facts));
    }
}
