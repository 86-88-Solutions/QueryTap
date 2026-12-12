#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use querytap_proxy::{Capture, Event, EventSink, Listener, ListenerConfig, QueryEvent, channel};
use tokio::sync::mpsc::Receiver;

pub struct Proxy {
    pub listener: Listener,
    pub sink: EventSink,
    pub events: Receiver<Event>,
    pub upstream: Url,
}

/// The parts of `QUERYTAP_TEST_PG` the tests need.
#[derive(Clone)]
pub struct Url {
    pub user: String,
    pub password: String,
    pub host: String,
    pub port: u16,
    pub database: String,
}

pub fn upstream() -> Url {
    let url = std::env::var("QUERYTAP_TEST_PG")
        .expect("set QUERYTAP_TEST_PG to postgres://user:password@host:port/database");
    let rest = url.strip_prefix("postgres://").expect("postgres:// URL");
    let (auth, rest) = rest.split_once('@').expect("user:password@");
    let (user, password) = auth.split_once(':').expect("user:password");
    let (addr, database) = rest.split_once('/').unwrap_or((rest, "postgres"));
    let (host, port) = addr.rsplit_once(':').unwrap_or((addr, "5432"));
    Url {
        user: user.into(),
        password: password.into(),
        host: host.into(),
        port: port.parse().expect("port"),
        database: database.into(),
    }
}

pub fn off() -> querytap_proxy::TlsConfig {
    querytap_proxy::TlsConfig {
        mode: querytap_proxy::TlsMode::Off,
        ..Default::default()
    }
}

pub async fn start(capacity: usize) -> Proxy {
    start_with(capacity, Arc::default(), None).await
}

pub async fn start_with(
    capacity: usize,
    capture: Arc<Capture>,
    client_tls: Option<querytap_proxy::ClientTls>,
) -> Proxy {
    start_all(capacity, capture, client_tls, None).await
}

pub async fn start_all(
    capacity: usize,
    capture: Arc<Capture>,
    client_tls: Option<querytap_proxy::ClientTls>,
    waiting_after: Option<Duration>,
) -> Proxy {
    let upstream = upstream();
    let (sink, events) = channel(capacity);
    let config = ListenerConfig {
        id: 1,
        engine: querytap_proxy::Engine::Postgres,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: format!("{}:{}", upstream.host, upstream.port),
        capture,
        tls: off(),
        client_tls,
        waiting_after,
    };
    let listener = Listener::start(config, sink.clone()).await.unwrap();
    Proxy {
        listener,
        sink,
        events,
        upstream,
    }
}

impl Proxy {
    pub fn port(&self) -> u16 {
        self.listener.local_addr().port()
    }

    pub fn url(&self) -> String {
        let u = &self.upstream;
        format!(
            "postgres://{}:{}@127.0.0.1:{}/{}",
            u.user,
            u.password,
            self.port(),
            u.database
        )
    }

    pub fn config(&self) -> String {
        let u = &self.upstream;
        format!(
            "host=127.0.0.1 port={} user={} password={} dbname={}",
            self.port(),
            u.user,
            u.password,
            u.database
        )
    }

    pub async fn client(&self) -> tokio_postgres::Client {
        let (client, conn) = tokio_postgres::connect(&self.config(), tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(conn);
        client
    }

    /// Collects events until one matches `done`, or fails after five seconds.
    pub async fn until(&mut self, done: impl Fn(&Event) -> bool) -> Vec<Event> {
        let mut seen = Vec::new();
        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                Some(event) = self.events.recv() => {
                    let stop = done(&event);
                    seen.push(event);
                    if stop {
                        return seen;
                    }
                }
                () = &mut deadline => panic!("timed out; saw {seen:#?}"),
            }
        }
    }

    pub async fn query(&mut self, sql: &str) -> QueryEvent {
        let events = self
            .until(|e| matches!(e, Event::Query(q) if &*q.sql == sql))
            .await;
        match events.into_iter().last() {
            Some(Event::Query(q)) => q,
            _ => unreachable!(),
        }
    }
}
