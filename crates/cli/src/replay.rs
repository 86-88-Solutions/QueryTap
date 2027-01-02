//! `querytap-cli replay`: sends a query log export to a database again and compares the time per
//! query shape with the capture, or with an earlier replay report.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use querytap_detect::{Dialect, fingerprint_as};
use querytap_explain::Engine;
use querytap_explain::replay::{self, Pace, Progress, Report, Settings, ShapeResult, Statement};
use querytap_proxy::{TlsConfig, Upstream};
use serde::{Deserialize, Serialize};

use crate::baseline::md_cell;

/// Environment variable read for the password when the target URL has none.
pub const PASSWORD_ENV: &str = "QUERYTAP_TARGET_PASSWORD";

/// One row of a JSON query log export. Fields the replay does not need are ignored.
#[derive(Debug, Deserialize)]
struct Row {
    time: String,
    #[serde(default)]
    duration_us: u64,
    #[serde(default)]
    connection: u64,
    statement: String,
    #[serde(default)]
    parameters: Vec<Option<String>>,
    #[serde(default)]
    parameter_names: Vec<String>,
    #[serde(default)]
    rows: Option<u64>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

/// Reads a JSON export from the query log, or from `querytap-cli ci --query-log`.
pub fn read_export(path: &Path, engine: Engine) -> Result<Vec<Statement>, String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    parse_export(&text, engine).map_err(|e| format!("{}: {e}", path.display()))
}

fn parse_export(text: &str, engine: Engine) -> Result<Vec<Statement>, String> {
    let rows: Vec<Row> =
        serde_json::from_str(text).map_err(|e| format!("not a JSON query log export ({e})"))?;
    let dialect = match engine {
        Engine::Postgres => Dialect::Postgres,
        Engine::MySql => Dialect::MySql,
        Engine::SqlServer => Dialect::SqlServer,
    };
    let mut out = rows
        .into_iter()
        .map(|r| {
            let started_at_ms =
                parse_time(&r.time).ok_or_else(|| format!("invalid time {:?}", r.time))?;
            Ok(Statement {
                connection: r.connection,
                started_at_ms,
                duration_us: r.duration_us,
                fingerprint: fingerprint_as(&r.statement, dialect),
                sql: r.statement,
                params: r.parameters,
                param_names: r.parameter_names,
                rows: r.rows,
                failed: r.error.is_some_and(|e| !e.is_null()),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    // Exports list the newest query first. Replay sends them in capture order.
    out.sort_by_key(|s| s.started_at_ms);
    Ok(out)
}

/// Milliseconds since the Unix epoch for `YYYY-MM-DDTHH:MM:SS[.fff]Z`, the export's time format.
fn parse_time(text: &str) -> Option<u64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut d = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (year, month, day) = (d.next()??, d.next()??, d.next()??);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (clock, fraction) = time.split_once('.').unwrap_or((time, "0"));
    let mut c = clock.splitn(3, ':').map(|p| p.parse::<i64>().ok());
    let (h, m, s) = (c.next()??, c.next()??, c.next()??);
    let digits: String = fraction.chars().take(3).collect();
    let ms = format!("{digits:0<3}").parse::<i64>().ok()?;
    // Days from civil date, proleptic Gregorian calendar.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let total = ((days * 86_400 + h * 3600 + m * 60 + s) * 1000) + ms;
    u64::try_from(total).ok()
}

/// Where to replay: parsed from `postgres://user:password@host:port/database`, `mysql://...` or
/// `sqlserver://...`.
#[derive(Debug, PartialEq, Eq)]
pub struct TargetUrl {
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: Option<String>,
    pub database: String,
}

pub fn parse_url(url: &str) -> Result<TargetUrl, String> {
    let invalid = || {
        "Invalid --target. Use postgres://user@host:port/database, mysql://... or sqlserver://..."
            .to_string()
    };
    let (scheme, rest) = url.split_once("://").ok_or_else(invalid)?;
    let engine = match scheme {
        "postgres" | "postgresql" => Engine::Postgres,
        "mysql" | "mariadb" => Engine::MySql,
        "sqlserver" => Engine::SqlServer,
        _ => return Err(invalid()),
    };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (auth, rest) = rest.rsplit_once('@').ok_or_else(invalid)?;
    let (user, password) = match auth.split_once(':') {
        Some((u, p)) => (decode(u)?, Some(decode(p)?)),
        None => (decode(auth)?, None),
    };
    let (address, database) = rest.split_once('/').unwrap_or((rest, ""));
    let default_port = match engine {
        Engine::Postgres => 5432,
        Engine::MySql => 3306,
        Engine::SqlServer => 1433,
    };
    let (host, port) = match address.strip_prefix('[') {
        Some(v6) => {
            let (host, after) = v6.split_once(']').ok_or_else(invalid)?;
            let port = match after.strip_prefix(':') {
                Some(p) => p.parse().map_err(|_| invalid())?,
                None => default_port,
            };
            (host.to_string(), port)
        }
        None => match address.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse().map_err(|_| invalid())?),
            None => (address.to_string(), default_port),
        },
    };
    if host.is_empty() || user.is_empty() {
        return Err(invalid());
    }
    Ok(TargetUrl {
        engine,
        host,
        port,
        user,
        password,
        database: decode(database)?,
    })
}

/// Percent-decoding for URL parts.
fn decode(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or("Invalid percent escape in --target.")?;
            out.push(hex);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "Invalid UTF-8 in --target.".into())
}

pub struct Options {
    pub export: PathBuf,
    pub target: TargetUrl,
    pub password: String,
    pub tls: TlsConfig,
    pub pace: Pace,
    pub disposable: bool,
    pub limits: Limits,
    /// An earlier replay report (JSON) to compare with instead of the captured times.
    pub compare: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// Percent slower per call that fails the run. None never fails on time.
    pub max_slowdown: Option<f64>,
    /// A shape whose time per call grows by less than this many milliseconds never fails.
    pub min_time_ms: f64,
    /// A shape that returns errors it did not return before fails the run.
    pub fail_on_errors: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_slowdown: None,
            min_time_ms: 1.0,
            fail_on_errors: false,
        }
    }
}

/// One shape compared with the capture or with the earlier report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeChange {
    pub fingerprint: String,
    pub calls: u64,
    pub before_ms: f64,
    pub after_ms: f64,
    /// Percent change in time per call. None when there is no earlier time.
    pub slowdown_percent: Option<f64>,
    pub new_errors: u64,
    pub row_differences: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_error: Option<String>,
    pub fails: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayReport {
    pub schema_version: u32,
    /// "capture" or the path of the earlier report.
    pub compared_with: String,
    pub disposable: bool,
    pub replay: Report,
    pub changes: Vec<ShapeChange>,
    pub failed: bool,
}

/// Time per call in milliseconds.
fn per_call_ms(total_us: u64, calls: u64) -> f64 {
    if calls == 0 {
        0.0
    } else {
        total_us as f64 / calls as f64 / 1000.0
    }
}

/// Compares each replayed shape with `earlier` (fingerprint, time per call ms, errors per call).
fn changes(
    report: &Report,
    earlier: Option<&HashMap<String, ShapeResult>>,
    limits: Limits,
) -> Vec<ShapeChange> {
    report
        .shapes
        .iter()
        .map(|s| {
            let after_ms = per_call_ms(s.after_us, s.calls);
            let (before_ms, errors_before) = match earlier {
                Some(map) => match map.get(&s.fingerprint) {
                    Some(old) => (
                        Some(per_call_ms(old.after_us, old.calls)),
                        old.errors_after as f64 / old.calls.max(1) as f64 * s.calls as f64,
                    ),
                    None => (None, 0.0),
                },
                None => (
                    Some(per_call_ms(s.before_us, s.calls)),
                    s.errors_before as f64,
                ),
            };
            let new_errors = (s.errors_after as f64 - errors_before).max(0.0).round() as u64;
            let slowdown_percent = before_ms
                .filter(|b| *b > 0.0)
                .map(|b| (after_ms - b) / b * 100.0);
            let slow = match (limits.max_slowdown, slowdown_percent, before_ms) {
                (Some(max), Some(pct), Some(b)) => pct > max && after_ms - b >= limits.min_time_ms,
                _ => false,
            };
            let fails = slow || (limits.fail_on_errors && new_errors > 0);
            ShapeChange {
                fingerprint: s.fingerprint.clone(),
                calls: s.calls,
                before_ms: before_ms.unwrap_or(0.0),
                after_ms,
                slowdown_percent,
                new_errors,
                row_differences: s.row_differences,
                first_error: s.first_error.clone(),
                fails,
            }
        })
        .collect()
}

fn read_earlier(path: &Path) -> Result<HashMap<String, ShapeResult>, String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let report: ReplayReport = serde_json::from_str(&text).map_err(|e| {
        format!(
            "{} is not a replay report from --format json ({e})",
            path.display()
        )
    })?;
    Ok(report
        .replay
        .shapes
        .into_iter()
        .map(|s| (s.fingerprint.clone(), s))
        .collect())
}

pub async fn run(options: Options) -> Result<ReplayReport, String> {
    let earlier = options.compare.as_deref().map(read_earlier).transpose()?;
    let engine = options.target.engine;
    let statements = read_export(&options.export, engine)?;
    if statements.is_empty() {
        return Err(format!("{} has no queries.", options.export.display()));
    }
    let tls = Upstream::new(&options.target.host, &options.tls)
        .map_err(|e| format!("TLS settings: {e}"))?;
    let target = querytap_explain::Target {
        host: options.target.host,
        port: options.target.port,
        user: options.target.user,
        database: options.target.database,
        password: options.password,
        tls,
    };
    let settings = Settings {
        pace: options.pace,
        disposable: options.disposable,
    };
    let report = replay::replay(
        engine,
        target,
        statements,
        settings,
        Arc::new(Progress::default()),
    )
    .await
    .map_err(|e| e.to_string())?;
    let changes = changes(&report, earlier.as_ref(), options.limits);
    let failed = changes.iter().any(|c| c.fails);
    Ok(ReplayReport {
        schema_version: crate::report::SCHEMA_VERSION,
        compared_with: options
            .compare
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "capture".into()),
        disposable: options.disposable,
        replay: report,
        changes,
        failed,
    })
}

fn percent(p: Option<f64>) -> String {
    match p {
        Some(p) => format!("{p:+.0}%"),
        None => "new".into(),
    }
}

fn reason(r: replay::SkipReason) -> &'static str {
    match r {
        replay::SkipReason::Masked => "masked values",
        replay::SkipReason::NoParameters => "no parameters captured",
        replay::SkipReason::Writes => "writes or procedure calls (target not disposable)",
        replay::SkipReason::Copy => "COPY, LOAD DATA or INSERT BULK",
    }
}

/// Skipped statements per reason.
fn skip_totals(report: &Report) -> Vec<(&'static str, u64)> {
    let mut totals: Vec<(replay::SkipReason, u64)> = Vec::new();
    for s in &report.skips {
        match totals.iter_mut().find(|(r, _)| *r == s.reason) {
            Some((_, n)) => *n += s.count,
            None => totals.push((s.reason, s.count)),
        }
    }
    totals.sort();
    totals.into_iter().map(|(r, n)| (reason(r), n)).collect()
}

impl ReplayReport {
    fn against(&self) -> &str {
        if self.compared_with == "capture" {
            "the capture"
        } else {
            &self.compared_with
        }
    }

    pub fn text(&self) -> String {
        let r = &self.replay;
        let mut t = format!(
            "QueryTap replay: {} of {} statements sent, {} skipped, {} ms. Compared with {}.\n",
            r.replayed,
            r.statements,
            r.skipped,
            r.elapsed_ms,
            self.against()
        );
        if !self.disposable {
            t.push_str("Reads only. Pass --disposable to send writes too.\n");
        }
        for (why, n) in skip_totals(r) {
            t += &format!("  skipped {n}: {why}\n");
        }
        if !self.changes.is_empty() {
            t.push_str("\nShapes (ms per call, before -> after):\n");
        }
        for c in &self.changes {
            let mark = if c.fails { "FAIL" } else { "    " };
            t += &format!(
                "{mark} {:>5} calls  {:>9.2} -> {:>9.2}  {:>6}",
                c.calls,
                c.before_ms,
                c.after_ms,
                percent(c.slowdown_percent)
            );
            if c.new_errors > 0 {
                t += &format!("  {} new errors", c.new_errors);
            }
            if c.row_differences > 0 {
                t += &format!("  {} row count changes", c.row_differences);
            }
            t += &format!("  {}\n", one_line(&c.fingerprint, 100));
            if let Some(e) = &c.first_error {
                t += &format!("       error: {}\n", one_line(e, 200));
            }
        }
        let failing = self.changes.iter().filter(|c| c.fails).count();
        t += &if failing == 0 {
            "\nResult: passed.\n".to_string()
        } else {
            format!("\nResult: failed, {failing} shapes past the limits.\n")
        };
        t
    }

    pub fn markdown(&self) -> String {
        let r = &self.replay;
        let failing = self.changes.iter().filter(|c| c.fails).count();
        let mut t = format!(
            "## QueryTap replay {}\n\n{} of {} statements sent, {} skipped, {} ms. Compared with {}.\n",
            if failing == 0 { "passed" } else { "failed" },
            r.replayed,
            r.statements,
            r.skipped,
            r.elapsed_ms,
            md_cell(self.against())
        );
        if !self.disposable {
            t.push_str("Reads only: writes were skipped.\n");
        }
        let skips = skip_totals(r);
        if !skips.is_empty() {
            t.push_str("\n| Skipped | Statements |\n| --- | ---: |\n");
            for (why, n) in skips {
                t += &format!("| {why} | {n} |\n");
            }
        }
        if !self.changes.is_empty() {
            t.push_str("\n| | Query shape | Calls | Before ms | After ms | Change | New errors |\n| --- | --- | ---: | ---: | ---: | ---: | ---: |\n");
            for c in &self.changes {
                t += &format!(
                    "| {} | {} | {} | {:.2} | {:.2} | {} | {} |\n",
                    if c.fails { "❌" } else { "" },
                    md_cell(&one_line(&c.fingerprint, 120)),
                    c.calls,
                    c.before_ms,
                    c.after_ms,
                    percent(c.slowdown_percent),
                    c.new_errors
                );
            }
        }
        t
    }
}

fn one_line(text: &str, max: usize) -> String {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > max {
        let cut: String = line.chars().take(max - 1).collect();
        format!("{cut}…")
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_parse_back_to_the_export_format() {
        for ms in [
            0,
            1_000,
            1_765_000_000_123,
            951_782_400_000,
            4_102_444_799_999,
        ] {
            let text = querytap_store::iso_time(ms);
            assert_eq!(parse_time(&text), Some(ms), "{text}");
        }
        assert_eq!(parse_time("2026-12-18T10:00:00Z"), Some(1_797_588_000_000));
        assert_eq!(parse_time("yesterday"), None);
    }

    #[test]
    fn exports_parse_oldest_first_with_shapes() {
        let text = r#"[
{"time":"2026-12-18T10:00:01.000Z","duration_us":900,"connection":2,"listener":"app","statement":"select * from t where id = $1","parameters":["7"],"rows":1,"error":null,"issues":[]},
{"time":"2026-12-18T10:00:00.000Z","duration_us":500,"connection":1,"listener":"app","statement":"SELECT * FROM t WHERE id = $1","parameters":["3"],"rows":null,"error":{"code":"42P01","message":"nope"},"issues":[]}
]"#;
        let s = parse_export(text, Engine::Postgres).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].connection, 1);
        assert!(s[0].failed);
        assert!(!s[1].failed);
        assert_eq!(s[0].fingerprint, s[1].fingerprint);
        assert_eq!(s[1].params, vec![Some("7".to_string())]);
        assert!(parse_export("{}", Engine::Postgres).is_err());
    }

    #[test]
    fn urls() {
        let u = parse_url("postgres://app:p%40ss@db.internal:6543/shop").unwrap();
        assert_eq!(u.engine, Engine::Postgres);
        assert_eq!((u.host.as_str(), u.port), ("db.internal", 6543));
        assert_eq!(u.user, "app");
        assert_eq!(u.password.as_deref(), Some("p@ss"));
        assert_eq!(u.database, "shop");
        let m = parse_url("mysql://root@[::1]/app?ssl=1").unwrap();
        assert_eq!(m.engine, Engine::MySql);
        assert_eq!((m.host.as_str(), m.port), ("::1", 3306));
        assert_eq!(m.password, None);
        assert!(parse_url("db:5432").is_err());
        assert!(parse_url("redis://x@h/db").is_err());
        let s = parse_url("sqlserver://sa@db/shop").unwrap();
        assert_eq!((s.engine, s.port), (Engine::SqlServer, 1433));
        assert!(parse_url("postgres://@h/db").is_err());
    }

    fn shape(name: &str, calls: u64, before_us: u64, after_us: u64) -> ShapeResult {
        ShapeResult {
            fingerprint: name.into(),
            calls,
            before_us,
            after_us,
            errors_before: 0,
            errors_after: 0,
            row_differences: 0,
            first_error: None,
        }
    }

    fn report(shapes: Vec<ShapeResult>) -> Report {
        Report {
            statements: 10,
            replayed: 10,
            skipped: 0,
            cancelled: false,
            elapsed_ms: 5,
            shapes,
            skips: vec![],
        }
    }

    #[test]
    fn slow_shapes_fail_past_the_limits() {
        let r = report(vec![
            shape("slow", 10, 10_000, 40_000), // 1 ms -> 4 ms per call
            shape("tiny", 10, 100, 900),       // 0.01 -> 0.09 ms: under min_time_ms
            shape("same", 10, 10_000, 10_500),
        ]);
        let limits = Limits {
            max_slowdown: Some(50.0),
            ..Limits::default()
        };
        let c = changes(&r, None, limits);
        assert!(c[0].fails);
        assert_eq!(c[0].slowdown_percent.map(f64::round), Some(300.0));
        assert!(!c[1].fails);
        assert!(!c[2].fails);
        // No limit set: nothing fails on time.
        assert!(
            changes(&r, None, Limits::default())
                .iter()
                .all(|c| !c.fails)
        );
    }

    #[test]
    fn an_earlier_report_replaces_the_captured_times() {
        let earlier: HashMap<_, _> = [("q".to_string(), shape("q", 5, 0, 50_000))].into();
        // Captured 1 ms per call, earlier replay 10 ms per call, now 12 ms per call.
        let r = report(vec![shape("q", 10, 10_000, 120_000), shape("new", 1, 1, 1)]);
        let limits = Limits {
            max_slowdown: Some(50.0),
            ..Limits::default()
        };
        let c = changes(&r, Some(&earlier), limits);
        assert_eq!(c[0].before_ms, 10.0);
        assert!(
            !c[0].fails,
            "20% slower than the earlier replay is within 50%"
        );
        assert_eq!(c[1].slowdown_percent, None);
        assert!(!c[1].fails);
    }

    #[test]
    fn new_errors_fail_when_asked() {
        let mut s = shape("q", 4, 100, 100);
        s.errors_after = 4;
        s.first_error = Some("relation \"t\" does not exist".into());
        let r = report(vec![s]);
        assert!(!changes(&r, None, Limits::default())[0].fails);
        let limits = Limits {
            fail_on_errors: true,
            ..Limits::default()
        };
        let c = changes(&r, None, limits);
        assert_eq!(c[0].new_errors, 4);
        assert!(c[0].fails);
        let rr = ReplayReport {
            schema_version: 1,
            compared_with: "capture".into(),
            disposable: false,
            replay: r,
            changes: c,
            failed: true,
        };
        assert!(rr.text().contains("4 new errors"));
        assert!(rr.markdown().contains("replay failed"));
    }
}
