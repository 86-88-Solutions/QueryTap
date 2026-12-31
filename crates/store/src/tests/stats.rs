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
    // Read from the histogram: the bucket holding 2,000 µs is centred on 2,016 µs.
    assert_eq!(select.p95_us, 2_016);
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

const HOUR: u64 = 60 * 60 * 1000;
const DAY: u64 = 24 * HOUR;

fn shape(store: &Store, filter: &StatsFilter) -> (u64, u64) {
    let stats = store.query_stats(filter).unwrap();
    stats.first().map_or((0, 0), |s| (s.calls, s.total_us))
}

#[test]
fn splits_part_hours_from_whole_hours() {
    let mut store = Store::open_in_memory().unwrap();
    // One call every ten minutes for three hours.
    let events: Vec<_> = (0..18)
        .map(|i| call(1, HOUR + i * 10 * 60_000, 100, "select 1", false))
        .collect();
    store.insert(&events).unwrap();
    assert_eq!(shape(&store, &StatsFilter::default()), (18, 1_800));
    let from_mid_hour = StatsFilter {
        from_ms: Some(HOUR + 25 * 60_000),
        ..Default::default()
    };
    assert_eq!(shape(&store, &from_mid_hour).0, 15);
    let across = StatsFilter {
        from_ms: Some(HOUR + 25 * 60_000),
        to_ms: Some(3 * HOUR + 15 * 60_000),
        ..Default::default()
    };
    assert_eq!(shape(&store, &across).0, 11);
    let inside_one_hour = StatsFilter {
        from_ms: Some(2 * HOUR + 5 * 60_000),
        to_ms: Some(2 * HOUR + 35 * 60_000),
        ..Default::default()
    };
    assert_eq!(shape(&store, &inside_one_hour).0, 3);
}

#[test]
fn a_range_that_ends_in_the_first_captured_hour_counts_only_its_part() {
    let mut store = Store::open_in_memory().unwrap();
    // Capture starts at 2:40 and runs for an hour.
    let events: Vec<_> = (0..6)
        .map(|i| {
            call(
                1,
                2 * HOUR + 40 * 60_000 + i * 10 * 60_000,
                100,
                "select 1",
                false,
            )
        })
        .collect();
    store.insert(&events).unwrap();
    // 1:30 to 2:30 ends before the first query, so nothing counts.
    let before = StatsFilter {
        from_ms: Some(HOUR + 30 * 60_000),
        to_ms: Some(2 * HOUR + 30 * 60_000),
        ..Default::default()
    };
    assert!(store.query_stats(&before).unwrap().is_empty());
    // 2:00 to 2:45 holds only the 2:40 call, not the 2:50 one.
    let start = StatsFilter {
        from_ms: Some(2 * HOUR),
        to_ms: Some(2 * HOUR + 45 * 60_000),
        ..Default::default()
    };
    assert_eq!(shape(&store, &start).0, 1);
}

#[test]
fn keeps_totals_after_queries_are_pruned() {
    let mut store = Store::open_in_memory().unwrap();
    let now = 200 * DAY;
    store
        .insert(&[
            call(1, now - 100 * DAY, 100, "select 1", false),
            call(1, now - 30 * DAY, 200, "select 2", false),
            call(1, now - 30 * DAY + 1, 300, "select 3", true),
            call(1, now - 60_000, 400, "select 4", false),
        ])
        .unwrap();
    assert_eq!(store.prune(now).unwrap().queries, 3);
    assert_eq!(store.usage().unwrap().queries, 1);
    let stats = store.query_stats(&StatsFilter::default()).unwrap();
    let shape = &stats[0];
    assert_eq!(shape.fingerprint, "select ?");
    // The call from 100 days ago is past the 90 day window for hourly totals.
    assert_eq!((shape.calls, shape.total_us, shape.errors), (3, 900, 1));
    assert_eq!((shape.max_us, shape.last_seen_ms), (400, now - 60_000));

    // A range that starts before the oldest kept query reads its first hour from the totals.
    let month = StatsFilter {
        from_ms: Some(now - 30 * DAY - 1),
        ..Default::default()
    };
    assert_eq!(store.query_stats(&month).unwrap()[0].calls, 3);

    store
        .set_retention(&Retention {
            stats_days: Some(7),
            compact_at: None,
            ..Default::default()
        })
        .unwrap();
    store.prune(now).unwrap();
    assert_eq!(
        store.query_stats(&StatsFilter::default()).unwrap()[0].calls,
        1
    );
    store.clear().unwrap();
    assert!(
        store
            .query_stats(&StatsFilter::default())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn adds_batches_to_the_same_hour() {
    let mut store = Store::open_in_memory().unwrap();
    for i in 0..100 {
        store
            .insert(&[call(1 + i % 2, 1_000 + i, (i + 1) * 10, "select 1", false)])
            .unwrap();
    }
    let all = store.query_stats(&StatsFilter::default()).unwrap();
    assert_eq!((all[0].calls, all[0].max_us), (100, 1_000));
    assert!((930..=970).contains(&all[0].p95_us), "{}", all[0].p95_us);
    let one = StatsFilter {
        listener: Some(2),
        ..Default::default()
    };
    assert_eq!(shape(&store, &one).0, 50);
}

#[test]
fn fills_hourly_totals_when_upgrading() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.querytap");
    {
        let mut store = Store::open(&path, &test_key()).unwrap();
        store
            .insert(&[
                call(1, 1_000, 100, "select 1", false),
                call(1, HOUR + 1, 300, "select 2", true),
                call(2, 1_000, 50, "insert into t values (1)", false),
            ])
            .unwrap();
        // Go back to a store from before the hourly totals.
        store
            .conn
            .execute_batch(
                "alter table queries drop column param_names;
                 drop table query_stats_hourly;
                 drop table client_certs;
                 drop index tokens_old_hash;
                 alter table tokens drop column last_used_from;
                 alter table tokens drop column old_hash;
                 alter table tokens drop column old_hash_until;
                 drop index audit_log_action;
                 alter table audit_log drop column prev_hash;
                 alter table audit_log drop column hash;
                 pragma user_version = 14;",
            )
            .unwrap();
    }
    let store = Store::open(&path, &test_key()).unwrap();
    let rows: u64 = store
        .conn
        .query_row("select count(*) from query_stats_hourly", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 3);
    let stats = store.query_stats(&StatsFilter::default()).unwrap();
    assert_eq!(
        (stats[0].calls, stats[0].total_us, stats[0].errors),
        (2, 400, 1)
    );
}

/// `QUERYTAP_PERF=1 cargo test -p querytap-store --release -- --ignored five_million --nocapture`
/// prints how long query groups take on a store with 5 million queries over a week. Without
/// `QUERYTAP_PERF` it does nothing, so database test runs with `--include-ignored` skip it.
#[test]
#[ignore = "slow: builds a 5 million query store"]
fn five_million_queries() {
    if std::env::var_os("QUERYTAP_PERF").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.querytap");
    let now = 1_000 * DAY + 30 * 60_000;
    {
        let store = Store::open(&path, &test_key()).unwrap();
        store
            .conn
            .execute_batch(&format!(
                "alter table queries drop column param_names;
                 drop table query_stats_hourly; pragma user_version = 14;
                 with recursive n(i) as (select 0 union all select i + 1 from n where i < 4999999)
                 insert into queries
                   (listener, connection, started_at, duration_us, sql, params, protocol, fingerprint, rows)
                 select 1 + i % 3, 1, {now} - 7 * {DAY} + i * 7 * {DAY} / 5000000, 50 + i % 9973,
                   'select ' || (i % 500), '[]', 'simple', 'select ' || (i % 500), i % 7
                 from n;"
            ))
            .unwrap();
    }
    let started = std::time::Instant::now();
    let store = Store::open(&path, &test_key()).unwrap();
    println!("upgrade backfill: {:?}", started.elapsed());
    for (label, from) in [
        ("all time", None),
        ("15 minutes", Some(now - 15 * 60_000)),
        ("1 hour", Some(now - HOUR)),
        ("24 hours", Some(now - DAY)),
    ] {
        let started = std::time::Instant::now();
        let stats = store
            .query_stats(&StatsFilter {
                from_ms: from,
                ..Default::default()
            })
            .unwrap();
        let took = started.elapsed();
        println!("{label}: {} shapes in {took:?}", stats.len());
        assert!(
            took < std::time::Duration::from_secs(1),
            "{label} took {took:?}"
        );
    }
}
