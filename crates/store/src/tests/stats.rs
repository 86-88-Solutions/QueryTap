use super::*;

fn call(listener: u64, at_ms: u64, duration_us: u64, sql: &str, failed: bool) -> Event {
    let Event::Query(mut q) = query(1, at_ms, sql) else {
        unreachable!()
    };
    q.listener = listener;
    q.duration_us = duration_us;
    if failed {
        q.error = Some(DbError {
            severity: "ERROR".into(),
            code: "23505".into(),
            message: "duplicate key".into(),
        });
    }
    Event::Query(q)
}

fn seeded() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    let mut events: Vec<Event> = (1..=20)
        .map(|i| {
            call(
                1,
                1_000 + i,
                i * 100,
                &format!("select id from t where id = {i}"),
                false,
            )
        })
        .collect();
    events.push(call(1, 3_000, 50, "insert into t values (1)", true));
    events.push(call(
        2,
        4_000,
        10_000,
        "select id from t where id = 9",
        false,
    ));
    store.insert(&events).unwrap();
    store
}

#[test]
fn groups_calls_by_shape_with_totals_and_percentile() {
    let stats = seeded().query_stats(&StatsFilter::default()).unwrap();
    assert_eq!(stats.len(), 2);
    let select = &stats[0];
    assert_eq!(select.fingerprint, "select id from t where id = ?");
    assert_eq!(select.calls, 21);
    assert_eq!(select.total_us, 21_000 + 10_000);
    assert_eq!(select.mean_us, 31_000 / 21);
    assert_eq!(select.p95_us, 2_000);
    assert_eq!(select.max_us, 10_000);
    assert_eq!(select.rows, 21);
    assert_eq!((select.errors, select.last_seen_ms), (0, 4_000));
    let insert = &stats[1];
    assert_eq!((insert.calls, insert.errors, insert.p95_us), (1, 1, 50));
}

#[test]
fn filters_by_listener_and_time_range() {
    let store = seeded();
    let on_two = StatsFilter {
        listener: Some(2),
        ..Default::default()
    };
    let stats = store.query_stats(&on_two).unwrap();
    assert_eq!((stats.len(), stats[0].calls), (1, 1));
    let window = StatsFilter {
        from_ms: Some(1_010),
        to_ms: Some(1_020),
        ..Default::default()
    };
    let stats = store.query_stats(&window).unwrap();
    assert_eq!((stats.len(), stats[0].calls), (1, 11));
    let none = StatsFilter {
        from_ms: Some(9_000),
        ..Default::default()
    };
    assert!(store.query_stats(&none).unwrap().is_empty());
}
