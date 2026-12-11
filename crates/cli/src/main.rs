//! Headless QueryTap: runs a test command through a capturing proxy and fails the build
//! when detection rules fire.

mod config;
mod report;
mod run;

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use querytap_detect::{Detector, Rule};
use querytap_proxy::{TlsConfig, TlsMode};
use querytap_store::Format as ExportFormat;

use report::{Collector, QueryLog};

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
    /// Settings file. Default: querytap.toml in the working directory, if there is one.
    /// Flags override the file.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Address the proxy listens on. Port 0 picks a free port. Default: 127.0.0.1:0.
    #[arg(long)]
    listen: Option<SocketAddr>,
    /// host:port of the real database.
    #[arg(long)]
    upstream: Option<String>,
    /// Rules that fail the run. Default: all rules.
    #[arg(long, value_delimiter = ',')]
    fail_on: Option<Vec<String>>,
    /// Rules to leave out of the report.
    #[arg(long, value_delimiter = ',')]
    ignore: Option<Vec<String>>,
    /// Report format. Default: text.
    #[arg(long, value_enum)]
    format: Option<Format>,
    /// Write the report to a file instead of stdout.
    #[arg(long)]
    output: Option<PathBuf>,
    /// Write every captured query to a file. The format follows the extension: .json, .csv or .md.
    #[arg(long)]
    query_log: Option<PathBuf>,
    /// Format of the query log when the extension does not say. Default: json.
    #[arg(long, value_enum)]
    query_log_format: Option<LogFormat>,
    /// How to connect to the database. Default: off.
    #[arg(long, value_enum)]
    tls: Option<Tls>,
    /// PEM file with extra trusted CA certificates.
    #[arg(long)]
    tls_ca: Option<PathBuf>,
    /// The test command, after `--`. It gets QUERYTAP_ADDR, QUERYTAP_HOST and QUERYTAP_PORT.
    #[arg(last = true)]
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

#[derive(Clone, Copy, ValueEnum)]
enum LogFormat {
    Json,
    Csv,
    Markdown,
}

fn rules(names: &[String]) -> Result<Vec<Rule>, String> {
    names
        .iter()
        .map(|n| Rule::parse(n).ok_or_else(|| format!("Unknown rule: {n}")))
        .collect()
}

/// A value from the settings file, parsed the way the flag is.
fn from_file<T: ValueEnum>(name: &str, value: Option<String>) -> Result<Option<T>, String> {
    value
        .map(|v| T::from_str(&v, true).map_err(|e| format!("Invalid {name} in config: {e}")))
        .transpose()
}

fn log_format(path: &Path, flag: Option<LogFormat>) -> LogFormat {
    flag.unwrap_or_else(|| match path.extension().and_then(|e| e.to_str()) {
        Some("csv") => LogFormat::Csv,
        Some("md" | "markdown") => LogFormat::Markdown,
        _ => LogFormat::Json,
    })
}

async fn ci(args: CiArgs) -> Result<ExitCode, String> {
    let file = config::load(args.config.as_deref())?;
    let upstream = args
        .upstream
        .or(file.upstream)
        .ok_or("No upstream. Pass --upstream or set upstream in querytap.toml.")?;
    let listen = match (args.listen, file.listen) {
        (Some(a), _) => a,
        (None, Some(a)) => a
            .parse()
            .map_err(|e| format!("Invalid listen in config: {e}"))?,
        (None, None) => SocketAddr::from(([127, 0, 0, 1], 0)),
    };
    let command = if args.command.is_empty() {
        file.command.unwrap_or_default()
    } else {
        args.command
    };
    if command.is_empty() {
        return Err("No test command. Pass it after -- or set command in querytap.toml.".into());
    }
    let tls = match args.tls {
        Some(t) => t,
        None => from_file("tls", file.tls)?.unwrap_or(Tls::Off),
    };
    let format = match args.format {
        Some(f) => f,
        None => from_file("format", file.format)?.unwrap_or(Format::Text),
    };
    let output = args.output.or(file.output);
    let fail_on = rules(&args.fail_on.or(file.fail_on).unwrap_or_default())?;
    let ignore = rules(&args.ignore.or(file.ignore).unwrap_or_default())?;

    let mut detector = Detector::new(file.rules);
    detector.set_tuning(file.tuning);
    let mut collector = Collector::new(detector, fail_on, ignore);
    if let Some(path) = args.query_log.or(file.query_log) {
        let flag = match args.query_log_format {
            Some(f) => Some(f),
            None => from_file("queryLogFormat", file.query_log_format)?,
        };
        let format = match log_format(&path, flag) {
            LogFormat::Json => ExportFormat::Json,
            LogFormat::Csv => ExportFormat::Csv,
            LogFormat::Markdown => ExportFormat::Markdown,
        };
        let out =
            fs::File::create(&path).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
        collector = collector.with_log(QueryLog::new(out, format)?);
    }
    let run = run::Run {
        listen,
        upstream,
        tls: TlsConfig {
            mode: match tls {
                Tls::Off => TlsMode::Off,
                Tls::NoVerify => TlsMode::NoVerify,
                Tls::Verify => TlsMode::Verify,
            },
            ca_file: args.tls_ca.or(file.tls_ca),
            ..TlsConfig::default()
        },
        command,
    };
    let report = run::run(run, collector).await.map_err(|e| e.to_string())?;
    let out = match format {
        Format::Text => report.text(),
        Format::Json => serde_json::to_string_pretty(&report).map_err(|e| e.to_string())? + "\n",
    };
    match output {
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
