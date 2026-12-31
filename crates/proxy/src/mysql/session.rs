use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use super::handshake::CLIENT_DEPRECATE_EOF;
use super::packet::{Framer, MAX_PAYLOAD, Packet, Reader};
use super::value;
use crate::capture::{Capture, CaptureLevel, Dialect, MAX_RESPONSE_ROWS};
use crate::event::{DbError, Event, Protocol, QueryEvent, now_ms, to_ms};
use crate::pg::DecodeError;

const MAX_CLIENT_PAYLOAD: usize = 8 << 20;
const SERVER_HEAD: usize = 1024;
const SERVER_ROWS: usize = 64 << 10;

const STATUS_IN_TRANS: u16 = 0x0001;
const STATUS_MORE_RESULTS: u16 = 0x0008;
const STATUS_CURSOR_EXISTS: u16 = 0x0040;

const COM_QUIT: u8 = 0x01;
const COM_QUERY: u8 = 0x03;
const COM_FIELD_LIST: u8 = 0x04;
const COM_PROCESS_INFO: u8 = 0x0A;
const COM_CHANGE_USER: u8 = 0x11;
const COM_STMT_PREPARE: u8 = 0x16;
const COM_STMT_EXECUTE: u8 = 0x17;
const COM_STMT_SEND_LONG_DATA: u8 = 0x18;
const COM_STMT_CLOSE: u8 = 0x19;
const COM_STMT_FETCH: u8 = 0x1C;
const COM_RESET_CONNECTION: u8 = 0x1F;

/// Statement id that MariaDB clients send to execute the statement they just prepared.
const LAST_PREPARED: u32 = u32::MAX;

#[derive(Debug, Clone)]
pub(crate) struct Column {
    pub name: String,
    pub kind: u8,
    pub unsigned: bool,
}

#[derive(Debug, Clone)]
struct Statement {
    sql: Arc<str>,
    params: u16,
    types: Vec<(u8, bool)>,
    long_data: HashSet<u16>,
    fresh: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Start,
    Columns(u64),
    ColumnsEof,
    Rows,
    Infile,
}

#[derive(Debug)]
struct Exec {
    sql: Arc<str>,
    params: Vec<Option<String>>,
    protocol: Protocol,
    report: bool,
    started_at: SystemTime,
    started: Instant,
    step: Step,
    columns: Vec<Column>,
    result_sets: u32,
    data_rows: u64,
    affected: u64,
    rows: Vec<Vec<Option<String>>>,
    rows_truncated: bool,
    bytes: u64,
    idle_in_txn_ms: Option<u64>,
    error: Option<DbError>,
    params_hash: u64,
    parsed: bool,
    /// An execute body waiting for its statement's prepare reply.
    deferred: Option<(Vec<u8>, bool)>,
}

impl Exec {
    fn new(sql: Arc<str>, params: Vec<Option<String>>, protocol: Protocol) -> Self {
        Self {
            params_hash: hash_params(&params),
            sql,
            params,
            protocol,
            report: true,
            started_at: SystemTime::now(),
            started: Instant::now(),
            step: Step::Start,
            columns: Vec::new(),
            result_sets: 0,
            data_rows: 0,
            affected: 0,
            rows: Vec::new(),
            rows_truncated: false,
            bytes: 0,
            idle_in_txn_ms: None,
            error: None,
            parsed: false,
            deferred: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrepareStep {
    Start,
    Params(u16),
    ParamsEof,
    Columns(u16),
    ColumnsEof,
}

#[derive(Debug)]
struct Prepare {
    sql: Arc<str>,
    step: PrepareStep,
    id: u32,
    params: u16,
    columns_left: u16,
}

/// A command still waiting for its response.
#[derive(Debug)]
enum Pending {
    Exec(Box<Exec>),
    Prepare(Prepare),
    /// Answered with one packet: OK, error, EOF or a plain string.
    Single,
    /// `COM_CHANGE_USER`: authentication runs again until OK or an error.
    Auth,
    /// Rows until an EOF or an error: `COM_STMT_FETCH` and `COM_FIELD_LIST`.
    Rows,
}

/// Read-only decoder for one proxied MySQL connection, after the login packet. Feed it both
/// directions in the order the bytes were seen; it emits a [`QueryEvent`] per finished command.
#[derive(Debug)]
pub struct Session {
    listener: u64,
    connection: u64,
    capture: Arc<Capture>,
    responses: bool,
    deprecate_eof: bool,
    client: Framer,
    server: Framer,
    packets: Vec<Packet>,
    authenticated: bool,
    stopped: bool,
    pending: VecDeque<Pending>,
    statements: HashMap<u32, Statement>,
    last_prepared: Option<u32>,
    txn_started: Option<(SystemTime, Instant)>,
    txn_candidate: Option<(SystemTime, Instant)>,
    idle_since: Option<Instant>,
    idle_ms: Option<u64>,
}

impl Session {
    /// `capabilities` are the ones both sides agreed on in the handshake.
    pub fn new(listener: u64, connection: u64, capture: Arc<Capture>, capabilities: u32) -> Self {
        let responses = capture.level() == CaptureLevel::Responses;
        Self {
            listener,
            connection,
            capture,
            responses,
            deprecate_eof: capabilities & CLIENT_DEPRECATE_EOF != 0,
            client: Framer::new(MAX_CLIENT_PAYLOAD),
            server: Framer::new(if responses { SERVER_ROWS } else { SERVER_HEAD }),
            packets: Vec::new(),
            authenticated: false,
            stopped: false,
            pending: VecDeque::new(),
            statements: HashMap::new(),
            last_prepared: None,
            txn_started: None,
            txn_candidate: None,
            idle_since: None,
            idle_ms: None,
        }
    }

    /// Starts in the command phase, for a caller that relayed the login itself.
    pub fn skip_auth(&mut self) {
        self.authenticated = true;
    }

    /// The oldest statement sent and not yet answered: when it started and how long ago.
    pub fn in_flight(&self) -> Option<(SystemTime, Duration)> {
        self.pending.iter().find_map(|p| match p {
            Pending::Exec(e) if e.report => Some((e.started_at, e.started.elapsed())),
            _ => None,
        })
    }

    /// Bytes from the client, after its login packet.
    pub fn frontend(&mut self, data: &[u8], emit: &mut impl FnMut(Event)) {
        self.feed(data, true, emit);
    }

    /// Bytes from the server, after the greeting.
    pub fn backend(&mut self, data: &[u8], emit: &mut impl FnMut(Event)) {
        self.feed(data, false, emit);
    }

    fn feed(&mut self, data: &[u8], from_client: bool, emit: &mut impl FnMut(Event)) {
        if self.stopped {
            return;
        }
        let mut packets = std::mem::take(&mut self.packets);
        if from_client {
            self.client.push(data, &mut packets);
        } else {
            self.server.push(data, &mut packets);
        }
        let mut result = Ok(());
        for packet in packets.drain(..) {
            if result.is_err() || self.stopped {
                break;
            }
            result = if from_client {
                self.on_client(&packet, emit)
            } else {
                self.on_server(&packet, emit)
            };
        }
        self.packets = packets;
        if let Err(err) = result {
            self.stopped = true;
            self.pending.clear();
            emit(Event::DecoderError {
                listener: self.listener,
                connection: self.connection,
                at_ms: now_ms(),
                message: err.to_string(),
            });
        }
    }

    fn on_client(
        &mut self,
        packet: &Packet,
        emit: &mut impl FnMut(Event),
    ) -> Result<(), DecodeError> {
        // A new command always starts at sequence 0. Anything else continues an exchange, such
        // as authentication or LOCAL INFILE data.
        if !self.authenticated || packet.seq != 0 {
            return Ok(());
        }
        let Some(command) = packet.first() else {
            return Ok(());
        };
        let body = &packet.data[1..];
        if matches!(command, COM_QUERY | COM_STMT_PREPARE | COM_STMT_EXECUTE) {
            if let Some(since) = self.idle_since.take() {
                self.idle_ms = Some(since.elapsed().as_millis() as u64);
            }
            if self.txn_started.is_none() && self.txn_candidate.is_none() {
                self.txn_candidate = Some((SystemTime::now(), Instant::now()));
            }
        }
        let pending = match command {
            COM_QUIT | COM_STMT_CLOSE | COM_STMT_SEND_LONG_DATA => {
                self.no_response(command, body);
                return Ok(());
            }
            COM_QUERY => {
                let sql: Arc<str> = if packet.complete() {
                    String::from_utf8_lossy(body).into()
                } else {
                    "/* query too large to capture */".into()
                };
                Pending::Exec(Box::new(self.exec(sql, Vec::new(), Protocol::Simple)))
            }
            COM_STMT_PREPARE => Pending::Prepare(Prepare {
                sql: if packet.complete() {
                    String::from_utf8_lossy(body).into()
                } else {
                    "/* statement too large to capture */".into()
                },
                step: PrepareStep::Start,
                id: 0,
                params: 0,
                columns_left: 0,
            }),
            COM_STMT_EXECUTE => Pending::Exec(Box::new(self.execute(body, packet.complete())?)),
            COM_PROCESS_INFO => {
                let mut exec = Exec::new("".into(), Vec::new(), Protocol::Simple);
                exec.report = false;
                Pending::Exec(Box::new(exec))
            }
            COM_FIELD_LIST | COM_STMT_FETCH => Pending::Rows,
            COM_CHANGE_USER => {
                self.statements.clear();
                Pending::Auth
            }
            COM_RESET_CONNECTION => {
                self.statements.clear();
                Pending::Single
            }
            // INIT_DB, CREATE_DB, DROP_DB, REFRESH, SHUTDOWN, STATISTICS, PROCESS_KILL, DEBUG,
            // PING, STMT_RESET, SET_OPTION.
            0x02 | 0x05..=0x09 | 0x0C..=0x0E | 0x1A | 0x1B => {
                if command == 0x1A
                    && let Ok(id) = Reader(body).u32()
                    && let Some(s) = self.statements.get_mut(&id)
                {
                    s.long_data.clear();
                }
                Pending::Single
            }
            other => {
                self.stopped = true;
                self.pending.clear();
                emit(Event::Passthrough {
                    listener: self.listener,
                    connection: self.connection,
                    at_ms: now_ms(),
                    message: format!(
                        "Command 0x{other:02x}, such as replication, is forwarded without being decoded."
                    ),
                });
                return Ok(());
            }
        };
        self.pending.push_back(pending);
        Ok(())
    }

    fn no_response(&mut self, command: u8, body: &[u8]) {
        let mut r = Reader(body);
        match command {
            COM_STMT_CLOSE => {
                if let Ok(id) = r.u32() {
                    self.statements.remove(&id);
                }
            }
            COM_STMT_SEND_LONG_DATA => {
                if let (Ok(id), Ok(param)) = (r.u32(), r.u16())
                    && let Some(s) = self.statements.get_mut(&self.resolve(id))
                {
                    s.long_data.insert(param);
                }
            }
            _ => {}
        }
    }

    fn resolve(&self, id: u32) -> u32 {
        match (id, self.last_prepared) {
            (LAST_PREPARED, Some(last)) => last,
            _ => id,
        }
    }

    fn exec(&mut self, sql: Arc<str>, params: Vec<Option<String>>, protocol: Protocol) -> Exec {
        let mut exec = Exec::new(sql, params, protocol);
        exec.idle_in_txn_ms = self.idle_ms.take();
        exec
    }

    fn execute(&mut self, body: &[u8], complete: bool) -> Result<Exec, DecodeError> {
        let raw_id = Reader(body).u32()?;
        // A pipelined execute of a statement whose prepare is still unanswered: decode the
        // parameters once the prepare reply says how many there are.
        if raw_id == LAST_PREPARED
            && let Some(sql) = self.pending.iter().rev().find_map(|p| match p {
                Pending::Prepare(p) => Some(p.sql.clone()),
                _ => None,
            })
        {
            let mut exec = self.exec(sql, Vec::new(), Protocol::Extended);
            exec.parsed = true;
            exec.deferred = Some((body.to_vec(), complete));
            return Ok(exec);
        }
        let id = self.resolve(raw_id);
        let Some(statement) = self.statements.get_mut(&id) else {
            return Ok(self.exec(
                "/* unknown statement */".into(),
                Vec::new(),
                Protocol::Extended,
            ));
        };
        let sql = statement.sql.clone();
        let parsed = std::mem::take(&mut statement.fresh);
        let params = decode_params(statement, body, complete)?;
        let mut exec = self.exec(sql, params, Protocol::Extended);
        exec.parsed = parsed;
        Ok(exec)
    }

    fn on_server(
        &mut self,
        packet: &Packet,
        emit: &mut impl FnMut(Event),
    ) -> Result<(), DecodeError> {
        if !self.authenticated {
            // Auth switch (0xFE) and auth more data (0x01) continue the exchange.
            if packet.first() == Some(0x00) {
                self.authenticated = true;
            }
            return Ok(());
        }
        let Some(front) = self.pending.front_mut() else {
            return Ok(());
        };
        let first = packet.first().unwrap_or(0);
        match front {
            Pending::Single => {
                self.pending.pop_front();
            }
            Pending::Auth => {
                if matches!(first, 0x00 | 0xFF) {
                    self.pending.pop_front();
                }
            }
            Pending::Rows => {
                if first == 0xFF || self.is_eof(packet) {
                    self.pending.pop_front();
                }
            }
            Pending::Prepare(_) => self.on_prepare(packet, emit)?,
            Pending::Exec(_) => self.on_exec(packet, emit)?,
        }
        Ok(())
    }

    fn is_eof(&self, packet: &Packet) -> bool {
        packet.first() == Some(0xFE)
            && if self.deprecate_eof {
                packet.len < MAX_PAYLOAD
            } else {
                packet.len < 9
            }
    }

    fn on_prepare(
        &mut self,
        packet: &Packet,
        emit: &mut impl FnMut(Event),
    ) -> Result<(), DecodeError> {
        let deprecate_eof = self.deprecate_eof;
        let Some(Pending::Prepare(p)) = self.pending.front_mut() else {
            return Ok(());
        };
        match p.step {
            PrepareStep::Start if packet.first() == Some(0xFF) => {
                let mut exec = Exec::new(p.sql.clone(), Vec::new(), Protocol::Extended);
                exec.error = Some(parse_error(&packet.data)?);
                self.pending.pop_front();
                if let Some(event) = self.finish(exec, None) {
                    emit(event);
                }
                return Ok(());
            }
            PrepareStep::Start => {
                let mut r = Reader(&packet.data[1..]);
                p.id = r.u32()?;
                p.columns_left = r.u16()?;
                p.params = r.u16()?;
                p.step = PrepareStep::Params(p.params);
            }
            PrepareStep::Params(left) => {
                p.step = if left > 1 {
                    PrepareStep::Params(left - 1)
                } else if deprecate_eof {
                    PrepareStep::Columns(p.columns_left)
                } else {
                    PrepareStep::ParamsEof
                };
            }
            PrepareStep::ParamsEof => p.step = PrepareStep::Columns(p.columns_left),
            PrepareStep::Columns(left) => {
                p.step = if left > 1 {
                    PrepareStep::Columns(left - 1)
                } else if deprecate_eof {
                    PrepareStep::Columns(0)
                } else {
                    PrepareStep::ColumnsEof
                };
            }
            PrepareStep::ColumnsEof => p.step = PrepareStep::Columns(0),
        }
        // Without parameters or columns there is nothing more to read.
        if p.step == PrepareStep::Params(0) {
            p.step = PrepareStep::Columns(p.columns_left);
        }
        if p.step == PrepareStep::Columns(0) {
            return self.prepared();
        }
        Ok(())
    }

    fn prepared(&mut self) -> Result<(), DecodeError> {
        let Some(Pending::Prepare(p)) = self.pending.pop_front() else {
            return Ok(());
        };
        self.last_prepared = Some(p.id);
        let mut statement = Statement {
            sql: p.sql,
            params: p.params,
            types: Vec::new(),
            long_data: HashSet::new(),
            fresh: true,
        };
        let deferred = self.pending.iter_mut().find_map(|p| match p {
            Pending::Exec(e) if e.deferred.is_some() => Some(e),
            _ => None,
        });
        if let Some(exec) = deferred
            && let Some((body, complete)) = exec.deferred.take()
        {
            statement.fresh = false;
            exec.params = decode_params(&mut statement, &body, complete)?;
            exec.params_hash = hash_params(&exec.params);
        }
        self.statements.insert(p.id, statement);
        Ok(())
    }

    fn on_exec(
        &mut self,
        packet: &Packet,
        emit: &mut impl FnMut(Event),
    ) -> Result<(), DecodeError> {
        let eof = self.is_eof(packet);
        let deprecate_eof = self.deprecate_eof;
        let responses = self.responses;
        let first = packet.first().unwrap_or(0);
        let mut done = None;
        {
            let Some(Pending::Exec(exec)) = self.pending.front_mut() else {
                return Ok(());
            };
            match exec.step {
                Step::Start | Step::Infile if first == 0xFF => {
                    exec.error = Some(parse_error(&packet.data)?);
                    done = Some(None);
                }
                Step::Start | Step::Infile if first == 0x00 => {
                    let (affected, status) = ok_packet(&packet.data)?;
                    exec.affected += affected;
                    if status & STATUS_MORE_RESULTS == 0 {
                        done = Some(Some(status));
                    } else {
                        exec.step = Step::Start;
                    }
                }
                Step::Start if first == 0xFB => exec.step = Step::Infile,
                Step::Infile => {}
                Step::Start => {
                    let count = Reader(&packet.data).lenenc_int()?;
                    exec.result_sets += 1;
                    exec.step = Step::Columns(count);
                    if count == 0 {
                        exec.step = Step::Rows;
                    }
                }
                Step::Columns(left) => {
                    // Rows of a later set have other columns, and masking goes by column name.
                    if responses && exec.result_sets == 1 {
                        exec.columns.push(parse_column(&packet.data)?);
                    }
                    exec.step = if left > 1 {
                        Step::Columns(left - 1)
                    } else if deprecate_eof {
                        Step::Rows
                    } else {
                        Step::ColumnsEof
                    };
                }
                Step::ColumnsEof => {
                    let mut r = Reader(&packet.data[1..]);
                    r.u16()?;
                    let status = r.u16()?;
                    if status & STATUS_CURSOR_EXISTS != 0 {
                        done = Some(Some(status));
                    } else {
                        exec.step = Step::Rows;
                    }
                }
                Step::Rows if first == 0xFF => {
                    exec.error = Some(parse_error(&packet.data)?);
                    done = Some(None);
                }
                Step::Rows if eof => {
                    let mut r = Reader(&packet.data[1..]);
                    let status = if deprecate_eof {
                        r.lenenc_int()?;
                        r.lenenc_int()?;
                        r.u16()?
                    } else {
                        r.u16()?;
                        r.u16()?
                    };
                    if status & STATUS_MORE_RESULTS == 0 {
                        done = Some(Some(status));
                    } else {
                        exec.step = Step::Start;
                    }
                }
                Step::Rows => {
                    exec.data_rows += 1;
                    exec.bytes += packet.len as u64;
                    if responses {
                        exec.add_row(packet);
                    }
                }
            }
        }
        if let Some(status) = done
            && let Some(Pending::Exec(exec)) = self.pending.pop_front()
        {
            if exec.report {
                if let Some(event) = self.finish(*exec, status) {
                    emit(event);
                }
            } else {
                self.update_txn(status);
            }
        }
        Ok(())
    }

    fn update_txn(&mut self, status: Option<u16>) {
        self.idle_ms = None;
        let Some(status) = status else {
            return;
        };
        if status & STATUS_IN_TRANS == 0 {
            self.txn_started = None;
            self.txn_candidate = None;
            self.idle_since = None;
        } else {
            self.txn_started = self.txn_started.or(self.txn_candidate.take());
            self.idle_since = Some(Instant::now());
        }
    }

    /// The query event, or `None` when a masking rule drops the statement.
    fn finish(&mut self, mut exec: Exec, status: Option<u16>) -> Option<Event> {
        if status.is_some_and(|s| s & STATUS_IN_TRANS != 0) {
            self.txn_started = self.txn_started.or(self.txn_candidate.take());
        }
        let txn_started_at_ms = self.txn_started.map(|(at, _)| to_ms(at));
        self.update_txn(status);
        let rows = if exec.error.is_some() {
            None
        } else if exec.result_sets > 0 {
            Some(exec.data_rows)
        } else {
            Some(exec.affected)
        };
        let command = exec.error.is_none().then(|| command_tag(&exec.sql, rows));
        let response = (self.responses && exec.result_sets > 0).then(|| {
            let names = Some(exec.columns.iter().map(|c| c.name.clone()).collect());
            self.capture
                .response(names, std::mem::take(&mut exec.rows), exec.rows_truncated)
        });
        let (sql, params) = self
            .capture
            .query_as(Dialect::MySql, exec.sql, exec.params)?;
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
            command,
            error: exec.error,
            protocol: exec.protocol,
            bytes: exec.bytes,
            txn_started_at_ms,
            idle_in_txn_ms: exec.idle_in_txn_ms,
            params_hash: exec.params_hash,
            parsed: exec.parsed,
        }))
    }
}

impl Exec {
    fn add_row(&mut self, packet: &Packet) {
        // Only the first result set is kept, with its columns.
        if self.result_sets > 1 || self.rows.len() >= MAX_RESPONSE_ROWS {
            self.rows_truncated = true;
            return;
        }
        let row = if !packet.complete() {
            Err(DecodeError::new("row too large to capture"))
        } else if self.protocol == Protocol::Extended {
            value::binary_row(&packet.data, &self.columns)
        } else {
            value::text_row(&packet.data, self.columns.len())
        };
        match row {
            Ok(row) => self.rows.push(row),
            Err(_) => self.rows_truncated = true,
        }
    }
}

/// The parameters of a `COM_STMT_EXECUTE` body. Remembers the types the client sent.
fn decode_params(
    statement: &mut Statement,
    body: &[u8],
    complete: bool,
) -> Result<Vec<Option<String>>, DecodeError> {
    let long_data = std::mem::take(&mut statement.long_data);
    let mut params = Vec::new();
    if statement.params == 0 {
        return Ok(params);
    }
    let n = usize::from(statement.params);
    let mut r = Reader(body);
    r.bytes(4 + 1 + 4)?;
    let nulls = r.bytes(n.div_ceil(8))?;
    if r.u8()? == 1 {
        statement.types = (0..n)
            .map(|_| Ok((r.u8()?, r.u8()? & 0x80 != 0)))
            .collect::<Result<_, DecodeError>>()?;
    }
    for i in 0..n {
        if nulls[i / 8] & (1 << (i % 8)) != 0 {
            params.push(None);
            continue;
        }
        if long_data.contains(&(i as u16)) {
            params.push(Some("/* long data */".into()));
            continue;
        }
        let (kind, unsigned) = statement.types.get(i).copied().unwrap_or((0xFD, false));
        match value::binary(&mut r, kind, unsigned) {
            Ok(v) => params.push(Some(v)),
            Err(_) if !complete => break,
            Err(err) => return Err(err),
        }
    }
    Ok(params)
}

/// Identifies the parameter values before masking, so equal values compare equal.
pub(crate) fn hash_params(params: &[Option<String>]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    params.hash(&mut h);
    h.finish()
}

/// Affected rows and status flags of an OK packet.
fn ok_packet(payload: &[u8]) -> Result<(u64, u16), DecodeError> {
    let mut r = Reader(payload.get(1..).unwrap_or_default());
    let affected = r.lenenc_int()?;
    r.lenenc_int()?;
    Ok((affected, r.u16()?))
}

/// An error packet. The code is the MySQL error number, such as `1213` for a deadlock.
pub(crate) fn parse_error(payload: &[u8]) -> Result<DbError, DecodeError> {
    let mut r = Reader(payload.get(1..).unwrap_or_default());
    let code = r.u16()?;
    if r.0.first() == Some(&b'#') {
        r.bytes(6)?;
    }
    Ok(DbError {
        severity: "ERROR".into(),
        code: code.to_string(),
        message: String::from_utf8_lossy(r.rest()).into_owned(),
    })
}

/// A column definition (protocol 4.1).
pub(crate) fn parse_column(payload: &[u8]) -> Result<Column, DecodeError> {
    let mut r = Reader(payload);
    for _ in 0..4 {
        r.lenenc_bytes()?;
    }
    let name = r.lenenc_str()?;
    r.lenenc_bytes()?;
    r.lenenc_int()?;
    r.bytes(2 + 4)?;
    let kind = r.u8()?;
    let flags = r.u16()?;
    Ok(Column {
        name,
        kind,
        unsigned: flags & 0x20 != 0,
    })
}

/// A Postgres-style command tag, such as `SELECT 3` or `UPDATE 2`, from the statement's first
/// keyword and its row count.
pub(crate) fn command_tag(sql: &str, rows: Option<u64>) -> String {
    let mut rest = sql.trim_start();
    loop {
        if let Some(r) = rest.strip_prefix("/*") {
            rest = r.find("*/").map_or("", |n| &r[n + 2..]).trim_start();
        } else if rest.starts_with("--") || rest.starts_with('#') {
            rest = rest.find('\n').map_or("", |n| &rest[n + 1..]).trim_start();
        } else if let Some(r) = rest.strip_prefix('(') {
            rest = r.trim_start();
        } else {
            break;
        }
    }
    let word: String = rest
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_uppercase();
    match (word.as_str(), rows) {
        (
            "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "MERGE" | "WITH" | "CALL",
            Some(n),
        ) => {
            format!("{word} {n}")
        }
        _ => word,
    }
}

#[cfg(test)]
mod tests;
