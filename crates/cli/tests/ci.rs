//! Needs a Postgres server and psql: `QUERYTAP_TEST_PG=postgres://user:password@host:port/db`.

use std::process::{Command, Output};

fn cli(args: &[&str], command: &str) -> Output {
    let url = std::env::var("QUERYTAP_TEST_PG").expect("set QUERYTAP_TEST_PG");
    let rest = url.strip_prefix("postgres://").expect("postgres:// URL");
    let (auth, rest) = rest.split_once('@').expect("user:password@");
    let (user, password) = auth.split_once(':').expect("user:password");
    let (addr, database) = rest.split_once('/').unwrap_or((rest, "postgres"));
    let script = format!(
        "PGHOST=$QUERYTAP_HOST PGPORT=$QUERYTAP_PORT PGUSER={user} PGDATABASE={database} psql -q -c \"{command}\""
    );
    Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
        .args(["ci", "--upstream", addr])
        .args(args)
        .args(["--", "sh", "-c", &script])
        .env("PGPASSWORD", password)
        .output()
        .expect("run querytap-cli")
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).expect("JSON report")
}

#[test]
#[ignore = "needs QUERYTAP_TEST_PG and psql"]
fn clean_run_exits_zero() {
    let out = cli(&["--format", "json"], "select 1");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let report = json(&out);
    assert_eq!(report["testExitCode"], 0);
    assert!(report["queries"].as_u64().unwrap() >= 1);
    assert_eq!(report["findings"].as_array().unwrap().len(), 0);
}

#[test]
#[ignore = "needs QUERYTAP_TEST_PG and psql"]
fn firing_rule_exits_one() {
    let out = cli(&["--format", "json"], "select * from pg_class");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report = json(&out);
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == "select_star" && f["fails"] == true)
    );
}

#[test]
#[ignore = "needs QUERYTAP_TEST_PG and psql"]
fn ignored_rule_exits_zero() {
    let out = cli(
        &[
            "--format",
            "json",
            "--ignore",
            "select_star,unbounded_result",
        ],
        "select * from pg_class",
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

#[test]
#[ignore = "needs QUERYTAP_TEST_PG and psql"]
fn failing_command_is_reported_and_fails() {
    let out = cli(
        &["--format", "json"],
        "select * from missing_table_xyz limit 1",
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(json(&out)["testExitCode"], 1);
}

#[test]
fn unknown_rule_exits_two() {
    let out = Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
        .args([
            "ci",
            "--upstream",
            "127.0.0.1:1",
            "--fail-on",
            "nope",
            "--",
            "true",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Unknown rule: nope"));
}

#[test]
#[ignore = "needs QUERYTAP_TEST_PG and psql"]
fn query_log_holds_the_captured_queries() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("queries.json");
    let out = cli(
        &[
            "--query-log",
            log.to_str().unwrap(),
            "--ignore",
            "select_star",
        ],
        "select 41 + 1 as answer",
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let rows: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(log).unwrap()).unwrap();
    let hit = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["statement"] == "select 41 + 1 as answer")
        .expect("the query is in the log");
    assert_eq!(hit["rows"], 1);
    assert_eq!(hit["listener"], "ci");
}

#[test]
#[ignore = "needs QUERYTAP_TEST_PG and psql"]
fn config_file_tunes_the_rules() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("querytap.toml");
    std::fs::write(
        &file,
        "[rules]\nselectStar = false\nunboundedResult = false\n",
    )
    .unwrap();
    let out = cli(
        &["--format", "json", "--config", file.to_str().unwrap()],
        "select * from pg_class",
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(json(&out)["findings"].as_array().unwrap().len(), 0);
}
