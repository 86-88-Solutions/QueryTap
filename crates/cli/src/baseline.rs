//! Baseline compare: per-test query count and time, saved from one run and checked in the next.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const BASELINE_VERSION: u32 = 1;

/// Test name for queries that carry no `test` key in a SQL comment.
pub const UNTAGGED: &str = "(untagged)";

/// What one test did during a run. Time is kept in microseconds until it is written out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TestStats {
    pub queries: u64,
    pub total_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub queries: u64,
    pub total_ms: f64,
}

/// The baseline file. `BTreeMap` keeps keys sorted so the file diffs cleanly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Baseline {
    pub version: u32,
    pub tests: BTreeMap<String, Entry>,
}

impl Baseline {
    pub fn from_stats(stats: &BTreeMap<String, TestStats>) -> Self {
        let tests = stats
            .iter()
            .map(|(name, s)| {
                let ms = (s.total_us as f64 / 100.0).round() / 10.0;
                (
                    name.clone(),
                    Entry {
                        queries: s.queries,
                        total_ms: ms,
                    },
                )
            })
            .collect();
        Self {
            version: BASELINE_VERSION,
            tests,
        }
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())? + "\n";
        fs::write(path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
    }

    /// `Ok(None)` when the file does not exist. A file that exists but is unusable is an error.
    pub fn read(path: &Path) -> Result<Option<Self>, String> {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
        };
        let baseline: Self = serde_json::from_str(&text)
            .map_err(|e| format!("Invalid baseline {}: {e}", path.display()))?;
        if baseline.version != BASELINE_VERSION {
            return Err(format!(
                "Baseline {} has version {}, this QueryTap reads version {BASELINE_VERSION}.",
                path.display(),
                baseline.version
            ));
        }
        Ok(Some(baseline))
    }
}

/// The test name in a SQL comment such as `/*test='checkout works',route='/cart'*/`.
/// Values may be single quoted, double quoted or bare.
pub fn test_name(sql: &str) -> String {
    let mut rest = sql;
    while let Some(start) = rest.find("/*") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("*/") else { break };
        if let Some(name) = test_key(&after[..end]) {
            return name;
        }
        rest = &after[end + 2..];
    }
    UNTAGGED.to_owned()
}

fn test_key(comment: &str) -> Option<String> {
    let mut s = comment;
    loop {
        s = s.trim_start_matches([' ', ',', '\n', '\t']);
        let eq = s.find('=')?;
        let key = s[..eq].trim();
        let value = s[eq + 1..].trim_start();
        let (val, tail) = match value.chars().next()? {
            q @ ('\'' | '"') => {
                let inner = &value[1..];
                let close = inner.find(q)?;
                (&inner[..close], &inner[close + 1..])
            }
            _ => {
                let close = value.find(',').unwrap_or(value.len());
                (value[..close].trim(), &value[close..])
            }
        };
        if key == "test" && !val.is_empty() {
            return Some(val.to_owned());
        }
        s = tail;
    }
}

/// Limits for the compare. Growth is in percent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub max_query_growth: f64,
    pub max_time_growth: f64,
    pub min_time_ms: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_query_growth: 20.0,
            max_time_growth: 50.0,
            min_time_ms: 50.0,
        }
    }
}

/// A test that used more queries or more time than in the baseline.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub test: String,
    pub old_queries: u64,
    pub new_queries: u64,
    /// Null when the baseline had no queries for the test.
    pub query_growth_percent: Option<f64>,
    pub old_ms: f64,
    pub new_ms: f64,
    /// Null when the baseline had no time for the test.
    pub time_growth_percent: Option<f64>,
    /// Whether this change is past a limit.
    pub fails: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub file: String,
    /// The baseline file was not there, so nothing was compared.
    pub missing: bool,
    pub limits: LimitsOut,
    pub changes: Vec<Change>,
    /// Tests that are not in the baseline. They never fail the run.
    pub new_tests: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitsOut {
    pub max_query_growth: f64,
    pub max_time_growth: f64,
    pub min_time_ms: f64,
}

impl From<Limits> for LimitsOut {
    fn from(l: Limits) -> Self {
        Self {
            max_query_growth: l.max_query_growth,
            max_time_growth: l.max_time_growth,
            min_time_ms: l.min_time_ms,
        }
    }
}

fn growth(old: f64, new: f64) -> Option<f64> {
    (old > 0.0).then(|| ((new - old) / old * 1000.0).round() / 10.0)
}

impl Comparison {
    pub fn missing(file: &Path, limits: Limits) -> Self {
        Self {
            file: file.display().to_string(),
            missing: true,
            limits: limits.into(),
            changes: Vec::new(),
            new_tests: Vec::new(),
        }
    }

    pub fn failed(&self) -> bool {
        self.changes.iter().any(|c| c.fails)
    }

    pub fn text(&self) -> String {
        if self.missing {
            return format!("Baseline: {} not found, nothing to compare.\n", self.file);
        }
        let failing = self.changes.iter().filter(|c| c.fails).count();
        let mut out = format!(
            "Baseline: {} tests grew, {} past a limit (limits: queries +{}%, time +{}% and {} ms)\n",
            self.changes.len(),
            failing,
            self.limits.max_query_growth,
            self.limits.max_time_growth,
            self.limits.min_time_ms
        );
        for c in &self.changes {
            let mark = if c.fails { "FAIL" } else { "note" };
            out += &format!(
                "\n[{mark}] {}\n  Queries: {} -> {} ({})\n  Time: {:.1} ms -> {:.1} ms ({})\n",
                c.test,
                c.old_queries,
                c.new_queries,
                percent(c.query_growth_percent),
                c.old_ms,
                c.new_ms,
                percent(c.time_growth_percent)
            );
        }
        if !self.new_tests.is_empty() {
            out += &format!(
                "\nNew since the baseline, not compared: {}\n",
                self.new_tests.join(", ")
            );
        }
        out
    }
}

fn percent(p: Option<f64>) -> String {
    p.map_or("new".to_owned(), |p| format!("{p:+.1}%"))
}

/// Compares this run with the baseline, test by test.
pub fn compare(file: &Path, baseline: &Baseline, current: &Baseline, limits: Limits) -> Comparison {
    let mut changes = Vec::new();
    let mut new_tests = Vec::new();
    for (test, new) in &current.tests {
        let Some(old) = baseline.tests.get(test) else {
            new_tests.push(test.clone());
            continue;
        };
        if new.queries <= old.queries && new.total_ms <= old.total_ms {
            continue;
        }
        let query_growth = growth(old.queries as f64, new.queries as f64);
        let time_growth = growth(old.total_ms, new.total_ms);
        // No baseline value to divide by: any growth counts as past the limit.
        let queries_fail =
            new.queries > old.queries && query_growth.is_none_or(|g| g > limits.max_query_growth);
        let time_fail = new.total_ms - old.total_ms >= limits.min_time_ms
            && time_growth.is_none_or(|g| g > limits.max_time_growth);
        changes.push(Change {
            test: test.clone(),
            old_queries: old.queries,
            new_queries: new.queries,
            query_growth_percent: query_growth,
            old_ms: old.total_ms,
            new_ms: new.total_ms,
            time_growth_percent: time_growth,
            fails: queries_fail || time_fail,
        });
    }
    Comparison {
        file: file.display().to_string(),
        missing: false,
        limits: limits.into(),
        changes,
        new_tests,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bl(tests: &[(&str, u64, f64)]) -> Baseline {
        Baseline {
            version: BASELINE_VERSION,
            tests: tests
                .iter()
                .map(|(n, q, ms)| {
                    (
                        (*n).to_owned(),
                        Entry {
                            queries: *q,
                            total_ms: *ms,
                        },
                    )
                })
                .collect(),
        }
    }

    fn run(old: &[(&str, u64, f64)], new: &[(&str, u64, f64)]) -> Comparison {
        compare(Path::new("b.json"), &bl(old), &bl(new), Limits::default())
    }

    #[test]
    fn query_growth_past_the_limit_fails() {
        let c = run(&[("a", 10, 10.0)], &[("a", 13, 10.0)]);
        assert!(c.failed());
        assert_eq!(c.changes[0].query_growth_percent, Some(30.0));
    }

    #[test]
    fn query_growth_within_the_limit_is_noted_only() {
        let c = run(&[("a", 10, 10.0)], &[("a", 12, 10.0)]);
        assert!(!c.failed());
        assert_eq!(c.changes.len(), 1);
    }

    #[test]
    fn time_growth_needs_the_absolute_floor() {
        // +200% but only 20 ms more: under the 50 ms floor.
        let c = run(&[("a", 5, 10.0)], &[("a", 5, 30.0)]);
        assert!(!c.failed());
        // +100% and 100 ms more.
        let c = run(&[("a", 5, 100.0)], &[("a", 5, 200.0)]);
        assert!(c.failed());
    }

    #[test]
    fn time_growth_under_the_percent_limit_passes() {
        let c = run(&[("a", 5, 1000.0)], &[("a", 5, 1200.0)]);
        assert!(!c.failed());
    }

    #[test]
    fn shrinking_or_equal_tests_are_not_listed() {
        let c = run(
            &[("a", 10, 10.0), ("b", 4, 4.0)],
            &[("a", 9, 9.0), ("b", 4, 4.0)],
        );
        assert!(c.changes.is_empty() && !c.failed());
    }

    #[test]
    fn new_tests_are_listed_and_never_fail() {
        let c = run(&[("a", 1, 1.0)], &[("a", 1, 1.0), ("b", 500, 900.0)]);
        assert_eq!(c.new_tests, ["b"]);
        assert!(!c.failed());
        assert!(c.text().contains("New since the baseline, not compared: b"));
    }

    #[test]
    fn custom_limits_apply() {
        let limits = Limits {
            max_query_growth: 5.0,
            ..Limits::default()
        };
        let c = compare(
            Path::new("b.json"),
            &bl(&[("a", 100, 1.0)]),
            &bl(&[("a", 110, 1.0)]),
            limits,
        );
        assert!(c.failed());
    }

    #[test]
    fn missing_file_is_not_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("none.json");
        assert_eq!(Baseline::read(&path).unwrap(), None);
        let c = Comparison::missing(&path, Limits::default());
        assert!(!c.failed());
        assert!(c.text().contains("not found"));
    }

    #[test]
    fn file_round_trips_with_sorted_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.json");
        let b = bl(&[("zeta", 2, 1.5), ("alpha", 1, 0.5)]);
        b.write(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.find("alpha").unwrap() < text.find("zeta").unwrap());
        assert!(text.contains("\"version\": 1"));
        assert_eq!(Baseline::read(&path).unwrap(), Some(b));
    }

    #[test]
    fn unknown_version_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.json");
        fs::write(&path, r#"{"version": 9, "tests": {}}"#).unwrap();
        assert!(Baseline::read(&path).unwrap_err().contains("version 9"));
    }

    #[test]
    fn test_name_comes_from_the_sql_comment() {
        assert_eq!(
            test_name("select 1 /*route='/x',test='checkout works'*/"),
            "checkout works"
        );
        assert_eq!(test_name("/* test=login */ select 1"), "login");
        assert_eq!(test_name("/* other */ /*test=\"b\"*/ select 1"), "b");
        assert_eq!(test_name("select 1"), UNTAGGED);
        assert_eq!(test_name("select 1 /*route='/x'*/"), UNTAGGED);
    }
}
