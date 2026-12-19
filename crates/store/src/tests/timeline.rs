use super::*;

fn at(connection: u64, ms: u64, us: u64, sql: &str, command: Option<&str>) -> Event {
    let Event::Query(mut q) = query(connection, ms, sql) else {
        unreachable!()
    };
    q.duration_us = us;
    q.command = command.map(Into::into);
    Event::Query(q)
}

fn range(from_ms: u64, to_ms: u64) -> TimelineFilter {
    TimelineFilter {
        from_ms,
        to_ms,
        ..Default::default()
    }
}

#[test]
fn reads_statement_kinds() {
    assert_eq!(statement_kind(Some("SELECT 1"), ""), "select");
    assert_eq!(statement_kind(Some("INSERT 0 1"), ""), "insert");
    assert_eq!(
        statement_kind(None, "/* app */ -- x\n  start transaction"),
        "begin"
    );
    assert_eq!(statement_kind(None, "COMMIT"), "commit");
    assert_eq!(statement_kind(Some(""), "update t set a = 1"), "update");
}

#[test]
fn draws_lanes_bars_and_transactions() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[
            opened(1),
            opened(2),
            at(1, 2_000, 100, "BEGIN", Some("BEGIN")),
            at(1, 2_010, 5_000, "update t set a = 1", Some("UPDATE 1")),
            at(1, 2_500, 200, "COMMIT", Some("COMMIT")),
            at(2, 2_100, 300, "select 1", Some("SELECT 1")),
            at(2, 2_200, 100, "begin", None),
            closed(2, 3_000),
            opened(3),
            closed(3, 1_500),
        ])
        .unwrap();
    let t = store.timeline(&range(1_800, 4_000)).unwrap();
    // Connection 3 closed before the range.
    assert_eq!(
        t.lanes.iter().map(|l| l.connection).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(t.queries.started_at_ms, [2_000, 2_010, 2_100, 2_200, 2_500]);
    let kinds: Vec<_> = t
        .queries
        .kind
        .iter()
        .map(|k| t.kinds[*k as usize].as_str())
        .collect();
    assert_eq!(kinds, ["begin", "update", "select", "begin", "commit"]);
    assert_eq!(
        t.transactions,
        [
            TxnSpan {
                connection: 1,
                start_ms: 2_000,
                end_ms: Some(2_500),
                rolled_back: false
            },
            TxnSpan {
                connection: 2,
                start_ms: 2_200,
                end_ms: None,
                rolled_back: false
            },
        ]
    );
    assert!(!t.truncated);
}

#[test]
fn filters_by_user_and_tag() {
    let mut store = Store::open_in_memory().unwrap();
    let Event::ConnectionOpened(mut other) = opened(2) else {
        unreachable!()
    };
    other.user = Some("batch".into());
    store
        .insert(&[
            opened(1),
            Event::ConnectionOpened(other),
            at(1, 2_000, 100, "select 1 /*route='a'*/", None),
            at(1, 2_001, 100, "select 2", None),
            at(2, 2_002, 100, "select 3 /*route='a'*/", None),
        ])
        .unwrap();
    let by_user = TimelineFilter {
        user: Some("batch".into()),
        ..range(0, 9_000)
    };
    let t = store.timeline(&by_user).unwrap();
    assert_eq!((t.lanes.len(), t.queries.id.len()), (1, 1));
    let by_tag = TimelineFilter {
        tag: Some("route=a".into()),
        ..range(0, 9_000)
    };
    let t = store.timeline(&by_tag).unwrap();
    assert_eq!((t.lanes.len(), t.queries.id.len()), (2, 2));
}

#[test]
fn links_lock_waits_and_lists_markers() {
    let mut store = Store::open_in_memory().unwrap();
    let records = store
        .insert(&[
            opened(1),
            opened(2),
            at(1, 2_000, 9_000, "update t set a = 1", None),
            at(2, 2_100, 8_000_000, "update t set a = 2", None),
        ])
        .unwrap();
    let issue = Issue {
        rule: Rule::BlockedByLock,
        detail: "Waited 8.0 s for a lock.\nBlocking session: connection #1".into(),
    };
    store.add_issue(records[1].id, &issue).unwrap();
    let t = store.timeline(&range(0, 20_000)).unwrap();
    assert_eq!(
        t.waits,
        [LockWait {
            query: records[1].id,
            connection: 2,
            blocking_connection: 1,
            start_ms: 2_100,
            end_ms: 10_100,
        }]
    );
    let lock = t
        .markers
        .iter()
        .find(|m| m.kind == "blocked_by_lock")
        .unwrap();
    assert_eq!((lock.at_ms, lock.query), (2_100, records[1].id));
    assert!(t.markers.windows(2).all(|w| w[0].at_ms <= w[1].at_ms));
    assert!(t.queries.issues[1] >= 1);
}
