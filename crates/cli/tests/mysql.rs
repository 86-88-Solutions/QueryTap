//! Needs a MySQL server and the mysql client: `QUERYTAP_TEST_MYSQL=mysql://user:password@host:port/`.

use std::process::{Command, Output};

fn cli(args: &[&str], sql: &str) -> Output {
    let url = std::env::var("QUERYTAP_TEST_MYSQL").expect("set QUERYTAP_TEST_MYSQL");
    let rest = url.strip_prefix("mysql://").expect("mysql:// URL");
    let (auth, rest) = rest.split_once('@').expect("user:password@");
    let (user, password) = auth.split_once(':').expect("user:password");
    let addr = rest.trim_end_matches('/');
    let script = format!(
        "mysql --protocol=tcp --get-server-public-key -h \"$QUERYTAP_HOST\" -P \"$QUERYTAP_PORT\" -u {user} -e \"{sql}\" mysql"
    );
    Command::new(env!("CARGO_BIN_EXE_querytap-cli"))
        .args(["ci", "--engine", "mysql", "--upstream", addr])
        .args(args)
        .args(["--", "sh", "-c", &script])
        .env("MYSQL_PWD", password)
        .output()
        .expect("run querytap-cli")
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).expect("JSON report")
}

#[test]
#[ignore = "needs QUERYTAP_TEST_MYSQL and the mysql client"]
fn captures_mysql_queries() {
    // The mysql client sends `select @@version_comment limit 1` on connect.
    let out = cli(
        &["--format", "json", "--ignore", "limit_without_order"],
        "select 1",
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let report = json(&out);
    assert_eq!(report["testExitCode"], 0);
    assert!(report["queries"].as_u64().unwrap() >= 1);
}

#[test]
#[ignore = "needs QUERYTAP_TEST_MYSQL and the mysql client"]
fn firing_rule_on_mysql_exits_one() {
    let out = cli(&["--format", "json"], "select * from mysql.db");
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
