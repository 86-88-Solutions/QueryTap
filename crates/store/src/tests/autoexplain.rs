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
        analyze: true,
        buffers: true,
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
            Some(25_000.0),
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
    store.save_plan(id + 100, &json!({}), None, &[]).unwrap();
    assert_eq!(store.plan(id + 100).unwrap(), None);
}

fn insert_shape(store: &mut Store, n: usize) -> Vec<i64> {
    let batch: Vec<_> = (0..n)
        .map(|i| query(1, 2_000 + i as u64, "select a from t where id = 1"))
        .collect();
    store.insert(&batch).unwrap();
    let mut ids: Vec<i64> = store
        .queries(&latest(100))
        .unwrap()
        .iter()
        .map(|q| q.id)
        .collect();
    ids.sort();
    ids
}

#[test]
fn every_plan_is_kept_in_the_history_of_its_shape() {
    let mut store = Store::open_in_memory().unwrap();
    store.insert(&[opened(1)]).unwrap();
    let ids = insert_shape(&mut store, 2);
    assert_eq!(
        store.last_plan(1, "select a from t where id = ?").unwrap(),
        None
    );
    store
        .save_plan(ids[0], &json!({"n": 1}), Some(10.0), &[])
        .unwrap();
    let regressed = Issue {
        rule: Rule::PlanRegressed,
        detail: "Total cost grew.".into(),
    };
    store
        .save_plan(ids[1], &json!({"n": 2}), Some(90.0), &[regressed])
        .unwrap();
    let history = store.plan_history(ids[0]).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].cost, Some(90.0));
    assert!(history[0].worse);
    assert_eq!(history[0].reason.as_deref(), Some("Total cost grew."));
    assert!(!history[1].worse);
    assert_eq!(store.history_plan(history[1].id).unwrap().unwrap()["n"], 1);
    let last = store
        .last_plan(1, &store.queries(&latest(1)).unwrap()[0].fingerprint)
        .unwrap();
    assert_eq!(last.unwrap()["n"], 2);
    assert_eq!(store.issue_groups().unwrap()[0].rule, Rule::PlanRegressed);
}

#[test]
fn the_history_is_capped_per_shape() {
    let mut store = Store::open_in_memory().unwrap();
    store.insert(&[opened(1)]).unwrap();
    let ids = insert_shape(&mut store, 25);
    for (i, id) in ids.iter().enumerate() {
        store.save_plan(*id, &json!({"n": i}), None, &[]).unwrap();
    }
    let history = store.plan_history(ids[0]).unwrap();
    assert_eq!(history.len(), 20);
    assert_eq!(store.history_plan(history[0].id).unwrap().unwrap()["n"], 24);
    assert_eq!(store.history_plan(history[19].id).unwrap().unwrap()["n"], 5);
}

#[test]
fn history_follows_retention() {
    let mut store = Store::open_in_memory().unwrap();
    store.insert(&[opened(1)]).unwrap();
    let ids = insert_shape(&mut store, 1);
    store.save_plan(ids[0], &json!({}), Some(1.0), &[]).unwrap();
    assert_eq!(store.plan_history(ids[0]).unwrap().len(), 1);
    store
        .set_retention(&crate::Retention {
            max_age_days: Some(1),
            max_bytes: None,
            stats_days: Some(90),
            compact_at: None,
            audit_days: Some(365),
        })
        .unwrap();
    store.prune(u64::MAX / 2).unwrap();
    assert!(store.plan_history(ids[0]).unwrap().is_empty());
}

#[test]
fn latest_plan_and_totals_per_shape() {
    let mut store = Store::open_in_memory().unwrap();
    store.insert(&[opened(1)]).unwrap();
    let ids = insert_shape(&mut store, 3);
    store
        .save_plan(ids[0], &json!({"n": 1}), None, &[])
        .unwrap();
    store
        .save_plan(ids[2], &json!({"n": 3}), None, &[])
        .unwrap();
    let plans = store.latest_plans(1).unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].1["n"], 3);
    assert!(store.latest_plans(2).unwrap().is_empty());
    let totals = store.shape_totals(1).unwrap();
    assert_eq!(totals[&plans[0].0].0, 3);
    let sql = store.latest_plan_sql(1).unwrap();
    assert_eq!(sql[&plans[0].0], "select a from t where id = 1");
}
