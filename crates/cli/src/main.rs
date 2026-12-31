//! Headless QueryTap: runs a test command through a capturing proxy and fails the build
//! when detection rules fire.

mod baseline;
mod config;
mod replay;
mod report;
mod run;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use querytap_detect::{Detector, Rule};
use querytap_proxy::{Engine, TlsConfig, TlsMode};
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
    /// Exit code 0: no failing findings. 1: rules fired, a test grew past the baseline limits or the test command failed.
    /// 2: QueryTap could not run.
    Ci(Box<CiArgs>),
    /// Send the queries of a JSON query log export to a database again and compare the time per
    /// query shape with the capture, or with an earlier replay report.
    ///
    /// Reads only, unless --disposable is set. Statements with masked values are skipped and
    /// counted. Exit code 0: no shape past the limits. 1: a shape got slower than --max-slowdown
    /// or, with --fail-on-errors, returned new errors. 2: QueryTap could not run.
    Replay(ReplayArgs),
}

#[derive(Parser)]
struct ReplayArgs {
    /// JSON export from the query log, or from `querytap-cli ci --query-log`.
    export: PathBuf,
    /// Database to replay against: postgres://user@host:port/database or
    /// mysql://user@host:port/database. The password comes from QUERYTAP_TARGET_PASSWORD when
    /// the URL has none.
    #[arg(long)]
    target: String,
    /// The target may be changed: statements that write are sent too. Use only on a throwaway
    /// database.
    #[arg(long)]
    disposable: bool,
    /// fast sends each connection's statements back to back. original keeps the captured gaps.
    #[arg(long, value_enum, default_value = "fast")]
    pace: PaceArg,
    /// Percent slower per call that fails the run. Without it, time never fails the run.
    #[arg(long)]
    max_slowdown: Option<f64>,
    /// A shape that gets slower by less than this many milliseconds per call never fails the run.
    #[arg(long, default_value_t = 1.0)]
    min_time_ms: f64,
    /// Fail when a shape returns errors it did not return before.
    #[arg(long)]
    fail_on_errors: bool,
    /// An earlier replay report, written with --format json, to compare with instead of the
    /// captured times. Replay before and after a migration on the same machine for a fair compare.
    #[arg(long)]
    compare: Option<PathBuf>,
    /// Report format.
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    /// Write the report to a file instead of stdout.
    #[arg(long)]
    output: Option<PathBuf>,
    /// Write files as AES-256 ZIPs (name plus .zip). The password comes from
    /// QUERYTAP_EXPORT_PASSWORD, 12 characters or more.
    #[arg(long)]
    encrypt: bool,
    /// How to connect to the database.
    #[arg(long, value_enum, default_value = "off")]
    tls: Tls,
    /// PEM file with extra trusted CA certificates.
    #[arg(long)]
    tls_ca: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum)]
enum PaceArg {
    Fast,
    Original,
}

#[derive(Parser)]
struct CiArgs {
    /// Settings file. Default: querytap.toml in the working directory, if there is one.
    /// Flags override the file.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Database engine of the upstream. Default: postgres.
    #[arg(long, value_enum)]
    engine: Option<EngineArg>,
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
    /// Write files as AES-256 ZIPs (name plus .zip). The password comes from
    /// QUERYTAP_EXPORT_PASSWORD, 12 characters or more.
    #[arg(long)]
    encrypt: bool,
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
    /// Compare the run with a baseline file and fail when a test grows past the limits.
    /// A missing file is a warning, not a failure.
    #[arg(long)]
    baseline: Option<PathBuf>,
    /// Write this run's queries and time per test to a baseline file.
    #[arg(long)]
    write_baseline: Option<PathBuf>,
    /// Percent more queries in a test that fails the run. Default: 20.
    #[arg(long)]
    max_query_growth: Option<f64>,
    /// Percent more time in a test that fails the run. Default: 50.
    #[arg(long)]
    max_time_growth: Option<f64>,
    /// Time growth under this many milliseconds never fails the run. Default: 50.
    #[arg(long)]
    min_time_ms: Option<f64>,
    /// A query shape with fewer extra calls than this never fails the run. Default: 2.
    #[arg(long)]
    min_shape_calls: Option<u64>,
    /// How many query groups the report lists, by total time. 0 leaves them out. Default: 10.
    #[arg(long)]
    top_groups: Option<usize>,
    /// The test command, after `--`. It gets QUERYTAP_ADDR, QUERYTAP_HOST and QUERYTAP_PORT.
    #[arg(last = true)]
    command: Vec<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum EngineArg {
    Postgres,
    /// MySQL or MariaDB.
    Mysql,
    /// Microsoft SQL Server. Test commands may connect with TLS, to a certificate made for the run.
    Sqlserver,
}

impl EngineArg {
    fn engine(self) -> Engine {
        match self {
            EngineArg::Postgres => Engine::Postgres,
            EngineArg::Mysql => Engine::MySql,
            EngineArg::Sqlserver => Engine::SqlServer,
        }
    }

    fn dialect(self) -> querytap_detect::Dialect {
        match self {
            // T-SQL has no dialect yet. Most checks read it as PostgreSQL.
            EngineArg::Postgres | EngineArg::Sqlserver => querytap_detect::Dialect::Postgres,
            EngineArg::Mysql => querytap_detect::Dialect::MySql,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
    /// GitHub flavored Markdown, for a job summary or a pull request comment.
    Markdown,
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

/// The password for --encrypt, from QUERYTAP_EXPORT_PASSWORD so it stays out of the command
/// line and shell history.
fn export_password(encrypt: bool, has_file: bool) -> Result<Option<String>, String> {
    if !encrypt {
        return Ok(None);
    }
    if !has_file {
        return Err("--encrypt needs a file to write: use --output.".into());
    }
    let password = std::env::var(PASSWORD_ENV)
        .ok()
        .filter(|p| !p.is_empty())
        .ok_or(format!(
            "--encrypt reads the password from {PASSWORD_ENV}, which is not set."
        ))?;
    querytap_store::check_export_password(&password).map_err(|e| e.to_string())?;
    Ok(Some(password))
}

const PASSWORD_ENV: &str = "QUERYTAP_EXPORT_PASSWORD";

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
    let engine = match args.engine {
        Some(e) => e,
        None => from_file("engine", file.engine)?.unwrap_or(EngineArg::Postgres),
    };
    let tls = match args.tls {
        Some(t) => t,
        None => from_file("tls", file.tls)?.unwrap_or(Tls::Off),
    };
    let format = match args.format {
        Some(f) => f,
        None => from_file("format", file.format)?.unwrap_or(Format::Text),
    };
    let output = args.output.or(file.output);
    let query_log = args.query_log.or(file.query_log);
    let password = export_password(args.encrypt, output.is_some() || query_log.is_some())?;
    let fail_on = rules(&args.fail_on.or(file.fail_on).unwrap_or_default())?;
    let ignore = rules(&args.ignore.or(file.ignore).unwrap_or_default())?;

    let defaults = baseline::Limits::default();
    let limits = baseline::Limits {
        max_query_growth: args
            .max_query_growth
            .or(file.baseline.max_query_growth)
            .unwrap_or(defaults.max_query_growth),
        max_time_growth: args
            .max_time_growth
            .or(file.baseline.max_time_growth)
            .unwrap_or(defaults.max_time_growth),
        min_time_ms: args
            .min_time_ms
            .or(file.baseline.min_time_ms)
            .unwrap_or(defaults.min_time_ms),
        min_shape_calls: args
            .min_shape_calls
            .or(file.baseline.min_shape_calls)
            .unwrap_or(defaults.min_shape_calls),
    };
    if [
        limits.max_query_growth,
        limits.max_time_growth,
        limits.min_time_ms,
    ]
    .iter()
    .any(|v| !v.is_finite() || *v < 0.0)
    {
        return Err("Baseline limits must be zero or more.".into());
    }
    // Read before the run, so a broken file fails fast.
    let previous = args
        .baseline
        .as_deref()
        .map(baseline::Baseline::read)
        .transpose()?;

    let mut detector = Detector::new(file.rules);
    detector.set_tuning(file.tuning);
    let top_groups = args
        .top_groups
        .or(file.top_groups)
        .unwrap_or(report::DEFAULT_TOP_GROUPS);
    let mut collector = Collector::new(detector, fail_on, ignore)
        .with_dialect(engine.dialect())
        .with_top_groups(top_groups);
    if let Some(path) = query_log {
        let flag = match args.query_log_format {
            Some(f) => Some(f),
            None => from_file("queryLogFormat", file.query_log_format)?,
        };
        let format = match log_format(&path, flag) {
            LogFormat::Json => ExportFormat::Json,
            LogFormat::Csv => ExportFormat::Csv,
            LogFormat::Markdown => ExportFormat::Markdown,
        };
        collector = collector.with_log(QueryLog::new(&path, format, password.as_deref())?);
    }
    let run = run::Run {
        engine: engine.engine(),
        listen,
        upstream,
        tls: TlsConfig {
            mode: tls_mode(tls),
            ca_file: args.tls_ca.or(file.tls_ca),
            ..TlsConfig::default()
        },
        command,
    };
    let mut report = run::run(run, collector).await.map_err(|e| e.to_string())?;
    let current = baseline::Baseline::from_stats(&report.test_stats, &report.shape_stats);
    if let Some(path) = args.baseline.as_deref() {
        report.baseline = Some(match previous.flatten() {
            Some(old) => baseline::compare(path, &old, &current, limits),
            None => {
                eprintln!(
                    "querytap-cli: warning: baseline {} not found, skipping the compare.",
                    path.display()
                );
                baseline::Comparison::missing(path, limits)
            }
        });
    }
    let out = match format {
        Format::Text => report.text(),
        Format::Json => serde_json::to_string_pretty(&report).map_err(|e| e.to_string())? + "\n",
        Format::Markdown => report.markdown(),
    };
    match output {
        Some(path) => {
            report::write_file(&path, out.as_bytes(), password.as_deref())?;
        }
        None => print!("{out}"),
    }
    let command_failed = report.test_exit_code != Some(0);
    if let Some(path) = &args.write_baseline {
        if command_failed {
            eprintln!(
                "querytap-cli: warning: the test command failed, so {} was not written.",
                path.display()
            );
        } else {
            current.write(path)?;
        }
    }
    Ok(if report.failed() || command_failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn tls_mode(tls: Tls) -> TlsMode {
    match tls {
        Tls::Off => TlsMode::Off,
        Tls::NoVerify => TlsMode::NoVerify,
        Tls::Verify => TlsMode::Verify,
    }
}

async fn replay(args: ReplayArgs) -> Result<ExitCode, String> {
    let zip_password = export_password(args.encrypt, args.output.is_some())?;
    let mut target = replay::parse_url(&args.target)?;
    let password = match target.password.take() {
        Some(p) => p,
        None => std::env::var(replay::PASSWORD_ENV).unwrap_or_default(),
    };
    if let Some(max) = args.max_slowdown
        && (!max.is_finite() || max < 0.0)
    {
        return Err("--max-slowdown must be zero or more.".into());
    }
    if !args.min_time_ms.is_finite() || args.min_time_ms < 0.0 {
        return Err("--min-time-ms must be zero or more.".into());
    }
    let report = replay::run(replay::Options {
        export: args.export,
        target,
        password,
        tls: TlsConfig {
            mode: tls_mode(args.tls),
            ca_file: args.tls_ca,
            ..TlsConfig::default()
        },
        pace: match args.pace {
            PaceArg::Fast => querytap_explain::replay::Pace::Fast,
            PaceArg::Original => querytap_explain::replay::Pace::Original,
        },
        disposable: args.disposable,
        limits: replay::Limits {
            max_slowdown: args.max_slowdown,
            min_time_ms: args.min_time_ms,
            fail_on_errors: args.fail_on_errors,
        },
        compare: args.compare,
    })
    .await?;
    let out = match args.format {
        Format::Text => report.text(),
        Format::Json => serde_json::to_string_pretty(&report).map_err(|e| e.to_string())? + "\n",
        Format::Markdown => report.markdown(),
    };
    match args.output {
        Some(path) => {
            report::write_file(&path, out.as_bytes(), zip_password.as_deref())?;
        }
        None => print!("{out}"),
    }
    Ok(if report.failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

#[tokio::main]
async fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Cmd::Ci(args) => ci(*args).await,
        Cmd::Replay(args) => replay(args).await,
    };
    match result {
        Ok(code) => code,
        Err(message) => {
            eprintln!("querytap-cli: {message}");
            ExitCode::from(2)
        }
    }
}
