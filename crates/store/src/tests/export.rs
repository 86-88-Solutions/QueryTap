use super::*;
use crate::{Format, export_queries, inline_params, iso_time};

fn names() -> HashMap<u64, String> {
    HashMap::from([(1, "orders-db".into())])
}

fn stored(sql: &str, params: Vec<Option<String>>) -> Store {
    let mut store = Store::open_in_memory().unwrap();
    let mut event = query(1, 1_765_450_361_123, sql);
    if let Event::Query(q) = &mut event {
        q.params = params;
    }
    store.insert(&[opened(1), event]).unwrap();
    store
}

fn export(store: &Store, format: Format, ids: &[i64]) -> String {
    let mut out = Vec::new();
    export_queries(&mut out, format, names(), &latest(0), ids, |f| {
        store.queries(f)
    })
    .unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn json_keeps_quotes_newlines_unicode_and_nulls() {
    let store = stored(
        "select 'é'\nfrom \"t\" where a = $1 and b = $2",
        vec![Some("a\"b\n✓".into()), None],
    );
    let json: serde_json::Value = serde_json::from_str(&export(&store, Format::Json, &[])).unwrap();
    let row = &json[0];
    assert_eq!(row["time"], "2025-12-11T10:52:41.123Z");
    assert_eq!(row["listener"], "orders-db");
    assert_eq!(
        row["statement"],
        "select 'é'\nfrom \"t\" where a = $1 and b = $2"
    );
    assert_eq!(row["parameters"], serde_json::json!(["a\"b\n✓", null]));
    assert_eq!(row["rows"], 1);
    assert!(row["error"].is_null());
}

#[test]
fn empty_json_is_a_valid_array() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<()>>(&export(&store, Format::Json, &[])).unwrap(),
        vec![]
    );
}

#[test]
fn csv_quotes_fields_with_separators() {
    let store = stored("select 1,\n\"x\"", vec![Some("a,b".into()), None]);
    let csv = export(&store, Format::Csv, &[]);
    let (head, body) = csv.split_once("\r\n").unwrap();
    assert_eq!(
        head,
        "time,duration_us,connection,listener,statement,parameters,rows,error,issues"
    );
    assert_eq!(
        body,
        "2025-12-11T10:52:41.123Z,1500,1,orders-db,\"select 1,\n\"\"x\"\"\",\"[\"\"a,b\"\",null]\",1,,\r\n"
    );
}

#[test]
fn csv_has_error_and_issue_columns() {
    let mut store = Store::open_in_memory().unwrap();
    let mut event = query(1, 2_000, "select * from t");
    if let Event::Query(q) = &mut event {
        q.error = Some(DbError {
            severity: "ERROR".into(),
            code: "42P01".into(),
            message: "no table".into(),
        });
        q.duration_us = 2_000_000;
    }
    store.insert(&[opened(1), event]).unwrap();
    let csv = export(&store, Format::Csv, &[]);
    assert!(csv.contains(",42P01 no table,"), "{csv}");
}

#[test]
fn markdown_fences_sql_that_contains_backticks() {
    let store = stored("select '```' as x", vec![Some("it's".into()), None]);
    let md = export(&store, Format::Markdown, &[]);
    assert!(md.contains("````sql\nselect '```' as x\n````"), "{md}");
    assert!(md.contains("1. `$1` = ` it's `"));
    assert!(md.contains("2. `$2` = NULL"));
}

#[test]
fn masked_values_stay_masked() {
    let store = stored(
        "select * from users where email = $1",
        vec![Some("***".into())],
    );
    for format in [Format::Json, Format::Csv, Format::Markdown] {
        let out = export(&store, format, &[]);
        assert!(out.contains("***"), "{out}");
    }
}

#[test]
fn exports_selected_ids_across_pages() {
    let mut store = Store::open_in_memory().unwrap();
    let events: Vec<Event> = std::iter::once(opened(1))
        .chain((0..1_200).map(|i| query(1, 2_000 + i, &format!("select {i}"))))
        .collect();
    store.insert(&events).unwrap();
    let all = export(&store, Format::Csv, &[]);
    assert_eq!(all.matches("\r\n").count(), 1_201);
    let some = export(&store, Format::Csv, &[3, 900]);
    assert_eq!(some.matches("\r\n").count(), 3);
    assert!(some.contains("select 2") && some.contains("select 899"));
}

#[test]
fn formats_times() {
    assert_eq!(iso_time(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(iso_time(951_782_400_000), "2000-02-29T00:00:00.000Z");
}

fn p(values: &[Option<&str>]) -> Vec<Option<String>> {
    values.iter().map(|v| v.map(String::from)).collect()
}

#[test]
fn inlines_parameters_as_literals() {
    let params = p(&[
        Some("42"),
        Some("O'Brien"),
        None,
        Some("-1.5"),
        Some("007"),
        Some("a\\b"),
    ]);
    assert_eq!(
        inline_params("select $1, $2, $3, $4, $5, $6", &params, &[]),
        "select 42, 'O''Brien', NULL, (-1.5), '007', 'a\\b'"
    );
}

#[test]
fn inline_skips_strings_comments_and_dollar_quotes() {
    let params = p(&[Some("x")]);
    let sql =
        "select '$1', \"$1\", E'\\'$1', $$ $1 $$, $f$ $1 $f$ -- $1\n, /* $1 /* $1 */ $1 */ $1";
    assert_eq!(
        inline_params(sql, &params, &[]),
        format!("{}'x'", &sql[..sql.len() - 2])
    );
}

#[test]
fn inline_handles_many_params_and_missing_values() {
    let params: Vec<_> = (1..=10).map(|i| Some(i.to_string())).collect();
    assert_eq!(inline_params("$10 $1 $11 $0", &params, &[]), "10 1 $11 $0");
    assert_eq!(inline_params("select 1", &[], &[]), "select 1");
    assert_eq!(
        inline_params("select 'é' || $1", &p(&[Some("ü")]), &[]),
        "select 'é' || 'ü'"
    );
}

#[test]
fn inlines_mysql_question_marks() {
    let params = p(&[Some("7"), Some("bob"), None]);
    let sql = "select * from `t?` where a = ? and b = 'it\\'s ?' # ?\n and c = ? and d = ?";
    assert_eq!(
        inline_params(sql, &params, &[]),
        "select * from `t?` where a = 7 and b = 'it\\'s ?' # ?\n and c = 'bob' and d = NULL"
    );
    // Without values a `?` stays, so a PostgreSQL jsonb `?` operator is untouched.
    assert_eq!(
        inline_params("select data ? 'k'", &[], &[]),
        "select data ? 'k'"
    );
}

#[test]
fn fills_named_parameters() {
    let names = ["@id".to_owned(), "@name".into(), "@list".into()];
    let params = p(&[
        Some("7"),
        Some("Zoë's"),
        Some("/* table dbo.Ids, 2 rows */"),
    ]);
    assert_eq!(
        inline_params(
            "select '@id', [@id] -- @id\n from t /* @id */ where a = @ID and b = @name and c in \
             (select id from @list) and d = @idx and e = @@rowcount",
            &params,
            &names
        ),
        "select '@id', [@id] -- @id\n from t /* @id */ where a = 7 and b = N'Zoë''s' and c in \
         (select id from @list) and d = @idx and e = @@rowcount"
    );
    assert_eq!(
        inline_params(
            "EXEC dbo.find @id = @id, @name = @name OUTPUT",
            &p(&[Some("7"), None]),
            &names
        ),
        "EXEC dbo.find @id = 7, @name = NULL"
    );
}

#[test]
fn text_parameters_keep_their_type() {
    let names = ["@a varchar", "@b nvarchar", "@c nvarchar"].map(str::to_owned);
    let params = p(&[Some("007"), Some("7"), None]);
    assert_eq!(
        inline_params("select @a, @b, @c", &params, &names),
        "select '007', N'7', NULL"
    );
}
