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

const CLEAN: &str = "select name from sys.databases where database_id = 1";
const STAR: &str = "select * from sys.databases where database_id = 1";

fn servers() -> Vec<String> {
    let urls = std::env::var("QUERYTAP_TEST_SQLSERVER").expect("set QUERYTAP_TEST_SQLSERVER");
    urls.split(',').map(str::to_owned).collect()
}

fn cli(url: &str, dir: &Path, args: &[&str], sql: &[&str]) -> Output {
    let rest = url.strip_prefix("sqlserver://").expect("sqlserver:// URL");
    let (login, addr) = rest.rsplit_once('@').expect("user:password@");
    let (user, password) = login.split_once(':').expect("user:password");
    std::fs::write(
        dir.join("querytap.toml"),
        "engine = \"sqlserver\"\ntls = \"no-verify\"\nformat = \"json\"\n",
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
        .current_dir(dir)
        .args(["ci", "--upstream", addr.trim_end_matches('/')])
        .args(args)
        .args(["--", "python3", "-c", CLIENT])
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
