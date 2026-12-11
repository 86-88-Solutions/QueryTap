use querytap_detect::{Issue, Rule};

use super::*;

fn key(connection: u64, pid: u32) -> Event {
    Event::BackendKey {
        listener: 1,
        connection,
        pid,
    }
}

fn waiting(connection: u64, started_at_ms: u64) -> Event {
    Event::QueryWaiting {
        listener: 1,
        connection,
        started_at_ms,
        waited_ms: 300,
    }
}

#[test]
fn a_backend_pid_maps_to_the_connection_and_its_last_query() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[
            opened(1),
            opened(2),
            key(1, 4001),
            key(2, 4002),
            query(1, 2_000, "update t set a = $1 where id = 1"),
            query(1, 2_100, "update t set b = $1 where id = 1"),
            query(2, 2_050, "select 1"),
        ])
        .unwrap();

    let blocker = store.mapped_blocker(1, 4001).unwrap().unwrap();
    assert_eq!(blocker.connection, 1);
    // The latest captured query, parameters filled in from what was captured.
    assert_eq!(
        blocker.sql.as_deref(),
        Some("update t set b = 42 where id = 1")
    );
    assert!(blocker.query_id.is_some());
    assert_eq!(
        store.mapped_blocker(1, 4002).unwrap().unwrap().connection,
        2
    );
}

#[test]
fn unknown_other_listener_and_closed_backends_do_not_map() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[
            opened(1),
            key(1, 4001),
            opened(2),
            key(2, 4002),
            closed(2, 3_000),
        ])
        .unwrap();
    assert_eq!(store.mapped_blocker(1, 9999).unwrap(), None);
    assert_eq!(store.mapped_blocker(7, 4001).unwrap(), None);
    assert_eq!(store.mapped_blocker(1, 4002).unwrap(), None);
}

#[test]
fn a_connection_without_queries_maps_without_a_query() {
    let mut store = Store::open_in_memory().unwrap();
    store.insert(&[opened(1), key(1, 4001)]).unwrap();
    let blocker = store.mapped_blocker(1, 4001).unwrap().unwrap();
    assert_eq!((blocker.query_id, blocker.sql), (None, None));
}

#[test]
fn waits_are_handed_out_once_with_the_backend_pid() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[
            opened(1),
            key(1, 4001),
            waiting(1, 2_000),
            opened(2),
            waiting(2, 2_100),
        ])
        .unwrap();
    let waits = store.take_waits();
    assert_eq!(waits.len(), 2);
    assert_eq!(waits[0].pid, Some(4001));
    assert_eq!(waits[0].started_at_ms, 2_000);
    assert_eq!(waits[1].pid, None);
    assert!(store.take_waits().is_empty());
}

#[test]
fn the_issue_is_filed_on_the_query_that_waited() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[opened(1), query(1, 2_000, "update t set a = $1")])
        .unwrap();
    let (id, sql) = store.find_query(1, 2_000).unwrap().unwrap();
    assert_eq!(sql, "update t set a = 42");
    assert_eq!(store.find_query(1, 2_001).unwrap(), None);
    store
        .add_issue(
            id,
            &Issue {
                rule: Rule::BlockedByLock,
                detail: "Waited 1.0 s for a lock.".into(),
            },
        )
        .unwrap();
    assert!(issue_rules(&store).contains(&Rule::BlockedByLock));
    // A pruned query is skipped without an error.
    store
        .add_issue(
            9999,
            &Issue {
                rule: Rule::BlockedByLock,
                detail: String::new(),
            },
        )
        .unwrap();
}
