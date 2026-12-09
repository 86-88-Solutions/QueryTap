use std::sync::{Arc, Mutex};

use querytap_proxy::{ConnectionInfo, DbError, Event, Protocol, QueryEvent};

use super::*;

fn opened(connection: u64) -> Event {
    Event::ConnectionOpened(ConnectionInfo {
        listener: 1,
        connection,
        at_ms: 1_000,
        client: "127.0.0.1:50000".into(),
        user: Some("app".into()),
        database: Some("orders".into()),
        application_name: None,
    })
}

fn closed(connection: u64, at_ms: u64) -> Event {
    Event::ConnectionClosed {
        listener: 1,
        connection,
        at_ms,
    }
}

fn query(connection: u64, started_at_ms: u64, sql: &str) -> Event {
    Event::Query(QueryEvent {
        listener: 1,
        connection,
        started_at_ms,
        duration_us: 1500,
        sql: sql.into(),
        params: vec![Some("42".into()), None],
        rows: Some(1),
        command: Some("SELECT 1".into()),
        error: None,
        protocol: Protocol::Extended,
    })
}

#[test]
fn stores_and_reads_back_queries() {
    let mut store = Store::open_in_memory().unwrap();
    let mut failed = query(1, 3_000, "select * from missing");
    if let Event::Query(q) = &mut failed {
        q.error = Some(DbError {
            severity: "ERROR".into(),
            code: "42P01".into(),
            message: "relation \"missing\" does not exist".into(),
        });
        q.protocol = Protocol::Simple;
    }
    let inserted = store
        .insert(&[
            opened(1),
            query(1, 2_000, "select 1"),
            failed,
            closed(1, 4_000),
        ])
        .unwrap();
    assert_eq!(inserted.len(), 2);

    let recent = store.recent_queries(10, None).unwrap();
    assert_eq!(recent, inserted.into_iter().rev().collect::<Vec<_>>());
    assert_eq!(recent[1].params, vec![Some("42".into()), None]);
    assert_eq!(recent[0].error.as_ref().unwrap().code, "42P01");
    assert_eq!(recent[0].protocol, Protocol::Simple);

    let older = store.recent_queries(10, Some(recent[0].id)).unwrap();
    assert_eq!(older.len(), 1);
    assert_eq!(&*older[0].sql, "select 1");
}

#[test]
fn connection_ids_continue_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    {
        let mut store = Store::open(&path).unwrap();
        store
            .insert(&[opened(1), opened(2), query(2, 1, "a")])
            .unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    let records = store.insert(&[opened(1), query(1, 2, "b")]).unwrap();
    assert_eq!(records[0].connection, 3);
    assert_eq!(store.recent_queries(10, None).unwrap()[1].connection, 2);
}

#[test]
fn settings_round_trip_with_defaults() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.retention().unwrap(), Retention::default());
    let custom = Retention {
        max_age_days: None,
        max_bytes: Some(1 << 20),
    };
    store.set_retention(&custom).unwrap();
    assert_eq!(store.retention().unwrap(), custom);
}

#[test]
fn prunes_by_age() {
    let mut store = Store::open_in_memory().unwrap();
    let day = 24 * 60 * 60 * 1000;
    let now = 30 * day;
    store
        .insert(&[
            opened(1),
            query(1, now - 8 * day, "old"),
            closed(1, now - 8 * day),
            opened(2),
            query(2, now - day, "new"),
        ])
        .unwrap();
    assert_eq!(store.prune(now).unwrap().queries, 1);
    let left: Vec<_> = store.recent_queries(10, None).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(&*left[0].sql, "new");

    store
        .set_retention(&Retention {
            max_age_days: None,
            max_bytes: None,
        })
        .unwrap();
    assert_eq!(store.prune(now * 10).unwrap().queries, 0);
}

#[test]
fn prunes_oldest_first_to_fit_the_size_cap() {
    let mut store = Store::open_in_memory().unwrap();
    let sql = "x".repeat(2000);
    let events: Vec<_> = (0..3000).map(|i| query(1, i, &sql)).collect();
    store.insert(&events).unwrap();
    let before = store.usage().unwrap();
    assert_eq!(before.queries, 3000);

    let cap = before.bytes / 2;
    store
        .set_retention(&Retention {
            max_age_days: None,
            max_bytes: Some(cap),
        })
        .unwrap();
    let pruned = store.prune(0).unwrap();
    let after = store.usage().unwrap();
    assert!(after.bytes <= cap, "{after:?} over {cap}");
    assert_eq!(after.queries, 3000 - pruned.queries);
    let newest = store.recent_queries(1, None).unwrap();
    assert_eq!(newest[0].started_at_ms, 2999);
}

#[test]
fn clear_deletes_captures_and_keeps_settings() {
    let mut store = Store::open_in_memory().unwrap();
    let custom = Retention {
        max_age_days: Some(1),
        max_bytes: None,
    };
    store.set_retention(&custom).unwrap();
    store.insert(&[opened(1), query(1, 1, "select 1")]).unwrap();
    store.clear().unwrap();
    assert_eq!(store.usage().unwrap().queries, 0);
    assert_eq!(store.retention().unwrap(), custom);
}

#[test]
fn writer_batches_events_until_the_channel_closes() {
    let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let (sink, rx) = querytap_proxy::channel(100);
    let (seen_tx, seen_rx) = std::sync::mpsc::channel();
    let writer = spawn_writer(store.clone(), rx, move |records| {
        seen_tx.send(records.len()).unwrap();
    });
    sink.send(opened(1));
    for i in 0..10 {
        sink.send(query(1, i, "select 1"));
    }
    drop(sink);
    writer.join().unwrap();
    assert_eq!(seen_rx.iter().sum::<usize>(), 10);
    assert_eq!(store.lock().unwrap().usage().unwrap().queries, 10);
}

#[test]
fn saves_updates_and_deletes_listeners() {
    let mut store = Store::open_in_memory().unwrap();
    let def = ListenerDef {
        id: 0,
        name: "orders-db".into(),
        bind_host: "127.0.0.1".into(),
        bind_port: 6543,
        upstream_host: "localhost".into(),
        upstream_port: 5432,
        auto_start: true,
    };
    let saved = store.save_listener(&def).unwrap();
    assert!(saved.id > 0);
    let renamed = ListenerDef {
        name: "orders".into(),
        ..saved.clone()
    };
    assert_eq!(store.save_listener(&renamed).unwrap().id, saved.id);
    assert_eq!(store.listeners().unwrap(), vec![renamed]);

    store.insert(&[query(1, 1, "select 1")]).unwrap();
    store.delete_listener(saved.id).unwrap();
    assert!(store.listeners().unwrap().is_empty());
    assert_eq!(store.usage().unwrap().queries, 1);
}
