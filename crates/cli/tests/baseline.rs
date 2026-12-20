//! `--baseline` and `--write-baseline`. The tests that capture queries need
//! `QUERYTAP_TEST_PG=postgres://user:password@host:port/db` and psql.

use std::path::Path;
use std::process::{Command, Output};

fn cli_true(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
        .args(["ci", "--upstream", "127.0.0.1:1"])
        .args(args)
        .args(["--", "true"])
        .output()
        .expect("run querytap-cli")
}

fn cli_pg(args: &[&str], statements: &[&str]) -> Output {
    let url = std::env::var("QUERYTAP_TEST_PG").expect("set QUERYTAP_TEST_PG");
    let rest = url.strip_prefix("postgres://").expect("postgres:// URL");
    let (auth, rest) = rest.split_once('@').expect("user:password@");
    let (user, password) = auth.split_once(':').expect("user:password");
    let (addr, database) = rest.split_once('/').unwrap_or((rest, "postgres"));
    let commands: String = statements.iter().map(|s| format!(" -c \"{s}\"")).collect();
    let script = format!(
        "PGHOST=$QUERYTAP_HOST PGPORT=$QUERYTAP_PORT PGUSER={user} PGDATABASE={database} psql -q{commands}"
    );
    // slow_query is left out because a cold CI database can take over 200 ms on the first
    // query. These tests check the baseline, not the slow query rule.
    Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
        .args([
            "ci",
            "--upstream",
            addr,
            "--ignore",
            "select_star,slow_query",
        ])
        .args(args)
        .args(["--", "sh", "-c", &script])
        .env("PGPASSWORD", password)
        .output()
        .expect("run querytap-cli")
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn missing_baseline_warns_and_passes() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("none.json");
    let out = cli_true(&["--baseline", path(&missing), "--format", "json"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("not found"));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["baseline"]["missing"], true);
}

#[test]
fn unreadable_baseline_exits_two() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, "{ nope").unwrap();
    let out = cli_true(&["--baseline", path(&bad)]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Invalid baseline"));
}

#[test]
fn write_baseline_writes_a_versioned_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("baseline.json");
    let out = cli_true(&["--write-baseline", path(&file)]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(written["version"], 1);
    assert!(written["tests"].is_object());
}

#[test]
#[ignore = "needs QUERYTAP_TEST_PG and psql"]
fn growth_past_the_baseline_exits_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("baseline.json");
    let sql = [
        "select 1 /*test='checkout'*/",
        "select 2 /*test='checkout'*/",
        "select 3 /*test='checkout'*/",
    ];
    let out = cli_pg(&["--write-baseline", path(&file)], &sql);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(written["tests"]["checkout"]["queries"].as_u64().unwrap() >= 3);

    // Same run against the file it wrote: nothing grew.
    let out = cli_pg(&["--baseline", path(&file)], &sql);
    assert_eq!(out.status.code(), Some(0), "{out:?}");

    // A baseline with one query makes the same run grow by far more than 20%.
    std::fs::write(
        &file,
        r#"{"version": 1, "tests": {"checkout": {"queries": 1, "total_ms": 0.0}}}"#,
    )
    .unwrap();
    let out = cli_pg(&["--baseline", path(&file), "--format", "json"], &sql);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let change = &report["baseline"]["changes"][0];
    assert_eq!(change["test"], "checkout");
    assert_eq!(change["oldQueries"], 1);
    assert_eq!(change["fails"], true);
}

#[test]
#[ignore = "needs QUERYTAP_TEST_PG and psql"]
fn a_shape_with_double_the_calls_fails_and_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("baseline.json");
    let before = [
        "select 1 from pg_class where oid = 1",
        "select 1 from pg_class where oid = 2",
    ];
    let out = cli_pg(&["--write-baseline", path(&file)], &before);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(written["shapes"].is_object(), "{written}");

    let after = [
        "select 1 from pg_class where oid = 1",
        "select 1 from pg_class where oid = 2",
        "select 1 from pg_class where oid = 3",
        "select 1 from pg_class where oid = 4",
    ];
    let out = cli_pg(&["--baseline", path(&file), "--format", "json"], &after);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let shape = &report["baseline"]["shapes"][0];
    assert!(
        shape["fingerprint"].as_str().unwrap().contains("pg_class"),
        "{shape}"
    );
    assert_eq!(shape["oldQueries"], 2);
    assert_eq!(shape["newQueries"], 4);
    assert_eq!(shape["fails"], true);
    let top = &report["groups"][0];
    assert!(
        top["fingerprint"].as_str().unwrap().contains("pg_class"),
        "{top}"
    );
    assert_eq!(top["calls"], 4);

    let out = cli_pg(&["--baseline", path(&file), "--format", "markdown"], &after);
    let md = String::from_utf8_lossy(&out.stdout);
    assert!(md.contains("## Top query groups"), "{md}");
    assert!(md.contains("pg_class"), "{md}");
}
