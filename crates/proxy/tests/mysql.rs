//! End-to-end tests against real MySQL and MariaDB servers. Run with
//! `QUERYTAP_TEST_MYSQL=mysql://root:root@127.0.0.1:3306/` and/or
//! `QUERYTAP_TEST_MARIADB=mysql://root:root@127.0.0.1:3307/`, then
//! `cargo test -p querytap-proxy --test mysql -- --ignored`.

use std::sync::Arc;
use std::time::Duration;

use mysql_async::prelude::*;
use mysql_async::{Opts, OptsBuilder, Pool};
use querytap_proxy::{
    Capture, CaptureLevel, Engine, Event, Listener, ListenerConfig, MaskConfig, MaskMode,
    QueryEvent, TlsConfig, TlsMode, channel,
};
use tokio::sync::mpsc::Receiver;

/// The servers to test against, from the environment.
fn servers() -> Vec<(&'static str, Opts)> {
    let found: Vec<_> = ["QUERYTAP_TEST_MYSQL", "QUERYTAP_TEST_MARIADB"]
        .into_iter()
        .filter_map(|var| {
            let url = std::env::var(var).ok()?;
            Some((var, Opts::from_url(&url).expect("mysql:// URL")))
        })
        .collect();
    assert!(
        !found.is_empty(),
        "set QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB to mysql://user:password@host:port/"
    );
    found
}

struct Proxy {
    _listener: Listener,
    events: Receiver<Event>,
    opts: Opts,
}

async fn start(upstream: &Opts, level: CaptureLevel, waiting_after: Option<Duration>) -> Proxy {
    let mask = MaskConfig {
        mode: MaskMode::Off,
        ..MaskConfig::default()
    };
    start_with(upstream, Capture::new(level, &mask).unwrap(), waiting_after).await
}

async fn start_with(
    upstream: &Opts,
    capture: Arc<Capture>,
    waiting_after: Option<Duration>,
) -> Proxy {
    let (sink, events) = channel(1024);
    let config = ListenerConfig {
        id: 1,
        engine: Engine::MySql,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: format!("{}:{}", upstream.ip_or_hostname(), upstream.tcp_port()),
        capture: Arc::clone(&capture),
        tls: TlsConfig {
            mode: TlsMode::Off,
            ..TlsConfig::default()
        },
        client_tls: None,
        waiting_after,
    };
    let listener = Listener::start(config, sink).await.unwrap();
    let opts = OptsBuilder::from_opts(upstream.clone())
        .ip_or_hostname("127.0.0.1")
        .tcp_port(listener.local_addr().port())
        .prefer_socket(false)
        .db_name(Some("mysql"))
        .connect_attribute("program_name", "querytap-test")
        .into();
    Proxy {
        _listener: listener,
        events,
        opts,
    }
}

impl Proxy {
    async fn conn(&self) -> mysql_async::Conn {
        mysql_async::Conn::new(self.opts.clone()).await.unwrap()
    }

    async fn until(&mut self, done: impl Fn(&Event) -> bool) -> Vec<Event> {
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

    async fn query(&mut self, sql: &str) -> QueryEvent {
        let events = self
            .until(|e| matches!(e, Event::Query(q) if &*q.sql == sql))
            .await;
        match events.into_iter().last() {
            Some(Event::Query(q)) => q,
            _ => unreachable!(),
        }
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn captures_text_queries_and_connection_info() {
    for (name, upstream) in servers() {
        let mut proxy = start(&upstream, CaptureLevel::Responses, None).await;
        let mut conn = proxy.conn().await;
        let id: u32 = conn
            .query_first("select connection_id()")
            .await
            .unwrap()
            .unwrap();
        let rows: Vec<(i64, String)> = conn
            .query("select 1 as n, 'a' as s union all select 2, 'b'")
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);

        let events = proxy
            .until(|e| matches!(e, Event::Query(q) if q.sql.starts_with("select 1 as n")))
            .await;
        let opened = events.iter().find_map(|e| match e {
            Event::ConnectionOpened(info) => Some(info.clone()),
            _ => None,
        });
        let opened = opened.unwrap_or_else(|| panic!("{name}: no ConnectionOpened"));
        assert_eq!(opened.user.as_deref(), upstream.user(), "{name}");
        assert_eq!(opened.database.as_deref(), Some("mysql"), "{name}");
        assert_eq!(
            opened.application_name.as_deref(),
            Some("querytap-test"),
            "{name}"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::BackendKey { pid, .. } if *pid == id)),
            "{name}: connection id"
        );
        let Some(Event::Query(q)) = events.last() else {
            unreachable!()
        };
        assert_eq!(q.rows, Some(2), "{name}");
        assert_eq!(q.command.as_deref(), Some("SELECT 2"), "{name}");
        let response = q.response.as_ref().unwrap();
        assert_eq!(response.columns, ["n", "s"], "{name}");
        assert_eq!(
            response.rows[1],
            vec![Some("2".into()), Some("b".into())],
            "{name}"
        );
        conn.disconnect().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn captures_prepared_statements() {
    for (name, upstream) in servers() {
        let mut proxy = start(&upstream, CaptureLevel::Responses, None).await;
        let mut conn = proxy.conn().await;
        let sql = "select ? + 1 as n, ? as s, ? as d, ? as missing";
        let row: Option<(i64, String, f64, Option<i64>)> = conn
            .exec_first(sql, (41, "bob", 2.5f64, None::<i64>))
            .await
            .unwrap();
        assert_eq!(row.unwrap().0, 42);
        let q = proxy.query(sql).await;
        assert_eq!(
            q.params,
            vec![
                Some("41".into()),
                Some("bob".into()),
                Some("2.5".into()),
                None
            ],
            "{name}"
        );
        assert_eq!(q.rows, Some(1), "{name}");
        let response = q.response.unwrap();
        assert_eq!(response.rows[0][0].as_deref(), Some("42"), "{name}");
        assert_eq!(response.rows[0][3], None, "{name}");

        // A second execute reuses the cached statement.
        let _: Option<(i64, String, f64, Option<i64>)> = conn
            .exec_first(sql, (1, "al", 0.5f64, Some(3)))
            .await
            .unwrap();
        let q = proxy.query(sql).await;
        assert_eq!(q.params[0].as_deref(), Some("1"), "{name}");
        assert_eq!(q.params[3].as_deref(), Some("3"), "{name}");
        assert!(!q.parsed, "{name}");
        conn.disconnect().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn captures_errors_writes_and_transactions() {
    for (name, upstream) in servers() {
        let mut proxy = start(&upstream, CaptureLevel::Parameters, None).await;
        let mut conn = proxy.conn().await;
        let missing = "select * from querytap_missing_table";
        assert!(conn.query_drop(missing).await.is_err());
        let q = proxy.query(missing).await;
        let error = q.error.unwrap();
        assert_eq!(error.code, "1146", "{name}");
        assert!(error.message.contains("querytap_missing_table"), "{name}");

        conn.query_drop("create temporary table qt (id int primary key, v int)")
            .await
            .unwrap();
        conn.query_drop("start transaction").await.unwrap();
        conn.query_drop("insert into qt values (1, 1), (2, 2)")
            .await
            .unwrap();
        conn.query_drop("update qt set v = v + 1").await.unwrap();
        conn.query_drop("commit").await.unwrap();
        let begin = proxy.query("start transaction").await;
        let insert = proxy.query("insert into qt values (1, 1), (2, 2)").await;
        assert_eq!(insert.rows, Some(2), "{name}");
        assert_eq!(insert.command.as_deref(), Some("INSERT 2"), "{name}");
        let update = proxy.query("update qt set v = v + 1").await;
        assert_eq!(update.rows, Some(2), "{name}");
        let started = begin.txn_started_at_ms.expect("transaction start");
        assert_eq!(update.txn_started_at_ms, Some(started), "{name}");
        conn.query_drop("select 1").await.unwrap();
        assert_eq!(
            proxy.query("select 1").await.txn_started_at_ms,
            None,
            "{name}"
        );
        conn.disconnect().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn joins_multiple_statements() {
    for (name, upstream) in servers() {
        let mut proxy = start(&upstream, CaptureLevel::Parameters, None).await;
        let mut conn = proxy.conn().await;
        let sql = "select 1 union all select 2; select 3";
        let mut result = conn.query_iter(sql).await.unwrap();
        while !result.is_empty() {
            let _: Vec<i64> = result.collect().await.unwrap();
        }
        drop(result);
        let q = proxy.query(sql).await;
        assert_eq!(q.rows, Some(3), "{name}");
        conn.disconnect().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn masks_rows_by_their_own_result_set() {
    for (name, upstream) in servers() {
        let capture = Capture::new(CaptureLevel::Responses, &MaskConfig::default()).unwrap();
        let mut proxy = start_with(&upstream, capture, None).await;
        let mut conn = proxy.conn().await;
        conn.query_drop("create database if not exists qt_mask")
            .await
            .unwrap();
        conn.query_drop("drop procedure if exists qt_mask.two_sets")
            .await
            .unwrap();
        conn.query_drop(
            "create procedure qt_mask.two_sets() begin \
             select concat('hun', 'ter2') as password; select 7 as total; end",
        )
        .await
        .unwrap();

        // Text rows.
        let text = "select concat('hun', 'ter2') as password; select 7 as total";
        let mut result = conn.query_iter(text).await.unwrap();
        while !result.is_empty() {
            let _: Vec<mysql_async::Row> = result.collect().await.unwrap();
        }
        drop(result);
        // Binary rows, from a prepared statement.
        let call = "call qt_mask.two_sets()";
        let mut result = conn.exec_iter(call, ()).await.unwrap();
        while !result.is_empty() {
            let _: Vec<mysql_async::Row> = result.collect().await.unwrap();
        }
        drop(result);

        for sql in [text, call] {
            let response = proxy.query(sql).await.response.unwrap();
            assert_eq!(response.columns, ["password"], "{name}: {sql}");
            assert_eq!(
                response.rows,
                vec![vec![Some("***".into())]],
                "{name}: {sql}"
            );
            assert!(response.truncated, "{name}: {sql}");
        }
        conn.disconnect().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn reports_waiting_queries_and_pools() {
    for (name, upstream) in servers() {
        let mut proxy = start(
            &upstream,
            CaptureLevel::Parameters,
            Some(Duration::from_millis(200)),
        )
        .await;
        let pool = Pool::new(proxy.opts.clone());
        let mut conn = pool.get_conn().await.unwrap();
        conn.query_drop("select sleep(0.6)").await.unwrap();
        drop(conn);
        let events = proxy
            .until(|e| matches!(e, Event::Query(q) if &*q.sql == "select sleep(0.6)"))
            .await;
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::QueryWaiting { waited_ms, .. } if *waited_ms >= 200)),
            "{name}: no QueryWaiting"
        );
        // A pooled connection is reset and reused without breaking the decoder.
        let mut conn = pool.get_conn().await.unwrap();
        let n: Option<i64> = conn.exec_first("select ?", (5,)).await.unwrap();
        assert_eq!(n, Some(5));
        assert_eq!(proxy.query("select ?").await.params, vec![Some("5".into())]);
        drop(conn);
        pool.disconnect().await.unwrap();
    }
}
