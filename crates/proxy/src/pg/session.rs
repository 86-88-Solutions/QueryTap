use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use super::{DecodeError, Frame, Framer, Reader};
use crate::capture::{Capture, CaptureLevel, MAX_RESPONSE_ROWS};
use crate::event::{DbError, Event, Protocol, QueryEvent, now_ms, to_ms};

const MAX_FRONTEND_BODY: usize = 8 << 20;
const MAX_PARAM_CHARS: usize = 4096;
const MAX_BINARY_PARAM_BYTES: usize = 64;

/// Frontend messages whose bodies the decoder reads. Password and SASL messages (`p`) and COPY
/// data are never buffered.
fn keep_frontend(tag: u8) -> bool {
    matches!(tag, b'Q' | b'P' | b'B' | b'E' | b'C' | b'D')
}

fn keep_backend(tag: u8) -> bool {
    matches!(tag, b'C' | b'E' | b't' | b'Z' | b'K')
}

fn keep_backend_rows(tag: u8) -> bool {
    matches!(tag, b'C' | b'E' | b't' | b'Z' | b'T' | b'D' | b'K')
}

#[derive(Debug, Clone)]
struct Column {
    name: String,
    oid: u32,
    binary: bool,
}

type Columns = Arc<[Column]>;

#[derive(Debug)]
struct Exec {
    sql: Arc<str>,
    params: Vec<Option<String>>,
    protocol: Protocol,
    started_at: SystemTime,
    started: Instant,
    /// Described result sets of a simple query, which may hold several statements.
    result_sets: u32,
    data_rows: u64,
    portal: String,
    columns: Option<Columns>,
    rows: Vec<Vec<Option<String>>>,
    rows_truncated: bool,
    bytes: u64,
    idle_in_txn_ms: Option<u64>,
    command: Option<String>,
    error: Option<DbError>,
    params_hash: u64,
    parsed: bool,
}

impl Exec {
    fn new(sql: Arc<str>, params: Vec<Option<String>>, protocol: Protocol) -> Self {
        Self {
            params_hash: hash_params(&params),
            parsed: false,
            sql,
            params,
            protocol,
            started_at: SystemTime::now(),
            started: Instant::now(),
            result_sets: 0,
            data_rows: 0,
            portal: String::new(),
            columns: None,
            rows: Vec::new(),
            rows_truncated: false,
            bytes: 0,
            idle_in_txn_ms: None,
            command: None,
            error: None,
        }
    }
}

/// A frontend message still waiting for its response from the server.
#[derive(Debug)]
enum Pending {
    Parse(Arc<str>),
    Bind(Arc<str>),
    /// Describe of a prepared statement (with its name) or of a portal.
    Describe {
        statement: bool,
        name: String,
    },
    Close,
    Execute(Exec),
    Query(Exec),
    FunctionCall,
    Sync,
}

#[derive(Debug, Clone)]
struct Statement {
    sql: Arc<str>,
    types: Vec<u32>,
    columns: Option<Columns>,
    /// Parsed and not yet executed.
    fresh: bool,
}

#[derive(Debug, Clone)]
struct Portal {
    statement: String,
    sql: Arc<str>,
    params: Vec<Option<String>>,
    columns: Option<Columns>,
}

/// Read-only decoder for one proxied connection. Feed it both directions in the order the
/// bytes were seen; it emits a [`QueryEvent`] when each statement completes.
#[derive(Debug)]
pub struct Session {
    listener: u64,
    connection: u64,
    frontend: Framer,
    backend: Framer,
    frames: Vec<Frame>,
    pending: VecDeque<Pending>,
    statements: HashMap<String, Statement>,
    portals: HashMap<String, Portal>,
    capture: Arc<Capture>,
    responses: bool,
    failed: bool,
    txn_started: Option<(SystemTime, Instant)>,
    txn_candidate: Option<(SystemTime, Instant)>,
    idle_since: Option<Instant>,
    idle_ms: Option<u64>,
    passthrough_reported: bool,
}

impl Session {
    pub fn new(listener: u64, connection: u64, capture: Arc<Capture>) -> Self {
        let responses = capture.level() == CaptureLevel::Responses;
        Self {
            listener,
            connection,
            frontend: Framer::new(keep_frontend, MAX_FRONTEND_BODY),
            backend: Framer::new(
                if responses {
                    keep_backend_rows
                } else {
                    keep_backend
                },
                64 << 10,
            ),
            frames: Vec::new(),
            pending: VecDeque::new(),
            statements: HashMap::new(),
            portals: HashMap::new(),
            capture,
            responses,
            failed: false,
            txn_started: None,
            txn_candidate: None,
            idle_since: None,
            idle_ms: None,
            passthrough_reported: false,
        }
    }

    /// The oldest statement sent and not yet answered: when it started and how long ago.
    pub fn in_flight(&self) -> Option<(SystemTime, std::time::Duration)> {
        self.pending.iter().find_map(|p| match p {
            Pending::Query(e) | Pending::Execute(e) => Some((e.started_at, e.started.elapsed())),
            _ => None,
        })
    }

    /// Bytes from the client, after the startup packet.
    pub fn frontend(&mut self, data: &[u8], emit: &mut impl FnMut(Event)) {
        self.feed(data, true, emit);
    }

    /// Bytes from the server.
    pub fn backend(&mut self, data: &[u8], emit: &mut impl FnMut(Event)) {
        self.feed(data, false, emit);
    }

    fn feed(&mut self, data: &[u8], from_client: bool, emit: &mut impl FnMut(Event)) {
        if self.failed {
            return;
        }
        let mut frames = std::mem::take(&mut self.frames);
        let framer = if from_client {
            &mut self.frontend
        } else {
            &mut self.backend
        };
        let mut result = framer.push(data, &mut frames);
        for frame in frames.drain(..) {
            if result.is_err() {
                break;
            }
            result = if from_client {
                self.on_frontend(frame)
            } else {
                self.on_backend(frame, emit)
            };
        }
        self.frames = frames;
        if let Err(err) = result {
            self.failed = true;
            self.pending.clear();
            emit(Event::DecoderError {
                listener: self.listener,
                connection: self.connection,
                at_ms: now_ms(),
                message: err.to_string(),
            });
        }
    }

    fn on_frontend(&mut self, frame: Frame) -> Result<(), DecodeError> {
        if matches!(frame.tag(), b'Q' | b'P' | b'B' | b'E' | b'F') {
            if let Some(since) = self.idle_since.take() {
                self.idle_ms = Some(since.elapsed().as_millis() as u64);
            }
            if self.txn_started.is_none() && self.txn_candidate.is_none() {
                self.txn_candidate = Some((SystemTime::now(), Instant::now()));
            }
        }
        let body = match &frame {
            Frame::Message { body, .. } => Some(body.as_ref()),
            Frame::Skipped { .. } => None,
        };
        let pending = match (frame.tag(), body) {
            (b'Q', Some(body)) => {
                let sql = Reader::new(body).cstr()?;
                Pending::Query(self.exec(sql.into(), Vec::new(), Protocol::Simple))
            }
            (b'Q', None) => Pending::Query(self.exec(
                "/* query too large to capture */".into(),
                Vec::new(),
                Protocol::Simple,
            )),
            (b'P', Some(body)) => {
                let mut r = Reader::new(body);
                let name = r.cstr()?;
                let sql: Arc<str> = r.cstr()?.into();
                let types = (0..r.i16()?)
                    .map(|_| r.i32().map(|oid| oid as u32))
                    .collect::<Result<_, _>>()?;
                self.statements.insert(
                    name.to_owned(),
                    Statement {
                        sql: sql.clone(),
                        types,
                        columns: None,
                        fresh: true,
                    },
                );
                Pending::Parse(sql)
            }
            (b'B', Some(body)) => {
                let (portal, statement, values, result_formats) = parse_bind(body)?;
                let (sql, types, columns) = match self.statements.get(statement) {
                    Some(s) => (s.sql.clone(), s.types.as_slice(), s.columns.as_ref()),
                    None => ("/* unknown statement */".into(), &[][..], None),
                };
                let columns = columns.map(|c| with_formats(c, &result_formats));
                let params = values
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| v.map(|v| v.render(types.get(i).copied().unwrap_or(0))))
                    .collect();
                self.portals.insert(
                    portal.to_owned(),
                    Portal {
                        statement: statement.to_owned(),
                        sql: sql.clone(),
                        params,
                        columns,
                    },
                );
                Pending::Bind(sql)
            }
            (b'P' | b'B', None) => Pending::Parse("/* statement too large to capture */".into()),
            (b'E', Some(body)) => {
                let portal = Reader::new(body).cstr()?;
                let Portal {
                    sql,
                    params,
                    columns,
                    ..
                } = self.portals.get(portal).cloned().unwrap_or(Portal {
                    statement: String::new(),
                    sql: "/* unknown portal */".into(),
                    params: Vec::new(),
                    columns: None,
                });
                let mut exec = self.exec(sql, params, Protocol::Extended);
                exec.columns = columns;
                exec.portal = portal.to_owned();
                exec.parsed = self
                    .portals
                    .get(portal)
                    .and_then(|p| self.statements.get_mut(&p.statement))
                    .is_some_and(|s| std::mem::take(&mut s.fresh));
                Pending::Execute(exec)
            }
            (b'C', Some(body)) => {
                let mut r = Reader::new(body);
                let kind = r.u8()?;
                let name = r.cstr()?;
                if kind == b'S' {
                    self.statements.remove(name);
                } else {
                    self.portals.remove(name);
                }
                Pending::Close
            }
            (b'D', Some(body)) => {
                let mut r = Reader::new(body);
                let kind = r.u8()?;
                let name = r.cstr()?;
                Pending::Describe {
                    statement: kind == b'S',
                    name: name.to_owned(),
                }
            }
            (b'S', _) => Pending::Sync,
            (b'F', _) => Pending::FunctionCall,
            _ => return Ok(()),
        };
        self.pending.push_back(pending);
        Ok(())
    }

    fn exec(&mut self, sql: Arc<str>, params: Vec<Option<String>>, protocol: Protocol) -> Exec {
        let mut exec = Exec::new(sql, params, protocol);
        exec.idle_in_txn_ms = self.idle_ms.take();
        exec
    }

    fn on_backend(
        &mut self,
        frame: Frame,
        emit: &mut impl FnMut(Event),
    ) -> Result<(), DecodeError> {
        match (frame.tag(), &frame) {
            (b'K', Frame::Message { body, .. }) => {
                emit(Event::BackendKey {
                    listener: self.listener,
                    connection: self.connection,
                    pid: Reader::new(body).i32()? as u32,
                });
            }
            (b't', Frame::Message { body, .. }) => {
                if let Some(Pending::Describe {
                    statement: true,
                    name,
                }) = self.pending.front()
                    && let Some(statement) = self.statements.get_mut(name)
                {
                    let mut r = Reader::new(body);
                    statement.types = (0..r.i16()?)
                        .map(|_| r.i32().map(|oid| oid as u32))
                        .collect::<Result<_, _>>()?;
                }
            }
            (b'1'..=b'3', _) => {
                self.pending.pop_front();
            }
            (b'T' | b'n', _) => {
                let columns = match &frame {
                    Frame::Message { tag: b'T', body } if self.responses => {
                        Some(parse_columns(body)?)
                    }
                    _ => None,
                };
                match self.pending.front_mut() {
                    Some(Pending::Describe { statement, name }) => {
                        if let Some(columns) = columns {
                            if *statement {
                                if let Some(s) = self.statements.get_mut(name.as_str()) {
                                    s.columns = Some(columns);
                                }
                            } else if let Some(p) = self.portals.get_mut(name.as_str()) {
                                if let Some(s) = self.statements.get_mut(&p.statement)
                                    && s.columns.is_none()
                                {
                                    s.columns = Some(with_formats(&columns, &[0]));
                                }
                                p.columns = Some(columns);
                            }
                        }
                        self.pending.pop_front();
                    }
                    Some(Pending::Query(exec)) => {
                        exec.result_sets += 1;
                        // Rows of a later set have other columns, and masking goes by column name.
                        if exec.result_sets == 1 {
                            exec.columns = columns;
                        }
                    }
                    _ => {}
                }
            }
            (b'D', _) => {
                let described = match self.pending.front() {
                    Some(Pending::Execute(exec)) if self.responses && exec.columns.is_none() => {
                        self.portals
                            .get(&exec.portal)
                            .and_then(|p| p.columns.clone())
                    }
                    _ => None,
                };
                if let Some(Pending::Execute(exec) | Pending::Query(exec)) =
                    self.pending.front_mut()
                {
                    exec.data_rows += 1;
                    exec.bytes += match &frame {
                        Frame::Skipped { len, .. } => *len as u64,
                        Frame::Message { body, .. } => body.len() as u64,
                    };
                    if self.responses {
                        exec.columns = exec.columns.take().or(described);
                        exec.add_row(&frame);
                    }
                }
            }
            (b'C', Frame::Message { body, .. }) => {
                let tag = Reader::new(body).cstr()?.to_owned();
                match self.pending.front_mut() {
                    Some(Pending::Execute(_)) => {
                        if let Some(Pending::Execute(mut exec)) = self.pending.pop_front() {
                            exec.command = Some(tag);
                            if let Some(event) = self.finish(exec) {
                                emit(event);
                            }
                        }
                    }
                    Some(Pending::Query(exec)) => {
                        exec.command = Some(tag);
                    }
                    _ => {}
                }
            }
            (b's', _) => {
                if let Some(Pending::Execute(_)) = self.pending.front()
                    && let Some(Pending::Execute(exec)) = self.pending.pop_front()
                    && let Some(event) = self.finish(exec)
                {
                    emit(event);
                }
            }
            (b'I', _) => {
                if let Some(Pending::Execute(_)) = self.pending.front() {
                    self.pending.pop_front();
                }
            }
            (b'G' | b'H' | b'W', _) => {
                if !std::mem::replace(&mut self.passthrough_reported, true) {
                    let what = if frame.tag() == b'W' {
                        "Replication"
                    } else {
                        "COPY"
                    };
                    emit(Event::Passthrough {
                        listener: self.listener,
                        connection: self.connection,
                        at_ms: now_ms(),
                        message: format!("{what} data is forwarded without being decoded."),
                    });
                }
            }
            (b'E', Frame::Message { body, .. }) => self.on_error(parse_error(body)?, emit),
            (b'Z', Frame::Message { body, .. }) => {
                let status = body.first().copied().unwrap_or(b'I');
                while let Some(pending) = self.pending.pop_front() {
                    match pending {
                        Pending::Query(exec) => {
                            if let Some(event) = self.finish(exec) {
                                emit(event);
                            }
                            break;
                        }
                        Pending::Sync | Pending::FunctionCall => break,
                        _ => {}
                    }
                }
                self.idle_ms = None;
                if status == b'I' {
                    self.txn_started = None;
                    self.txn_candidate = None;
                    self.idle_since = None;
                } else {
                    self.txn_started = self.txn_started.or(self.txn_candidate.take());
                    self.idle_since = Some(Instant::now());
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// In the extended protocol the server skips everything up to the next Sync after an error.
    fn on_error(&mut self, error: DbError, emit: &mut impl FnMut(Event)) {
        let failed = match self.pending.front_mut() {
            Some(Pending::Query(exec)) => {
                exec.error = Some(error);
                return;
            }
            None | Some(Pending::Sync | Pending::FunctionCall) => return,
            Some(_) => self.pending.pop_front(),
        };
        let exec = match failed {
            Some(Pending::Execute(exec)) => Some(exec),
            Some(Pending::Parse(sql) | Pending::Bind(sql)) => {
                Some(Exec::new(sql, Vec::new(), Protocol::Extended))
            }
            _ => None,
        };
        if let Some(mut exec) = exec {
            exec.error = Some(error);
            if let Some(event) = self.finish(exec) {
                emit(event);
            }
        }
        while !matches!(self.pending.front(), None | Some(Pending::Sync)) {
            self.pending.pop_front();
        }
    }

    /// The query event, or `None` when a masking rule drops the statement.
    fn finish(&self, mut exec: Exec) -> Option<Event> {
        let rows = exec
            .command
            .as_deref()
            .and_then(rows_from_tag)
            .or((exec.data_rows > 0).then_some(exec.data_rows));
        let response =
            (self.responses && (exec.columns.is_some() || !exec.rows.is_empty())).then(|| {
                let names = exec
                    .columns
                    .as_ref()
                    .map(|c| c.iter().map(|c| c.name.clone()).collect());
                self.capture
                    .response(names, std::mem::take(&mut exec.rows), exec.rows_truncated)
            });
        let (sql, params) = self.capture.query(exec.sql, exec.params)?;
        Some(Event::Query(QueryEvent {
            param_names: Vec::new(),
            listener: self.listener,
            connection: self.connection,
            started_at_ms: to_ms(exec.started_at),
            duration_us: exec.started.elapsed().as_micros() as u64,
            sql,
            params,
            rows,
            response,
            command: exec.command,
            error: exec.error,
            protocol: exec.protocol,
            bytes: exec.bytes,
            txn_started_at_ms: self.txn_started.map(|(at, _)| to_ms(at)),
            idle_in_txn_ms: exec.idle_in_txn_ms,
            params_hash: exec.params_hash,
            parsed: exec.parsed,
        }))
    }
}

/// Identifies the parameter values before masking, so equal values compare equal.
fn hash_params(params: &[Option<String>]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    params.hash(&mut h);
    h.finish()
}

impl Exec {
    fn add_row(&mut self, frame: &Frame) {
        // Only the first result set is kept, with its columns.
        if self.result_sets > 1 || self.rows.len() >= MAX_RESPONSE_ROWS {
            self.rows_truncated = true;
            return;
        }
        let row = match frame {
            Frame::Message { body, .. } => parse_row(body, self.columns.as_deref().unwrap_or(&[])),
            Frame::Skipped { .. } => Err(DecodeError::new("row too large to capture")),
        };
        match row {
            Ok(row) => self.rows.push(row),
            Err(_) => self.rows_truncated = true,
        }
    }
}

fn parse_columns(body: &[u8]) -> Result<Columns, DecodeError> {
    let mut r = Reader::new(body);
    (0..r.i16()?)
        .map(|_| {
            let name = r.cstr()?.to_owned();
            r.bytes(6)?;
            let oid = r.i32()? as u32;
            r.bytes(6)?;
            Ok(Column {
                name,
                oid,
                binary: r.i16()? == 1,
            })
        })
        .collect()
}

/// Applies the result format codes from Bind: none means text, one applies to all columns.
fn with_formats(columns: &Columns, formats: &[i16]) -> Columns {
    columns
        .iter()
        .enumerate()
        .map(|(i, c)| Column {
            binary: match formats {
                [] => c.binary,
                [format] => *format == 1,
                formats => formats.get(i) == Some(&1),
            },
            ..c.clone()
        })
        .collect()
}

fn parse_row(body: &[u8], columns: &[Column]) -> Result<Vec<Option<String>>, DecodeError> {
    let mut r = Reader::new(body);
    (0..r.i16()? as usize)
        .map(|i| {
            let len = r.i32()?;
            if len < 0 {
                return Ok(None);
            }
            let value = r.bytes(len as usize)?;
            Ok(Some(match columns.get(i) {
                Some(c) if c.binary => binary(value, c.oid).unwrap_or_else(|| hex(value)),
                _ => text(value),
            }))
        })
        .collect()
}

enum Value<'a> {
    Text(&'a [u8]),
    Binary(&'a [u8]),
}

impl Value<'_> {
    fn render(&self, oid: u32) -> String {
        match *self {
            Value::Text(v) => text(v),
            Value::Binary(v) => binary(v, oid).unwrap_or_else(|| hex(v)),
        }
    }
}

type BindValues<'a> = (&'a str, &'a str, Vec<Option<Value<'a>>>, Vec<i16>);

fn parse_bind(body: &[u8]) -> Result<BindValues<'_>, DecodeError> {
    let mut r = Reader::new(body);
    let portal = r.cstr()?;
    let statement = r.cstr()?;
    let formats = (0..r.i16()?)
        .map(|_| r.i16())
        .collect::<Result<Vec<_>, _>>()?;
    let count = r.i16()?;
    let mut values = Vec::with_capacity(count.max(0) as usize);
    for i in 0..count as usize {
        let len = r.i32()?;
        if len < 0 {
            values.push(None);
            continue;
        }
        let value = r.bytes(len as usize)?;
        let binary = match formats.as_slice() {
            [] => false,
            [format] => *format == 1,
            formats => formats.get(i) == Some(&1),
        };
        values.push(Some(if binary {
            Value::Binary(value)
        } else {
            Value::Text(value)
        }));
    }
    let result_formats = (0..r.i16()?).map(|_| r.i16()).collect::<Result<_, _>>()?;
    Ok((portal, statement, values, result_formats))
}

/// Renders common binary-format parameters as text. Other types fall back to hex.
fn binary(v: &[u8], oid: u32) -> Option<String> {
    Some(match (oid, v.len()) {
        (16, 1) => (v[0] != 0).to_string(),
        (21, 2) => i16::from_be_bytes(v.try_into().ok()?).to_string(),
        (23, 4) => i32::from_be_bytes(v.try_into().ok()?).to_string(),
        (26, 4) => u32::from_be_bytes(v.try_into().ok()?).to_string(),
        (20, 8) => i64::from_be_bytes(v.try_into().ok()?).to_string(),
        (700, 4) => f32::from_be_bytes(v.try_into().ok()?).to_string(),
        (701, 8) => f64::from_be_bytes(v.try_into().ok()?).to_string(),
        (25 | 1042 | 1043 | 114, _) => text(v),
        (3802, _) => text(v.get(1..)?),
        (2950, 16) => {
            let h = v.iter().fold(String::new(), |mut s, b| {
                let _ = write!(s, "{b:02x}");
                s
            });
            format!(
                "{}-{}-{}-{}-{}",
                &h[..8],
                &h[8..12],
                &h[12..16],
                &h[16..20],
                &h[20..]
            )
        }
        _ => return None,
    })
}

fn text(value: &[u8]) -> String {
    let s = String::from_utf8_lossy(value);
    match s.char_indices().nth(MAX_PARAM_CHARS) {
        Some((end, _)) => format!("{}…", &s[..end]),
        None => s.into_owned(),
    }
}

fn hex(value: &[u8]) -> String {
    let mut s = String::from("\\x");
    for b in value.iter().take(MAX_BINARY_PARAM_BYTES) {
        let _ = write!(s, "{b:02x}");
    }
    if value.len() > MAX_BINARY_PARAM_BYTES {
        s.push('…');
    }
    s
}

fn parse_error(body: &[u8]) -> Result<DbError, DecodeError> {
    let mut r = Reader::new(body);
    let mut error = DbError::default();
    while !r.is_empty() {
        let field = r.u8()?;
        if field == 0 {
            break;
        }
        let value = r.cstr()?.to_owned();
        match field {
            b'V' => error.severity = value,
            b'S' if error.severity.is_empty() => error.severity = value,
            b'C' => error.code = value,
            b'M' => error.message = value,
            _ => {}
        }
    }
    Ok(error)
}

fn rows_from_tag(tag: &str) -> Option<u64> {
    let mut words = tag.split_whitespace();
    match words.next()? {
        "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "COPY" | "FETCH" | "MOVE" => {
            words.last()?.parse().ok()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
