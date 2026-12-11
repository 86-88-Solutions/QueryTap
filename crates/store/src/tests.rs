use std::sync::{Arc, Mutex};

use querytap_proxy::pg::Session;
use querytap_proxy::{Capture, ConnectionInfo, DbError, Event, Protocol, QueryEvent};

use super::*;

fn opened(connection: u64) -> Event {
    Event::ConnectionOpened(ConnectionInfo {
        listener: 1,
        connection,
        at_ms: 1_000,
        client: "127.0.0.1:50000".into(),
        user: Some("app".into()),
        database: Some("orders".into()),
        application_name: None,
    })
}

fn closed(connection: u64, at_ms: u64) -> Event {
    Event::ConnectionClosed {
        listener: 1,
        connection,
        at_ms,
    }
}

fn query(connection: u64, started_at_ms: u64, sql: &str) -> Event {
    Event::Query(QueryEvent {
        listener: 1,
        connection,
        started_at_ms,
        duration_us: 1500,
        sql: sql.into(),
        params: vec![Some("42".into()), None],
        rows: Some(1),
        response: None,
        command: Some("SELECT 1".into()),
        error: None,
        protocol: Protocol::Extended,
        bytes: 0,
        txn_started_at_ms: None,
        idle_in_txn_ms: None,
    })
}

fn latest(limit: usize) -> QueryFilter {
    QueryFilter {
        limit,
        ..Default::default()
    }
}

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
        let mut store = Store::open(&path).unwrap();
        store
            .insert(&[opened(1), opened(2), query(2, 1, "a")])
            .unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    let records = store.insert(&[opened(1), query(1, 2, "b")]).unwrap();
    assert_eq!(records[0].connection, 3);
    assert_eq!(store.queries(&latest(10)).unwrap()[1].connection, 2);
}

#[test]
fn settings_round_trip_with_defaults() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.retention().unwrap(), Retention::default());
    let custom = Retention {
        max_age_days: None,
        max_bytes: Some(1 << 20),
    };
    store.set_retention(&custom).unwrap();
    assert_eq!(store.retention().unwrap(), custom);
}

#[test]
fn prunes_by_age() {
    let mut store = Store::open_in_memory().unwrap();
    let day = 24 * 60 * 60 * 1000;
    let now = 30 * day;
    store
        .insert(&[
            opened(1),
            query(1, now - 8 * day, "old"),
            closed(1, now - 8 * day),
            opened(2),
            query(2, now - day, "new"),
        ])
        .unwrap();
    assert_eq!(store.prune(now).unwrap().queries, 1);
    let left: Vec<_> = store.queries(&latest(10)).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(&*left[0].sql, "new");

    store
        .set_retention(&Retention {
            max_age_days: None,
            max_bytes: None,
        })
        .unwrap();
    assert_eq!(store.prune(now * 10).unwrap().queries, 0);
}

#[test]
fn prunes_oldest_first_to_fit_the_size_cap() {
    let mut store = Store::open_in_memory().unwrap();
    let sql = "x".repeat(2000);
    let events: Vec<_> = (0..3000).map(|i| query(1, i, &sql)).collect();
    store.insert(&events).unwrap();
    let before = store.usage().unwrap();
    assert_eq!(before.queries, 3000);

    let cap = before.bytes / 2;
    store
        .set_retention(&Retention {
            max_age_days: None,
            max_bytes: Some(cap),
        })
        .unwrap();
    let pruned = store.prune(0).unwrap();
    let after = store.usage().unwrap();
    assert!(after.bytes <= cap, "{after:?} over {cap}");
    assert_eq!(after.queries, 3000 - pruned.queries);
    let newest = store.queries(&latest(1)).unwrap();
    assert_eq!(newest[0].started_at_ms, 2999);
}

#[test]
fn clear_deletes_captures_and_keeps_settings() {
    let mut store = Store::open_in_memory().unwrap();
    let custom = Retention {
        max_age_days: Some(1),
        max_bytes: None,
    };
    store.set_retention(&custom).unwrap();
    store.insert(&[opened(1), query(1, 1, "select 1")]).unwrap();
    store.clear().unwrap();
    assert_eq!(store.usage().unwrap().queries, 0);
    assert_eq!(store.retention().unwrap(), custom);
}

#[test]
fn writer_batches_events_until_the_channel_closes() {
    let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let (sink, rx) = querytap_proxy::channel(100);
    let (seen_tx, seen_rx) = std::sync::mpsc::channel();
    let writer = spawn_writer(store.clone(), rx, move |records| {
        seen_tx.send(records.len()).unwrap();
    });
    sink.send(opened(1));
    for i in 0..10 {
        sink.send(query(1, i, "select 1"));
    }
    drop(sink);
    writer.join().unwrap();
    assert_eq!(seen_rx.iter().sum::<usize>(), 10);
    assert_eq!(store.lock().unwrap().usage().unwrap().queries, 10);
}

#[test]
fn saves_updates_and_deletes_listeners() {
    let mut store = Store::open_in_memory().unwrap();
    let def = ListenerDef {
        id: 0,
        name: "orders-db".into(),
        bind_host: "127.0.0.1".into(),
        bind_port: 6543,
        upstream_host: "localhost".into(),
        upstream_port: 5432,
        auto_start: true,
        tls_mode: "verify".into(),
        tls_ca_file: "/etc/ca.pem".into(),
        tls_client_cert: String::new(),
        tls_client_key: String::new(),
        client_tls: "allow".into(),
        capture: CaptureLevel::Responses,
    };
    let saved = store.save_listener(&def).unwrap();
    assert!(saved.id > 0);
    let renamed = ListenerDef {
        name: "orders".into(),
        ..saved.clone()
    };
    assert_eq!(store.save_listener(&renamed).unwrap().id, saved.id);
    assert_eq!(store.listeners().unwrap(), vec![renamed]);

    store.insert(&[query(1, 1, "select 1")]).unwrap();
    store.delete_listener(saved.id).unwrap();
    assert!(store.listeners().unwrap().is_empty());
    assert_eq!(store.usage().unwrap().queries, 1);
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
fn stores_issues_and_groups_them() {
    let mut store = Store::open_in_memory().unwrap();
    let mut events = vec![opened(1)];
    for i in 0..12 {
        events.push(query(
            1,
            1_000 + i,
            &format!("select * from users where id = {i}"),
        ));
    }
    events.push(query(1, 2_000, "select id from users order by id limit 1"));
    let records = store.insert(&events).unwrap();
    let rules: Vec<Rule> = records[11].issues.iter().map(|i| i.rule).collect();
    assert_eq!(rules, [Rule::NPlusOne, Rule::SelectStar]);
    assert!(records[12].issues.is_empty());

    let groups = store.issue_groups().unwrap();
    let count = |rule| groups.iter().find(|g| g.rule == rule).map(|g| g.count);
    assert_eq!(count(Rule::SelectStar), Some(12));
    assert_eq!(count(Rule::NPlusOne), Some(3));
    assert_eq!(groups[0].fingerprint, "select * from users where id = ?");
    assert_eq!(groups[0].latest_query, records[11].id);

    let only = |filter: QueryFilter| store.queries(&filter).unwrap().len();
    assert_eq!(
        only(QueryFilter {
            issues_only: true,
            ..latest(0)
        }),
        12
    );
    assert_eq!(
        only(QueryFilter {
            rule: Some(Rule::NPlusOne),
            ..latest(0)
        }),
        3
    );
    let fingerprint = Some("select id from users order by id limit ?".to_string());
    assert_eq!(
        only(QueryFilter {
            fingerprint,
            ..latest(0)
        }),
        1
    );
    assert_eq!(store.queries(&latest(1)).unwrap()[0].issues, vec![]);
    assert_eq!(
        store.queries(&latest(2)).unwrap()[1].issues,
        records[11].issues
    );

    store
        .set_retention(&Retention {
            max_age_days: Some(1),
            max_bytes: None,
        })
        .unwrap();
    store.prune(10 * 24 * 60 * 60 * 1000).unwrap();
    assert!(store.issue_groups().unwrap().is_empty());
}

#[test]
fn rule_changes_apply_to_new_queries_and_persist() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    {
        let mut store = Store::open(&path).unwrap();
        let rules = Rules {
            select_star: false,
            slow_query_ms: 1,
            ..Rules::default()
        };
        store.set_rules(&rules).unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    assert!(!store.rules().unwrap().select_star);
    let records = store.insert(&[query(1, 1, "select * from t")]).unwrap();
    let rules: Vec<Rule> = records[0].issues.iter().map(|i| i.rule).collect();
    assert_eq!(rules, [Rule::SlowQuery]);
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
fn runtime_rules_flag_stored_queries() {
    let mut store = Store::open_in_memory().unwrap();
    let Event::Query(mut q) = query(1, 20_000, "select id from t") else {
        unreachable!()
    };
    q.rows = Some(6_000);
    q.txn_started_at_ms = Some(1_000);
    let records = store.insert(&[Event::Query(q)]).unwrap();
    let rules: Vec<Rule> = records[0].issues.iter().map(|i| i.rule).collect();
    assert_eq!(rules, [Rule::LongTransaction, Rule::UnboundedResult]);
}

fn issue_rules(store: &Store) -> Vec<Rule> {
    let filter = QueryFilter {
        issues_only: true,
        ..latest(10)
    };
    store
        .queries(&filter)
        .unwrap()
        .iter()
        .flat_map(|q| q.issues.iter().map(|i| i.rule))
        .collect()
}

#[test]
fn listener_overrides_apply_per_listener_and_persist() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.db");
    let tuning = Tuning {
        listeners: [(
            2,
            serde_json::from_str::<RulesOverride>(r#"{"selectStar": false}"#).unwrap(),
        )]
        .into(),
        ..Tuning::default()
    };
    Store::open(&path).unwrap().set_tuning(&tuning).unwrap();
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.tuning().unwrap(), tuning);
    let Event::Query(mut other) = query(2, 1, "select * from t") else {
        unreachable!()
    };
    other.listener = 2;
    let records = store
        .insert(&[query(1, 1, "select * from t"), Event::Query(other)])
        .unwrap();
    assert_eq!(records[0].issues.len(), 1);
    assert!(records[1].issues.is_empty());
}

#[test]
fn muting_hides_a_query_shape_and_unmuting_restores_it() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .insert(&[query(1, 1, "select * from t where id = 1")])
        .unwrap();
    let fingerprint = store.issue_groups().unwrap()[0].fingerprint.clone();
    store.mute(&fingerprint).unwrap();
    store.mute(&fingerprint).unwrap();
    assert_eq!(store.tuning().unwrap().muted, vec![fingerprint.clone()]);
    assert!(store.issue_groups().unwrap().is_empty());
    assert!(issue_rules(&store).is_empty());

    let records = store
        .insert(&[query(1, 2, "select * from t where id = 2")])
        .unwrap();
    assert!(records[0].issues.is_empty());

    store.unmute(&fingerprint).unwrap();
    assert_eq!(store.issue_groups().unwrap()[0].count, 1);
    assert_eq!(issue_rules(&store), [Rule::SelectStar]);
}

#[test]
fn excluded_tables_are_not_flagged() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .set_tuning(&Tuning {
            exclusions: vec![Exclusion {
                rule: Rule::SelectStar,
                table: "schema_migrations".into(),
            }],
            ..Tuning::default()
        })
        .unwrap();
    let records = store
        .insert(&[
            query(1, 1, "select * from schema_migrations"),
            query(1, 2, "select * from orders"),
        ])
        .unwrap();
    assert!(records[0].issues.is_empty());
    assert_eq!(records[1].issues.len(), 1);
}

#[test]
fn recheck_replaces_issues_in_the_range_only() {
    let mut store = Store::open_in_memory().unwrap();
    let Event::Query(mut long) = query(1, 20_000, "select id from t") else {
        unreachable!()
    };
    long.txn_started_at_ms = Some(1_000);
    store
        .insert(&[
            query(1, 100, "select * from t"),
            query(1, 200, "select * from schema_migrations"),
            query(1, 900, "select * from u"),
            Event::Query(long),
        ])
        .unwrap();
    assert_eq!(store.issue_groups().unwrap().len(), 4);

    let mut tuning = store.tuning().unwrap();
    tuning.exclusions.push(Exclusion {
        rule: Rule::SelectStar,
        table: "t".into(),
    });
    store.set_tuning(&tuning).unwrap();
    store
        .set_rules(&Rules {
            slow_query_ms: 1,
            ..Rules::default()
        })
        .unwrap();

    let done = store.recheck(0, 500).unwrap();
    assert_eq!((done.queries, done.issues), (2, 3));
    let groups = store.issue_groups().unwrap();
    let has = |rule, sql: &str| {
        groups
            .iter()
            .any(|g| g.rule == rule && g.fingerprint == querytap_detect::fingerprint(sql))
    };
    assert!(!has(Rule::SelectStar, "select * from t"));
    assert!(has(Rule::SlowQuery, "select * from t"));
    assert!(has(Rule::SelectStar, "select * from schema_migrations"));
    // Outside the range and rules that need live data stay as they were.
    assert!(has(Rule::SelectStar, "select * from u"));
    assert!(!has(Rule::SlowQuery, "select * from u"));
    assert!(groups.iter().any(|g| g.rule == Rule::LongTransaction));
}

fn msg(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut m = vec![tag];
    m.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
    m.extend_from_slice(body);
    m
}

fn cstrs(parts: &[&str]) -> Vec<u8> {
    parts.iter().flat_map(|p| p.bytes().chain([0])).collect()
}

fn row_description(columns: &[&str]) -> Vec<u8> {
    let mut body = (columns.len() as i16).to_be_bytes().to_vec();
    for name in columns {
        body.extend(cstrs(&[name]));
        body.extend_from_slice(&[0; 6]);
        body.extend_from_slice(&25i32.to_be_bytes());
        body.extend_from_slice(&[0; 8]);
    }
    msg(b'T', &body)
}

fn data_row(values: &[&str]) -> Vec<u8> {
    let mut body = (values.len() as i16).to_be_bytes().to_vec();
    for v in values {
        body.extend_from_slice(&(v.len() as i32).to_be_bytes());
        body.extend_from_slice(v.as_bytes());
    }
    msg(b'D', &body)
}

fn extended(sql: &str, param: &str) -> Vec<u8> {
    let mut parse = cstrs(&["", sql]);
    parse.extend_from_slice(&0i16.to_be_bytes());
    let mut bind = cstrs(&["", ""]);
    bind.extend_from_slice(&0i16.to_be_bytes());
    bind.extend_from_slice(&1i16.to_be_bytes());
    bind.extend_from_slice(&(param.len() as i32).to_be_bytes());
    bind.extend_from_slice(param.as_bytes());
    bind.extend_from_slice(&0i16.to_be_bytes());
    let mut describe = vec![b'P'];
    describe.extend(cstrs(&[""]));
    let mut execute = cstrs(&[""]);
    execute.extend_from_slice(&0i32.to_be_bytes());
    [
        msg(b'P', &parse),
        msg(b'B', &bind),
        msg(b'D', &describe),
        msg(b'E', &execute),
        msg(b'S', b""),
    ]
    .concat()
}

/// Plays a session through the decoder with the default masking and stores what it reports.
fn capture_and_store(level: CaptureLevel, client: &[u8], server: &[u8]) -> Store {
    let capture = Capture::new(level, &MaskConfig::default()).unwrap();
    let mut session = Session::new(1, 1, capture);
    let mut events = Vec::new();
    session.frontend(client, &mut |e| events.push(e));
    session.backend(server, &mut |e| events.push(e));
    let mut store = Store::open_in_memory().unwrap();
    store.insert(&events).unwrap();
    store
}

fn everything_stored(store: &Store) -> String {
    store
        .conn
        .query_row(
            "select group_concat(sql || params || coalesce(response, '') || coalesce(error, ''))
             from queries",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn tag(tag: &str) -> Vec<u8> {
    msg(b'C', &cstrs(&[tag]))
}

#[test]
fn masked_values_never_reach_the_store() {
    let reply = [
        row_description(&["name", "email"]),
        data_row(&["ann", "ann@example.com"]),
        tag("SELECT 1"),
        msg(b'Z', b"I"),
    ]
    .concat();

    let simple = msg(
        b'Q',
        &cstrs(&[
            "select name, email from users where password = 'hunter2' and note = '4111 1111 1111 1111'",
        ]),
    );
    let store = capture_and_store(CaptureLevel::Responses, &simple, &reply);
    let stored = everything_stored(&store);
    assert!(
        stored.contains("password = '***'"),
        "password was not masked"
    );
    for secret in ["hunter2", "4111", "ann@example.com"] {
        assert!(!stored.contains(secret), "a secret reached the store");
    }
    assert!(stored.contains("ann"));

    let extended_reply = [
        msg(b'1', b""),
        msg(b'2', b""),
        reply[..reply.len() - 6].to_vec(),
        msg(b'Z', b"I"),
    ]
    .concat();
    let client = extended("select name, email from users where token = $1", "tok-123");
    let store = capture_and_store(CaptureLevel::Responses, &client, &extended_reply);
    let stored = everything_stored(&store);
    for secret in ["tok-123", "ann@example.com"] {
        assert!(!stored.contains(secret), "a secret reached the store");
    }
    let record = &store.queries(&latest(1)).unwrap()[0];
    assert_eq!(record.params, vec![Some("***".to_string())]);
    assert_eq!(
        record.response.as_ref().unwrap().rows[0][0].as_deref(),
        Some("ann")
    );
}

#[test]
fn capture_level_limits_what_is_stored() {
    let client = extended("select name from users where id = $1", "42");
    let server = [
        msg(b'1', b""),
        msg(b'2', b""),
        row_description(&["name"]),
        data_row(&["ann"]),
        tag("SELECT 1"),
        msg(b'Z', b"I"),
    ]
    .concat();
    let full = &capture_and_store(CaptureLevel::Responses, &client, &server)
        .queries(&latest(1))
        .unwrap()[0];
    assert_eq!(full.params, vec![Some("42".to_string())]);
    assert!(full.response.is_some());

    let none = &capture_and_store(CaptureLevel::Statements, &client, &server)
        .queries(&latest(1))
        .unwrap()[0];
    assert!(none.params.is_empty() && none.response.is_none());
    assert_eq!(none.rows, Some(1));
}

#[test]
fn masking_settings_default_to_rules_and_persist() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.masking().unwrap(), MaskConfig::default());
    assert_eq!(store.masking().unwrap().mode, MaskMode::Rules);
    let off = MaskConfig {
        mode: MaskMode::Off,
        columns: vec!["pin".into()],
        patterns: Vec::new(),
    };
    store.set_masking(&off).unwrap();
    assert_eq!(store.masking().unwrap(), off);
}
