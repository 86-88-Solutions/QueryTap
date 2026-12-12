//! Rules on MySQL and MariaDB syntax.

use super::*;

fn mysql() -> Runtime {
    Runtime {
        dialect: Dialect::MySql,
        ..Runtime::default()
    }
}

fn rules_of(d: &mut Detector, sql: &str, runtime: &Runtime) -> Vec<Rule> {
    d.check_with(1, 0, 10, sql, runtime)
        .issues
        .iter()
        .map(|i| i.rule)
        .filter(|r| *r != Rule::RepeatedQuery)
        .collect()
}

#[test]
fn fingerprints_mysql_literals_and_quotes() {
    let a = fingerprint_as(
        "SELECT * FROM `orders` WHERE `name` = \"bob\" # who\n AND id IN (1, 2, 3)",
        Dialect::MySql,
    );
    let b = fingerprint_as(
        "select * from `orders` where `name` = 'al' and id in (?)",
        Dialect::MySql,
    );
    assert_eq!(a, b);
    assert!(!a.contains("bob"), "{a}");
}

#[test]
fn finds_shapes_in_mysql_syntax() {
    let s = shapes(
        "select * from `t` order by rand() limit 50000, 20",
        Dialect::MySql,
    );
    assert_eq!(s.max_offset, 50_000);
    assert!(s.order_by_random);
    assert_eq!(shapes("select ? , ?", Dialect::MySql).params, 2);
    assert!(select_star_without_limit(
        "select * from `orders`",
        Dialect::MySql
    ));
    assert_eq!(
        tables("update `shop`.`Orders` set a = 1", Dialect::MySql),
        ["shop.orders"]
    );
}

#[test]
fn flags_mysql_queries() {
    let mut d = Detector::new(Rules::default());
    let found = rules_of(&mut d, "select * from `orders` order by rand()", &mysql());
    assert!(found.contains(&Rule::SelectStar), "{found:?}");
    assert!(found.contains(&Rule::OrderByRandom), "{found:?}");
}

#[test]
fn maps_mysql_lock_errors() {
    let mut d = Detector::new(Rules::default());
    for code in ["1213", "1205"] {
        let runtime = Runtime {
            error_code: Some(code.into()),
            ..mysql()
        };
        let found = rules_of(&mut d, "update t set a = 1 where id = 1", &runtime);
        assert!(found.contains(&Rule::LockConflict), "{code}: {found:?}");
    }
}
