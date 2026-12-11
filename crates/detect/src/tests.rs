use super::*;

#[test]
fn fingerprints_ignore_literals_case_and_whitespace() {
    let a = fingerprint("select * from Orders where id = 42 and note = 'x';");
    let b = fingerprint("SELECT *\n  FROM orders\n WHERE id = $1 AND note = 'other' -- comment");
    assert_eq!(a, b);
    assert_eq!(a, "select * from orders where id = ? and note = ?");
}

#[test]
fn fingerprints_collapse_in_lists_and_keep_quoted_names() {
    assert_eq!(
        fingerprint(r#"select "Name" from t where id in (1, 2, 3)"#),
        r#"select "Name" from t where id in (?)"#
    );
    assert_eq!(
        fingerprint("select 1 from t where id in ($1,$2)"),
        fingerprint("select 1 from t where id in ($1)")
    );
}

#[test]
fn fingerprints_keep_punctuation_tight() {
    assert_eq!(
        fingerprint("SELECT o.*, count(*) FROM s.orders o WHERE o.data->>'k' = $1::text"),
        "select o.*, count(*) from s.orders o where o.data ->> ? = ?::text"
    );
}

#[test]
fn fingerprints_join_calls_but_space_keywords() {
    assert_eq!(
        fingerprint("SELECT pg_sleep(0.3), SUM (total) FROM t WHERE id IN(1) AND EXISTS(SELECT 1)"),
        "select pg_sleep(?), sum(total) from t where id in (?) and exists (select ?)"
    );
    assert_eq!(
        fingerprint("insert into t (a, b) values (1, 2)"),
        "insert into t (a, b) values (?)"
    );
}

#[test]
fn fingerprints_survive_unterminated_strings() {
    assert_eq!(fingerprint("select  'oops"), "select 'oops");
}

#[test]
fn select_star_rule() {
    assert!(select_star_without_limit("select * from orders"));
    assert!(select_star_without_limit(
        "select o.* from orders o join users u on u.id = o.user_id"
    ));
    assert!(select_star_without_limit("(select * from orders)"));
    assert!(!select_star_without_limit("select * from orders limit 10"));
    assert!(!select_star_without_limit(
        "select * from orders fetch first 5 rows only"
    ));
    assert!(!select_star_without_limit("select id, total from orders"));
    assert!(!select_star_without_limit("select count(*) from orders"));
    assert!(!select_star_without_limit(
        "insert into a select * from b limit 1"
    ));
    assert!(!select_star_without_limit("not sql at all"));
}

fn rules(f: impl FnOnce(&mut Rules)) -> Rules {
    let mut r = Rules::default();
    f(&mut r);
    r
}

fn flagged(analysis: &Analysis) -> Vec<Rule> {
    analysis.issues.iter().map(|i| i.rule).collect()
}

#[test]
fn slow_query_rule() {
    let mut d = Detector::new(Rules::default());
    assert_eq!(
        flagged(&d.check(1, 0, 250_000, "select 1")),
        [Rule::SlowQuery]
    );
    assert_eq!(flagged(&d.check(1, 0, 199_999, "select 1")), []);
    d.rules = rules(|r| r.slow_query = false);
    assert_eq!(flagged(&d.check(1, 0, 10_000_000, "select 1")), []);
}

#[test]
fn n_plus_one_rule() {
    let mut d = Detector::new(rules(|r| r.n_plus_one_count = 3));
    let run = |d: &mut Detector, conn, at, id: u32| {
        flagged(&d.check(
            conn,
            at,
            100,
            &format!("select * from users where id = {id} limit 1"),
        ))
    };
    assert_eq!(run(&mut d, 1, 0, 1), []);
    assert_eq!(run(&mut d, 1, 10, 2), []);
    assert_eq!(run(&mut d, 2, 20, 3), [], "other connections do not count");
    assert_eq!(run(&mut d, 1, 30, 3), [Rule::NPlusOne]);
    assert_eq!(run(&mut d, 1, 2000, 4), [], "outside the window");
    d.forget(1);
    assert!(d.recent.keys().all(|(c, _)| *c != 1));
}

#[test]
fn n_plus_one_ignores_writes_and_different_shapes() {
    let mut d = Detector::new(rules(|r| r.n_plus_one_count = 2));
    for i in 0..5 {
        assert!(flagged(&d.check(1, i, 100, &format!("update t set a = {i}"))).is_empty());
    }
    assert!(flagged(&d.check(1, 10, 100, "select a from t")).is_empty());
    assert!(flagged(&d.check(1, 11, 100, "select b from t")).is_empty());
}

#[test]
fn select_star_rule_in_detector() {
    let mut d = Detector::new(Rules::default());
    let a = d.check(1, 0, 100, "select * from orders where status = 'paid'");
    assert_eq!(flagged(&a), [Rule::SelectStar]);
    assert_eq!(a.fingerprint, "select * from orders where status = ?");
    d.rules = rules(|r| r.select_star = false);
    assert!(flagged(&d.check(1, 0, 100, "select * from orders")).is_empty());
}

#[test]
fn rules_deserialize_with_defaults() {
    let r: Rules = serde_json::from_str(r#"{"slowQueryMs": 50}"#).unwrap();
    assert_eq!(r.slow_query_ms, 50);
    assert_eq!(r.n_plus_one_count, 10);
}

fn runtime(f: impl FnOnce(&mut Runtime)) -> Runtime {
    let mut r = Runtime::default();
    f(&mut r);
    r
}

#[test]
fn long_transaction_flags_once_per_transaction() {
    let mut d = Detector::new(Rules::default());
    let mut run = |at: u64, begun: u64| {
        flagged(&d.check_with(
            1,
            at,
            1000,
            "update t set a = 1",
            &runtime(|r| {
                r.txn_started_at_ms = Some(begun);
            }),
        ))
    };
    assert_eq!(run(5_000, 0), []);
    assert_eq!(run(11_000, 0), [Rule::LongTransaction]);
    assert_eq!(run(12_000, 0), []);
    assert_eq!(
        run(30_000, 20_000),
        [Rule::LongTransaction],
        "a new transaction"
    );
}

#[test]
fn idle_in_transaction_uses_its_own_limit() {
    let mut d = Detector::new(Rules::default());
    let idle = |ms| runtime(|r| r.idle_in_txn_ms = Some(ms));
    assert!(flagged(&d.check_with(1, 0, 100, "select 1", &idle(4_999))).is_empty());
    assert_eq!(
        flagged(&d.check_with(1, 0, 100, "select 1", &idle(5_000))),
        [Rule::LongTransaction]
    );
    d.rules.long_transaction = false;
    assert!(flagged(&d.check_with(1, 0, 100, "select 1", &idle(60_000))).is_empty());
}

#[test]
fn unbounded_result_needs_many_rows_or_bytes_and_no_limit() {
    let mut d = Detector::new(Rules::default());
    let big = runtime(|r| r.rows = Some(5_001));
    let heavy = runtime(|r| r.bytes = (4 << 20) + 1);
    let small = runtime(|r| r.rows = Some(5_000));
    assert_eq!(
        flagged(&d.check_with(1, 0, 100, "select id from t", &big)),
        [Rule::UnboundedResult]
    );
    assert_eq!(
        flagged(&d.check_with(1, 0, 100, "select id from t", &heavy)),
        [Rule::UnboundedResult]
    );
    assert!(flagged(&d.check_with(1, 0, 100, "select id from t", &small)).is_empty());
    assert!(flagged(&d.check_with(1, 0, 100, "select id from t limit 10000", &big)).is_empty());
    assert!(
        flagged(&d.check_with(1, 0, 100, "select id from t fetch first 9 rows only", &big))
            .is_empty()
    );
    assert!(flagged(&d.check_with(1, 0, 100, "update t set a = 1", &big)).is_empty());
}

#[test]
fn unknown_traffic_is_flagged_once_per_connection() {
    let mut d = Detector::new(Rules::default());
    assert!(
        d.unknown_traffic(1, "COPY data is forwarded without decoding.")
            .is_some()
    );
    assert!(d.unknown_traffic(1, "again").is_none());
    assert!(d.unknown_traffic(2, "other").is_some());
    d.forget(1);
    assert!(d.unknown_traffic(1, "reused id").is_some());
    d.rules.unknown_traffic = false;
    assert!(d.unknown_traffic(3, "off").is_none());
}
