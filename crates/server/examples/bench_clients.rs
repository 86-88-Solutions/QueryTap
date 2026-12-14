//! Event stream clients for benchmarks. See bench/README.md.
//!
//! bench_clients <ws://host:port/v1/events> <token> [--clients N] [--slow N] [--slow-ms MS]
//!
//! Opens N clients that read as fast as they can, and `--slow` more that wait `--slow-ms`
//! after each message. Prints one summary line per kind on SIGINT:
//! `fast clients=5 batches=1234 lagged=0 bytes=...` and `slow clients=1 batches=67 lagged=3 bytes=...`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite::Message;

fn flag(args: &[String], name: &str, default: u64) -> u64 {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map_or(default, |v| v.parse().expect(name))
}

#[derive(Default)]
struct Counts {
    batches: AtomicU64,
    bytes: AtomicU64,
    lagged: AtomicU64,
}

async fn client(url: String, token: String, delay: Duration, counts: Arc<Counts>) {
    let (mut socket, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("connect to the event stream");
    socket
        .send(Message::Text(json!({ "token": token }).to_string().into()))
        .await
        .expect("send hello");
    while let Some(Ok(message)) = socket.next().await {
        let Message::Text(text) = message else {
            continue;
        };
        // Clients share the machine with the server under test, so they read cheaply: a
        // lagged message is short, everything else counts as a batch of queries.
        if text.len() < 100 && text.contains("\"lagged\"") {
            counts.lagged.fetch_add(1, Ordering::Relaxed);
        } else if text.starts_with("{\"type\":\"queries\"") {
            counts.batches.fetch_add(1, Ordering::Relaxed);
            counts.bytes.fetch_add(text.len() as u64, Ordering::Relaxed);
        }
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let url = args.first().expect("event stream URL").clone();
    let token = args.get(1).expect("token").clone();
    let fast_n = flag(&args, "--clients", 5);
    let slow_n = flag(&args, "--slow", 0);
    let delay = Duration::from_millis(flag(&args, "--slow-ms", 50));
    let fast = Arc::new(Counts::default());
    let slow = Arc::new(Counts::default());
    for _ in 0..fast_n {
        tokio::spawn(client(
            url.clone(),
            token.clone(),
            Duration::ZERO,
            fast.clone(),
        ));
    }
    for _ in 0..slow_n {
        tokio::spawn(client(url.clone(), token.clone(), delay, slow.clone()));
    }
    let _ = tokio::signal::ctrl_c().await;
    for (kind, n, counts) in [("fast", fast_n, &fast), ("slow", slow_n, &slow)] {
        println!(
            "{kind} clients={n} batches={} lagged={} bytes={}",
            counts.batches.load(Ordering::Relaxed),
            counts.lagged.load(Ordering::Relaxed),
            counts.bytes.load(Ordering::Relaxed)
        );
    }
}
