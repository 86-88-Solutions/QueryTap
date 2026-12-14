use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use querytap_server::{Config, Server};

/// QueryTap as a server: runs listeners and serves what they capture over an HTTP API.
#[derive(Parser)]
#[command(name = "querytapd", version)]
struct Cli {
    /// Path to querytapd.toml.
    #[arg(short, long, env = "QUERYTAP_CONFIG")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Copy the store to a file. Safe while the server runs.
    Backup { file: PathBuf },
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("QUERYTAP_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("querytapd: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<(), String> {
    let config = Config::load(cli.config.as_deref())?;
    if let Some(Command::Backup { file }) = cli.command {
        querytap_server::backup(&config.data_dir, &file)?;
        println!("Saved a copy of the store to {}", file.display());
        return Ok(());
    }
    let server = Server::start(config).await?;
    shutdown_signal().await;
    server.shutdown().await;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
