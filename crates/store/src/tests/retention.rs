use super::*;

#[test]
fn settings_round_trip_with_defaults() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.retention().unwrap(), Retention::default());
    let custom = Retention {
        max_age_days: None,
        max_bytes: Some(1 << 20),
        stats_days: Some(90),
        compact_at: None,
        audit_days: Some(365),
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
    let left: Vec<_> = store.queries(&latest(10)).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(&*left[0].sql, "new");

    store
        .set_retention(&Retention {
            max_age_days: None,
            max_bytes: None,
            stats_days: Some(90),
            compact_at: None,
            audit_days: Some(365),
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
            stats_days: Some(90),
            compact_at: None,
            audit_days: Some(365),
        })
        .unwrap();
    let pruned = store.prune(0).unwrap();
    let after = store.usage().unwrap();
    assert!(after.bytes <= cap, "{after:?} over {cap}");
    assert_eq!(after.queries, 3000 - pruned.queries);
    let newest = store.queries(&latest(1)).unwrap();
    assert_eq!(newest[0].started_at_ms, 2999);
}

#[test]
fn clear_deletes_captures_and_keeps_settings() {
    let mut store = Store::open_in_memory().unwrap();
    let custom = Retention {
        max_age_days: Some(1),
        max_bytes: None,
        stats_days: Some(90),
        compact_at: None,
        audit_days: Some(365),
    };
    store.set_retention(&custom).unwrap();
    store.insert(&[opened(1), query(1, 1, "select 1")]).unwrap();
    store.clear().unwrap();
    assert_eq!(store.usage().unwrap().queries, 0);
    assert_eq!(store.retention().unwrap(), custom);
}

#[test]
fn reads_old_settings_with_the_default_stats_window() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting(
            "retention",
            &serde_json::json!({ "maxAgeDays": 3, "maxBytes": null }),
        )
        .unwrap();
    let retention = store.retention().unwrap();
    assert_eq!(retention.max_age_days, Some(3));
    assert_eq!(retention.stats_days, Some(90));
}

#[test]
fn the_size_cap_drops_connections_with_their_last_query() {
    let mut store = Store::open_in_memory().unwrap();
    let sql = "x".repeat(2000);
    let mut events = vec![opened(1), query(1, 5, &sql), closed(1, 6), opened(2)];
    events.extend((0..3000).map(|i| query(2, 10 + i, &sql)));
    events.push(closed(2, 4000));
    store.insert(&events).unwrap();
    store
        .set_retention(&Retention {
            max_age_days: None,
            max_bytes: Some(store.bytes().unwrap() / 2),
            ..Retention::default()
        })
        .unwrap();
    assert!(store.prune(0).unwrap().queries >= 1000);
    let left: Vec<i64> = store
        .conn
        .prepare("select id from connections")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(left, [2]);
}
