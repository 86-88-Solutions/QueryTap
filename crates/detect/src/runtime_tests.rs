use super::*;

fn rules(f: impl FnOnce(&mut Rules)) -> Rules {
    let mut r = Rules::default();
    f(&mut r);
    r
}

fn rules_of(a: &Analysis) -> Vec<Rule> {
    a.issues
        .iter()
        .map(|i| i.rule)
        .filter(|r| *r != Rule::RepeatedQuery)
        .collect()
}

fn failed(code: &str) -> Runtime {
    Runtime {
        error_code: Some(code.into()),
        ..Runtime::default()
    }
}

fn in_txn(begun: u64) -> Runtime {
    Runtime {
        txn_started_at_ms: Some(begun),
        ..Runtime::default()
    }
}

#[test]
fn chatty_transaction_flags_once_per_transaction() {
    let mut d = Detector::new(rules(|r| r.chatty_transaction_statements = 3));
    let mut run = |begun| rules_of(&d.check_with(1, 0, 10, "select 1", &in_txn(begun)));
    assert_eq!((run(1), run(1)), (vec![], vec![]));
    assert_eq!(run(1), [Rule::ChattyTransaction]);
    assert_eq!(run(1), []);
    assert_eq!((run(2), run(2)), (vec![], vec![]));
    assert_eq!(run(2), [Rule::ChattyTransaction], "a new transaction");
}

#[test]
fn chatty_transaction_can_be_off_and_ignores_autocommit() {
    let mut d = Detector::new(rules(|r| {
        r.chatty_transaction_statements = 1;
        r.chatty_transaction = false;
    }));
    assert!(
        d.check_with(1, 0, 10, "select 1", &in_txn(1))
            .issues
            .is_empty()
    );
    d.set_rules(rules(|r| r.chatty_transaction_statements = 1));
    assert!(d.check(1, 0, 10, "select 1").issues.is_empty());
}

#[test]
fn lock_conflicts_come_from_sqlstate() {
    let mut d = Detector::default();
    for code in ["40P01", "55P03", "40001"] {
        let a = d.check_with(1, 0, 10, "update t set a = 1 where id = 1", &failed(code));
        assert_eq!(rules_of(&a), [Rule::LockConflict], "{code}");
    }
    let a = d.check_with(1, 0, 10, "select 1", &failed("42P01"));
    assert!(a.issues.is_empty());
    d.rules.lock_conflict = false;
    assert!(
        d.check_with(1, 0, 10, "select 1", &failed("40P01"))
            .issues
            .is_empty()
    );
}

#[test]
fn error_spike_counts_per_query_and_per_listener() {
    let mut d = Detector::new(rules(|r| r.error_spike_count = 3));
    let mut run = |at, sql: &str| rules_of(&d.check_with(1, at, 10, sql, &failed("23505")));
    assert_eq!((run(0, "select 1"), run(10, "select 1")), (vec![], vec![]));
    assert_eq!(run(20, "select 1"), [Rule::ErrorSpike]);
    assert_eq!(run(30, "select 1"), [], "counting starts over");
    assert_eq!(run(40, "select a from t2"), []);
    assert_eq!(
        run(50, "select a from t3"),
        [Rule::ErrorSpike],
        "three errors on the listener"
    );
    assert_eq!(
        run(60_000, "select a from t4"),
        [],
        "old errors left the window"
    );
}

#[test]
fn error_spike_describes_what_repeated() {
    let mut d = Detector::new(rules(|r| r.error_spike_count = 2));
    let run = |d: &mut Detector, sql| d.check_with(1, 0, 10, sql, &failed("23505")).issues;
    run(&mut d, "select 1");
    assert!(
        run(&mut d, "select 1")[0]
            .detail
            .starts_with("This query failed 2 times")
    );
    let mut d = Detector::new(rules(|r| r.error_spike_count = 2));
    run(&mut d, "select 1");
    assert!(
        run(&mut d, "select a from t2")[0]
            .detail
            .starts_with("2 statements failed")
    );
}

#[test]
fn too_many_connections_flags_once_until_the_count_drops() {
    let mut d = Detector::new(rules(|r| r.max_connections_per_client = 2));
    let open = |d: &mut Detector, id, client| d.connection_opened(1, id, client);
    assert!(open(&mut d, 1, "10.0.0.1:5000").is_none());
    assert!(open(&mut d, 2, "10.0.0.1:5001").is_none());
    assert!(open(&mut d, 9, "10.0.0.2:5000").is_none());
    let issue = open(&mut d, 3, "10.0.0.1:5002").unwrap();
    assert_eq!(issue.rule, Rule::TooManyConnections);
    assert!(issue.detail.starts_with("10.0.0.1 has 3 open connections"));
    assert!(open(&mut d, 4, "10.0.0.1:5003").is_none());
    for id in [1, 2, 3] {
        d.connection_closed(1, id, 0);
    }
    assert!(open(&mut d, 5, "10.0.0.1:5004").is_none());
    assert!(
        open(&mut d, 6, "10.0.0.1:5005").is_some(),
        "over the limit again"
    );
}

#[test]
fn connection_churn_counts_short_connections_per_client() {
    let mut d = Detector::new(rules(|r| {
        r.connection_churn_count = 3;
        r.connection_churn_queries = 2;
    }));
    let short = |d: &mut Detector, id: u64, queries: u64, at: u64| {
        d.connection_opened(1, id, "10.0.0.1:5000");
        for _ in 0..queries {
            d.check(id, at, 10, "select 1");
        }
        d.connection_closed(1, id, at)
    };
    assert!(short(&mut d, 1, 1, 0).is_none());
    assert!(short(&mut d, 2, 5, 10).is_none(), "ran more than the limit");
    assert!(short(&mut d, 3, 0, 20).is_none());
    let issue = short(&mut d, 4, 2, 30).unwrap();
    assert_eq!(issue.rule, Rule::ConnectionChurn);
    assert!(
        issue
            .detail
            .starts_with("10.0.0.1 opened and closed 3 connections")
    );
    assert!(short(&mut d, 5, 1, 40).is_none());
    assert!(
        short(&mut d, 6, 1, 60_000).is_none(),
        "old ones left the window"
    );
    d.set_rules(rules(|r| r.connection_churn = false));
    for id in 10..20 {
        assert!(short(&mut d, id, 0, 70_000).is_none());
    }
}
