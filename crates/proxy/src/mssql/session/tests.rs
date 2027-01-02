use super::super::packet::{RESPONSE, encode};
use super::*;
use crate::{MaskConfig, MaskMode};

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn request(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut data = 4u32.to_le_bytes().to_vec();
    data.extend_from_slice(body);
    encode(kind, &data)
}

fn text_param(name: &str, value: &str) -> Vec<u8> {
    let mut out = vec![name.len() as u8];
    out.extend(wide(name));
    out.extend_from_slice(&[0, 0xE7, 0x40, 0x1F, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&((value.len() * 2) as u16).to_le_bytes());
    out.extend(wide(value));
    out
}

fn int_param(name: &str, flags: u8, value: Option<i32>) -> Vec<u8> {
    let mut out = vec![name.len() as u8];
    out.extend(wide(name));
    out.extend_from_slice(&[flags, 0x26, 4]);
    match value {
        Some(n) => {
            out.push(4);
            out.extend_from_slice(&n.to_le_bytes());
        }
        None => out.push(0),
    }
    out
}

fn rpc(procedure: u8, params: &[Vec<u8>]) -> Vec<u8> {
    let mut body = vec![0xFF, 0xFF, procedure, 0, 0, 0];
    body.extend(params.concat());
    request(RPC, &body)
}

fn done(kind: u8, status: u8, rows: u64) -> Vec<u8> {
    let mut out = vec![kind, status, 0, 0, 0];
    out.extend_from_slice(&rows.to_le_bytes());
    out
}

fn handle(n: i32) -> Vec<u8> {
    let mut out = vec![0xAC, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x26, 4, 4];
    out.extend_from_slice(&n.to_le_bytes());
    out
}

/// One `nvarchar(max)` column.
fn column(name: &str) -> Vec<u8> {
    let mut out = vec![0x81, 1, 0, 0, 0, 0, 0, 0, 0, 0xE7, 0xFF, 0xFF];
    out.extend_from_slice(&[0; 5]);
    out.push(name.len() as u8);
    out.extend(wide(name));
    out
}

fn row(value: &str) -> Vec<u8> {
    let mut out = vec![0xD1];
    out.extend_from_slice(&(u64::MAX - 1).to_le_bytes());
    for part in wide(value).chunks(3) {
        out.extend_from_slice(&(part.len() as u32).to_le_bytes());
        out.extend_from_slice(part);
    }
    out.extend_from_slice(&[0; 4]);
    out
}

fn login() -> Vec<u8> {
    let mut data = vec![0xAD, 6, 0, 1, 0x74, 0, 0, 4, 0];
    data.extend(done(0xFD, 0, 0));
    encode(RESPONSE, &data)
}

struct Test {
    session: Session,
    events: Vec<Event>,
}

impl Test {
    fn with(mask: &MaskConfig, mars: bool) -> Self {
        let capture = Capture::new(CaptureLevel::Responses, mask).unwrap();
        let mut test = Self {
            session: Session::new(1, 2, capture, mars),
            events: Vec::new(),
        };
        test.server(&login());
        assert!(matches!(
            test.events.remove(0),
            Event::BackendKey { pid: 0, .. }
        ));
        test
    }

    fn new() -> Self {
        let off = MaskConfig {
            mode: MaskMode::Off,
            ..MaskConfig::default()
        };
        Self::with(&off, false)
    }

    /// One byte at a time, so every token is cut everywhere.
    fn server(&mut self, data: &[u8]) {
        for byte in data.chunks(1) {
            self.session.backend(byte, &mut |e| self.events.push(e));
        }
    }

    fn client(&mut self, data: &[u8]) {
        for part in data.chunks(7) {
            self.session.frontend(part, &mut |e| self.events.push(e));
        }
    }

    fn query(&mut self) -> QueryEvent {
        assert_eq!(self.events.len(), 1, "{:#?}", self.events);
        match self.events.remove(0) {
            Event::Query(q) => q,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_prepared_handle_maps_to_its_sql() {
    let mut t = Test::new();
    t.client(&rpc(
        13,
        &[
            int_param("", 1, None),
            text_param("", "@id int"),
            text_param("", "select @id"),
            int_param("", 0, Some(1)),
        ],
    ));
    t.server(&encode(
        RESPONSE,
        &[handle(9), done(0xFE, 0x10, 3)].concat(),
    ));
    let q = t.query();
    assert_eq!(&*q.sql, "select @id");
    assert!(q.parsed);

    let execute = rpc(12, &[int_param("", 0, Some(9)), int_param("", 0, Some(5))]);
    t.client(&execute);
    t.server(&encode(RESPONSE, &done(0xFE, 0, 0)));
    let q = t.query();
    assert_eq!(&*q.sql, "select @id");
    assert_eq!(q.params, [Some("5".into())]);
    assert_eq!(q.param_names, ["@id"]);
    assert!(!q.parsed);

    // A pooled connection starts over without its handles.
    let mut reset = execute;
    reset[1] |= 0x08;
    t.client(&reset);
    t.server(&encode(RESPONSE, &done(0xFE, 0, 0)));
    assert_eq!(&*t.query().sql, "/* unknown statement */");
}

#[test]
fn rows_cut_anywhere_read_the_same() {
    let mut t = Test::new();
    t.client(&request(SQL_BATCH, &wide("select a; select b")));
    let response = [
        column("a"),
        row("żółw"),
        row(""),
        done(0xFD, 0x11, 2),
        column("b"),
        row("other"),
        done(0xFD, 0x10, 1),
    ];
    t.server(&encode(RESPONSE, &response.concat()));
    let q = t.query();
    assert_eq!(q.rows, Some(3));
    let response = q.response.unwrap();
    assert_eq!(response.columns, ["a"]);
    assert_eq!(
        response.rows,
        [[Some("żółw".to_owned())], [Some(String::new())]]
    );
    assert!(response.truncated);
}

#[test]
fn a_cancelled_statement_has_an_error() {
    let mut t = Test::new();
    t.client(&request(SQL_BATCH, &wide("waitfor delay '1:00'")));
    assert!(t.session.in_flight().is_some());
    t.client(&encode(ATTENTION, &[]));
    t.server(&encode(RESPONSE, &done(0xFD, 0, 0)));
    assert_eq!(t.query().error.unwrap().code, "cancelled");
    // The server confirms the cancel on its own.
    t.server(&encode(RESPONSE, &done(0xFD, 0x20, 0)));
    assert!(t.events.is_empty());
    assert!(t.session.in_flight().is_none());
}

#[test]
fn mars_sessions_answer_out_of_order() {
    let off = MaskConfig {
        mode: MaskMode::Off,
        ..MaskConfig::default()
    };
    let mut t = Test::with(&off, true);
    let smp = |flags: u8, session: u8, data: &[u8]| {
        let mut out = vec![0x53, flags, session, 0];
        out.extend_from_slice(&(data.len() as u32 + 16).to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(data);
        out
    };
    let ok = encode(RESPONSE, &done(0xFD, 0, 0));
    for (id, sql) in [(0, "select 0"), (1, "select 1")] {
        t.client(&smp(1, id, &[]));
        t.client(&smp(8, id, &request(SQL_BATCH, &wide(sql))));
    }
    t.server(&smp(8, 1, &ok));
    assert_eq!(&*t.query().sql, "select 1");
    t.server(&smp(8, 0, &ok));
    assert_eq!(&*t.query().sql, "select 0");
    t.client(&smp(4, 1, &[]));
    t.server(&smp(4, 1, &[]));
    assert!(t.events.is_empty());
}

#[test]
fn an_unreadable_response_stops_decoding_only() {
    let mut t = Test::new();
    t.client(&request(SQL_BATCH, &wide("select 1")));
    t.server(&encode(RESPONSE, &[0x01, 2, 3]));
    assert!(matches!(t.events[..], [Event::DecoderError { .. }]));
    t.client(&request(SQL_BATCH, &wide("select 2")));
    assert_eq!(t.events.len(), 1);
}

#[test]
fn masks_by_column_and_parameter_name() {
    // The default rules cover password columns.
    let mut t = Test::with(&MaskConfig::default(), false);
    let mut masked = |sql: &str, params: &[Vec<u8>]| {
        let mut all = vec![text_param("", sql), text_param("", "")];
        all.extend_from_slice(params);
        t.client(&rpc(10, &all));
        t.server(&encode(RESPONSE, &done(0xFE, 0, 0)));
        t.query()
    };
    let q = masked(
        "select 1 from u where [u].[password] = @p0 and id = @p1 and [password] = N'x'",
        &[text_param("@p1", "7"), text_param("@p0", "hunter2")],
    );
    assert_eq!(q.params, [Some("7".into()), Some("***".into())]);
    assert!(q.sql.ends_with("[password] = N'***'"), "{}", q.sql);
    let q = masked("exec login @x", &[text_param("@password", "hunter2")]);
    assert_eq!(q.params, [Some("***".into())]);
}

#[test]
fn driver_lookups_are_not_statements() {
    let mut t = Test::new();
    let name = "sp_describe_parameter_encryption";
    let mut body = (name.len() as u16).to_le_bytes().to_vec();
    body.extend(wide(name));
    body.extend_from_slice(&[0, 0]);
    body.extend(text_param("", "select 'secret'"));
    t.client(&request(RPC, &body));
    t.server(&encode(RESPONSE, &done(0xFE, 0, 0)));
    assert!(t.events.is_empty());
}

#[test]
fn a_transaction_end_can_begin_the_next_one() {
    for (body, sql) in [
        (&[7, 0, 0, 0][..], "COMMIT TRANSACTION"),
        (&[7, 0, 0, 1, 0, 0], "COMMIT TRANSACTION; BEGIN TRANSACTION"),
        (
            &[8, 0, 2, b'a', 0, 1, 0, 0],
            "ROLLBACK TRANSACTION; BEGIN TRANSACTION",
        ),
    ] {
        let mut t = Test::new();
        t.client(&request(TRANSACTION, body));
        t.server(&encode(RESPONSE, &done(0xFD, 0, 0)));
        assert_eq!(&*t.query().sql, sql);
    }
}
