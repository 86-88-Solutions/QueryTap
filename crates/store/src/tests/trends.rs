use super::*;

const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;

fn call(listener: u64, at_ms: u64, duration_us: u64, sql: &str) -> Event {
    let Event::Query(mut q) = query(1, at_ms, sql) else {
        unreachable!()
    };
    q.listener = listener;
    q.duration_us = duration_us;
    Event::Query(q)
}

#[test]
fn draws_minute_buckets_from_queries() {
    let mut store = Store::open_in_memory().unwrap();
    let base = 100 * HOUR;
    store
        .insert(&[
            call(1, base + 10, 100, "select 1"),
            call(1, base + 20, 300, "select 2"),
            call(1, base + 5 * MIN, 1_000, "select 3"),
            call(1, base + 5 * MIN, 50, "update t set a = 1"),
        ])
        .unwrap();
    let trends = store
        .query_trends(&TrendFilter {
            from_ms: Some(base),
            to_ms: Some(base + 30 * MIN - 1),
            points: 30,
            ..Default::default()
        })
        .unwrap();
    assert_eq!((trends.from_ms, trends.bucket_ms), (base, MIN));
    let select = &trends.shapes[0];
    assert_eq!(select.fingerprint, "select ?");
    assert_eq!(select.points.len(), 30);
    assert_eq!(
        (select.points[0].calls, select.points[0].total_us),
        (2, 400)
    );
    assert_eq!(select.points[1], TrendPoint::default());
    assert_eq!(select.points[5].calls, 1);
    assert!((970..=1030).contains(&select.points[5].p95_us));

    let one = store
        .query_trends(&TrendFilter {
            from_ms: Some(base),
            to_ms: Some(base + 30 * MIN - 1),
            fingerprints: vec!["update t set a = ?".into()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(one.shapes.len(), 1);
}

#[test]
fn draws_hour_buckets_from_hourly_totals() {
    let mut store = Store::open_in_memory().unwrap();
    let day = 24 * HOUR;
    let base = 100 * day;
    let events: Vec<_> = (0..48)
        .map(|h| call(1, base + h * HOUR + 1, 100 * (h + 1), "select 1"))
        .collect();
    store.insert(&events).unwrap();
    // Raw queries are gone, the trend still shows.
    store.conn.execute("delete from queries", []).unwrap();
    let trends = store
        .query_trends(&TrendFilter {
            from_ms: Some(base),
            to_ms: Some(base + 2 * day - 1),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(trends.bucket_ms, 3 * HOUR);
    let points = &trends.shapes[0].points;
    assert_eq!(points.len(), 16);
    assert!(points.iter().all(|p| p.calls == 3));
    assert_eq!(points[0].total_us, 100 + 200 + 300);
}

fn stats_at(store: &mut Store, at: u64, shapes: &[(&str, u64, u64)]) {
    let events: Vec<_> = shapes
        .iter()
        .flat_map(|(sql, calls, us)| (0..*calls).map(move |i| call(1, at + i, *us, sql)))
        .collect();
    store.insert(&events).unwrap();
}

#[test]
fn compares_two_ranges_by_extra_time() {
    let mut store = Store::open_in_memory().unwrap();
    stats_at(
        &mut store,
        0,
        &[
            ("select a from t", 10, 100),
            ("select b from t", 10, 100),
            ("select c from t", 5, 100),
        ],
    );
    stats_at(
        &mut store,
        HOUR,
        &[
            ("select a from t", 10, 500),
            ("select b from t", 20, 100),
            ("select d from t", 1, 50),
        ],
    );
    let before = StatsFilter {
        to_ms: Some(HOUR - 1),
        ..Default::default()
    };
    let after = StatsFilter {
        from_ms: Some(HOUR),
        ..Default::default()
    };
    let changes = store.compare_stats(&before, &after).unwrap();
    let names: Vec<_> = changes
        .iter()
        .map(|c| (c.fingerprint.as_str(), c.extra_us))
        .collect();
    assert_eq!(
        names,
        [
            ("select a from t", 4_000),
            ("select d from t", 50),
            ("select b from t", 0),
            ("select c from t", -500),
        ]
    );
    assert!(changes[1].before.is_none());
    assert!(changes[3].after.is_none());
}

#[test]
fn groups_by_tag_value() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[
            call(1, 1, 100, "select 1 /*route='%2Forders'*/"),
            call(1, 2, 300, "select 2 /*route='%2Forders',job='x'*/"),
            call(1, 3, 50, "update t set a = 1 /*route='%2Forders'*/"),
            call(1, 4, 1_000, "select 1 /*route='%2Fhome'*/"),
            call(2, 5, 1_000, "select 1"),
        ])
        .unwrap();
    assert_eq!(store.tag_keys().unwrap(), ["route", "job"]);
    let stats = store.tag_stats(&StatsFilter::default(), "route").unwrap();
    assert_eq!(stats.len(), 2);
    assert_eq!((stats[0].value.as_str(), stats[0].calls), ("/home", 1));
    let orders = &stats[1];
    assert_eq!(
        (
            orders.value.as_str(),
            orders.calls,
            orders.total_us,
            orders.shapes
        ),
        ("/orders", 3, 450, 2)
    );
    let later = StatsFilter {
        from_ms: Some(3),
        ..Default::default()
    };
    assert_eq!(store.tag_stats(&later, "route").unwrap()[1].calls, 1);
    assert!(
        store
            .tag_stats(&StatsFilter::default(), "none")
            .unwrap()
            .is_empty()
    );
}
