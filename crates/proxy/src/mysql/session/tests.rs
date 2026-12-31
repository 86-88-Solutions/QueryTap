use super::*;
use crate::capture::{MaskConfig, MaskMode};
use crate::mysql::handshake::CLIENT_PROTOCOL_41;
use crate::mysql::packet::encode;

/// A session whose login has been answered with OK.
fn session(level: CaptureLevel, deprecate_eof: bool) -> Session {
    let capture = Capture::new(
        level,
        &MaskConfig {
            mode: MaskMode::Off,
            ..MaskConfig::default()
        },
    )
    .unwrap();
    let caps = CLIENT_PROTOCOL_41
        | if deprecate_eof {
            CLIENT_DEPRECATE_EOF
        } else {
            0
        };
    let mut s = Session::new(1, 7, capture, caps);
    s.backend(&encode(2, &ok(0, 0)), &mut |_| {});
    s
}

fn ok(affected: u8, status: u16) -> Vec<u8> {
    let mut p = vec![0x00, affected, 0];
    p.extend_from_slice(&status.to_le_bytes());
    p.extend_from_slice(&[0, 0]);
    p
}

fn eof(status: u16, deprecate_eof: bool) -> Vec<u8> {
    if deprecate_eof {
        let mut p = ok(0, status);
        p[0] = 0xFE;
        p
    } else {
        let mut p = vec![0xFE, 0, 0];
        p.extend_from_slice(&status.to_le_bytes());
        p
    }
}

fn err(code: u16, message: &str) -> Vec<u8> {
    let mut p = vec![0xFF];
    p.extend_from_slice(&code.to_le_bytes());
    p.extend_from_slice(b"#40001");
    p.extend_from_slice(message.as_bytes());
    p
}

fn lenenc(s: &str) -> Vec<u8> {
    let mut v = vec![s.len() as u8];
    v.extend_from_slice(s.as_bytes());
    v
}

fn column(name: &str, kind: u8) -> Vec<u8> {
    let mut p = Vec::new();
    for part in ["def", "shop", "t", "t", name, name] {
        p.extend(lenenc(part));
    }
    p.push(0x0C);
    p.extend_from_slice(&[33, 0, 0, 1, 0, 0, kind, 0, 0, 0, 0, 0]);
    p
}

/// Packets for a text result set, numbered from sequence 1.
fn result_set(
    columns: &[(&str, u8)],
    rows: &[Vec<u8>],
    status: u16,
    deprecate_eof: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut seq = 1;
    let mut push = |p: Vec<u8>| {
        out.extend(encode(seq, &p));
        seq += 1;
    };
    push(vec![columns.len() as u8]);
    for (name, kind) in columns {
        push(column(name, *kind));
    }
    if !deprecate_eof {
        push(eof(0, false));
    }
    for row in rows {
        push(row.clone());
    }
    push(eof(status, deprecate_eof));
    out
}

fn command(code: u8, body: &[u8]) -> Vec<u8> {
    let mut p = vec![code];
    p.extend_from_slice(body);
    encode(0, &p)
}

fn queries(s: &mut Session, client: &[u8], server: &[u8]) -> Vec<QueryEvent> {
    let mut events = Vec::new();
    s.frontend(client, &mut |e| events.push(e));
    s.backend(server, &mut |e| events.push(e));
    events
        .into_iter()
        .filter_map(|e| match e {
            Event::Query(q) => Some(q),
            Event::DecoderError { message, .. } => panic!("decoder error: {message}"),
            _ => None,
        })
        .collect()
}

#[test]
fn ignores_traffic_until_authenticated() {
    let caps = CLIENT_PROTOCOL_41 | CLIENT_DEPRECATE_EOF;
    let mut s = Session::new(1, 1, Arc::default(), caps);
    let mut events = Vec::new();
    // Auth switch, then caching_sha2 fast auth success, then OK.
    s.backend(&encode(2, b"\xFEcaching_sha2_password\0salt"), &mut |e| {
        events.push(e)
    });
    s.frontend(&encode(3, b"scrambled"), &mut |e| events.push(e));
    s.backend(&encode(4, b"\x01\x03"), &mut |e| events.push(e));
    assert!(!s.authenticated);
    s.backend(&encode(5, &ok(0, 2)), &mut |e| events.push(e));
    assert!(s.authenticated);
    assert!(events.is_empty());
}

#[test]
fn captures_a_text_query_with_rows() {
    for deprecate_eof in [true, false] {
        let mut s = session(CaptureLevel::Responses, deprecate_eof);
        let rows = [lenenc("1"), [lenenc("2"), vec![0xFB]].concat()];
        let rows = [[rows[0].clone(), lenenc("a")].concat(), rows[1].clone()];
        let server = result_set(&[("id", 3), ("name", 0xFD)], &rows, 2, deprecate_eof);
        let q = queries(
            &mut s,
            &command(COM_QUERY, b"select id, name from t"),
            &server,
        );
        assert_eq!(q.len(), 1, "deprecate_eof {deprecate_eof}");
        let q = &q[0];
        assert_eq!(&*q.sql, "select id, name from t");
        assert_eq!(q.rows, Some(2));
        assert_eq!(q.command.as_deref(), Some("SELECT 2"));
        assert_eq!(q.protocol, Protocol::Simple);
        let response = q.response.as_ref().unwrap();
        assert_eq!(response.columns, ["id", "name"]);
        assert_eq!(response.rows[1], vec![Some("2".into()), None]);
        assert!(q.bytes > 0);
    }
}

#[test]
fn reports_affected_rows_and_errors() {
    let mut s = session(CaptureLevel::Parameters, true);
    let q = queries(
        &mut s,
        &command(COM_QUERY, b"update t set a = 1"),
        &encode(1, &ok(3, 2)),
    );
    assert_eq!(q[0].rows, Some(3));
    assert_eq!(q[0].command.as_deref(), Some("UPDATE 3"));

    let q = queries(
        &mut s,
        &command(COM_QUERY, b"select * from missing"),
        &encode(1, &err(1146, "Table 'shop.missing' doesn't exist")),
    );
    let error = q[0].error.as_ref().unwrap();
    assert_eq!(error.code, "1146");
    assert_eq!(error.message, "Table 'shop.missing' doesn't exist");
    assert_eq!(q[0].rows, None);
}

#[test]
fn joins_multiple_result_sets_into_one_event() {
    let mut s = session(CaptureLevel::Parameters, true);
    let mut server = encode(1, &ok(1, STATUS_MORE_RESULTS));
    let rest = result_set(&[("x", 3)], &[lenenc("1")], 2, true);
    // Renumber is not needed: the decoder does not check server sequence ids.
    server.extend(rest);
    let q = queries(
        &mut s,
        &command(COM_QUERY, b"insert into t values (1); select 1"),
        &server,
    );
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].rows, Some(1));
}

#[test]
fn tracks_transactions_from_status_flags() {
    let mut s = session(CaptureLevel::Parameters, true);
    let q = queries(
        &mut s,
        &command(COM_QUERY, b"begin"),
        &encode(1, &ok(0, STATUS_IN_TRANS)),
    );
    let begun = q[0].txn_started_at_ms.unwrap();
    std::thread::sleep(Duration::from_millis(20));
    let q = queries(
        &mut s,
        &command(COM_QUERY, b"update t set a = 2"),
        &encode(1, &ok(1, STATUS_IN_TRANS)),
    );
    assert_eq!(q[0].txn_started_at_ms, Some(begun));
    assert!(q[0].idle_in_txn_ms.unwrap() >= 20);
    let q = queries(
        &mut s,
        &command(COM_QUERY, b"commit"),
        &encode(1, &ok(0, 2)),
    );
    assert_eq!(q[0].txn_started_at_ms, Some(begun));
    let q = queries(
        &mut s,
        &command(COM_QUERY, b"select 1"),
        &encode(1, &ok(0, 2)),
    );
    assert_eq!(q[0].txn_started_at_ms, None);
}

fn prepare_ok(id: u32, columns: u16, params: u16) -> Vec<u8> {
    let mut p = vec![0x00];
    p.extend_from_slice(&id.to_le_bytes());
    p.extend_from_slice(&columns.to_le_bytes());
    p.extend_from_slice(&params.to_le_bytes());
    p.extend_from_slice(&[0, 0, 0]);
    p
}

fn prepare(s: &mut Session, id: u32, sql: &str, params: u16, columns: u16, deprecate_eof: bool) {
    let mut server = encode(1, &prepare_ok(id, columns, params));
    for _ in 0..params {
        server.extend(encode(2, &column("?", 0xFD)));
    }
    if params > 0 && !deprecate_eof {
        server.extend(encode(3, &eof(2, false)));
    }
    for _ in 0..columns {
        server.extend(encode(4, &column("c", 3)));
    }
    if columns > 0 && !deprecate_eof {
        server.extend(encode(5, &eof(2, false)));
    }
    assert!(queries(s, &command(COM_STMT_PREPARE, sql.as_bytes()), &server).is_empty());
    assert!(s.pending.is_empty(), "prepare still pending");
}

fn execute(id: u32, params: &[Option<(u8, Vec<u8>)>]) -> Vec<u8> {
    let mut p = id.to_le_bytes().to_vec();
    p.push(0);
    p.extend_from_slice(&1u32.to_le_bytes());
    if !params.is_empty() {
        let mut nulls = vec![0u8; params.len().div_ceil(8)];
        for (i, v) in params.iter().enumerate() {
            if v.is_none() {
                nulls[i / 8] |= 1 << (i % 8);
            }
        }
        p.extend(nulls);
        p.push(1);
        for v in params {
            p.extend_from_slice(&[v.as_ref().map_or(0x06, |(k, _)| *k), 0]);
        }
        for (_, value) in params.iter().flatten() {
            p.extend_from_slice(value);
        }
    }
    command(COM_STMT_EXECUTE, &p)
}

#[test]
fn captures_prepared_statements_with_parameters() {
    for deprecate_eof in [true, false] {
        let mut s = session(CaptureLevel::Responses, deprecate_eof);
        prepare(
            &mut s,
            5,
            "select c from t where id = ? and name = ? and x = ?",
            3,
            1,
            deprecate_eof,
        );
        let params = [
            Some((0x08, 42i64.to_le_bytes().to_vec())),
            Some((0xFD, lenenc("bob"))),
            None,
        ];
        let mut row = vec![0x00, 0];
        row.extend_from_slice(&7i32.to_le_bytes());
        let server = result_set(&[("c", 3)], &[row], 2, deprecate_eof);
        let q = queries(&mut s, &execute(5, &params), &server);
        assert_eq!(q.len(), 1);
        let q = &q[0];
        assert_eq!(
            &*q.sql,
            "select c from t where id = ? and name = ? and x = ?"
        );
        assert_eq!(q.params, vec![Some("42".into()), Some("bob".into()), None]);
        assert_eq!(q.protocol, Protocol::Extended);
        assert!(q.parsed);
        assert_eq!(
            q.response.as_ref().unwrap().rows,
            vec![vec![Some("7".into())]]
        );

        // Executing again reuses the parameter types sent the first time.
        let mut p = 5u32.to_le_bytes().to_vec();
        p.extend_from_slice(&[0, 1, 0, 0, 0, 0b100, 0]);
        p.extend_from_slice(&1i64.to_le_bytes());
        p.extend(lenenc("al"));
        let q = queries(
            &mut s,
            &command(COM_STMT_EXECUTE, &p),
            &encode(1, &ok(0, 2)),
        );
        assert_eq!(q[0].params, vec![Some("1".into()), Some("al".into()), None]);
        assert!(!q[0].parsed);
    }
}

#[test]
fn reports_failed_prepares() {
    let mut s = session(CaptureLevel::Parameters, true);
    let q = queries(
        &mut s,
        &command(COM_STMT_PREPARE, b"selec 1"),
        &encode(1, &err(1064, "You have an error in your SQL syntax")),
    );
    assert_eq!(&*q[0].sql, "selec 1");
    assert_eq!(q[0].error.as_ref().unwrap().code, "1064");
}

#[test]
fn handles_pipelined_prepare_and_execute() {
    // MariaDB clients send PREPARE and EXECUTE with id 0xFFFFFFFF before reading replies.
    let mut s = session(CaptureLevel::Parameters, true);
    let mut client = command(COM_STMT_PREPARE, b"select ?");
    client.extend(execute(
        LAST_PREPARED,
        &[Some((0x03, 9i32.to_le_bytes().to_vec()))],
    ));
    let mut events = Vec::new();
    s.frontend(&client, &mut |e| events.push(e));
    let mut server = encode(1, &prepare_ok(3, 0, 1));
    server.extend(encode(2, &column("?", 3)));
    server.extend(encode(1, &ok(0, 2)));
    s.backend(&server, &mut |e| events.push(e));
    let q: Vec<_> = events
        .into_iter()
        .filter_map(|e| match e {
            Event::Query(q) => Some(q),
            _ => None,
        })
        .collect();
    assert_eq!(q.len(), 1);
    assert_eq!(&*q[0].sql, "select ?");
    assert_eq!(q[0].params, vec![Some("9".into())]);
    assert!(q[0].parsed);
    let q = queries(
        &mut s,
        &execute(3, &[Some((0x03, 1i32.to_le_bytes().to_vec()))]),
        &encode(1, &ok(0, 2)),
    );
    assert_eq!(q[0].params, vec![Some("1".into())]);
}

#[test]
fn skips_commands_without_queries() {
    let mut s = session(CaptureLevel::Parameters, true);
    let mut client = command(0x0E, b"");
    client.extend(command(0x02, b"shop"));
    client.extend(command(COM_STMT_CLOSE, &9u32.to_le_bytes()));
    client.extend(command(COM_QUERY, b"select 1"));
    let mut server = encode(1, &ok(0, 2));
    server.extend(encode(1, &ok(0, 2)));
    server.extend(result_set(&[("1", 8)], &[lenenc("1")], 2, true));
    let q = queries(&mut s, &client, &server);
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].rows, Some(1));
}

#[test]
fn reports_queries_in_flight() {
    let mut s = session(CaptureLevel::Parameters, true);
    s.frontend(&command(COM_QUERY, b"select sleep(10)"), &mut |_| {});
    assert!(s.in_flight().is_some());
    s.backend(&encode(1, &ok(0, 2)), &mut |_| {});
    assert!(s.in_flight().is_none());
}

#[test]
fn stops_on_replication() {
    let mut s = session(CaptureLevel::Parameters, true);
    let mut events = Vec::new();
    s.frontend(&command(0x12, &[0; 10]), &mut |e| events.push(e));
    s.frontend(&command(COM_QUERY, b"select 1"), &mut |e| events.push(e));
    assert!(matches!(events[..], [Event::Passthrough { .. }]));
}

#[test]
fn local_infile_waits_for_the_final_ok() {
    let mut s = session(CaptureLevel::Parameters, true);
    let mut events = Vec::new();
    s.frontend(
        &command(COM_QUERY, b"load data local infile 'x' into table t"),
        &mut |e| events.push(e),
    );
    s.backend(&encode(1, b"\xFBx"), &mut |e| events.push(e));
    s.frontend(&encode(2, b"1,2\n"), &mut |e| events.push(e));
    s.frontend(&encode(3, b""), &mut |e| events.push(e));
    s.backend(&encode(4, &ok(1, 2)), &mut |e| events.push(e));
    assert!(matches!(&events[..], [Event::Query(q)] if q.rows == Some(1)));
}

#[test]
fn masks_mysql_literals() {
    let capture = Capture::new(CaptureLevel::Parameters, &MaskConfig::default()).unwrap();
    let caps = CLIENT_PROTOCOL_41 | CLIENT_DEPRECATE_EOF;
    let mut s = Session::new(1, 1, capture, caps);
    s.backend(&encode(2, &ok(0, 0)), &mut |_| {});
    let sql = "select * from `users` where `email` = \"a@b.c\" # who\n and password = 'it\\'s'";
    let q = queries(
        &mut s,
        &command(COM_QUERY, sql.as_bytes()),
        &encode(1, &ok(0, 2)),
    );
    assert!(!q[0].sql.contains("a@b.c"), "{}", q[0].sql);
    assert!(!q[0].sql.contains("it\\'s"), "{}", q[0].sql);
}

#[test]
fn command_tags() {
    assert_eq!(command_tag("  /* x */ select 1", Some(1)), "SELECT 1");
    assert_eq!(
        command_tag("# c\nINSERT INTO t VALUES (1)", Some(1)),
        "INSERT 1"
    );
    assert_eq!(
        command_tag("(select 1) union (select 2)", Some(2)),
        "SELECT 2"
    );
    assert_eq!(command_tag("set names utf8mb4", Some(0)), "SET");
}

#[test]
fn masks_rows_by_their_own_result_set() {
    for deprecate_eof in [true, false] {
        let capture = Capture::new(CaptureLevel::Responses, &MaskConfig::default()).unwrap();
        let mut s = session(CaptureLevel::Responses, deprecate_eof);
        s.capture = capture;
        // `password` comes back first, then a set whose only column no rule names.
        let mut server = result_set(
            &[("id", 3), ("password", 0xFD)],
            &[[lenenc("1"), lenenc("hunter2")].concat()],
            STATUS_MORE_RESULTS,
            deprecate_eof,
        );
        server.extend(result_set(
            &[("total", 3)],
            &[lenenc("7")],
            2,
            deprecate_eof,
        ));
        let q = queries(
            &mut s,
            &command(
                COM_QUERY,
                b"select id, password from users; select count(*) total from t",
            ),
            &server,
        );
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].rows, Some(2));
        let response = q[0].response.as_ref().unwrap();
        assert_eq!(response.columns, ["id", "password"]);
        assert_eq!(
            response.rows,
            vec![vec![Some("1".into()), Some("***".into())]]
        );
        assert!(response.truncated);
    }
}
