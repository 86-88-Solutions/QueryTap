use std::io;
use std::net::SocketAddr;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use querytap_proxy::{
    Capture, ClientTls, ClientTlsMode, Engine, Listener, ListenerConfig, TlsConfig, channel,
};
use tokio::process::Command;

use crate::report::{Collector, Report};

pub struct Run {
    pub engine: Engine,
    pub listen: SocketAddr,
    pub upstream: String,
    pub tls: TlsConfig,
    /// Program and arguments of the test command.
    pub command: Vec<String>,
}

/// Starts the listener, runs the command against it, stops the listener and builds the report.
pub async fn run(run: Run, collector: Collector) -> io::Result<Report> {
    let (sink, mut rx) = channel(100_000);
    let config = ListenerConfig {
        id: 1,
        engine: run.engine,
        bind: run.listen,
        upstream: run.upstream,
        capture: Arc::new(Capture::default()),
        tls: run.tls,
        client_tls: client_tls(run.engine)?,
        waiting_after: None,
    };
    let listener = Listener::start(config, sink.clone()).await?;
    let addr = listener.local_addr();

    let collector = Arc::new(Mutex::new(collector));
    let sink_side = collector.clone();
    let drain = tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            sink_side.lock().expect("collector lock").handle(event);
        }
    });

    let status = run_command(&run.command, addr).await;

    listener.shutdown().await;
    let dropped = sink.dropped();
    drop(sink);
    // Events still in flight when the listener stops are processed before the report.
    let _ = tokio::time::timeout(Duration::from_secs(2), drain).await;

    let code = status?.code();
    let mut collector = collector.lock().expect("collector lock");
    collector
        .finish_log()
        .map_err(|e| io::Error::other(format!("Cannot write the query log: {e}")))?;
    Ok(collector.report(dropped, code))
}

/// SQL Server drivers encrypt unless told not to, so its listener takes TLS with a certificate
/// that lasts for this run.
fn client_tls(engine: Engine) -> io::Result<Option<ClientTls>> {
    if engine != Engine::SqlServer {
        return Ok(None);
    }
    let leaf = querytap_ca::Ca::generate()
        .and_then(|ca| ca.issue_loopback())
        .map_err(io::Error::other)?;
    ClientTls::new(ClientTlsMode::Allow, leaf.cert, leaf.key)
        .map(Some)
        .map_err(io::Error::other)
}

/// Runs the test command. Its stdout goes to stderr, so stdout only carries the report.
async fn run_command(command: &[String], addr: SocketAddr) -> io::Result<ExitStatus> {
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .env("QUERYTAP_ADDR", addr.to_string())
        .env("QUERYTAP_HOST", addr.ip().to_string())
        .env("QUERYTAP_PORT", addr.port().to_string())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = tokio::io::stderr();
    let (_, status) = tokio::join!(tokio::io::copy(&mut stdout, &mut stderr), child.wait());
    status
}
