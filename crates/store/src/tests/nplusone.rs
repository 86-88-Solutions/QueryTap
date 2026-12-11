use super::*;

fn loop_of(connection: u64, from: u64, n: u64) -> Vec<Event> {
    (0..n)
        .map(|i| {
            query(
                connection,
                from + i * 10,
                &format!("select name from users where id = {i} order by id limit 1"),
            )
        })
        .collect()
}

fn burst_issues(store: &Store) -> Vec<(String, Option<i64>, Option<i64>)> {
    store
        .conn
        .prepare("select detail, first_query, last_query from issues where rule = 'n_plus_one'")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn one_issue_per_burst_links_first_and_last_query() {
    let mut store = Store::open_in_memory().unwrap();
    let mut events = vec![opened(1)];
    events.extend(loop_of(1, 1_000, 14));
    events.extend(loop_of(1, 5_000, 12));
    let records = store.insert(&events).unwrap();

    let issues = burst_issues(&store);
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[0].1, Some(records[0].id));
    assert_eq!(issues[0].2, Some(records[13].id));
    assert!(
        issues[0].0.starts_with("Ran 14 times in 130 ms"),
        "{}",
        issues[0].0
    );
    assert_eq!(issues[1].1, Some(records[14].id));
    assert_eq!(issues[1].2, Some(records[25].id));

    let group = &store.issue_groups().unwrap()[0];
    assert_eq!((group.rule, group.count), (Rule::NPlusOne, 2));
    assert_eq!(group.first_query, Some(records[14].id));
    assert_eq!(group.last_query, Some(records[25].id));
}

#[test]
fn interleaved_connections_each_get_their_own_burst() {
    let mut store = Store::open_in_memory().unwrap();
    let mut events = vec![opened(1), opened(2)];
    for (a, b) in loop_of(1, 1_000, 11).into_iter().zip(loop_of(2, 1_005, 11)) {
        events.extend([a, b]);
    }
    store.insert(&events).unwrap();
    assert_eq!(burst_issues(&store).len(), 2);
}

#[test]
fn recheck_rebuilds_bursts_and_honours_new_settings() {
    let mut store = Store::open_in_memory().unwrap();
    let mut events = vec![opened(1)];
    events.extend(loop_of(1, 1_000, 12));
    store.insert(&events).unwrap();
    store
        .set_rules(&Rules {
            n_plus_one_count: 20,
            ..Rules::default()
        })
        .unwrap();
    store.recheck(0, 10_000).unwrap();
    assert!(burst_issues(&store).is_empty());

    store.set_rules(&Rules::default()).unwrap();
    store.recheck(0, 10_000).unwrap();
    let issues = burst_issues(&store);
    assert_eq!(issues.len(), 1);
    assert!(issues[0].0.starts_with("Ran 12 times"), "{}", issues[0].0);
    assert!(issues[0].1.is_some() && issues[0].2.is_some());
}
