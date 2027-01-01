use super::*;

fn capture(level: CaptureLevel, mode: MaskMode) -> Arc<Capture> {
    let config = MaskConfig {
        mode,
        ..MaskConfig::default()
    };
    Capture::new(level, &config).unwrap()
}

fn mask(sql: &str, params: &[&str]) -> (String, Vec<Option<String>>) {
    let params = params.iter().map(|p| Some((*p).to_owned())).collect();
    let (sql, params) = capture(CaptureLevel::Parameters, MaskMode::Rules)
        .query(sql.into(), params)
        .unwrap();
    (sql.to_string(), params)
}

#[test]
fn masks_literals_compared_with_listed_columns() {
    let (sql, _) = mask(
        "select * from users where email = 'a@b.com' and name = 'ann' and Password like 'x%'",
        &[],
    );
    assert_eq!(
        sql,
        "select * from users where email = '***' and name = 'ann' and Password like '***'"
    );
}

#[test]
fn masks_parameters_by_column() {
    let (sql, params) = mask(
        "update users set token = $2, name = $1 where id = $3",
        &["ann", "abc", "7"],
    );
    assert_eq!(sql, "update users set token = $2, name = $1 where id = $3");
    assert_eq!(
        params,
        vec![Some("ann".into()), Some(MASK.into()), Some("7".into())]
    );
}

#[test]
fn masks_insert_values_by_position() {
    let (sql, params) = mask(
        "insert into users (name, \"Email\", age) values ('ann', 'a@b.c', 3), ($1, $2, 4) returning id",
        &["bob", "b@b.c"],
    );
    assert_eq!(
        sql,
        "insert into users (name, \"Email\", age) values ('ann', '***', 3), ($1, $2, 4) returning id"
    );
    assert_eq!(params, vec![Some("bob".into()), Some(MASK.into())]);
}

#[test]
fn masks_in_lists_and_reversed_comparisons() {
    let (sql, _) = mask(
        "select 1 from t where email not in ('a', 'b') or 'c' = email or n in (1, 2)",
        &[],
    );
    assert_eq!(
        sql,
        "select 1 from t where email not in ('***', '***') or '***' = email or n in (1, 2)"
    );
}

#[test]
fn masks_values_that_match_a_pattern() {
    let (sql, params) = mask(
        "select * from orders where note = 'card 4111 1111 1111 1111'",
        &["4111-1111-1111-1111", "5"],
    );
    assert_eq!(sql, "select * from orders where note = '***'");
    assert_eq!(params, vec![Some(MASK.into()), Some("5".into())]);
}

#[test]
fn ignores_quotes_comments_and_dollar_strings() {
    let (sql, _) = mask(
        "select 'it''s', $$password = 'x'$$ /* email = 'y' */ from t where email = 'o''k' -- email = 'z'",
        &[],
    );
    assert_eq!(
        sql,
        "select 'it''s', $$password = 'x'$$ /* email = 'y' */ from t where email = '***' -- email = 'z'"
    );
}

#[test]
fn mask_all_hides_every_value_and_off_hides_none() {
    let all = capture(CaptureLevel::Parameters, MaskMode::All);
    let (sql, params) = all
        .query(
            "select * from t where a = 1 and b = $1".into(),
            vec![Some("x".into()), None],
        )
        .unwrap();
    assert_eq!(&*sql, "select * from t where a = '***' and b = $1");
    assert_eq!(params, vec![Some(MASK.into()), None]);

    let off = capture(CaptureLevel::Parameters, MaskMode::Off);
    let (sql, params) = off
        .query("select 'password'".into(), vec![Some("x".into())])
        .unwrap();
    assert_eq!(
        (&*sql, params),
        ("select 'password'", vec![Some("x".into())])
    );
}

#[test]
fn statements_level_drops_parameters() {
    let c = capture(CaptureLevel::Statements, MaskMode::Off);
    let (_, params) = c.query("select $1".into(), vec![Some("x".into())]).unwrap();
    assert!(params.is_empty());
}

#[test]
fn masks_response_columns_and_patterns() {
    let c = capture(CaptureLevel::Responses, MaskMode::Rules);
    let rows = vec![vec![
        Some("ann".into()),
        Some("a@b.c".into()),
        Some("4111111111111111".into()),
        None,
    ]];
    let names = Some(
        ["name", "user_email", "ref", "email"]
            .map(String::from)
            .to_vec(),
    );
    let r = c.response(names, rows.clone(), false);
    assert_eq!(
        r.rows[0],
        vec![
            Some("ann".into()),
            Some(MASK.into()),
            Some(MASK.into()),
            None
        ]
    );
    let r = c.response(None, rows, false);
    assert!(r.rows[0].iter().flatten().all(|v| v == MASK));
}

#[test]
fn rejects_invalid_patterns() {
    let config = MaskConfig {
        patterns: vec!["(".into()],
        ..MaskConfig::default()
    };
    assert!(config.validate().is_err());
    assert!(Capture::new(CaptureLevel::Parameters, &config).is_err());
}

#[test]
fn masks_tag_values_in_comments() {
    let sql = "select 1 /*route='%2Forders',user='jo%40example.com'*/";
    let all = capture(CaptureLevel::Parameters, MaskMode::All);
    assert_eq!(
        all.query(sql.into(), Vec::new()).unwrap().0.as_ref(),
        "select '***' /*route='***',user='***'*/"
    );
    let off = capture(CaptureLevel::Parameters, MaskMode::Off);
    assert_eq!(off.query(sql.into(), Vec::new()).unwrap().0.as_ref(), sql);
}

#[test]
fn masks_text_the_database_reported() {
    let rules = capture(CaptureLevel::Parameters, MaskMode::Rules);
    assert_eq!(
        rules.mask_sql("update users set x = 1 where email = 'a@b.com'"),
        "update users set x = 1 where email = '***'"
    );
    let masked = rules.mask_sql("UPDATE [users] SET x = 1 WHERE [email] = N'a@b.com'");
    assert!(!masked.contains("a@b.com"), "{masked}");
}
