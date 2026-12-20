//! `--encrypt`: reports and query logs written as AES-256 ZIPs.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Output};

const PASSWORD: &str = "correct horse battery";

fn ci(args: &[&str], password: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_querytap-cli"));
    command
        .args(["ci", "--upstream", "127.0.0.1:1"])
        .args(args)
        .args(["--", "true"])
        .env_remove("QUERYTAP_EXPORT_PASSWORD");
    if let Some(password) = password {
        command.env("QUERYTAP_EXPORT_PASSWORD", password);
    }
    command.output().expect("run querytap-cli")
}

fn unzip(path: &Path, password: &str) -> Result<(String, String), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut entry = zip
        .by_index_decrypt(0, password.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut text = String::new();
    entry.read_to_string(&mut text).map_err(|e| e.to_string())?;
    Ok((entry.name().unwrap().to_string(), text))
}

#[test]
fn writes_the_report_and_query_log_as_encrypted_zips() {
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("report.json");
    let log = dir.path().join("queries.csv");
    let out = ci(
        &[
            "--format",
            "json",
            "--output",
            report.to_str().unwrap(),
            "--query-log",
            log.to_str().unwrap(),
            "--encrypt",
        ],
        Some(PASSWORD),
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        !report.exists() && !log.exists(),
        "plain files were written"
    );

    let (name, text) = unzip(&dir.path().join("report.json.zip"), PASSWORD).unwrap();
    assert_eq!(name, "report.json");
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["testExitCode"], 0, "{report}");
    let (name, text) = unzip(&dir.path().join("queries.csv.zip"), PASSWORD).unwrap();
    assert_eq!(name, "queries.csv");
    assert!(text.starts_with("time,duration_us,"), "{text}");

    assert!(unzip(&dir.path().join("report.json.zip"), "the wrong password").is_err());
}

#[test]
fn encrypt_needs_a_password_and_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("report.json");
    let output = ["--output", report.to_str().unwrap(), "--encrypt"];

    let out = ci(&output, None);
    assert_ne!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stderr).contains("QUERYTAP_EXPORT_PASSWORD"));

    let out = ci(&output, Some("short"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("at least 12 characters"));

    let out = ci(&["--encrypt"], Some(PASSWORD));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--output"));
    assert!(!dir.path().join("report.json.zip").exists());
}
