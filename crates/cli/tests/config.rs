//! Settings file and query log. None of these need a database: the test command never connects.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
        .arg("ci")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run querytap-cli")
}

fn dir_with(config: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("querytap.toml"), config).unwrap();
    dir
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn querytap_toml_replaces_the_flags() {
    let dir = dir_with("upstream = \"127.0.0.1:1\"\nformat = \"json\"\ncommand = [\"true\"]\n");
    let out = cli(dir.path(), &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["testExitCode"], 0);
}

#[test]
fn flags_override_the_file() {
    let dir = dir_with("upstream = \"nonsense\"\nformat = \"json\"\n");
    let out = cli(
        dir.path(),
        &[
            "--upstream",
            "127.0.0.1:1",
            "--format",
            "text",
            "--",
            "true",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("QueryTap:"));
}

#[test]
fn explicit_config_path_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ci.toml");
    fs::write(&file, "upstream = \"127.0.0.1:1\"\n").unwrap();
    let out = cli(dir.path(), &["--config", "ci.toml", "--", "true"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

#[test]
fn errors_exit_two() {
    let dir = tempfile::tempdir().unwrap();
    let out = cli(dir.path(), &["--", "true"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("No upstream"), "{}", stderr(&out));

    let out = cli(dir.path(), &["--upstream", "127.0.0.1:1"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("No test command"));

    let out = cli(dir.path(), &["--config", "missing.toml", "--", "true"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("Cannot read missing.toml"));

    let bad = dir_with("upstrem = \"x\"\n");
    let out = cli(bad.path(), &["--", "true"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("Invalid config"));

    let bad = dir_with("upstream = \"x:1\"\ntls = \"sometimes\"\n");
    let out = cli(bad.path(), &["--", "true"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("Invalid tls in config"));
}

#[test]
fn query_log_format_follows_extension_and_flag() {
    let dir = dir_with("upstream = \"127.0.0.1:1\"\n");
    let read = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();

    cli(dir.path(), &["--query-log", "q.csv", "--", "true"]);
    assert!(read("q.csv").starts_with("time,duration_us"));
    cli(dir.path(), &["--query-log", "q.md", "--", "true"]);
    assert!(read("q.md").starts_with("# QueryTap query log"));
    cli(dir.path(), &["--query-log", "q.json", "--", "true"]);
    let log: serde_json::Value = serde_json::from_str(&read("q.json")).unwrap();
    assert_eq!(log, serde_json::json!([]));
    cli(
        dir.path(),
        &[
            "--query-log",
            "q.log",
            "--query-log-format",
            "csv",
            "--",
            "true",
        ],
    );
    assert!(read("q.log").starts_with("time,duration_us"));
}

#[test]
fn unwritable_query_log_exits_two() {
    let dir = dir_with("upstream = \"127.0.0.1:1\"\n");
    let out = cli(
        dir.path(),
        &["--query-log", "no/such/dir/q.json", "--", "true"],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("Cannot write no/such/dir/q.json"));
}
