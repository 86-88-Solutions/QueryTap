mod common;

use std::time::Duration;

use futures_util::SinkExt;
use querytap_proxy::{Event, Protocol};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn captures_simple_and_extended_queries() {
    let mut proxy = common::start(1024).await;
    let client = proxy.client().await;

    let opened = proxy
        .until(|e| matches!(e, Event::ConnectionOpened(_)))
        .await;
    let Some(Event::ConnectionOpened(info)) = opened.last() else {
        unreachable!()
    };
    assert_eq!(info.user.as_deref(), Some(proxy.upstream.user.as_str()));

    client.simple_query("select 1 as one").await.unwrap();
    let q = proxy.query("select 1 as one").await;
    assert_eq!(
        (q.protocol, q.rows, q.command.as_deref()),
        (Protocol::Simple, Some(1), Some("SELECT 1"))
    );

    let rows = client
        .query("select g from generate_series(1, $1::int) g", &[&5i32])
        .await
        .unwrap();
    assert_eq!(rows.len(), 5);
    let q = proxy
        .query("select g from generate_series(1, $1::int) g")
        .await;
    assert_eq!(q.protocol, Protocol::Extended);
    assert_eq!(q.rows, Some(5));
    assert_eq!(q.params, vec![Some("5".to_string())]);
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn captures_errors() {
    let mut proxy = common::start(1024).await;
    let client = proxy.client().await;

    assert!(
        client
            .simple_query("select * from no_such_table")
            .await
            .is_err()
    );
    let q = proxy.query("select * from no_such_table").await;
    assert_eq!(q.error.unwrap().code, "42P01");

    assert!(client.query("select 1 / $1::int", &[&0i32]).await.is_err());
    let q = proxy.query("select 1 / $1::int").await;
    assert_eq!(q.error.unwrap().code, "22012");

    client.simple_query("select 'still works'").await.unwrap();
    proxy.query("select 'still works'").await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn passes_cancel_requests_through() {
    let proxy = common::start(1024).await;
    let client = proxy.client().await;
    let cancel = client.cancel_token();
    let sleep = tokio::spawn(async move { client.simple_query("select pg_sleep(30)").await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    cancel.cancel_query(tokio_postgres::NoTls).await.unwrap();
    let err = tokio::time::timeout(Duration::from_secs(5), sleep)
        .await
        .expect("cancel did not reach the server")
        .unwrap()
        .unwrap_err();
    assert_eq!(
        err.code(),
        Some(&tokio_postgres::error::SqlState::QUERY_CANCELED)
    );
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn passes_copy_through() {
    let mut proxy = common::start(1024).await;
    let client = proxy.client().await;
    client
        .batch_execute("create temp table copy_test (n int)")
        .await
        .unwrap();
    let sink = client.copy_in("copy copy_test from stdin").await.unwrap();
    futures_util::pin_mut!(sink);
    sink.send(bytes::Bytes::from_static(b"1\n2\n3\n"))
        .await
        .unwrap();
    assert_eq!(sink.finish().await.unwrap(), 3);
    assert_eq!(proxy.query("copy copy_test from stdin").await.rows, Some(3));

    let row = client
        .query_one("select sum(n)::int from copy_test", &[])
        .await
        .unwrap();
    assert_eq!(row.get::<_, i32>(0), 6);
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn answers_ssl_requests_with_n() {
    let proxy = common::start(16).await;
    let mut socket = TcpStream::connect(proxy.listener.local_addr())
        .await
        .unwrap();
    socket
        .write_all(&[0, 0, 0, 8, 4, 210, 22, 47])
        .await
        .unwrap();
    assert_eq!(socket.read_u8().await.unwrap(), b'N');
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn reports_clean_disconnects() {
    let mut proxy = common::start(1024).await;
    let client = proxy.client().await;
    client.simple_query("select 1").await.unwrap();
    assert_eq!(proxy.listener.connections(), 1);
    drop(client);
    proxy
        .until(|e| matches!(e, Event::ConnectionClosed { .. }))
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(proxy.listener.connections(), 0);
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn keeps_forwarding_when_capture_falls_behind() {
    let proxy = common::start(1).await;
    let client = proxy.client().await;
    for i in 0..50 {
        let row = client.query_one("select $1::int", &[&i]).await.unwrap();
        assert_eq!(row.get::<_, i32>(0), i);
    }
    assert!(proxy.sink.dropped() >= 49);
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn streams_large_results() {
    let proxy = common::start(1024).await;
    let client = proxy.client().await;
    let row = client
        .query_one("select repeat('x', 50 * 1024 * 1024)", &[])
        .await
        .unwrap();
    assert_eq!(row.get::<_, &str>(0).len(), 50 * 1024 * 1024);
}

#[tokio::test]
async fn reports_unreachable_upstream_to_the_client() {
    let (sink, _events) = querytap_proxy::channel(16);
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let upstream = closed.local_addr().unwrap().to_string();
    drop(closed);
    let config = querytap_proxy::ListenerConfig {
        id: 1,
        engine: querytap_proxy::Engine::Postgres,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream,
        tls: common::off(),
        client_tls: None,
        waiting_after: None,
        capture: Default::default(),
    };
    let listener = querytap_proxy::Listener::start(config, sink).await.unwrap();
    let conf = format!(
        "host=127.0.0.1 port={} user=app",
        listener.local_addr().port()
    );
    let Err(err) = tokio_postgres::connect(&conf, tokio_postgres::NoTls).await else {
        panic!("connected through a dead upstream");
    };
    let message = err.as_db_error().expect("an ErrorResponse").message();
    assert!(message.starts_with("QueryTap could not reach"), "{message}");
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn tracks_open_transactions_and_idle_time() {
    let mut proxy = common::start(1024).await;
    let client = proxy.client().await;

    client.batch_execute("begin").await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    client.simple_query("select 1 as one").await.unwrap();
    let q = proxy.query("select 1 as one").await;
    assert!(q.txn_started_at_ms.is_some());
    assert!(q.idle_in_txn_ms.is_some_and(|ms| ms >= 300));
    assert!(q.bytes > 0);

    client.batch_execute("commit").await.unwrap();
    client.simple_query("select 2 as two").await.unwrap();
    let q = proxy.query("select 2 as two").await;
    assert_eq!((q.txn_started_at_ms, q.idle_in_txn_ms), (None, None));
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn masks_values_in_both_protocols() {
    use querytap_proxy::{Capture, CaptureLevel, MaskConfig};

    let capture = Capture::new(CaptureLevel::Responses, &MaskConfig::default()).unwrap();
    let mut proxy = common::start_with(1024, capture, None).await;
    let client = proxy.client().await;

    client
        .batch_execute("create temp table users (name text, email text)")
        .await
        .unwrap();
    let sql = "insert into users (name, email) values ('ann', 'ann@example.com')";
    client.simple_query(sql).await.unwrap();
    let q = proxy
        .query("insert into users (name, email) values ('ann', '***')")
        .await;
    assert_eq!(q.protocol, Protocol::Simple);

    let sql = "select name, email from users where email = 'ann@example.com'";
    client.simple_query(sql).await.unwrap();
    let q = proxy
        .query("select name, email from users where email = '***'")
        .await;
    assert_eq!(
        q.response.unwrap().rows,
        vec![vec![Some("ann".into()), Some("***".into())]]
    );

    let sql = "select name, email from users where email = $1";
    client.query(sql, &[&"ann@example.com"]).await.unwrap();
    let q = proxy.query(sql).await;
    assert_eq!(q.protocol, Protocol::Extended);
    assert_eq!(q.params, vec![Some("***".to_string())]);
    assert_eq!(
        q.response.unwrap().rows,
        vec![vec![Some("ann".into()), Some("***".into())]]
    );
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn reports_the_backend_pid_and_a_query_that_keeps_running() {
    let mut proxy = common::start_all(
        1024,
        Default::default(),
        None,
        Some(Duration::from_millis(200)),
    )
    .await;
    let client = proxy.client().await;
    let pid: i32 = client
        .query_one("select pg_backend_pid()", &[])
        .await
        .unwrap()
        .get(0);
    let seen = proxy
        .until(|e| matches!(e, Event::Query(q) if q.sql.contains("pg_backend_pid")))
        .await;
    assert!(
        seen.iter()
            .any(|e| matches!(e, Event::BackendKey { pid: p, .. } if *p as i32 == pid))
    );

    client.simple_query("select pg_sleep(1)").await.unwrap();
    let seen = proxy
        .until(|e| matches!(e, Event::Query(q) if q.sql.contains("pg_sleep")))
        .await;
    let waiting: Vec<_> = seen
        .iter()
        .filter(|e| matches!(e, Event::QueryWaiting { .. }))
        .collect();
    assert_eq!(waiting.len(), 1, "reported once: {seen:#?}");
    // A quick query is never reported.
    client.simple_query("select 1").await.unwrap();
    let seen = proxy
        .until(|e| matches!(e, Event::Query(q) if &*q.sql == "select 1"))
        .await;
    assert!(!seen.iter().any(|e| matches!(e, Event::QueryWaiting { .. })));
}
