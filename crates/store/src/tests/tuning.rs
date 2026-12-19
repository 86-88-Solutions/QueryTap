use super::*;

#[test]
fn listener_overrides_apply_per_listener_and_persist() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    let tuning = Tuning {
        listeners: [(
            2,
            serde_json::from_str::<RulesOverride>(r#"{"selectStar": false}"#).unwrap(),
        )]
        .into(),
        ..Tuning::default()
    };
    Store::open(&path, &test_key())
        .unwrap()
        .set_tuning(&tuning)
        .unwrap();
    let mut store = Store::open(&path, &test_key()).unwrap();
    assert_eq!(store.tuning().unwrap(), tuning);
    let Event::Query(mut other) = query(2, 1, "select * from t") else {
        unreachable!()
    };
    other.listener = 2;
    let records = store
        .insert(&[query(1, 1, "select * from t"), Event::Query(other)])
        .unwrap();
    assert_eq!(records[0].issues.len(), 1);
    assert!(records[1].issues.is_empty());
}

#[test]
fn muting_hides_a_query_shape_and_unmuting_restores_it() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[query(1, 1, "select * from t where id = 1")])
        .unwrap();
    let fingerprint = store.issue_groups().unwrap()[0].fingerprint.clone();
    store.mute(&fingerprint).unwrap();
    store.mute(&fingerprint).unwrap();
    assert_eq!(store.tuning().unwrap().muted, vec![fingerprint.clone()]);
    assert!(store.issue_groups().unwrap().is_empty());
    assert!(issue_rules(&store).is_empty());

    let records = store
        .insert(&[query(1, 2, "select * from t where id = 2")])
        .unwrap();
    assert!(records[0].issues.is_empty());

    store.unmute(&fingerprint).unwrap();
    assert_eq!(store.issue_groups().unwrap()[0].count, 1);
    assert_eq!(issue_rules(&store), [Rule::SelectStar]);
}

#[test]
fn excluded_tables_are_not_flagged() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .set_tuning(&Tuning {
            exclusions: vec![Exclusion {
                rule: Rule::SelectStar,
                table: "schema_migrations".into(),
            }],
            ..Tuning::default()
        })
        .unwrap();
    let records = store
        .insert(&[
            query(1, 1, "select * from schema_migrations"),
            query(1, 2, "select * from orders"),
        ])
        .unwrap();
    assert!(records[0].issues.is_empty());
    assert_eq!(records[1].issues.len(), 1);
}
