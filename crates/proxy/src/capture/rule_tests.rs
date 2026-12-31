use super::*;
use crate::Engine;

fn with_rules(rules: Vec<MaskRule>) -> MaskConfig {
    MaskConfig {
        mode: MaskMode::Rules,
        rules,
        columns: Vec::new(),
        patterns: Vec::new(),
        hash_key: Some([7; 32]),
    }
}

fn rule(on: Match, action: Action) -> MaskRule {
    MaskRule {
        action,
        ..MaskRule::new(on)
    }
}

fn preset_finds(preset: Preset, value: &str) -> bool {
    let capture = Capture::new(
        CaptureLevel::Parameters,
        &with_rules(vec![rule(Match::Preset(preset), Action::Mask)]),
    )
    .unwrap();
    capture
        .trace(Engine::Postgres, "select $1", vec![Some(value.into())])
        .params[0]
        .as_deref()
        == Some(MASK)
}

#[test]
fn presets_find_real_values_and_skip_look_alikes() {
    let cases: &[(Preset, &[&str], &[&str])] = &[
        (
            Preset::Email,
            &["ann@example.com", "to: a.b+c@mail.example.co.uk"],
            &["ann@localhost", "@example.com", "not an email"],
        ),
        (
            Preset::Card,
            &[
                "4111 1111 1111 1111",
                "5500-0000-0000-0004",
                "378282246310005",
            ],
            &["4111 1111 1111 1112", "1234567890123", "2026-12-19"],
        ),
        (
            Preset::Iban,
            &["GB82 WEST 1234 5698 7654 32", "DE89370400440532013000"],
            &["GB82 WEST 1234 5698 7654 33", "AB12"],
        ),
        (
            Preset::Jwt,
            &[
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
            ],
            &["eyJhbGciOiJIUzI1NiJ9", "header.payload.signature"],
        ),
        (
            Preset::CloudKey,
            &[
                "AKIAIOSFODNN7EXAMPLE",
                "AIzaSyD-9tSrke72PouQMnMX-a7eZSW0jkFMBWY",
                "DefaultEndpointsProtocol=https;AccountKey=Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
            ],
            &["AKIA123", "AIza-too-short"],
        ),
        (
            Preset::Phone,
            &["+44 20 7946 0958", "(555) 123-4567", "+14155552671"],
            &["12345", "2026-12-19", "v1.2.3"],
        ),
        (
            Preset::UsSsn,
            &["123-45-6789", "ssn 078-05-1120"],
            &[
                "000-12-3456",
                "666-12-3456",
                "912-34-5678",
                "123-00-4567",
                "123456789",
            ],
        ),
        (
            Preset::UkNino,
            &["JG 10 37 75 A", "AB123456D"],
            &["BG123456A", "QQ123456E", "DQ123456A"],
        ),
    ];
    for (preset, hits, misses) in cases {
        for hit in *hits {
            assert!(preset_finds(*preset, hit), "{preset:?} missed {hit}");
        }
        for miss in *misses {
            assert!(!preset_finds(*preset, miss), "{preset:?} matched {miss}");
        }
    }
    assert_eq!(Preset::ALL.len(), cases.len());
}

#[test]
fn actions_mask_keep_last_four_or_hash() {
    let config = with_rules(vec![
        rule(Match::ColumnEquals("card".into()), Action::KeepLast4),
        rule(Match::ColumnContains("mail".into()), Action::Hash),
        rule(Match::ColumnRegex("^pass".into()), Action::Mask),
    ]);
    let capture = Capture::new(CaptureLevel::Parameters, &config).unwrap();
    let trace = capture.trace(
        Engine::Postgres,
        "update users set card = '4111111111111111', email = $1, password = 'x', scard = 'y' where id = $2",
        vec![Some("ann@example.com".into()), Some("7".into())],
    );
    assert!(trace.sql.contains("card = '***1111'"), "{}", trace.sql);
    assert!(trace.sql.contains("password = '***'"));
    assert!(
        trace.sql.contains("scard = 'y'"),
        "equals is exact: {}",
        trace.sql
    );
    let hashed = trace.params[0].clone().unwrap();
    assert!(hashed.starts_with('#') && hashed.len() == 13, "{hashed}");
    assert_eq!(trace.params[1].as_deref(), Some("7"));

    // Equal values hash the same, so they still group; another key gives another hash.
    let again = capture.trace(
        Engine::Postgres,
        "select 1 from users where email = $1",
        vec![Some("ann@example.com".into())],
    );
    assert_eq!(again.params[0].as_deref(), Some(hashed.as_str()));
    let other = Capture::new(
        CaptureLevel::Parameters,
        &MaskConfig {
            hash_key: Some([8; 32]),
            ..config
        },
    )
    .unwrap()
    .trace(
        Engine::Postgres,
        "select 1 from users where email = $1",
        vec![Some("ann@example.com".into())],
    );
    assert_ne!(other.params[0].as_deref(), Some(hashed.as_str()));
}

#[test]
fn drop_rules_drop_the_statement_on_capture_only() {
    let config = with_rules(vec![
        rule(Match::Comment("no-capture".into()), Action::Drop),
        rule(Match::ColumnEquals("pin".into()), Action::Drop),
    ]);
    let capture = Capture::new(CaptureLevel::Parameters, &config).unwrap();
    assert!(
        capture
            .query("select 1 /* no-capture */".into(), Vec::new())
            .is_none()
    );
    assert!(
        capture
            .query(
                "select 1 from t where pin = $1".into(),
                vec![Some("1234".into())]
            )
            .is_none()
    );
    let kept = capture
        .query(
            "select 1 from t where id = $1".into(),
            vec![Some("1".into())],
        )
        .unwrap();
    assert_eq!(kept.1, vec![Some("1".into())]);

    // Readers of stored rows get every value masked instead.
    let (sql, params, _) = capture.remask(
        Engine::Postgres,
        "select 'a' /* No-Capture */ where x = $1",
        vec![Some("b".into())],
        &[],
        None,
    );
    assert_eq!(sql, "select '***' /* No-Capture */ where x = $1");
    assert_eq!(params, vec![Some(MASK.into())]);

    let trace = capture.trace(Engine::Postgres, "select 1 -- no-capture", Vec::new());
    assert!(trace.dropped);
    assert_eq!(trace.fired, ["Comment contains no-capture"]);
}

#[test]
fn comment_rules_cover_tags_and_mask_every_value() {
    let config = with_rules(vec![rule(
        Match::Comment("route='/admin".into()),
        Action::Mask,
    )]);
    let capture = Capture::new(CaptureLevel::Parameters, &config).unwrap();
    let trace = capture.trace(
        Engine::MySql,
        "select name from t where id = 4 and s = ? /*route='/admin/users'*/",
        vec![Some("x".into())],
    );
    assert!(trace.sql.contains("id = '***' and s = ?"), "{}", trace.sql);
    assert_eq!(trace.params, vec![Some(MASK.into())]);
}

#[test]
fn scoped_rules_apply_to_chosen_listeners() {
    let mut scoped = rule(Match::ColumnEquals("name".into()), Action::Mask);
    scoped.listeners = vec![2];
    let config = with_rules(vec![scoped]);
    let sql = "select 1 from t where name = 'ann'";
    let on = |listener| {
        Capture::for_listener(CaptureLevel::Parameters, &config, listener)
            .unwrap()
            .query(sql.into(), Vec::new())
            .unwrap()
            .0
            .to_string()
    };
    assert_eq!(on(Some(1)), sql);
    assert!(on(Some(2)).contains("'***'"));
    // Readers of stored rows see every scope.
    assert!(on(None).contains("'***'"));
}

#[test]
fn disabled_rules_do_nothing() {
    let mut off = rule(Match::ColumnEquals("name".into()), Action::Mask);
    off.enabled = false;
    let capture = Capture::new(CaptureLevel::Parameters, &with_rules(vec![off])).unwrap();
    let trace = capture.trace(Engine::Postgres, "select 1 where name = 'ann'", Vec::new());
    assert!(trace.fired.is_empty());
    assert!(trace.sql.contains("'ann'"));
}

#[test]
fn old_lists_convert_to_rules_that_store_the_same_rows() {
    let old: MaskConfig = serde_json::from_str(
        r#"{"mode":"rules","columns":["password","email","card"],"patterns":["\\b(?:\\d[ -]?){13,19}\\b","^sk_"]}"#,
    )
    .unwrap();
    assert!(old.rules.is_empty());
    let new = old.clone().normalized();
    assert!(new.columns.is_empty() && new.patterns.is_empty());
    assert_eq!(new.rules.len(), 5);
    let saved = serde_json::to_value(&new).unwrap();
    assert!(saved.get("columns").is_none() && saved.get("patterns").is_none());

    let statements: &[(&str, &[&str])] = &[
        (
            "select * from users where email = 'a@b.c' and Password like 'x%'",
            &[],
        ),
        (
            "update users set token = $2, name = $1 where id = $3",
            &["ann", "sk_live_1", "7"],
        ),
        (
            "insert into users (name, \"Email\", card) values ('ann', 'a@b.c', '4111 1111 1111 1111')",
            &[],
        ),
        (
            "select 1 from t where note = 'card 4111111111111111' /*route='/x'*/",
            &[],
        ),
    ];
    let before = Capture::new(CaptureLevel::Parameters, &old).unwrap();
    let after = Capture::new(CaptureLevel::Parameters, &new).unwrap();
    for (sql, params) in statements {
        let params: Vec<Option<String>> = params.iter().map(|p| Some((*p).into())).collect();
        assert_eq!(
            before.query((*sql).into(), params.clone()),
            after.query((*sql).into(), params),
            "{sql}"
        );
    }
}

#[test]
fn trace_names_the_rules_that_fired() {
    let config = MaskConfig::default();
    let capture = Capture::new(CaptureLevel::Parameters, &config).unwrap();
    let trace = capture.trace(
        Engine::Postgres,
        "update users set password = $1 where email = 'a@b.c'",
        vec![Some("hunter2".into())],
    );
    assert_eq!(
        trace.fired,
        ["Column contains password", "Column contains email"]
    );
    assert!(!trace.dropped);
    assert_eq!(trace.params, vec![Some(MASK.into())]);
}

#[test]
fn validate_reports_bad_rules() {
    assert!(
        with_rules(vec![rule(Match::ValueRegex("(".into()), Action::Mask)])
            .validate()
            .is_err()
    );
    assert!(
        with_rules(vec![rule(Match::ColumnEquals(" ".into()), Action::Mask)])
            .validate()
            .is_err()
    );
    assert!(MaskConfig::default().validate().is_ok());
}

#[test]
fn the_rule_listed_first_wins_between_column_and_value_rules() {
    let digits = || {
        rule(
            Match::ValueRegex(r"\b(?:\d[ -]?){13,19}\b".into()),
            Action::Mask,
        )
    };
    let card = || rule(Match::ColumnContains("card".into()), Action::KeepLast4);
    let sql = "update customers set card = '4242424242424242' where id = 2";
    let param_sql = "update customers set card = $1 where id = 2";
    let value = || vec![Some("4242424242424242".to_owned())];

    // Column rule first: the card keeps its last four, as a literal, a parameter and a result.
    let capture =
        Capture::new(CaptureLevel::Responses, &with_rules(vec![card(), digits()])).unwrap();
    let trace = capture.trace(Engine::Postgres, sql, Vec::new());
    assert!(trace.sql.contains("card = '***4242'"), "{}", trace.sql);
    let trace = capture.trace(Engine::Postgres, param_sql, value());
    assert_eq!(trace.params[0].as_deref(), Some("***4242"));
    let rows = capture.response(Some(vec!["card".into()]), vec![value()], false);
    assert_eq!(rows.rows[0][0].as_deref(), Some("***4242"));

    // Value rule first: it masks the card fully everywhere.
    let capture =
        Capture::new(CaptureLevel::Responses, &with_rules(vec![digits(), card()])).unwrap();
    let trace = capture.trace(Engine::Postgres, sql, Vec::new());
    assert!(trace.sql.contains("card = '***'"), "{}", trace.sql);
    let trace = capture.trace(Engine::Postgres, param_sql, value());
    assert_eq!(trace.params[0].as_deref(), Some(MASK));
    let rows = capture.response(Some(vec!["card".into()]), vec![value()], false);
    assert_eq!(rows.rows[0][0].as_deref(), Some(MASK));
}

#[test]
fn a_column_drop_rule_drops_a_statement_whose_parameters_are_not_kept() {
    let config = with_rules(vec![rule(Match::ColumnEquals("pin".into()), Action::Drop)]);
    let capture = Capture::new(CaptureLevel::Statements, &config).unwrap();
    let trace = capture.trace(
        Engine::Postgres,
        "update cards set pin = $1 where id = 2",
        vec![Some("1234".into())],
    );
    assert!(trace.dropped);
}

#[test]
fn sql_server_parameters_mask_by_name() {
    let capture = Capture::new(
        CaptureLevel::Parameters,
        &with_rules(vec![rule(
            Match::ColumnEquals("email".into()),
            Action::Mask,
        )]),
    )
    .unwrap();
    let sql = "select id from users where id = @id and [email] = @mail";
    let values = || vec![Some("a@b.com".into()), Some("7".into())];
    let masked = vec![Some(MASK.to_owned()), Some("7".into())];
    let names = ["@mail".to_owned(), "@id".into()];

    let (_, params, _) = capture.remask(Engine::SqlServer, sql, values(), &names, None);
    assert_eq!(params, masked);
    let (_, params, _) = capture
        .rewrite(Engine::SqlServer, sql, values(), &names, None)
        .unwrap();
    assert_eq!(params, masked);

    // The test box takes values in the order the statement names them.
    let trace = capture.trace(
        Engine::SqlServer,
        sql,
        vec![Some("7".into()), Some("a@b.com".into())],
    );
    assert_eq!(trace.params, [Some("7".into()), Some(MASK.into())]);

    assert_eq!(
        capture.mask_sql("update users set x = 1 where [email] = 'a@b.com'"),
        "update users set x = 1 where [email] = '***'"
    );
}
