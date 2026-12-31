use super::*;

const HOUR: u64 = 60 * 60 * 1000;

fn store_with(events: &[Event]) -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store.insert(events).unwrap();
    store
}

fn sqls(store: &Store) -> Vec<String> {
    let mut sqls: Vec<String> = store
        .queries(&latest(100))
        .unwrap()
        .into_iter()
        .map(|q| q.sql.to_string())
        .collect();
    sqls.sort();
    sqls
}

fn hourly_calls(store: &Store) -> Vec<(u64, u64)> {
    let mut stmt = store
        .conn
        .prepare("select hour, sum(calls) from query_stats_hourly group by hour order by hour")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn deletes_a_time_range_with_its_hours_and_connections() {
    let store = store_with(&[
        opened(1),
        query(1, 10 * HOUR + 5, "select 'early'"),
        closed(1, 10 * HOUR + 10),
        opened(2),
        query(2, 12 * HOUR + 5, "select 'middle'"),
        query(2, 13 * HOUR + 5, "select 'late'"),
    ]);
    let scope = DeleteScope::Filter {
        filter: QueryFilter {
            since_ms: Some(0),
            until_ms: Some(13 * HOUR),
            ..Default::default()
        },
    };
    assert_eq!(store.count_deletable(&scope).unwrap(), 2);
    assert_eq!(store.delete_captures(&scope).unwrap().queries, 2);
    assert_eq!(sqls(&store), ["select 'late'"]);
    assert_eq!(hourly_calls(&store), [(13 * HOUR, 1)]);
    let connections: u64 = store
        .conn
        .query_row("select count(*) from connections", [], |r| r.get(0))
        .unwrap();
    assert_eq!(connections, 1, "the closed, emptied connection went");
}

#[test]
fn whole_hours_go_even_when_their_queries_were_pruned() {
    let store = store_with(&[opened(1), query(1, 5 * HOUR + 1, "select 1")]);
    store.conn.execute("delete from queries", []).unwrap();
    assert_eq!(hourly_calls(&store), [(5 * HOUR, 1)]);
    let scope = DeleteScope::Filter {
        filter: QueryFilter {
            until_ms: Some(6 * HOUR),
            ..Default::default()
        },
    };
    store.delete_captures(&scope).unwrap();
    assert!(hourly_calls(&store).is_empty());
}

#[test]
fn deleting_chosen_queries_takes_them_out_of_the_hourly_totals() {
    let store = store_with(&[
        opened(1),
        query(1, HOUR + 1, "select 1"),
        query(1, HOUR + 2, "select 2"),
        query(1, HOUR + 3, "select 3"),
    ]);
    let ids: Vec<i64> = store
        .queries(&latest(10))
        .unwrap()
        .iter()
        .filter(|q| &*q.sql != "select 3")
        .map(|q| q.id)
        .collect();
    let scope = DeleteScope::Queries { ids };
    assert_eq!(store.count_deletable(&scope).unwrap(), 2);
    store.delete_captures(&scope).unwrap();
    assert_eq!(sqls(&store), ["select 3"]);
    assert_eq!(hourly_calls(&store), [(HOUR, 1)]);
    let stats = store.query_stats(&StatsFilter::default()).unwrap();
    assert_eq!(stats[0].calls, 1);
}

#[test]
fn a_text_filter_deletes_only_matches() {
    let store = store_with(&[
        opened(1),
        query(1, HOUR + 1, "select * from cards"),
        query(1, HOUR + 2, "select * from orders"),
    ]);
    let scope = DeleteScope::Filter {
        filter: QueryFilter {
            text: Some("cards".into()),
            limit: 1,
            ..Default::default()
        },
    };
    assert_eq!(
        store.delete_captures(&scope).unwrap().queries,
        1,
        "the limit is ignored"
    );
    assert_eq!(sqls(&store), ["select * from orders"]);
    assert_eq!(hourly_calls(&store), [(HOUR, 1)]);
}

#[test]
fn deletes_everything_but_settings() {
    let store = store_with(&[opened(1), query(1, HOUR, "select 1")]);
    store.set_setting("kept", &1).unwrap();
    assert_eq!(store.delete_captures(&DeleteScope::All).unwrap().queries, 1);
    assert!(sqls(&store).is_empty());
    assert!(hourly_calls(&store).is_empty());
    assert_eq!(store.setting::<i64>("kept").unwrap(), 1);
}

#[test]
fn deleted_sql_is_gone_from_the_store_and_wal_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.db");
    // A plain store, so the file shows what secure delete leaves behind.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.pragma_update(None, "journal_mode", "wal").unwrap();
    let mut store = Store::init(conn, false).unwrap();
    let secret = "select 'card 4111111111111111'";
    let mut events = vec![opened(1)];
    for i in 0..200 {
        events.push(query(1, HOUR + i, secret));
    }
    events.push(query(1, 3 * HOUR, "select 'kept'"));
    store.insert(&events).unwrap();
    let raw = |name: &str| std::fs::read(dir.path().join(name)).unwrap_or_default();
    let found = |bytes: &[u8]| bytes.windows(16).any(|w| w == b"4111111111111111");
    assert!(found(&raw("plain.db")) || found(&raw("plain.db-wal")));

    let scope = DeleteScope::Filter {
        filter: QueryFilter {
            text: Some("4111".into()),
            ..Default::default()
        },
    };
    assert_eq!(store.delete_captures(&scope).unwrap().queries, 200);
    assert!(!found(&raw("plain.db")), "store file");
    assert!(!found(&raw("plain.db-wal")), "WAL file");
    assert_eq!(sqls(&store), ["select 'kept'"]);
}

#[test]
fn compacts_once_a_day_after_the_set_time() {
    let store = store_with(&[opened(1), query(1, HOUR, "select 1")]);
    let at = |s: &str| s.parse::<jiff::ZonedDateTime>().unwrap();
    assert!(!store.compaction_due(&at("2026-12-20T02:59[UTC]")).unwrap());
    assert!(store.compaction_due(&at("2026-12-20T03:00[UTC]")).unwrap());
    assert!(!store.compaction_due(&at("2026-12-20T23:00[UTC]")).unwrap());
    assert!(store.compaction_due(&at("2026-12-21T04:00[UTC]")).unwrap());
    let mut retention = store.retention().unwrap();
    retention.compact_at = None;
    store.set_retention(&retention).unwrap();
    assert!(!store.compaction_due(&at("2026-12-22T04:00[UTC]")).unwrap());
    retention.compact_at = Some("25:00".into());
    assert!(store.set_retention(&retention).is_err());
}

fn auto_vacuum(store: &Store) -> i64 {
    store
        .conn
        .pragma_query_value(None, "auto_vacuum", |r| r.get(0))
        .unwrap()
}

fn free_pages(store: &Store) -> i64 {
    store
        .conn
        .pragma_query_value(None, "freelist_count", |r| r.get(0))
        .unwrap()
}

#[test]
fn compaction_returns_space_a_few_pages_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let mut store = Store::open(&path, &Key::random().unwrap()).unwrap();
    let sql = "x".repeat(2000);
    let events: Vec<_> = (0..2000).map(|i| query(1, HOUR + i, &sql)).collect();
    store.insert(&events).unwrap();
    store.delete_captures(&DeleteScope::All).unwrap();
    let (free, size) = (free_pages(&store), std::fs::metadata(&path).unwrap().len());
    assert!(free > 100, "{free} free pages");

    assert!(store.return_pages(10).unwrap(), "more to return");
    assert_eq!(free_pages(&store), free - 10);

    let store = Mutex::new(store);
    crate::compact(&store).unwrap();
    assert_eq!(free_pages(&store.lock().unwrap()), 0);
    let after = std::fs::metadata(&path).unwrap().len();
    assert!(after < size / 10, "{after} of {size} bytes left");
}

#[test]
fn a_store_without_incremental_vacuum_gets_it_when_opened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let key = Key::random().unwrap();
    {
        let mut store = Store::open(&path, &key).unwrap();
        store.insert(&[query(1, HOUR, "select 1")]).unwrap();
        store
            .conn
            .execute_batch("pragma journal_mode = delete; pragma auto_vacuum = none; vacuum;")
            .unwrap();
        assert_eq!(auto_vacuum(&store), 0);
    }
    let store = Store::open(&path, &key).unwrap();
    assert_eq!(auto_vacuum(&store), 2);
    assert_eq!(sqls(&store), ["select 1"]);
}

#[test]
fn a_large_delete_takes_many_steps_and_keeps_what_comes_in_between() {
    // Many queries share a start time, more than one window holds.
    let mut events = vec![opened(1), opened(2)];
    events.extend((0..5000).map(|i| query(1, HOUR + i / 2500, "select 'old'")));
    events.extend((0..5000).map(|i| query(2, 2 * HOUR + i, "select 'old'")));
    events.extend([closed(1, HOUR + 5), closed(2, 3 * HOUR)]);
    for scope in [
        DeleteScope::All,
        DeleteScope::Filter {
            filter: QueryFilter {
                since_ms: Some(0),
                ..Default::default()
            },
        },
        DeleteScope::Filter {
            filter: QueryFilter {
                text: Some("old".into()),
                ..Default::default()
            },
        },
    ] {
        let mut store = store_with(&events);
        assert_eq!(store.count_deletable(&scope).unwrap(), 10_000);
        let mut deletion = crate::sweep::Deletion::new(&store, &scope).unwrap();
        let mut steps = 0;
        while deletion.step(&store).unwrap() {
            steps += 1;
            if steps == 3 {
                let now = crate::now_ms();
                store
                    .insert(&[
                        opened(3),
                        query(3, 2 * HOUR, "select 'old' as same_time"),
                        query(3, now, "select 'old' as new"),
                    ])
                    .unwrap();
            }
        }
        assert!(steps > 5, "{steps} steps");
        assert_eq!(deletion.queries, 10_000, "{scope:?}");
        assert_eq!(
            sqls(&store),
            ["select 'old' as new", "select 'old' as same_time"]
        );
        let hourly: u64 = hourly_calls(&store).iter().map(|(_, calls)| calls).sum();
        assert!(hourly >= 1, "the new capture keeps its totals");
    }
}

#[test]
fn a_range_delete_keeps_closed_connections_that_still_have_queries() {
    let store = store_with(&[
        opened(1),
        query(1, HOUR, "select 1"),
        query(1, 5 * HOUR, "select 2"),
        closed(1, 6 * HOUR),
        opened(2),
        query(2, HOUR, "select 3"),
        closed(2, 2 * HOUR),
    ]);
    let scope = DeleteScope::Filter {
        filter: QueryFilter {
            until_ms: Some(3 * HOUR),
            ..Default::default()
        },
    };
    assert_eq!(store.delete_captures(&scope).unwrap().queries, 2);
    let left: Vec<i64> = store
        .conn
        .prepare("select id from connections")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(left, [1]);
}
