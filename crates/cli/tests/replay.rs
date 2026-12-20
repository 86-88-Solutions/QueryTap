//! `querytap-cli replay`. The tests that replay need
//! `QUERYTAP_TEST_PG=postgres://user:password@host:port/db` and psql.

use std::path::Path;
use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
        .arg("replay")
        .args(args)
        .output()
        .expect("run querytap-cli")
}

fn psql(sql: &str) {
    let url = std::env::var("QUERYTAP_TEST_PG").expect("set QUERYTAP_TEST_PG");
    let out = Command::new("psql")
        .args([&url, "-q", "-v", "ON_ERROR_STOP=1", "-c", sql])
        .output()
        .expect("run psql");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn row(ms: u64, connection: u64, statement: &str, params: &[&str]) -> serde_json::Value {
    serde_json::json!({
        "time": format!("2026-12-18T10:00:{:02}.{:03}Z", ms / 1000, ms % 1000),
        "duration_us": 1000,
        "connection": connection,
        "listener": "app",
        "statement": statement,
        "parameters": params,
        "rows": 1,
        "error": null,
        "issues": [],
    })
}

#[test]
fn a_bad_target_exits_two() {
    let dir = tempfile::tempdir().unwrap();
    let export = dir.path().join("log.json");
    std::fs::write(&export, "[]").unwrap();
    let out = cli(&[path(&export), "--target", "db:5432"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Invalid --target"));
}

#[test]
fn a_missing_export_exits_two() {
    let out = cli(&[
        "/nonexistent/log.json",
        "--target",
        "postgres://u@127.0.0.1:1/db",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Cannot read"));
}

#[test]
#[ignore = "needs QUERYTAP_TEST_PG and psql"]
fn replay_before_and_after_a_migration_fails_on_the_slower_shape() {
    psql(
        "drop table if exists qt_cli_replay;
         create table qt_cli_replay (id int primary key, a int, pad text);
         insert into qt_cli_replay select g, g % 50000, repeat('x', 100) from generate_series(1, 300000) g;
         create index qt_cli_replay_a on qt_cli_replay (a);
         analyze qt_cli_replay;",
    );
    // Sets hint bits and the visibility map, so the indexed lookups are index-only and
    // stay far faster than the full scans after the migration, even on a busy runner.
    psql("vacuum qt_cli_replay;");
    let lookup = "select count(*) from qt_cli_replay where a = $1";
    let mut rows: Vec<_> = (0..30)
        .map(|i| row(i * 10, 1 + i % 2, lookup, &[&(i * 7).to_string()]))
        .collect();
    rows.push(row(400, 1, lookup, &["***"]));
    rows.push(row(
        410,
        2,
        "insert into qt_cli_replay values (0, 0, '')",
        &[],
    ));
    let dir = tempfile::tempdir().unwrap();
    let export = dir.path().join("log.json");
    std::fs::write(&export, serde_json::to_string(&rows).unwrap()).unwrap();
    let before = dir.path().join("before.json");
    let target = std::env::var("QUERYTAP_TEST_PG").unwrap();

    let out = cli(&[
        path(&export),
        "--target",
        &target,
        "--format",
        "json",
        "--output",
        path(&before),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&before).unwrap()).unwrap();
    assert_eq!(report["replay"]["replayed"], 30, "{report:#}");
    assert_eq!(report["replay"]["skipped"], 2);
    let reasons: Vec<&str> = report["replay"]["skips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["reason"].as_str().unwrap())
        .collect();
    assert!(
        reasons.contains(&"masked") && reasons.contains(&"writes"),
        "{reasons:?}"
    );

    // The migration drops the index: every lookup becomes a full scan.
    psql("drop index qt_cli_replay_a;");
    let out = cli(&[
        path(&export),
        "--target",
        &target,
        "--compare",
        path(&before),
        "--max-slowdown",
        "100",
        "--min-time-ms",
        "0.5",
        "--format",
        "markdown",
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("replay failed"), "{stdout}");
    assert!(stdout.contains("qt_cli_replay"), "{stdout}");
    // Reads only: the insert never ran.
    psql(
        "do $$ begin if exists (select 1 from qt_cli_replay where id = 0) then raise 'insert ran'; end if; end $$;",
    );
    psql("drop table qt_cli_replay;");
}
