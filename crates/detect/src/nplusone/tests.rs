use super::*;
use crate::{Detector, Exclusion, Rule, Rules, Tuning};

fn rules() -> Rules {
    Rules {
        n_plus_one_count: 3,
        n_plus_one_window_ms: 100,
        ..Rules::default()
    }
}

fn select(id: u32) -> String {
    format!("select name from users where id = {id} order by id limit 1")
}

fn bursts(d: &mut Detector, conn: u64, at: u64, id: u32) -> Option<Burst> {
    d.check(conn, at, 2_000, &select(id)).burst
}

#[test]
fn opens_at_the_threshold_and_grows_without_a_second_issue() {
    let mut d = Detector::new(rules());
    assert_eq!(bursts(&mut d, 1, 0, 1), None);
    assert_eq!(bursts(&mut d, 1, 10, 2), None);
    let opened = d.check(1, 20, 2_000, &select(3));
    assert_eq!(opened.issues.len(), 1);
    assert_eq!(opened.issues[0].rule, Rule::NPlusOne);
    assert_eq!(
        opened.burst,
        Some(Burst {
            first_ms: 0,
            last_ms: 20,
            count: 3,
            total_us: 6_000,
            opened: true
        })
    );
    let next = d.check(1, 30, 2_000, &select(4));
    assert!(next.issues.is_empty());
    assert_eq!(
        next.burst,
        Some(Burst {
            first_ms: 0,
            last_ms: 30,
            count: 4,
            total_us: 8_000,
            opened: false
        })
    );
    assert!(opened.issues[0].detail.contains("Ran 3 times in 20 ms"));
}

#[test]
fn near_miss_stays_quiet() {
    let mut d = Detector::new(rules());
    assert_eq!(bursts(&mut d, 1, 0, 1), None);
    assert_eq!(bursts(&mut d, 1, 10, 2), None);
    assert_eq!(
        bursts(&mut d, 1, 500, 3),
        None,
        "third is outside the window"
    );
}

#[test]
fn window_expiry_ends_the_burst_and_the_next_one_reports_again() {
    let mut d = Detector::new(rules());
    for (i, at) in [0, 10, 20].into_iter().enumerate() {
        bursts(&mut d, 1, at, i as u32);
    }
    assert_eq!(bursts(&mut d, 1, 1_000, 9), None);
    assert_eq!(bursts(&mut d, 1, 1_010, 10), None);
    let again = d.check(1, 1_020, 2_000, &select(11));
    assert!(again.burst.is_some_and(|b| b.opened && b.first_ms == 1_000));
    assert_eq!(again.issues.len(), 1);
}

#[test]
fn connections_are_counted_apart() {
    let mut d = Detector::new(rules());
    for (i, conn) in [1, 2, 1, 2, 1, 2].into_iter().enumerate() {
        let burst = bursts(&mut d, conn, i as u64, i as u32);
        assert_eq!(burst.is_some(), i >= 4, "step {i}");
    }
    d.forget(1);
    assert_eq!(bursts(&mut d, 1, 7, 7), None);
}

#[test]
fn ignores_writes_and_different_shapes() {
    let mut d = Detector::new(rules());
    for i in 0..6 {
        let a = d.check(1, i, 100, &format!("update t set a = {i} where id = 1"));
        assert_eq!(a.burst, None);
    }
    assert_eq!(d.check(1, 10, 100, "select a from t").burst, None);
    assert_eq!(d.check(1, 11, 100, "select b from t").burst, None);
}

#[test]
fn off_muted_and_excluded_bursts_report_nothing() {
    let run = |d: &mut Detector| {
        (0..4)
            .map(|i| d.check(1, i, 100, "select a from users where id = 1"))
            .last()
            .unwrap()
    };
    let mut off = Detector::new(Rules {
        n_plus_one: false,
        ..rules()
    });
    assert_eq!(run(&mut off).burst, None);

    let mut muted = Detector::new(rules());
    muted.set_tuning(Tuning {
        muted: vec!["select a from users where id = ?".into()],
        ..Tuning::default()
    });
    assert_eq!(run(&mut muted).burst, None);

    let mut excluded = Detector::new(rules());
    excluded.set_tuning(Tuning {
        exclusions: vec![Exclusion {
            rule: Rule::NPlusOne,
            table: "users".into(),
        }],
        ..Tuning::default()
    });
    let last = run(&mut excluded);
    assert_eq!((last.burst, last.issues), (None, vec![]));
}

#[test]
fn listener_overrides_change_the_threshold() {
    let mut d = Detector::new(rules());
    let mut tuning = Tuning::default();
    tuning
        .listeners
        .insert(7, serde_json::from_str(r#"{"nPlusOneCount": 2}"#).unwrap());
    d.set_tuning(tuning);
    let runtime = crate::Runtime {
        listener: 7,
        ..Default::default()
    };
    d.check_with(1, 0, 100, &select(1), &runtime);
    let second = d.check_with(1, 1, 100, &select(2), &runtime);
    assert!(second.burst.is_some_and(|b| b.opened));
    assert_eq!(d.check(2, 0, 100, &select(1)).burst, None);
    assert_eq!(d.check(2, 1, 100, &select(2)).burst, None);
}
