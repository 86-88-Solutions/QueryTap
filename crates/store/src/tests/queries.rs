use super::*;

#[test]
fn stores_and_reads_back_queries() {
    let mut store = Store::open_in_memory().unwrap();
    let mut failed = query(1, 3_000, "select * from missing");
    if let Event::Query(q) = &mut failed {
        q.error = Some(DbError {
            severity: "ERROR".into(),
            code: "42P01".into(),
            message: "relation \"missing\" does not exist".into(),
        });
        q.protocol = Protocol::Simple;
    }
    let inserted = store
        .insert(&[
            opened(1),
            query(1, 2_000, "select 1"),
            failed,
            closed(1, 4_000),
        ])
        .unwrap();
    assert_eq!(inserted.len(), 2);

    let recent = store.queries(&latest(10)).unwrap();
    assert_eq!(recent, inserted.into_iter().rev().collect::<Vec<_>>());
    assert_eq!(recent[1].params, vec![Some("42".into()), None]);
    assert_eq!(recent[0].error.as_ref().unwrap().code, "42P01");
    assert_eq!(recent[0].protocol, Protocol::Simple);

    let older = store
        .queries(&QueryFilter {
            before: Some(recent[0].id),
            ..latest(10)
        })
        .unwrap();
    assert_eq!(older.len(), 1);
    assert_eq!(&*older[0].sql, "select 1");
}

#[test]
fn connection_ids_continue_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    {
        let mut store = Store::open(&path, &test_key()).unwrap();
        store
            .insert(&[opened(1), opened(2), query(2, 1, "a")])
            .unwrap();
    }
    let mut store = Store::open(&path, &test_key()).unwrap();
    let records = store.insert(&[opened(1), query(1, 2, "b")]).unwrap();
    assert_eq!(records[0].connection, 3);
    assert_eq!(store.queries(&latest(10)).unwrap()[1].connection, 2);
}

#[test]
fn filters_queries() {
    let mut store = Store::open_in_memory().unwrap();
    let mut slow_error = query(2, 3, "select * from orders where note like '50%_off'");
    if let Event::Query(q) = &mut slow_error {
        q.duration_us = 900_000;
        q.error = Some(DbError::default());
    }
    store
        .insert(&[
            query(1, 1, "select * from users"),
            query(1, 2, "update orders set x = 1"),
            slow_error,
        ])
        .unwrap();
    let sql = |filter: QueryFilter| -> Vec<String> {
        store
            .queries(&filter)
            .unwrap()
            .iter()
            .map(|q| q.sql.to_string())
            .collect()
    };
    assert_eq!(
        sql(QueryFilter {
            text: Some("ORDERS".into()),
            ..latest(0)
        })
        .len(),
        2
    );
    assert_eq!(
        sql(QueryFilter {
            text: Some("50%_".into()),
            ..latest(0)
        })
        .len(),
        1
    );
    assert_eq!(
        sql(QueryFilter {
            text: Some("0%o".into()),
            ..latest(0)
        })
        .len(),
        0
    );
    assert_eq!(
        sql(QueryFilter {
            connection: Some(1),
            ..latest(0)
        })
        .len(),
        2
    );
    assert_eq!(
        sql(QueryFilter {
            listener: Some(2),
            ..latest(0)
        })
        .len(),
        0
    );
    assert_eq!(
        sql(QueryFilter {
            status: Some(Status::Ok),
            ..latest(0)
        }),
        ["update orders set x = 1", "select * from users"]
    );
    assert_eq!(
        sql(QueryFilter {
            status: Some(Status::Error),
            ..latest(0)
        })
        .len(),
        1
    );
    assert_eq!(
        sql(QueryFilter {
            min_duration_us: Some(100_000),
            ..latest(0)
        })
        .len(),
        1
    );
    assert_eq!(
        sql(QueryFilter {
            after: Some(2),
            ..latest(0)
        })
        .len(),
        1
    );
    assert_eq!(sql(latest(2)).len(), 2);
}

#[test]
fn unknown_traffic_is_stored_once_per_connection() {
    let mut store = Store::open_in_memory().unwrap();
    let passthrough = |at_ms| Event::Passthrough {
        listener: 1,
        connection: 1,
        at_ms,
        message: "COPY data is forwarded without being decoded.".into(),
    };
    let decoder_error = Event::DecoderError {
        listener: 1,
        connection: 1,
        at_ms: 3,
        message: "bad frame".into(),
    };
    let records = store
        .insert(&[passthrough(1), passthrough(2), decoder_error])
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].issues[0].rule, Rule::UnknownTraffic);
    assert_eq!(store.issue_groups().unwrap().len(), 1);
}

#[test]
fn stores_request_tags_and_filters_by_them() {
    let mut store = Store::open_in_memory().unwrap();
    let tagged = "select * from orders where id = $1 /*action='show',route='%2Forders'*/";
    store
        .insert(&[
            opened(1),
            query(1, 1_000, tagged),
            query(
                1,
                2_000,
                "select * from orders where id = $1 /*action='index',route='%2Forders'*/",
            ),
            query(1, 3_000, "select 1"),
        ])
        .unwrap();
    let by = |tag: &str| {
        store
            .queries(&QueryFilter {
                tag: Some(tag.into()),
                ..latest(10)
            })
            .unwrap()
    };
    assert_eq!(by("route").len(), 2);
    assert_eq!(by("route=/orders").len(), 2);
    let show = by("action=show");
    assert_eq!(show.len(), 1);
    assert_eq!(show[0].tags[0].key, "action");
    assert_eq!(show[0].tags[1].value, "/orders");
    assert!(by("action=missing").is_empty());
    assert!(by("rou").is_empty());
    assert!(store.queries(&latest(10)).unwrap()[0].tags.is_empty());
    // The comment does not change the shape.
    let all = store.queries(&latest(10)).unwrap();
    assert_eq!(all[1].fingerprint, all[2].fingerprint);
}

#[test]
fn filters_queries_by_time_range() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[
            opened(1),
            query(1, 1_000, "a"),
            query(1, 2_000, "b"),
            query(1, 3_000, "c"),
        ])
        .unwrap();
    let sql: Vec<String> = store
        .queries(&QueryFilter {
            since_ms: Some(2_000),
            until_ms: Some(3_000),
            ..latest(10)
        })
        .unwrap()
        .iter()
        .map(|q| q.sql.to_string())
        .collect();
    assert_eq!(sql, ["b"]);
}
