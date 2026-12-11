use serde_json::json;

use super::*;
use crate::AutoExplain;

fn stored() -> (Store, i64) {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[opened(1), query(1, 2_000, "select a from t where id = 1")])
        .unwrap();
    let id = store.queries(&latest(10)).unwrap()[0].id;
    (store, id)
}

#[test]
fn config_is_kept_per_listener() {
    let (store, _) = stored();
    assert_eq!(store.auto_explain(1).unwrap(), AutoExplain::default());
    let config = AutoExplain {
        enabled: true,
        user: "app".into(),
        database: "orders".into(),
        analyze: false,
    };
    store.set_auto_explain(1, config.clone()).unwrap();
    store.set_auto_explain(2, AutoExplain::default()).unwrap();
    assert_eq!(store.auto_explain(1).unwrap(), config);
    assert!(!store.auto_explain(2).unwrap().enabled);
}

#[test]
fn a_plan_comes_back_with_its_findings_as_issues() {
    let (mut store, id) = stored();
    assert_eq!(store.plan(id).unwrap(), None);
    let finding = Issue {
        rule: Rule::FullScan,
        detail: "Full scan of t (about 50000 rows).".into(),
    };
    store
        .save_plan(
            id,
            &json!({"root": {"kind": "Seq Scan"}}),
            std::slice::from_ref(&finding),
        )
        .unwrap();
    assert_eq!(store.plan(id).unwrap().unwrap()["root"]["kind"], "Seq Scan");
    let groups = store.issue_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].rule, Rule::FullScan);
    assert_eq!(groups[0].latest_query, id);
    assert!(
        store.queries(&latest(10)).unwrap()[0]
            .issues
            .contains(&finding)
    );
}

#[test]
fn a_pruned_query_is_skipped() {
    let (mut store, id) = stored();
    store.save_plan(id + 100, &json!({}), &[]).unwrap();
    assert_eq!(store.plan(id + 100).unwrap(), None);
}
