use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use querytap_server::{Config, Server, auth};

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
    /// Manage API tokens. Safe while the server runs.
    #[command(subcommand)]
    Token(TokenCommand),
}

#[derive(Subcommand)]
enum TokenCommand {
    /// Create a token and print it once.
    Create {
        #[arg(long)]
        name: String,
        /// viewer, operator or admin.
        #[arg(long, default_value = "viewer")]
        role: String,
        /// Days until the token stops working. Never, if left out.
        #[arg(long)]
        expires_days: Option<u32>,
    },
    /// List tokens. Their values are never shown again.
    List,
    /// Revoke a token by its id.
    Revoke { id: i64 },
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
    match cli.command {
        Some(Command::Backup { file }) => {
            querytap_server::backup(&config.data_dir, &file)?;
            println!("Saved a copy of the store to {}", file.display());
            return Ok(());
        }
        Some(Command::Token(command)) => return token(&config, command),
        None => {}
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

fn token(config: &Config, command: TokenCommand) -> Result<(), String> {
    std::fs::create_dir_all(&config.data_dir).map_err(|e| e.to_string())?;
    let store = querytap_store::Store::open(&config.data_dir.join("captures.db"))
        .map_err(|e| e.to_string())?;
    let now = querytap_core::now_ms();
    match command {
        TokenCommand::Create {
            name,
            role,
            expires_days,
        } => {
            let role = auth::Role::parse(&role)?;
            let (token, record) = auth::create(&store, &name, role, expires_days, now)?;
            let detail = format!("{} ({})", record.name, record.role);
            store
                .audit(now, "querytapd token", "token.create", &detail, None)
                .map_err(|e| e.to_string())?;
            println!("{token}");
            eprintln!("Token {} created. It is shown only this once.", record.id);
        }
        TokenCommand::List => {
            for t in store.tokens().map_err(|e| e.to_string())? {
                let expires = t.expires_at_ms.map_or("never".into(), |ms| {
                    format!("in {} days", ms.saturating_sub(now) / 86_400_000)
                });
                println!("{}\t{}\t{}\texpires {expires}", t.id, t.role, t.name);
            }
        }
        TokenCommand::Revoke { id } => {
            if !store.revoke_token(id).map_err(|e| e.to_string())? {
                return Err(format!("No token has id {id}."));
            }
            store
                .audit(
                    now,
                    "querytapd token",
                    "token.revoke",
                    &format!("token {id}"),
                    None,
                )
                .map_err(|e| e.to_string())?;
            println!("Revoked token {id}.");
        }
    }
    Ok(())
}
