use crate::Dialect;
use crate::{Detector, Rule, Rules, Runtime, shapes};

fn hits(rules: Rules, sql: &str) -> Vec<Rule> {
    Detector::new(rules)
        .check(1, 0, 0, sql)
        .issues
        .into_iter()
        .map(|i| i.rule)
        .collect()
}

fn only(rule: Rule, sql: &str) -> bool {
    hits(
        Rules {
            inlined_literals: true,
            ..Rules::default()
        },
        sql,
    )
    .contains(&rule)
}

#[test]
fn deep_offset_uses_the_limit() {
    assert!(only(
        Rule::DeepOffset,
        "select a from t order by a limit 10 offset 10000"
    ));
    assert!(only(
        Rule::DeepOffset,
        "select a from t order by a limit 10 offset 20000 rows"
    ));
    assert!(!only(
        Rule::DeepOffset,
        "select a from t order by a limit 10 offset 9999"
    ));
    assert!(!only(
        Rule::DeepOffset,
        "select a from t order by a limit 10 offset $1"
    ));
    assert_eq!(
        shapes("select 1 from t offset 5", Dialect::Postgres).max_offset,
        5
    );
}

#[test]
fn large_in_list_and_parameters() {
    let list = (0..200)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    assert!(only(
        Rule::LargeInList,
        &format!("select a from t where id in ({list})")
    ));
    assert!(!only(
        Rule::LargeInList,
        "select a from t where id in (1, 2, 3)"
    ));
    assert!(!only(
        Rule::LargeInList,
        "select a from t where id in (select id from u)"
    ));
    let params = (1..=1000)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(only(
        Rule::LargeInList,
        &format!("insert into t values ({params})")
    ));
    assert_eq!(shapes("select $2, $1", Dialect::Postgres).params, 2);
}

#[test]
fn order_by_random() {
    assert!(only(
        Rule::OrderByRandom,
        "select a from t order by random() limit 1"
    ));
    assert!(only(Rule::OrderByRandom, "select a from t order by RAND()"));
    assert!(!only(Rule::OrderByRandom, "select a from t order by a"));
    assert!(!only(
        Rule::OrderByRandom,
        "select random() from t order by a"
    ));
}

#[test]
fn cartesian_join() {
    for sql in [
        "select * from a cross join b",
        "select * from a, b",
        "select * from a join b",
        "select * from a, b where a.x = 1",
    ] {
        assert_eq!(
            only(Rule::CartesianJoin, sql),
            !sql.contains("where"),
            "{sql}"
        );
    }
    for sql in [
        "select * from a join b on a.id = b.a_id",
        "select * from a join b using (id)",
        "select * from a natural join b",
        "select * from a, b where a.id = b.id",
        "select * from a cross join unnest(a.items)",
        "select * from a join lateral (select 1) s on true",
    ] {
        assert!(!only(Rule::CartesianJoin, sql), "{sql}");
    }
}

#[test]
fn not_in_subquery() {
    assert!(only(
        Rule::NotInSubquery,
        "select a from t where id not in (select id from u)"
    ));
    assert!(only(
        Rule::NotInSubquery,
        "select a from t where exists (select 1 from u where id not in (select x from v))"
    ));
    assert!(!only(
        Rule::NotInSubquery,
        "select a from t where id not in (1, 2)"
    ));
    assert!(!only(
        Rule::NotInSubquery,
        "select a from t where id in (select id from u)"
    ));
    assert!(!only(
        Rule::NotInSubquery,
        "select a from t where not exists (select 1 from u)"
    ));
}

#[test]
fn inlined_literals_are_off_by_default() {
    let sql = "select a from t where id = 42 and name = 'x'";
    assert!(only(Rule::InlinedLiterals, sql));
    assert!(!hits(Rules::default(), sql).contains(&Rule::InlinedLiterals));
    assert!(!only(
        Rule::InlinedLiterals,
        "select a from t where id = $1"
    ));
    assert!(!only(
        Rule::InlinedLiterals,
        "select a from t where flag = true"
    ));
    assert!(!only(Rule::InlinedLiterals, "select 1"));
}

#[test]
fn switches_and_limits_apply() {
    let sql = "select a from t order by random() offset 500";
    let off = Rules {
        order_by_random: false,
        ..Rules::default()
    };
    assert!(hits(off, sql).is_empty());
    let low = Rules {
        deep_offset_rows: 100,
        ..off
    };
    assert_eq!(hits(low, sql), vec![Rule::DeepOffset]);
}

fn repeat(d: &mut Detector, at: u64, sql: &str, runtime: &Runtime) -> Vec<Rule> {
    d.check_with(1, at, 100, sql, runtime)
        .issues
        .into_iter()
        .map(|i| i.rule)
        .collect()
}

#[test]
fn repeated_query_needs_the_same_values() {
    let mut d = Detector::default();
    let same = Runtime {
        params_hash: 7,
        ..Runtime::default()
    };
    let sql = "select a from t where id = $1";
    assert!(repeat(&mut d, 0, sql, &same).is_empty());
    assert!(repeat(&mut d, 10, sql, &same).is_empty());
    assert_eq!(repeat(&mut d, 20, sql, &same), vec![Rule::RepeatedQuery]);
    assert!(repeat(&mut d, 30, sql, &same).is_empty());

    let mut d = Detector::default();
    for (at, hash) in [(0, 1), (10, 2), (20, 3), (30, 4)] {
        let different = Runtime {
            params_hash: hash,
            ..Runtime::default()
        };
        assert!(repeat(&mut d, at, sql, &different).is_empty());
    }
}

#[test]
fn repeated_query_ignores_writes_and_slow_spacing() {
    let mut d = Detector::default();
    let r = Runtime::default();
    for at in 0..5 {
        assert!(repeat(&mut d, at, "insert into t values (1)", &r).is_empty());
    }
    for at in [0, 2_000, 4_000, 6_000] {
        assert!(repeat(&mut d, at, "select a from t where id = 1", &r).is_empty());
    }
}

#[test]
fn repeated_prepare_counts_fresh_parses() {
    let mut d = Detector::default();
    let parsed = Runtime {
        parsed: true,
        ..Runtime::default()
    };
    let sql = "insert into t values ($1)";
    for at in 0..4 {
        assert!(repeat(&mut d, at, sql, &parsed).is_empty());
    }
    assert_eq!(repeat(&mut d, 4, sql, &parsed), vec![Rule::RepeatedPrepare]);

    let mut d = Detector::default();
    for at in 0..20 {
        assert!(repeat(&mut d, at, sql, &Runtime::default()).is_empty());
    }
}

#[test]
fn repeated_count_on_one_table() {
    let mut d = Detector::default();
    let r = Runtime::default();
    assert!(repeat(&mut d, 0, "select count(*) from orders", &r).is_empty());
    assert!(repeat(&mut d, 5, "SELECT COUNT(1) FROM public.orders", &r).is_empty());
    assert!(repeat(&mut d, 10, "select count(*) from users", &r).is_empty());
    assert_eq!(
        repeat(&mut d, 15, "select count(*) from orders", &r),
        vec![Rule::RepeatedCount]
    );

    for sql in [
        "select count(*) from orders where a = 1",
        "select count(*), max(a) from orders",
        "select count(*) from orders group by a",
        "select a from orders",
    ] {
        assert!(
            crate::shape::count_table(sql, Dialect::Postgres).is_none(),
            "{sql}"
        );
    }
    assert_eq!(
        crate::shape::count_table("select count(*) from S.Orders", Dialect::Postgres).as_deref(),
        Some("s.orders")
    );
}

#[test]
fn repeats_are_per_connection_and_forgotten() {
    let mut d = Detector::default();
    let r = Runtime::default();
    for conn in 1..=3 {
        assert!(
            d.check_with(conn, 0, 100, "select count(*) from t", &r)
                .issues
                .is_empty()
        );
    }
    d.forget(1);
    d.check_with(1, 1, 100, "select count(*) from t", &r);
    assert!(
        d.check_with(1, 2, 100, "select count(*) from t", &r)
            .issues
            .is_empty()
    );
}
