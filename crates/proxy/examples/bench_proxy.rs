//! Standalone QueryTap listener for benchmarks. See bench/README.md.
//!
//! bench_proxy <bind> <upstream> [--level statements|parameters|responses]
//!             [--mask off|rules|all] [--tls off|no-verify]
//!
//! Drains events like the app would and prints a summary when stdin closes or on SIGINT.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use querytap_proxy::{
    Capture, CaptureLevel, Listener, ListenerConfig, MaskConfig, MaskMode, TlsConfig, TlsMode,
    channel,
};

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bind = args
        .first()
        .expect("bind address")
        .parse()
        .expect("bind address");
    let upstream = args.get(1).expect("upstream host:port").clone();
    let level = flag(&args, "--level").map_or(CaptureLevel::Parameters, |v| {
        CaptureLevel::parse(&v).expect("level")
    });
    let mode = match flag(&args, "--mask").as_deref() {
        Some("off") => MaskMode::Off,
        Some("all") => MaskMode::All,
        _ => MaskMode::Rules,
    };
    let tls = match flag(&args, "--tls").as_deref() {
        Some("no-verify") => TlsMode::NoVerify,
        _ => TlsMode::Off,
    };
    let mask = MaskConfig {
        mode,
        ..MaskConfig::default()
    };
    let (sink, mut events) = channel(8192);
    let seen = Arc::new(AtomicU64::new(0));
    let counter = seen.clone();
    tokio::spawn(async move {
        while events.recv().await.is_some() {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    });
    let listener = Listener::start(
        ListenerConfig {
            id: 1,
            engine: querytap_proxy::Engine::Postgres,
            bind,
            upstream,
            capture: Capture::new(level, &mask).expect("capture"),
            client_tls: None,
            waiting_after: None,
            tls: TlsConfig {
                mode: tls,
                ..TlsConfig::default()
            },
        },
        sink.clone(),
    )
    .await
    .expect("start listener");
    println!("listening on {}", listener.local_addr());
    tokio::signal::ctrl_c().await.ok();
    println!(
        "events {} dropped {}",
        seen.load(Ordering::Relaxed),
        sink.dropped()
    );
}
