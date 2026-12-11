//! Headless QueryTap: runs a test command through a capturing proxy and fails the build
//! when detection rules fire.

mod report;
mod run;

use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use querytap_detect::{Detector, Rule, Rules, Tuning};
use querytap_proxy::{TlsConfig, TlsMode};
use serde::Deserialize;

use report::Collector;

#[derive(Parser)]
#[command(name = "querytap-cli", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Capture the database traffic of a test command and report detection rule findings.
    ///
    /// Exit code 0: no failing findings. 1: rules fired or the test command failed.
    /// 2: QueryTap could not run.
    Ci(CiArgs),
}

#[derive(Parser)]
struct CiArgs {
    /// Address the proxy listens on. Port 0 picks a free port.
    #[arg(long, default_value = "127.0.0.1:0")]
    listen: SocketAddr,
    /// host:port of the real database.
    #[arg(long)]
    upstream: String,
    /// JSON file with `rules` and `tuning`, in the same shape as the app settings.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Rules that fail the run. Default: all rules.
    #[arg(long, value_delimiter = ',')]
    fail_on: Vec<String>,
    /// Rules to leave out of the report.
    #[arg(long, value_delimiter = ',')]
    ignore: Vec<String>,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    /// Write the report to a file instead of stdout.
    #[arg(long)]
    output: Option<PathBuf>,
    /// How to connect to the database.
    #[arg(long, value_enum, default_value = "off")]
    tls: Tls,
    /// PEM file with extra trusted CA certificates.
    #[arg(long)]
    tls_ca: Option<PathBuf>,
    /// The test command, after `--`. It gets QUERYTAP_ADDR, QUERYTAP_HOST and QUERYTAP_PORT.
    #[arg(last = true, required = true, num_args = 1..)]
    command: Vec<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
enum Tls {
    Off,
    NoVerify,
    Verify,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Config {
    rules: Rules,
    tuning: Tuning,
}

fn rules(names: &[String]) -> Result<Vec<Rule>, String> {
    names
        .iter()
        .map(|n| Rule::parse(n).ok_or_else(|| format!("Unknown rule: {n}")))
        .collect()
}

fn config(path: Option<&PathBuf>) -> Result<Config, String> {
    let Some(path) = path else {
        return Ok(Config::default());
    };
    let text =
        fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("Invalid config {}: {e}", path.display()))
}

async fn ci(args: CiArgs) -> Result<ExitCode, String> {
    let config = config(args.config.as_ref())?;
    let mut detector = Detector::new(config.rules);
    detector.set_tuning(config.tuning);
    let collector = Collector::new(detector, rules(&args.fail_on)?, rules(&args.ignore)?);
    let run = run::Run {
        listen: args.listen,
        upstream: args.upstream,
        tls: TlsConfig {
            mode: match args.tls {
                Tls::Off => TlsMode::Off,
                Tls::NoVerify => TlsMode::NoVerify,
                Tls::Verify => TlsMode::Verify,
            },
            ca_file: args.tls_ca,
            ..TlsConfig::default()
        },
        command: args.command,
    };
    let report = run::run(run, collector).await.map_err(|e| e.to_string())?;
    let out = match args.format {
        Format::Text => report.text(),
        Format::Json => serde_json::to_string_pretty(&report).map_err(|e| e.to_string())? + "\n",
    };
    match args.output {
        Some(path) => {
            fs::write(&path, out).map_err(|e| format!("Cannot write {}: {e}", path.display()))?
        }
        None => print!("{out}"),
    }
    let command_failed = report.test_exit_code != Some(0);
    Ok(if report.failed() || command_failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

#[tokio::main]
async fn main() -> ExitCode {
    let Cmd::Ci(args) = Cli::parse().command;
    match ci(args).await {
        Ok(code) => code,
        Err(message) => {
            eprintln!("querytap-cli: {message}");
            ExitCode::from(2)
        }
    }
}
