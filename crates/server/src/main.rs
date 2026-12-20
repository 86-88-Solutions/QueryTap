use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use querytap_server::store_key::{self, Rekeyed};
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
    /// Manage the encrypted capture store.
    #[command(subcommand)]
    Store(StoreCommand),
    /// Client certificates for `[api.tls] client_auth`. Safe while the server runs.
    #[command(subcommand)]
    Cert(CertCommand),
}

#[derive(Subcommand)]
enum StoreCommand {
    /// Re-encrypt the store with a new random key. Stop the server first.
    Rekey,
    /// Overwrite the store and its key file, so nothing captured can be read again. Settings,
    /// listeners and tokens go too. Stop the server first.
    Wipe {
        /// Confirms the wipe.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum CertCommand {
    /// Sign a client certificate with the server's CA and write it to a PKCS#12 file.
    Issue {
        /// The device or person it is for.
        #[arg(long)]
        name: String,
        /// Days until it stops working.
        #[arg(long, default_value_t = 365)]
        days: u32,
        /// Where to write it. `<name>.p12` in this folder, if left out.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// List the certificates issued and revoked.
    List,
    /// Block a certificate by its serial. New connections with it fail at once.
    Revoke { serial: String },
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
        /// Days until the token stops working. 0 means never. Left out, `[api.tokens]
        /// default_days` applies (90 unless set).
        #[arg(long)]
        expires_days: Option<u32>,
    },
    /// List tokens. Their values are never shown again.
    List,
    /// Give a token a new secret and print it once. The old secret works for
    /// `[api.tokens] rotate_grace_hours` (24 unless set).
    Rotate { id: i64 },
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
            querytap_server::backup(&config, &file)?;
            println!("Saved a copy of the store to {}", file.display());
            return Ok(());
        }
        Some(Command::Token(command)) => return token(&config, command),
        Some(Command::Store(StoreCommand::Rekey)) => return rekey(&config),
        Some(Command::Store(StoreCommand::Wipe { yes })) => {
            if !yes {
                return Err(format!(
                    "This deletes every capture, setting, listener and token in {}. Stop the \
                     server, then run `querytapd store wipe --yes`.",
                    config.data_dir.display()
                ));
            }
            let env_key = querytap_server::store_key::wipe(&config)?;
            println!("Wiped the store in {}.", config.data_dir.display());
            if env_key {
                eprintln!(
                    "The key came from QUERYTAP_STORE_KEY. Set a new one before the next start, \
                     so the old key opens nothing."
                );
            }
            return Ok(());
        }
        Some(Command::Cert(command)) => return cert(&config, command),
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

fn rekey(config: &Config) -> Result<(), String> {
    match store_key::rekey(config)? {
        Rekeyed::File(file) => {
            println!(
                "Re-encrypted the store. The new key is in {}.",
                file.display()
            );
        }
        Rekeyed::Env(key) => {
            println!("{}", key.to_hex());
            eprintln!(
                "Re-encrypted the store. Put the new key above in {} before the next start.",
                store_key::ENV
            );
        }
    }
    Ok(())
}

fn token(config: &Config, command: TokenCommand) -> Result<(), String> {
    std::fs::create_dir_all(&config.data_dir).map_err(|e| e.to_string())?;
    let store = store_key::open(config)?;
    let now = querytap_core::now_ms();
    match command {
        TokenCommand::Create {
            name,
            role,
            expires_days,
        } => {
            let role = auth::Role::parse(&role)?;
            let (token, record) =
                auth::create(&store, &config.api.tokens, &name, role, expires_days, now)?;
            let detail = format!("{} ({})", record.name, record.role);
            store
                .audit(now, "querytapd token", "token.create", &detail, None)
                .map_err(|e| e.to_string())?;
            println!("{token}");
            eprintln!("Token {} created. It is shown only this once.", record.id);
        }
        TokenCommand::List => {
            println!("ID\tROLE\tNAME\tEXPIRES\tLAST USED\tFROM");
            for t in store.tokens().map_err(|e| e.to_string())? {
                println!("{}", token_line(&t, now));
            }
        }
        TokenCommand::Rotate { id } => {
            let (token, record) = auth::rotate(&store, &config.api.tokens, id, now)?;
            let detail = format!("token {id} ({})", record.name);
            store
                .audit(now, "querytapd token", "token.rotate", &detail, None)
                .map_err(|e| e.to_string())?;
            println!("{token}");
            eprintln!(
                "Token {id} has a new secret. It is shown only this once. The old one works for \
                 {} more hours.",
                config.api.tokens.rotate_grace_hours
            );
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

/// One row of `querytapd token list`, with a warning for tokens that never or soon expire.
fn token_line(t: &querytap_store::Token, now: u64) -> String {
    const DAY: u64 = 86_400_000;
    let expires = match t.expires_at_ms {
        None => "never (warning: set an expiry)".to_string(),
        Some(ms) if ms <= now => "expired".to_string(),
        Some(ms) if ms - now <= auth::EXPIRING_DAYS * DAY => {
            format!(
                "in {} days (warning: rotate soon)",
                (ms - now).div_ceil(DAY)
            )
        }
        Some(ms) => format!("in {} days", (ms - now) / DAY),
    };
    let used = t.last_used_at_ms.map_or("never".to_string(), |ms| {
        format!("{} days ago", now.saturating_sub(ms) / DAY)
    });
    let from = t.last_used_from.as_deref().unwrap_or("-");
    format!(
        "{}\t{}\t{}\t{expires}\t{used}\t{from}",
        t.id, t.role, t.name
    )
}

fn cert(config: &Config, command: CertCommand) -> Result<(), String> {
    use querytap_server::certs;
    std::fs::create_dir_all(&config.data_dir).map_err(|e| e.to_string())?;
    let store = store_key::open(config)?;
    let now = querytap_core::now_ms();
    match command {
        CertCommand::Issue { name, days, out } => {
            let password = std::env::var("QUERYTAP_CERT_PASSWORD").ok();
            let issued = certs::issue(&config.data_dir, &store, &name, days, out, password, now)?;
            println!("{}", issued.file.display());
            eprintln!(
                "Certificate for {} written, serial {}. It lasts {days} days.",
                issued.name, issued.serial
            );
            if let Some(password) = issued.generated_password {
                eprintln!("File password, shown only this once: {password}");
            }
        }
        CertCommand::List => {
            const DAY: u64 = 86_400_000;
            println!("SERIAL\tNAME\tSTATUS");
            for c in store.client_certs().map_err(|e| e.to_string())? {
                let status = match (c.revoked_at_ms, c.expires_at_ms) {
                    (Some(_), _) => "revoked".to_string(),
                    (None, Some(e)) if e <= now => "expired".to_string(),
                    (None, Some(e)) => format!("expires in {} days", (e - now) / DAY),
                    (None, None) => "-".to_string(),
                };
                println!("{}\t{}\t{status}", c.serial, c.name);
            }
        }
        CertCommand::Revoke { serial } => {
            let name = certs::revoke(&store, &serial, now)?;
            println!("Revoked {}.", if name.is_empty() { serial } else { name });
        }
    }
    Ok(())
}
