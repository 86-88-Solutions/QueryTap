use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use querytap_detect::{Detector, Dialect, Issue, Rule, Runtime};
use querytap_proxy::Event;
use querytap_store::{Exporter, QueryRecord};
use serde::Serialize;

use crate::baseline::{self, Comparison, TestStats, md_cell};

/// How many query groups the report lists when `topGroups` is not set.
pub const DEFAULT_TOP_GROUPS: usize = 10;

pub const SCHEMA_VERSION: u32 = 1;

/// One query shape (fingerprint) and the time the run spent in it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub fingerprint: String,
    pub calls: u64,
    pub total_ms: f64,
    pub mean_ms: f64,
    pub p95_ms: f64,
    pub example: String,
}

/// One kind of problem found in the run, grouped by rule and query fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub rule: Rule,
    pub fingerprint: String,
    pub count: u64,
    pub example: String,
    pub detail: String,
    pub hint: &'static str,
    /// Whether this finding makes the run fail.
    pub fails: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub schema_version: u32,
    pub queries: u64,
    /// Events dropped because the collector fell behind. Findings can be incomplete when above 0.
    pub dropped_events: u64,
    /// Exit code of the test command. Null when it was stopped by a signal.
    pub test_exit_code: Option<i32>,
    pub findings: Vec<Finding>,
    /// The query groups with the most total time, slowest first.
    pub groups: Vec<Group>,
    /// Present when the run was compared with `--baseline`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Comparison>,
    /// Queries and time per test. Used to write the baseline file.
    #[serde(skip)]
    pub test_stats: BTreeMap<String, TestStats>,
    /// Calls and time per query shape. Used to write the baseline file.
    #[serde(skip)]
    pub shape_stats: BTreeMap<String, TestStats>,
}

fn ms(us: f64) -> f64 {
    (us / 100.0).round() / 10.0
}

impl Report {
    pub fn failed(&self) -> bool {
        self.findings.iter().any(|f| f.fails) || self.baseline.as_ref().is_some_and(|b| b.failed())
    }

    pub fn text(&self) -> String {
        let mut out = format!(
            "QueryTap: {} queries captured, test command exit code {}\n",
            self.queries,
            self.test_exit_code
                .map_or("unknown".to_owned(), |c| c.to_string())
        );
        if self.dropped_events > 0 {
            out += &format!("Warning: {} events dropped.\n", self.dropped_events);
        }
        if self.findings.is_empty() {
            out += "No issues found.\n";
        } else {
            out += &self.findings_text();
        }
        out += &self.groups_text();
        if let Some(b) = &self.baseline {
            out += "\n";
            out += &b.text();
        }
        out
    }

    fn groups_text(&self) -> String {
        if self.groups.is_empty() {
            return String::new();
        }
        let mut out = format!("\nTop {} query groups by total time:\n", self.groups.len());
        for g in &self.groups {
            out += &format!(
                "\n{:.1} ms total, {} calls, mean {:.2} ms, p95 {:.2} ms\n  {}\n",
                g.total_ms, g.calls, g.mean_ms, g.p95_ms, g.fingerprint
            );
        }
        out
    }

    /// GitHub flavored Markdown, for a job summary or a pull request comment.
    pub fn markdown(&self) -> String {
        let mut out = format!(
            "# QueryTap\n\n{} queries captured, test command exit code {}.\n",
            self.queries,
            self.test_exit_code
                .map_or("unknown".to_owned(), |c| c.to_string())
        );
        if self.dropped_events > 0 {
            out += &format!("\n> Warning: {} events dropped.\n", self.dropped_events);
        }
        out += "\n## Issues\n\n";
        if self.findings.is_empty() {
            out += "No issues found.\n";
        } else {
            out += "| | Rule | Count | Detail | Query |\n|---|---|---|---|---|\n";
            for f in &self.findings {
                out += &format!(
                    "| {} | {} | {} | {} | {} |\n",
                    if f.fails { "❌" } else { "ℹ️" },
                    f.rule.as_str(),
                    f.count,
                    f.detail.replace('|', "\\|").replace('\n', " "),
                    md_cell(&f.example)
                );
            }
        }
        if !self.groups.is_empty() {
            out += "\n## Top query groups\n\n| Query | Calls | Total | Mean | p95 |\n|---|---|---|---|---|\n";
            for g in &self.groups {
                out += &format!(
                    "| {} | {} | {:.1} ms | {:.2} ms | {:.2} ms |\n",
                    md_cell(&g.fingerprint),
                    g.calls,
                    g.total_ms,
                    g.mean_ms,
                    g.p95_ms
                );
            }
        }
        if let Some(b) = &self.baseline {
            out += "\n";
            out += &b.markdown();
        }
        out
    }

    fn findings_text(&self) -> String {
        let mut out = format!("{} issue groups found:\n", self.findings.len());
        for f in &self.findings {
            let mark = if f.fails { "FAIL" } else { "note" };
            out += &format!(
                "\n[{mark}] {} x{}\n  {}\n  Query: {}\n  Fix: {}\n",
                f.rule.as_str(),
                f.count,
                f.detail,
                f.example,
                f.hint
            );
        }
        out
    }
}

pub fn hint(rule: Rule) -> &'static str {
    match rule {
        Rule::SlowQuery => "Check the query plan with EXPLAIN ANALYZE and add a missing index.",
        Rule::NPlusOne => "Load the related rows in one query with a join or an IN list.",
        Rule::SelectStar => "List only the columns the code uses.",
        Rule::LongTransaction => "Keep transactions short and commit before slow work.",
        Rule::UnboundedResult => "Add a LIMIT or page through the results.",
        Rule::UnknownTraffic => "QueryTap forwards this traffic but cannot read it.",
        Rule::WriteWithoutWhere => {
            "Add a WHERE clause so the statement touches only the intended rows."
        }
        Rule::LeadingWildcardLike => {
            "A pattern starting with % cannot use an index. Use full-text search or a trigram index."
        }
        Rule::LimitWithoutOrder => "Add an ORDER BY so the rows returned are predictable.",
        Rule::DeepOffset => "Page with a keyset (WHERE id > last seen id) instead of OFFSET.",
        Rule::LargeInList => "Use = ANY(array) or join against a temporary table.",
        Rule::OrderByRandom => "Pick a random id in application code or sample with TABLESAMPLE.",
        Rule::CartesianJoin => "Add the join condition, or use CROSS JOIN only when you mean it.",
        Rule::NotInSubquery => "Use NOT EXISTS, which handles NULL as expected.",
        Rule::InlinedLiterals => "Pass the values as bound parameters.",
        Rule::RepeatedQuery => "Cache the result or load it once per request.",
        Rule::RepeatedPrepare => {
            "Reuse the prepared statement or enable the driver's statement cache."
        }
        Rule::RepeatedCount => "Count once and reuse it, or keep a counter or estimate.",
        Rule::FullScan => "Add an index on the columns the query filters or joins on.",
        Rule::BadEstimate => "Run ANALYZE on the table so the planner has current statistics.",
        Rule::PlanProblem => {
            "Read the finding's detail: it names the plan step and what to change."
        }
        Rule::BlockedByLock => {
            "Find what the blocking session is doing and keep its transaction short."
        }
        Rule::PlanRegressed => {
            "Compare the two plans, then check for a dropped index or stale statistics."
        }
        Rule::IdleInTransaction => "Commit or roll back right after the last statement.",
        Rule::ChattyTransaction => "Batch the statements or use one set-based statement.",
        Rule::ConnectionChurn => "Reuse connections with a connection pool.",
        Rule::TooManyConnections => "Lower the pool size or put a pooler in front of the database.",
        Rule::ErrorSpike => "Fix the failing statement or the code that sends it.",
        Rule::LockConflict => {
            "Take locks in a consistent order, keep transactions short and retry."
        }
    }
}

/// Runs the detector over captured events and groups what it finds.
pub struct Collector {
    detector: Detector,
    ignore: Vec<Rule>,
    fail_on: Vec<Rule>,
    queries: u64,
    index: HashMap<(Rule, String), usize>,
    findings: Vec<Finding>,
    log: Option<QueryLog>,
    tests: BTreeMap<String, TestStats>,
    shapes: HashMap<String, Shape>,
    top_groups: usize,
    dialect: Dialect,
}

#[derive(Default)]
struct Shape {
    total_us: u64,
    durations: Vec<u64>,
    example: String,
}

/// Writes every captured query to the query log file as it arrives. An encrypted log is held
/// in memory and written once, as an AES-256 ZIP, so the plain log never touches the disk.
pub struct QueryLog {
    exporter: Exporter<Box<dyn Write + Send>>,
    zip: Option<Zipped>,
    /// The first write error. Later queries are skipped, and the run reports it at the end.
    error: Option<String>,
}

struct Zipped {
    buffer: Shared,
    path: PathBuf,
    password: String,
}

/// A buffer the exporter writes to while the log keeps a handle for the ZIP at the end.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("log buffer").extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl QueryLog {
    /// Creates the log file at `path`. With a password it goes to `path` plus `.zip`.
    pub fn new(
        path: &Path,
        format: querytap_store::Format,
        password: Option<&str>,
    ) -> Result<Self, String> {
        let names = HashMap::from([(1, "ci".to_owned())]);
        let (out, zip): (Box<dyn Write + Send>, _) = match password {
            Some(password) => {
                let buffer = Shared::default();
                let zip = Zipped {
                    buffer: buffer.clone(),
                    path: zipped_path(path),
                    password: password.to_owned(),
                };
                (Box::new(buffer), Some(zip))
            }
            None => {
                let file = File::create(path)
                    .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
                (Box::new(BufWriter::new(file)), None)
            }
        };
        let exporter = Exporter::new(out, format, names).map_err(|e| e.to_string())?;
        Ok(Self {
            exporter,
            zip,
            error: None,
        })
    }
}

/// Where an encrypted file goes: the path with `.zip` added, unless it already ends so.
pub fn zipped_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(querytap_store::zip_name(&name))
}

/// Writes a report, inside an AES-256 ZIP when there is a password. Returns the path written.
pub fn write_file(path: &Path, data: &[u8], password: Option<&str>) -> Result<PathBuf, String> {
    let (path, bytes) = match password {
        Some(password) => {
            let path = zipped_path(path);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let zip =
                querytap_store::encrypt_zip(&name, data, password).map_err(|e| e.to_string())?;
            (path, zip)
        }
        None => (path.to_owned(), data.to_owned()),
    };
    std::fs::write(&path, bytes).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    Ok(path)
}

impl Collector {
    /// `fail_on` empty means every rule fails the run.
    pub fn new(detector: Detector, fail_on: Vec<Rule>, ignore: Vec<Rule>) -> Self {
        Self {
            detector,
            ignore,
            fail_on,
            queries: 0,
            index: HashMap::new(),
            findings: Vec::new(),
            log: None,
            tests: BTreeMap::new(),
            shapes: HashMap::new(),
            top_groups: DEFAULT_TOP_GROUPS,
            dialect: Dialect::Postgres,
        }
    }

    /// How many query groups the report lists. 0 leaves the section out.
    pub fn with_top_groups(mut self, n: usize) -> Self {
        self.top_groups = n;
        self
    }

    /// Parses queries in the syntax of the upstream. PostgreSQL if not set.
    pub fn with_dialect(mut self, dialect: Dialect) -> Self {
        self.dialect = dialect;
        self
    }

    pub fn with_log(mut self, log: QueryLog) -> Self {
        self.log = Some(log);
        self
    }

    /// Closes the query log, if there is one.
    pub fn finish_log(&mut self) -> Result<(), String> {
        let Some(log) = self.log.take() else {
            return Ok(());
        };
        if let Some(e) = log.error {
            return Err(e);
        }
        log.exporter.finish().map_err(|e| e.to_string())?;
        if let Some(zip) = log.zip {
            let data = std::mem::take(&mut *zip.buffer.0.lock().expect("log buffer"));
            // `zip.path` already ends in .zip, so write_file keeps it.
            write_file(&zip.path, &data, Some(&zip.password))?;
        }
        Ok(())
    }

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Query(q) => {
                self.queries += 1;
                let stats = self.tests.entry(baseline::test_name(&q.sql)).or_default();
                stats.queries += 1;
                stats.total_us += q.duration_us;
                let runtime = Runtime {
                    txn_started_at_ms: q.txn_started_at_ms,
                    idle_in_txn_ms: q.idle_in_txn_ms,
                    rows: q.rows,
                    bytes: q.bytes,
                    listener: q.listener,
                    params_hash: q.params_hash,
                    parsed: q.parsed,
                    error_code: q.error.as_ref().map(|e| e.code.clone()),
                    dialect: self.dialect,
                };
                let analysis = self.detector.check_with(
                    q.connection,
                    q.started_at_ms,
                    q.duration_us,
                    &q.sql,
                    &runtime,
                );
                if let Some(log) = self.log.as_mut().filter(|l| l.error.is_none()) {
                    let record = QueryRecord {
                        id: self.queries as i64,
                        listener: q.listener,
                        connection: q.connection,
                        started_at_ms: q.started_at_ms,
                        duration_us: q.duration_us,
                        sql: q.sql.clone(),
                        params: q.params,
                        param_names: q.param_names,
                        rows: q.rows,
                        response: q.response,
                        command: q.command,
                        error: q.error,
                        protocol: q.protocol,
                        fingerprint: analysis.fingerprint.clone(),
                        issues: analysis.issues.clone(),
                        tags: Vec::new(),
                    };
                    if let Err(e) = log.exporter.push(&record) {
                        log.error = Some(e.to_string());
                    }
                }
                let shape = self.shapes.entry(analysis.fingerprint.clone()).or_default();
                if shape.durations.is_empty() {
                    shape.example = q.sql.to_string();
                }
                shape.total_us += q.duration_us;
                shape.durations.push(q.duration_us);
                for issue in analysis.issues {
                    self.add(issue.rule, &analysis.fingerprint, &q.sql, issue.detail);
                }
            }
            Event::Passthrough {
                connection,
                message,
                ..
            } => {
                if let Some(issue) = self.detector.unknown_traffic(connection, &message) {
                    self.add(issue.rule, "unknown traffic", &message, issue.detail);
                }
            }
            Event::ConnectionOpened(c) => {
                let issue = self
                    .detector
                    .connection_opened(c.listener, c.connection, &c.client);
                self.connection_issue(issue);
            }
            Event::ConnectionClosed {
                listener,
                connection,
                at_ms,
            } => {
                let issue = self.detector.connection_closed(listener, connection, at_ms);
                self.connection_issue(issue);
            }
            Event::DecoderError { .. } | Event::BackendKey { .. } | Event::QueryWaiting { .. } => {}
        }
    }

    fn connection_issue(&mut self, issue: Option<Issue>) {
        if let Some(issue) = issue {
            self.add(issue.rule, "connection", "/* connection */", issue.detail);
        }
    }

    fn add(&mut self, rule: Rule, fingerprint: &str, example: &str, detail: String) {
        if self.ignore.contains(&rule) {
            return;
        }
        let next = self.findings.len();
        let i = *self
            .index
            .entry((rule, fingerprint.to_owned()))
            .or_insert(next);
        if i == next {
            self.findings.push(Finding {
                rule,
                fingerprint: fingerprint.to_owned(),
                count: 0,
                example: example.to_owned(),
                detail,
                hint: hint(rule),
                fails: self.fail_on.is_empty() || self.fail_on.contains(&rule),
            });
        }
        self.findings[i].count += 1;
    }

    fn groups(&self) -> Vec<Group> {
        let mut top: Vec<_> = self.shapes.iter().collect();
        top.sort_by(|a, b| b.1.total_us.cmp(&a.1.total_us).then(a.0.cmp(b.0)));
        top.into_iter()
            .take(self.top_groups)
            .map(|(fingerprint, s)| {
                let mut d = s.durations.clone();
                d.sort_unstable();
                let calls = d.len() as u64;
                let rank = (d.len() * 95).div_ceil(100).max(1) - 1;
                Group {
                    fingerprint: fingerprint.clone(),
                    calls,
                    total_ms: ms(s.total_us as f64),
                    mean_ms: ms(s.total_us as f64 / calls as f64 * 10.0) / 10.0,
                    p95_ms: ms(d[rank] as f64 * 10.0) / 10.0,
                    example: s.example.clone(),
                }
            })
            .collect()
    }

    pub fn report(&self, dropped_events: u64, test_exit_code: Option<i32>) -> Report {
        Report {
            schema_version: SCHEMA_VERSION,
            queries: self.queries,
            dropped_events,
            test_exit_code,
            findings: self.findings.clone(),
            groups: self.groups(),
            baseline: None,
            test_stats: self.tests.clone(),
            shape_stats: self
                .shapes
                .iter()
                .map(|(f, s)| {
                    let stats = TestStats {
                        queries: s.durations.len() as u64,
                        total_us: s.total_us,
                    };
                    (f.clone(), stats)
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use querytap_detect::Rules;
    use querytap_proxy::{Protocol, QueryEvent};

    use super::*;

    fn query(sql: &str) -> Event {
        Event::Query(QueryEvent {
            param_names: Vec::new(),
            listener: 1,
            connection: 1,
            started_at_ms: 0,
            duration_us: 10,
            sql: Arc::from(sql),
            params: Vec::new(),
            rows: Some(1),
            response: None,
            command: None,
            error: None,
            protocol: Protocol::Simple,
            bytes: 0,
            txn_started_at_ms: None,
            idle_in_txn_ms: None,
            params_hash: 0,
            parsed: false,
        })
    }

    fn collector(fail_on: Vec<Rule>, ignore: Vec<Rule>) -> Collector {
        Collector::new(Detector::new(Rules::default()), fail_on, ignore)
    }

    #[test]
    fn groups_findings_by_rule_and_fingerprint() {
        let mut c = collector(vec![], vec![]);
        c.handle(query("select * from users where id = 1"));
        c.handle(query("select * from users where id = 2"));
        c.handle(query("select 1"));
        let report = c.report(0, Some(0));
        assert_eq!(report.queries, 3);
        let f: Vec<_> = report
            .findings
            .iter()
            .filter(|f| f.rule == Rule::SelectStar)
            .collect();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].count, 2);
        assert_eq!(f[0].example, "select * from users where id = 1");
        assert!(report.failed());
    }

    #[test]
    fn top_groups_are_sorted_by_total_time() {
        let mut c = collector(vec![], vec![]).with_top_groups(1);
        c.handle(query("select 1"));
        c.handle(query("select 2"));
        c.handle(query("select now()"));
        let report = c.report(0, Some(0));
        assert_eq!(report.groups.len(), 1);
        let g = &report.groups[0];
        assert_eq!(g.calls, 2);
        assert_eq!(g.example, "select 1");
        assert_eq!(report.shape_stats.len(), 2);
        assert!(report.text().contains("Top 1 query groups"));
        assert!(report.markdown().contains("## Top query groups"));
    }

    #[test]
    fn no_groups_when_top_groups_is_zero() {
        let mut c = collector(vec![], vec![]).with_top_groups(0);
        c.handle(query("select 1"));
        let report = c.report(0, Some(0));
        assert!(report.groups.is_empty());
        assert!(!report.text().contains("query groups"));
        assert_eq!(report.shape_stats.len(), 1);
    }

    #[test]
    fn clean_run_does_not_fail() {
        let mut c = collector(vec![], vec![]);
        c.handle(query("select 1"));
        let report = c.report(0, Some(0));
        assert!(report.findings.is_empty() && !report.failed());
        assert!(report.text().contains("No issues found."));
    }

    #[test]
    fn ignore_drops_findings() {
        let mut c = collector(vec![], vec![Rule::SelectStar]);
        c.handle(query("select * from users"));
        assert!(c.report(0, Some(0)).findings.is_empty());
    }

    #[test]
    fn fail_on_limits_which_findings_fail() {
        let mut c = collector(vec![Rule::SlowQuery], vec![]);
        c.handle(query("select * from users"));
        let report = c.report(0, Some(0));
        assert_eq!(report.findings.len(), 1);
        assert!(!report.findings[0].fails && !report.failed());
        assert!(report.text().contains("[note] select_star"));
    }

    #[test]
    fn json_schema_is_camel_case() {
        let mut c = collector(vec![], vec![]);
        c.handle(query("delete from users"));
        let json = serde_json::to_value(c.report(2, None)).unwrap();
        assert_eq!(json["schemaVersion"], 1);
        assert_eq!(json["droppedEvents"], 2);
        assert!(json["testExitCode"].is_null());
        let f = &json["findings"][0];
        assert_eq!(f["rule"], "write_without_where");
        for key in ["fingerprint", "count", "example", "detail", "hint", "fails"] {
            assert!(f.get(key).is_some(), "{key}");
        }
    }
}
