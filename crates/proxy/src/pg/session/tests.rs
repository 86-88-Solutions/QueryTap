use super::*;

fn msg(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut m = vec![tag];
    m.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
    m.extend_from_slice(body);
    m
}

fn cstrs(parts: &[&str]) -> Vec<u8> {
    parts.iter().flat_map(|p| p.bytes().chain([0])).collect()
}

fn query(sql: &str) -> Vec<u8> {
    msg(b'Q', &cstrs(&[sql]))
}

fn parse(name: &str, sql: &str) -> Vec<u8> {
    let mut body = cstrs(&[name, sql]);
    body.extend_from_slice(&0i16.to_be_bytes());
    msg(b'P', &body)
}

fn bind(portal: &str, statement: &str, formats: &[i16], params: &[Option<&[u8]>]) -> Vec<u8> {
    let mut body = cstrs(&[portal, statement]);
    body.extend_from_slice(&(formats.len() as i16).to_be_bytes());
    for f in formats {
        body.extend_from_slice(&f.to_be_bytes());
    }
    body.extend_from_slice(&(params.len() as i16).to_be_bytes());
    for p in params {
        match p {
            Some(v) => {
                body.extend_from_slice(&(v.len() as i32).to_be_bytes());
                body.extend_from_slice(v);
            }
            None => body.extend_from_slice(&(-1i32).to_be_bytes()),
        }
    }
    body.extend_from_slice(&0i16.to_be_bytes());
    msg(b'B', &body)
}

fn execute(portal: &str, max_rows: i32) -> Vec<u8> {
    let mut body = cstrs(&[portal]);
    body.extend_from_slice(&max_rows.to_be_bytes());
    msg(b'E', &body)
}

fn describe(kind: u8, name: &str) -> Vec<u8> {
    let mut body = vec![kind];
    body.extend(cstrs(&[name]));
    msg(b'D', &body)
}

fn complete(tag: &str) -> Vec<u8> {
    msg(b'C', &cstrs(&[tag]))
}

fn error(code: &str, message: &str) -> Vec<u8> {
    let mut body = Vec::new();
    for (f, v) in [
        (b'S', "ERROR"),
        (b'V', "ERROR"),
        (b'C', code),
        (b'M', message),
    ] {
        body.push(f);
        body.extend(cstrs(&[v]));
    }
    body.push(0);
    msg(b'E', &body)
}

fn data_row() -> Vec<u8> {
    msg(b'D', &[0, 1, 0, 0, 0, 1, b'1'])
}

fn ready() -> Vec<u8> {
    msg(b'Z', b"I")
}

fn sync() -> Vec<u8> {
    msg(b'S', b"")
}

fn simple(tag: u8) -> Vec<u8> {
    msg(tag, b"")
}

/// Plays alternating client and server chunks through a session and returns the query events.
fn run(exchanges: &[(Vec<u8>, Vec<u8>)]) -> Vec<Event> {
    let mut session = Session::new(1, 7, Arc::default());
    let mut events = Vec::new();
    let mut emit = |e| events.push(e);
    for (client, server) in exchanges {
        session.frontend(client, &mut emit);
        session.backend(server, &mut emit);
    }
    events
}

fn queries(events: &[Event]) -> Vec<&QueryEvent> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Query(q) => Some(q),
            _ => None,
        })
        .collect()
}

fn concat(parts: &[Vec<u8>]) -> Vec<u8> {
    parts.concat()
}

#[test]
fn simple_query_with_rows() {
    let events = run(&[(
        query("select 1 union select 2"),
        concat(&[
            simple(b'T'),
            data_row(),
            data_row(),
            complete("SELECT 2"),
            ready(),
        ]),
    )]);
    let q = queries(&events);
    assert_eq!(q.len(), 1);
    assert_eq!(&*q[0].sql, "select 1 union select 2");
    assert_eq!(q[0].rows, Some(2));
    assert_eq!(q[0].command.as_deref(), Some("SELECT 2"));
    assert_eq!(q[0].protocol, Protocol::Simple);
    assert_eq!((q[0].listener, q[0].connection), (1, 7));
}

#[test]
fn simple_query_error() {
    let events = run(&[(
        query("select * from missing"),
        concat(&[
            error("42P01", "relation \"missing\" does not exist"),
            ready(),
        ]),
    )]);
    let q = queries(&events);
    let err = q[0].error.as_ref().unwrap();
    assert_eq!(err.code, "42P01");
    assert_eq!(err.severity, "ERROR");
    assert_eq!(q[0].rows, None);
}

#[test]
fn extended_query_with_text_null_and_binary_params() {
    let client = concat(&[
        parse("", "select $1, $2, $3"),
        bind(
            "",
            "",
            &[0, 0, 1],
            &[Some(b"42"), None, Some(&[0xde, 0xad])],
        ),
        describe(b'P', ""),
        execute("", 0),
        sync(),
    ]);
    let server = concat(&[
        simple(b'1'),
        simple(b'2'),
        simple(b'T'),
        data_row(),
        complete("SELECT 1"),
        ready(),
    ]);
    let events = run(&[(client, server)]);
    let q = queries(&events);
    assert_eq!(q.len(), 1);
    assert_eq!(&*q[0].sql, "select $1, $2, $3");
    assert_eq!(
        q[0].params,
        vec![Some("42".into()), None, Some("\\xdead".into())]
    );
    assert_eq!(q[0].rows, Some(1));
    assert_eq!(q[0].protocol, Protocol::Extended);
}

#[test]
fn named_statement_is_reused_across_syncs() {
    let prepare = concat(&[parse("s1", "update t set a = $1"), sync()]);
    let run_it = |v: &[u8]| concat(&[bind("", "s1", &[], &[Some(v)]), execute("", 0), sync()]);
    let events = run(&[
        (prepare, concat(&[simple(b'1'), ready()])),
        (
            run_it(b"1"),
            concat(&[simple(b'2'), complete("UPDATE 3"), ready()]),
        ),
        (
            run_it(b"2"),
            concat(&[simple(b'2'), complete("UPDATE 0"), ready()]),
        ),
    ]);
    let q = queries(&events);
    assert_eq!(q.len(), 2);
    assert!(q.iter().all(|q| &*q.sql == "update t set a = $1"));
    assert_eq!(q[0].rows, Some(3));
    assert_eq!(q[1].rows, Some(0));
    assert_eq!(q[1].params, vec![Some("2".into())]);
    assert_eq!((q[0].parsed, q[1].parsed), (true, false));
    assert_ne!(q[0].params_hash, q[1].params_hash);
}

#[test]
fn parse_error_skips_to_sync_then_recovers() {
    let client = concat(&[
        parse("", "selec 1"),
        bind("", "", &[], &[]),
        execute("", 0),
        sync(),
        parse("", "select 2"),
        bind("", "", &[], &[]),
        execute("", 0),
        sync(),
    ]);
    let server = concat(&[
        error("42601", "syntax error at or near \"selec\""),
        ready(),
        simple(b'1'),
        simple(b'2'),
        data_row(),
        complete("SELECT 1"),
        ready(),
    ]);
    let events = run(&[(client, server)]);
    let q = queries(&events);
    assert_eq!(q.len(), 2);
    assert_eq!(&*q[0].sql, "selec 1");
    assert_eq!(q[0].error.as_ref().unwrap().code, "42601");
    assert_eq!(&*q[1].sql, "select 2");
    assert!(q[1].error.is_none());
}

#[test]
fn execution_error_is_attributed_to_the_execute() {
    let client = concat(&[
        parse("", "insert into t values ($1)"),
        bind("", "", &[], &[Some(b"1")]),
        execute("", 0),
        sync(),
    ]);
    let server = concat(&[
        simple(b'1'),
        simple(b'2'),
        error("23505", "duplicate key value violates unique constraint"),
        ready(),
    ]);
    let q = run(&[(client, server)]);
    let q = queries(&q);
    assert_eq!(q[0].params, vec![Some("1".into())]);
    assert_eq!(q[0].error.as_ref().unwrap().code, "23505");
}

#[test]
fn portal_suspended_reports_rows_so_far() {
    let client = concat(&[
        parse("", "select generate_series(1, 10)"),
        bind("c", "", &[], &[]),
        execute("c", 2),
        sync(),
    ]);
    let server = concat(&[
        simple(b'1'),
        simple(b'2'),
        data_row(),
        data_row(),
        simple(b's'),
        ready(),
    ]);
    let q = run(&[(client, server)]);
    let q = queries(&q);
    assert_eq!(q[0].rows, Some(2));
    assert_eq!(q[0].command, None);
}

#[test]
fn copy_in_passes_through() {
    let events = run(&[
        (query("copy t from stdin"), msg(b'G', &[0, 0, 1, 0, 0])),
        (
            concat(&[msg(b'd', b"1\n2\n3\n"), simple(b'c')]),
            concat(&[complete("COPY 3"), ready()]),
        ),
        (
            query("select 1"),
            concat(&[data_row(), complete("SELECT 1"), ready()]),
        ),
    ]);
    let q = queries(&events);
    assert_eq!(q.len(), 2);
    assert_eq!(q[0].rows, Some(3));
    assert_eq!(&*q[1].sql, "select 1");
}

#[test]
fn password_messages_are_never_buffered() {
    let mut session = Session::new(1, 1, Arc::default());
    let mut out = Vec::new();
    session
        .frontend
        .push(&msg(b'p', b"hunter2\0"), &mut out)
        .unwrap();
    assert_eq!(out, vec![Frame::Skipped { tag: b'p', len: 8 }]);
}

#[test]
fn decodes_byte_by_byte() {
    let client = concat(&[query("select 1"), query("select 2")]);
    let server = concat(&[
        data_row(),
        complete("SELECT 1"),
        ready(),
        data_row(),
        complete("SELECT 1"),
        ready(),
    ]);
    let mut session = Session::new(1, 1, Arc::default());
    let mut events = Vec::new();
    let mut emit = |e| events.push(e);
    for b in &client {
        session.frontend(std::slice::from_ref(b), &mut emit);
    }
    for b in &server {
        session.backend(std::slice::from_ref(b), &mut emit);
    }
    let sql: Vec<_> = queries(&events).iter().map(|q| q.sql.to_string()).collect();
    assert_eq!(sql, ["select 1", "select 2"]);
}

#[test]
fn malformed_stream_reports_once_and_stops_decoding() {
    let mut session = Session::new(1, 1, Arc::default());
    let mut events = Vec::new();
    let mut emit = |e| events.push(e);
    session.frontend(&[b'Q', 0, 0, 0, 1], &mut emit);
    session.frontend(&query("select 1"), &mut emit);
    session.backend(&concat(&[complete("SELECT 1"), ready()]), &mut emit);
    assert_eq!(events.len(), 1);
    assert!(matches!(events[0], Event::DecoderError { .. }));
}

#[test]
fn long_text_params_are_truncated() {
    let long = "x".repeat(MAX_PARAM_CHARS + 10);
    assert_eq!(text(long.as_bytes()).chars().count(), MAX_PARAM_CHARS + 1);
    assert_eq!(
        hex(&[0; 100]).len(),
        2 + MAX_BINARY_PARAM_BYTES * 2 + '…'.len_utf8()
    );
}

#[test]
fn row_counts_from_command_tags() {
    assert_eq!(rows_from_tag("INSERT 0 5"), Some(5));
    assert_eq!(rows_from_tag("UPDATE 2"), Some(2));
    assert_eq!(rows_from_tag("COPY 10"), Some(10));
    assert_eq!(rows_from_tag("CREATE TABLE"), None);
    assert_eq!(rows_from_tag("BEGIN"), None);
}

#[test]
fn binary_params_render_by_type() {
    assert_eq!(binary(&[1], 16).as_deref(), Some("true"));
    assert_eq!(binary(&[0, 41], 21).as_deref(), Some("41"));
    assert_eq!(binary(&[0, 0, 0, 42], 23).as_deref(), Some("42"));
    assert_eq!(binary(&(-7i64).to_be_bytes(), 20).as_deref(), Some("-7"));
    assert_eq!(binary(&1.5f64.to_be_bytes(), 701).as_deref(), Some("1.5"));
    assert_eq!(binary(b"abc", 25).as_deref(), Some("abc"));
    assert_eq!(binary(b"\x01{}", 3802).as_deref(), Some("{}"));
    assert_eq!(
        binary(&[0x12; 16], 2950).as_deref(),
        Some("12121212-1212-1212-1212-121212121212")
    );
    assert_eq!(binary(&[0, 0, 0, 42], 1700), None);
    assert_eq!(binary(&[0, 42], 23), None);
}

#[test]
fn binary_params_use_parse_types() {
    let mut parse_with_types = cstrs(&["", "select $1"]);
    parse_with_types.extend_from_slice(&1i16.to_be_bytes());
    parse_with_types.extend_from_slice(&23i32.to_be_bytes());
    let client = concat(&[
        msg(b'P', &parse_with_types),
        bind("", "", &[1], &[Some(&[0, 0, 1, 0])]),
        execute("", 0),
        sync(),
    ]);
    let server = concat(&[simple(b'1'), simple(b'2'), complete("SELECT 1"), ready()]);
    let events = run(&[(client, server)]);
    assert_eq!(queries(&events)[0].params, vec![Some("256".into())]);
}

#[test]
fn binary_params_use_described_types() {
    let prepare = concat(&[parse("s1", "select $1"), describe(b'S', "s1"), sync()]);
    let mut types = 1i16.to_be_bytes().to_vec();
    types.extend_from_slice(&20i32.to_be_bytes());
    let described = concat(&[simple(b'1'), msg(b't', &types), simple(b'n'), ready()]);
    let run_it = concat(&[
        bind("", "s1", &[1], &[Some(&7i64.to_be_bytes())]),
        execute("", 0),
        sync(),
    ]);
    let events = run(&[
        (prepare, described),
        (
            run_it,
            concat(&[simple(b'2'), complete("SELECT 1"), ready()]),
        ),
    ]);
    assert_eq!(queries(&events)[0].params, vec![Some("7".into())]);
}

#[test]
fn tracks_transactions_idle_time_and_result_size() {
    let in_txn = || msg(b'Z', b"T");
    let mut session = Session::new(1, 7, Arc::default());
    let mut events = Vec::new();
    let mut emit = |e| events.push(e);
    let mut exchange = |client: Vec<u8>, server: Vec<u8>, pause: u64| {
        std::thread::sleep(std::time::Duration::from_millis(pause));
        session.frontend(&client, &mut emit);
        session.backend(&server, &mut emit);
    };
    exchange(query("begin"), concat(&[complete("BEGIN"), in_txn()]), 0);
    exchange(
        query("select 1"),
        concat(&[simple(b'T'), data_row(), complete("SELECT 1"), in_txn()]),
        20,
    );
    exchange(query("commit"), concat(&[complete("COMMIT"), ready()]), 0);
    exchange(
        query("select 2"),
        concat(&[complete("SELECT 0"), ready()]),
        20,
    );
    let q = queries(&events);
    assert_eq!(q.len(), 4);
    assert_eq!(q[0].txn_started_at_ms, None);
    assert!(q[1].txn_started_at_ms.is_some());
    assert!(q[1].idle_in_txn_ms.is_some_and(|ms| ms >= 20));
    assert_eq!(q[1].bytes, 7);
    assert_eq!(q[2].txn_started_at_ms, q[1].txn_started_at_ms);
    assert_eq!(q[2].idle_in_txn_ms.map(|ms| ms < 20), Some(true));
    assert_eq!(q[3].txn_started_at_ms, None);
    assert_eq!(q[3].idle_in_txn_ms, None);
}

#[test]
fn reports_copy_and_replication_once() {
    let events = run(&[
        (
            query("copy t to stdout"),
            concat(&[simple(b'H'), simple(b'H')]),
        ),
        (query("x"), simple(b'W')),
    ]);
    let passthrough = events
        .iter()
        .filter(|e| matches!(e, Event::Passthrough { .. }))
        .count();
    assert_eq!(passthrough, 1);
}

fn row_description(columns: &[&str]) -> Vec<u8> {
    let mut body = (columns.len() as i16).to_be_bytes().to_vec();
    for name in columns {
        body.extend(cstrs(&[name]));
        body.extend_from_slice(&[0; 6]);
        body.extend_from_slice(&25i32.to_be_bytes());
        body.extend_from_slice(&[0; 6]);
        body.extend_from_slice(&0i16.to_be_bytes());
    }
    msg(b'T', &body)
}

fn data_row_of(values: &[&str]) -> Vec<u8> {
    let mut body = (values.len() as i16).to_be_bytes().to_vec();
    for v in values {
        body.extend_from_slice(&(v.len() as i32).to_be_bytes());
        body.extend_from_slice(v.as_bytes());
    }
    msg(b'D', &body)
}

fn run_with(capture: Arc<Capture>, exchanges: &[(Vec<u8>, Vec<u8>)]) -> Vec<Event> {
    let mut session = Session::new(1, 7, capture);
    let mut events = Vec::new();
    let mut emit = |e| events.push(e);
    for (client, server) in exchanges {
        session.frontend(client, &mut emit);
        session.backend(server, &mut emit);
    }
    events
}

fn level(level: CaptureLevel) -> Arc<Capture> {
    Capture::new(level, &Default::default()).unwrap()
}

#[test]
fn simple_query_masks_before_reporting() {
    let events = run_with(
        level(CaptureLevel::Responses),
        &[(
            query("select name, email from users where password = 'hunter2'"),
            concat(&[
                row_description(&["name", "email"]),
                data_row_of(&["ann", "ann@example.com"]),
                complete("SELECT 1"),
                ready(),
            ]),
        )],
    );
    let q = queries(&events);
    assert_eq!(
        &*q[0].sql,
        "select name, email from users where password = '***'"
    );
    let response = q[0].response.as_ref().unwrap();
    assert_eq!(response.columns, ["name", "email"]);
    assert_eq!(
        response.rows,
        vec![vec![Some("ann".into()), Some("***".into())]]
    );
    assert!(!format!("{events:?}").contains("hunter2"));
    assert!(!format!("{events:?}").contains("ann@example.com"));
}

#[test]
fn extended_query_masks_parameters_and_responses() {
    let events = run_with(
        level(CaptureLevel::Responses),
        &[
            (
                concat(&[
                    parse("s1", "select name, token from users where email = $1"),
                    bind("", "s1", &[], &[Some(b"ann@example.com")]),
                    describe(b'P', ""),
                    execute("", 0),
                    sync(),
                ]),
                concat(&[
                    simple(b'1'),
                    simple(b'2'),
                    row_description(&["name", "token"]),
                    data_row_of(&["ann", "tok-123"]),
                    complete("SELECT 1"),
                    ready(),
                ]),
            ),
            (
                concat(&[
                    bind("", "s1", &[], &[Some(b"bob@example.com")]),
                    execute("", 0),
                    sync(),
                ]),
                concat(&[
                    simple(b'2'),
                    data_row_of(&["bob", "tok-9"]),
                    complete("SELECT 1"),
                    ready(),
                ]),
            ),
        ],
    );
    let q = queries(&events);
    assert_eq!(q.len(), 2);
    for (q, name) in q.iter().zip(["ann", "bob"]) {
        assert_eq!(q.params, vec![Some("***".to_string())]);
        let rows = &q.response.as_ref().unwrap().rows;
        assert_eq!(rows[0][0].as_deref(), Some(name));
        assert_eq!(rows[0][1].as_deref(), Some("***"));
    }
    let dump = format!("{events:?}");
    assert!(!dump.contains("example.com") && !dump.contains("tok-"));
}

#[test]
fn lower_levels_leave_out_parameters_and_responses() {
    let exchange = [(
        concat(&[
            parse("", "select 1 where $1 = 1"),
            bind("", "", &[], &[Some(b"1")]),
            execute("", 0),
            sync(),
        ]),
        concat(&[
            simple(b'1'),
            simple(b'2'),
            data_row(),
            complete("SELECT 1"),
            ready(),
        ]),
    )];
    let q = &queries(&run_with(level(CaptureLevel::Parameters), &exchange))[0].clone();
    assert_eq!(q.params, vec![Some("1".to_string())]);
    assert!(q.response.is_none());
    let q = &queries(&run_with(level(CaptureLevel::Statements), &exchange))[0].clone();
    assert!(q.params.is_empty() && q.response.is_none());
    assert_eq!(q.rows, Some(1));
}

#[test]
fn caps_captured_rows() {
    let mut server = vec![row_description(&["n"])];
    server.extend((0..MAX_RESPONSE_ROWS + 5).map(|i| data_row_of(&[&i.to_string()])));
    server.extend([complete("SELECT 105"), ready()]);
    let events = run_with(
        level(CaptureLevel::Responses),
        &[(query("select n from t"), concat(&server))],
    );
    let response = queries(&events)[0].response.clone().unwrap();
    assert_eq!(response.rows.len(), MAX_RESPONSE_ROWS);
    assert!(response.truncated);
}

#[test]
fn reports_the_backend_process_id() {
    let mut key = 4242i32.to_be_bytes().to_vec();
    key.extend_from_slice(&[1, 2, 3, 4]);
    let events = run(&[(Vec::new(), msg(b'K', &key))]);
    assert_eq!(
        events,
        [Event::BackendKey {
            listener: 1,
            connection: 7,
            pid: 4242
        }]
    );
}

#[test]
fn a_statement_is_in_flight_until_it_is_answered() {
    let mut session = Session::new(1, 7, Arc::default());
    let mut emit = |_| {};
    assert!(session.in_flight().is_none());
    session.frontend(&query("select pg_sleep(5)"), &mut emit);
    assert!(session.in_flight().is_some());
    session.backend(&concat(&[complete("SELECT 1"), ready()]), &mut emit);
    assert!(session.in_flight().is_none());
}

#[test]
fn masks_rows_by_their_own_result_set() {
    // `password` comes back first, then a set whose only column no rule names.
    let events = run_with(
        level(CaptureLevel::Responses),
        &[(
            query("select id, password from users; select count(*) total from t"),
            concat(&[
                row_description(&["id", "password"]),
                data_row_of(&["1", "hunter2"]),
                complete("SELECT 1"),
                row_description(&["total"]),
                data_row_of(&["7"]),
                complete("SELECT 1"),
                ready(),
            ]),
        )],
    );
    let q = queries(&events);
    assert_eq!(q.len(), 1);
    let response = q[0].response.as_ref().unwrap();
    assert_eq!(response.columns, ["id", "password"]);
    assert_eq!(
        response.rows,
        vec![vec![Some("1".into()), Some("***".into())]]
    );
    assert!(response.truncated);
}
