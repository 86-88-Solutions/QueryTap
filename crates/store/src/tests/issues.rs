use super::*;

#[test]
fn stores_issues_and_groups_them() {
    let mut store = Store::open_in_memory().unwrap();
    let mut events = vec![opened(1)];
    for i in 0..12 {
        events.push(query(
            1,
            1_000 + i,
            &format!("select * from users where id = {i}"),
        ));
    }
    events.push(query(1, 2_000, "select id from users order by id limit 1"));
    let records = store.insert(&events).unwrap();
    let rules: Vec<Rule> = records[9].issues.iter().map(|i| i.rule).collect();
    assert_eq!(rules, [Rule::NPlusOne, Rule::SelectStar]);
    assert!(records[12].issues.is_empty());

    let groups = store.issue_groups().unwrap();
    let count = |rule| groups.iter().find(|g| g.rule == rule).map(|g| g.count);
    assert_eq!(count(Rule::SelectStar), Some(12));
    assert_eq!(count(Rule::NPlusOne), Some(1));
    assert_eq!(groups[0].fingerprint, "select * from users where id = ?");
    assert_eq!(groups[0].latest_query, records[11].id);

    let only = |filter: QueryFilter| store.queries(&filter).unwrap().len();
    assert_eq!(
        only(QueryFilter {
            issues_only: true,
            ..latest(0)
        }),
        12
    );
    assert_eq!(
        only(QueryFilter {
            rule: Some(Rule::NPlusOne),
            ..latest(0)
        }),
        1
    );
    let fingerprint = Some("select id from users order by id limit ?".to_string());
    assert_eq!(
        only(QueryFilter {
            fingerprint,
            ..latest(0)
        }),
        1
    );
    assert_eq!(store.queries(&latest(1)).unwrap()[0].issues, vec![]);
    assert_eq!(
        store.queries(&latest(2)).unwrap()[1].issues,
        records[11].issues
    );

    store
        .set_retention(&Retention {
            max_age_days: Some(1),
            max_bytes: None,
            stats_days: Some(90),
            compact_at: None,
            audit_days: Some(365),
        })
        .unwrap();
    store.prune(10 * 24 * 60 * 60 * 1000).unwrap();
    assert!(store.issue_groups().unwrap().is_empty());
}

#[test]
fn rule_changes_apply_to_new_queries_and_persist() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    {
        let mut store = Store::open(&path, &test_key()).unwrap();
        let rules = Rules {
            select_star: false,
            slow_query_ms: 1,
            ..Rules::default()
        };
        store.set_rules(&rules).unwrap();
    }
    let mut store = Store::open(&path, &test_key()).unwrap();
    assert!(!store.rules().unwrap().select_star);
    let records = store.insert(&[query(1, 1, "select * from t")]).unwrap();
    let rules: Vec<Rule> = records[0].issues.iter().map(|i| i.rule).collect();
    assert_eq!(rules, [Rule::SlowQuery]);
}

#[test]
fn runtime_rules_flag_stored_queries() {
    let mut store = Store::open_in_memory().unwrap();
    let Event::Query(mut q) = query(1, 20_000, "select id from t") else {
        unreachable!()
    };
    q.rows = Some(6_000);
    q.txn_started_at_ms = Some(1_000);
    let records = store.insert(&[Event::Query(q)]).unwrap();
    let rules: Vec<Rule> = records[0].issues.iter().map(|i| i.rule).collect();
    assert_eq!(rules, [Rule::LongTransaction, Rule::UnboundedResult]);
}

#[test]
fn recheck_replaces_issues_in_the_range_only() {
    let mut store = Store::open_in_memory().unwrap();
    let Event::Query(mut long) = query(1, 20_000, "select id from t") else {
        unreachable!()
    };
    long.txn_started_at_ms = Some(1_000);
    store
        .insert(&[
            query(1, 100, "select * from t"),
            query(1, 200, "select * from schema_migrations"),
            query(1, 900, "select * from u"),
            Event::Query(long),
        ])
        .unwrap();
    assert_eq!(store.issue_groups().unwrap().len(), 4);

    let mut tuning = store.tuning().unwrap();
    tuning.exclusions.push(Exclusion {
        rule: Rule::SelectStar,
        table: "t".into(),
    });
    store.set_tuning(&tuning).unwrap();
    store
        .set_rules(&Rules {
            slow_query_ms: 1,
            ..Rules::default()
        })
        .unwrap();

    let done = store.recheck(0, 500).unwrap();
    assert_eq!((done.queries, done.issues), (2, 3));
    let groups = store.issue_groups().unwrap();
    let has = |rule, sql: &str| {
        groups
            .iter()
            .any(|g| g.rule == rule && g.fingerprint == querytap_detect::fingerprint(sql))
    };
    assert!(!has(Rule::SelectStar, "select * from t"));
    assert!(has(Rule::SlowQuery, "select * from t"));
    assert!(has(Rule::SelectStar, "select * from schema_migrations"));
    // Outside the range and rules that need live data stay as they were.
    assert!(has(Rule::SelectStar, "select * from u"));
    assert!(!has(Rule::SlowQuery, "select * from u"));
    assert!(groups.iter().any(|g| g.rule == Rule::LongTransaction));
}

fn failing(connection: u64, at_ms: u64, code: &str) -> Event {
    let mut event = query(connection, at_ms, "update t set a = 1 where id = 1");
    if let Event::Query(q) = &mut event {
        q.error = Some(DbError {
            code: code.into(),
            ..DbError::default()
        });
    }
    event
}

#[test]
fn stores_lock_conflicts_and_error_spikes_and_rechecks_them() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .set_rules(&Rules {
            error_spike_count: 3,
            ..Rules::default()
        })
        .unwrap();
    let events: Vec<_> = (0..3).map(|i| failing(1, 100 + i, "40P01")).collect();
    let records = store.insert(&events).unwrap();
    let rules = |i: usize| records[i].issues.iter().map(|x| x.rule).collect::<Vec<_>>();
    assert_eq!(rules(0), [Rule::LockConflict]);
    assert_eq!(rules(2), [Rule::LockConflict, Rule::ErrorSpike]);

    store
        .set_rules(&Rules {
            lock_conflict: false,
            ..Rules::default()
        })
        .unwrap();
    store.recheck(0, 1_000).unwrap();
    let found: Vec<_> = store
        .issue_groups()
        .unwrap()
        .into_iter()
        .map(|g| g.rule)
        .collect();
    assert!(!found.contains(&Rule::LockConflict) && !found.contains(&Rule::ErrorSpike));
}

#[test]
fn stores_connection_issues_on_a_placeholder_and_skips_it_on_recheck() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .set_rules(&Rules {
            connection_churn_count: 2,
            ..Rules::default()
        })
        .unwrap();
    let records = store
        .insert(&[opened(1), closed(1, 2_000), opened(2), closed(2, 3_000)])
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(&*records[0].sql, "/* connection */");
    assert_eq!(records[0].issues[0].rule, Rule::ConnectionChurn);
    let done = store.recheck(0, 10_000).unwrap();
    assert_eq!(done.queries, 0);
    assert_eq!(store.issue_groups().unwrap().len(), 1);
}
