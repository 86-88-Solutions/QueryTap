//! Needs SQL Server and the mssql-python package:
//! `QUERYTAP_TEST_SQLSERVER=sqlserver://user:password@host:port`, more than one with commas.

use std::path::Path;
use std::process::{Command, Output};

/// Runs each argument as a statement. The driver encrypts, as SQL Server drivers do by default.
const CLIENT: &str = r#"
import os, sys, mssql_python
c = mssql_python.connect(
    f"Server={os.environ['QUERYTAP_HOST']},{os.environ['QUERYTAP_PORT']};Database=master;"
    f"UID={os.environ['DB_USER']};PWD={os.environ['DB_PASSWORD']};TrustServerCertificate=yes")
for sql in sys.argv[1:]:
    c.cursor().execute(sql).fetchall()
c.close()
"#;

/// Sends values of many types, a write and a procedure call.
const PARAMETERS: &str = r#"
import os, datetime, decimal, uuid, mssql_python
c = mssql_python.connect(
    f"Server={os.environ['QUERYTAP_HOST']},{os.environ['QUERYTAP_PORT']};Database=tempdb;"
    f"UID={os.environ['DB_USER']};PWD={os.environ['DB_PASSWORD']};TrustServerCertificate=yes")
cur = c.cursor()
for kind, value in [
    ("int", 5), ("bigint", 2**60), ("bit", True), ("float", 1.5e-7),
    ("decimal(9, 2)", decimal.Decimal("-12.34")), ("nvarchar(50)", "it's \u4f60\u597d @p1"),
    ("date", datetime.date(2026, 12, 18)), ("datetime2", datetime.datetime(2026, 12, 18, 10, 0, 1, 250000)),
    ("time", datetime.time(10, 0, 1)), ("varbinary(20)", b"\x00\x01'"), ("uniqueidentifier", uuid.UUID(int=7)),
]:
    sql = f"select 1 as found from (select cast(? as {kind}) v) t where v = ?"
    assert len(cur.execute(sql, (value, value)).fetchall()) == 1, kind
cur.execute("create table #t (id int)")
cur.execute("insert into #t values (?)", (5,))
cur.execute("exec sp_server_info ?", (1,)).fetchall()
c.commit()
c.close()
"#;

const CLEAN: &str = "select name from sys.databases where database_id = 1";
const STAR: &str = "select * from sys.databases where database_id = 1";

fn servers() -> Vec<String> {
    let urls = std::env::var("QUERYTAP_TEST_SQLSERVER").expect("set QUERYTAP_TEST_SQLSERVER");
    urls.split(',').map(str::to_owned).collect()
}

fn cli(url: &str, dir: &Path, args: &[&str], sql: &[&str]) -> Output {
    ci(url, dir, args, CLIENT, sql)
}

fn ci(url: &str, dir: &Path, args: &[&str], client: &str, sql: &[&str]) -> Output {
    let rest = url.strip_prefix("sqlserver://").expect("sqlserver:// URL");
    let (login, addr) = rest.rsplit_once('@').expect("user:password@");
    let (user, password) = login.split_once(':').expect("user:password");
    // A cold CI database can take over 200 ms on the first query.
    std::fs::write(
        dir.join("querytap.toml"),
        "engine = \"sqlserver\"\ntls = \"no-verify\"\nformat = \"json\"\n\
         [rules]\nslowQueryMs = 10000\n",
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
        .current_dir(dir)
        .args(["ci", "--upstream", addr.trim_end_matches('/')])
        .args(args)
        .args(["--", "python3", "-c", client])
        .args(sql)
        .env("DB_USER", user)
        .env("DB_PASSWORD", password)
        .output()
        .expect("run querytap-cli")
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("no JSON report: {out:?}"))
}

#[test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER and mssql-python"]
fn a_new_issue_fails_the_run() {
    for url in servers() {
        let dir = tempfile::tempdir().unwrap();
        let out = cli(&url, dir.path(), &["--query-log", "log.json"], &[CLEAN]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(json(&out)["testExitCode"], 0);
        let log = std::fs::read_to_string(dir.path().join("log.json")).unwrap();
        assert!(log.contains(CLEAN), "{log}");

        let out = cli(&url, dir.path(), &[], &[CLEAN, STAR]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let report = json(&out);
        assert!(
            report["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["rule"] == "select_star" && f["fails"] == true),
            "{report}"
        );
    }
}

#[test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER and mssql-python"]
fn more_queries_than_the_baseline_fail_the_run() {
    for url in servers() {
        let dir = tempfile::tempdir().unwrap();
        let limits = ["--baseline", "b.json", "--fail-on", "select_star"];
        let out = cli(&url, dir.path(), &["--write-baseline", "b.json"], &[CLEAN]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let slow = ["--max-time-growth", "100000"];
        let args = [&limits[..], &slow].concat();
        let out = cli(&url, dir.path(), &args, &[CLEAN]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let out = cli(&url, dir.path(), &args, &[CLEAN; 6]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
    }
}

#[test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER and mssql-python"]
fn replays_what_a_driver_sent() {
    for url in servers() {
        let dir = tempfile::tempdir().unwrap();
        let args = ["--query-log", "log.json"];
        let out = ci(&url, dir.path(), &args, PARAMETERS, &[]);
        assert_eq!(json(&out)["testExitCode"], 0, "{out:?}");

        let (login, address) = url.rsplit_once('@').unwrap();
        let (login, password) = login.rsplit_once(':').unwrap();
        let target = format!("{login}@{}/tempdb", address.trim_end_matches('/'));
        let replay = |more: &[&str]| {
            let out = Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
                .current_dir(dir.path())
                .args([
                    "replay", "log.json", "--target", &target, "--format", "json",
                ])
                .args(["--fail-on-errors", "--tls", "no-verify"])
                .args(more)
                .env("QUERYTAP_TARGET_PASSWORD", password)
                .output()
                .expect("run querytap-cli");
            assert_eq!(out.status.code(), Some(0), "{}", json(&out));
            json(&out)["replay"].clone()
        };
        for (more, sent) in [(&[][..], 11), (&["--disposable"], 14)] {
            let report = replay(more);
            let shapes = report["shapes"].as_array().unwrap();
            assert!(report["replayed"].as_u64().unwrap() >= sent, "{report}");
            let same = |s: &serde_json::Value| s["rowDifferences"] == 0 && s["errorsAfter"] == 0;
            assert!(shapes.iter().all(same), "{report}");
        }
    }
}
