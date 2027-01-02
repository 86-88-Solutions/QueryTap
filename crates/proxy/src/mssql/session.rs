use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use super::packet::{
    ATTENTION, BULK_LOAD, Message, Mux, RPC, Reader, Requests, SQL_BATCH, Smp, Stop, TRANSACTION,
    utf16,
};
use super::rpc::{self, Call};
use super::tokens::{Token, Tokens};
use crate::capture::{Capture, CaptureLevel, Dialect, MAX_RESPONSE_ROWS};
use crate::event::{DbError, Event, Protocol, QueryEvent, now_ms, to_ms};
use crate::mysql::{command_tag, hash_params};
use crate::pg::DecodeError;

const MAX_REQUEST: usize = 8 << 20;
/// Protocol 7.2, from SQL Server 2005. Older ones lay out tokens differently.
const OLDEST_VERSION: u32 = 0x7200_0000;

/// A statement the client prepared.
#[derive(Debug, Clone)]
struct Prepared {
    sql: Arc<str>,
    names: Vec<String>,
    fresh: bool,
}

/// A statement or procedure call still waiting for its response.
#[derive(Debug)]
struct Exec {
    sql: Arc<str>,
    params: Vec<Option<String>>,
    names: Vec<String>,
    protocol: Protocol,
    report: bool,
    /// What the first output parameter becomes a handle for.
    prepares: Option<Prepared>,
    started_at: SystemTime,
    started: Instant,
    columns: Vec<String>,
    result_sets: u32,
    /// The statement now running returns rows, so its row count is not a change count.
    returns_rows: bool,
    data_rows: u64,
    affected: u64,
    rows: Vec<Vec<Option<String>>>,
    rows_truncated: bool,
    bytes: u64,
    txn_started: Option<SystemTime>,
    idle_in_txn_ms: Option<u64>,
    error: Option<DbError>,
    cancelled: bool,
    parsed: bool,
}

impl Exec {
    fn new(sql: impl Into<Arc<str>>, protocol: Protocol) -> Self {
        Self {
            sql: sql.into(),
            params: Vec::new(),
            names: Vec::new(),
            protocol,
            report: true,
            prepares: None,
            started_at: SystemTime::now(),
            started: Instant::now(),
            columns: Vec::new(),
            result_sets: 0,
            returns_rows: false,
            data_rows: 0,
            affected: 0,
            rows: Vec::new(),
            rows_truncated: false,
            bytes: 0,
            txn_started: None,
            idle_in_txn_ms: None,
            error: None,
            cancelled: false,
            parsed: false,
        }
    }

    /// A request that is not a statement. Only reported when it fails.
    fn silent(sql: impl Into<Arc<str>>) -> Self {
        Self {
            report: false,
            ..Self::new(sql, Protocol::Extended)
        }
    }
}

/// One request and response stream. A connection has one, or one per MARS session.
#[derive(Debug)]
struct Stream {
    requests: Requests,
    tokens: Tokens,
    /// The calls of the request being answered. The server takes one request at a time.
    pending: VecDeque<Exec>,
}

impl Stream {
    fn new(tokens: Tokens) -> Self {
        Self {
            requests: Requests::new(MAX_REQUEST),
            tokens,
            pending: VecDeque::new(),
        }
    }
}

/// Read-only decoder for one proxied SQL Server connection, after the client's login message.
/// Feed it both directions in the order the bytes were seen; it emits a [`QueryEvent`] per
/// finished statement.
#[derive(Debug)]
pub struct Session {
    listener: u64,
    connection: u64,
    capture: Arc<Capture>,
    responses: bool,
    logged_in: bool,
    /// The login's response ended, so queries follow.
    opened: bool,
    stopped: bool,
    /// Both sides agreed on MARS, which starts after the login.
    mars: bool,
    /// The two directions of a MARS connection, once it started.
    mux: Option<(Mux, Mux)>,
    streams: HashMap<u16, Stream>,
    prepared: HashMap<String, Prepared>,
    txn_started: Option<SystemTime>,
    idle_since: Option<Instant>,
}

impl Session {
    pub fn new(listener: u64, connection: u64, capture: Arc<Capture>, mars: bool) -> Self {
        let responses = capture.level() == CaptureLevel::Responses;
        let limit = row_limit(responses);
        Self {
            listener,
            connection,
            responses,
            capture,
            logged_in: false,
            opened: false,
            stopped: false,
            mars,
            mux: None,
            streams: HashMap::from([(0, Stream::new(Tokens::new(Default::default(), limit)))]),
            prepared: HashMap::new(),
            txn_started: None,
            idle_since: None,
        }
    }

    /// The oldest statement sent and not yet answered: when it started and how long ago.
    pub fn in_flight(&self) -> Option<(SystemTime, Duration)> {
        self.streams
            .values()
            .filter_map(|s| s.pending.front())
            .filter(|e| e.report)
            .map(|e| (e.started_at, e.started.elapsed()))
            .max_by_key(|&(_, elapsed)| elapsed)
    }

    /// Bytes from the client, after its login message.
    pub fn frontend(&mut self, data: &[u8], emit: &mut impl FnMut(Event)) {
        self.feed(data, true, emit);
    }

    /// Bytes from the server, after the prelogin answer.
    pub fn backend(&mut self, data: &[u8], emit: &mut impl FnMut(Event)) {
        self.feed(data, false, emit);
    }

    fn feed(&mut self, data: &[u8], from_client: bool, emit: &mut impl FnMut(Event)) {
        if self.stopped {
            return;
        }
        if let Err(err) = self.split(data, from_client, emit) {
            self.stop();
            emit(Event::DecoderError {
                listener: self.listener,
                connection: self.connection,
                at_ms: now_ms(),
                message: err.to_string(),
            });
        }
    }

    fn stop(&mut self) {
        self.stopped = true;
        self.streams.clear();
        self.prepared.clear();
    }

    fn pass_through(&mut self, message: &str, emit: &mut impl FnMut(Event)) {
        emit(Event::Passthrough {
            listener: self.listener,
            connection: self.connection,
            at_ms: now_ms(),
            message: message.into(),
        });
    }

    /// Hands the bytes of each MARS session to its stream.
    fn split(
        &mut self,
        mut data: &[u8],
        from_client: bool,
        emit: &mut impl FnMut(Event),
    ) -> Result<(), DecodeError> {
        if self.mux.is_none() {
            return self.stream(0, data, from_client, emit);
        }
        while let Some((client, server)) = &mut self.mux {
            let mux = if from_client { client } else { server };
            let Some((kind, id, piece)) = mux.next(&mut data)? else {
                break;
            };
            match kind {
                Smp::Data => self.stream(id, piece, from_client, emit)?,
                Smp::Open if from_client => {
                    let features = self.streams.values().next().map(|s| s.tokens.features);
                    let tokens =
                        Tokens::new(features.unwrap_or_default(), row_limit(self.responses));
                    self.streams.insert(id, Stream::new(tokens));
                }
                // The first session stays, to remember the login's features.
                Smp::Close if from_client && id != 0 => {
                    self.streams.remove(&id);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn stream(
        &mut self,
        id: u16,
        data: &[u8],
        from_client: bool,
        emit: &mut impl FnMut(Event),
    ) -> Result<(), DecodeError> {
        // Taken out so the handlers can change the connection's shared state.
        let Some(mut stream) = self.streams.remove(&id) else {
            return Ok(());
        };
        let result = if from_client {
            self.on_client(&mut stream, data, emit)
        } else {
            self.on_server(&mut stream, data, emit)
        };
        if !self.stopped {
            self.streams.insert(id, stream);
        }
        result
    }

    fn on_client(
        &mut self,
        stream: &mut Stream,
        data: &[u8],
        emit: &mut impl FnMut(Event),
    ) -> Result<(), DecodeError> {
        let mut messages = Vec::new();
        let result = stream.requests.push(data, &mut messages);
        for message in messages {
            if message.kind == ATTENTION
                && let Some(exec) = stream.pending.front_mut()
            {
                exec.cancelled = true;
            }
            if !self.logged_in || message.kind == ATTENTION {
                continue;
            }
            if message.reset {
                self.prepared.clear();
                if !message.keep_transaction {
                    self.txn_started = None;
                    self.idle_since = None;
                }
            }
            let mut execs = match message.kind {
                SQL_BATCH => vec![batch(&message)],
                RPC => self.calls(&message)?,
                TRANSACTION => vec![transaction(&message.data)],
                BULK_LOAD => {
                    self.pass_through("Bulk load data is forwarded without being decoded.", emit);
                    Vec::new()
                }
                other => {
                    return Err(DecodeError::new(format!(
                        "unknown request type 0x{other:02x}"
                    )));
                }
            };
            let idle = self.idle_since.take();
            if let Some(first) = execs.first_mut() {
                first.idle_in_txn_ms = idle.map(|i| i.elapsed().as_millis() as u64);
            }
            // A request the server never answered would otherwise shift every later answer.
            stream.pending = execs.into();
            if let Some(first) = stream.pending.front_mut() {
                first.txn_started = self.txn_started;
            }
        }
        result
    }

    /// The statements behind an RPC request.
    fn calls(&mut self, message: &Message) -> Result<Vec<Exec>, DecodeError> {
        let calls = match after_headers(&message.data).and_then(|r| rpc::calls(r, message.complete))
        {
            Ok(calls) => calls,
            Err(Stop::Bad(e)) => return Err(e),
            Err(Stop::Short) => return Err(DecodeError::new("a procedure call ends early")),
        };
        Ok(calls.into_iter().map(|c| self.call(c)).collect())
    }

    fn call(&mut self, mut call: Call) -> Exec {
        let name = call.name.to_ascii_lowercase();
        let name = name.strip_prefix("sys.").unwrap_or(&name);
        let text = |call: &Call, at: usize| -> String {
            call.params
                .get(at)
                .and_then(|p| p.value.clone())
                .unwrap_or_default()
        };
        // Where the statement, the parameter declaration and the first value sit.
        let (sql, declaration, values) = match name {
            "sp_executesql" => (0, 1, 2),
            "sp_prepexec" => (2, 1, 3),
            "sp_cursorprepexec" => (3, 2, 7),
            "sp_cursoropen" => (1, 5, 6),
            "sp_prepexecrpc" => (1, usize::MAX, 2),
            "sp_prepare" | "sp_cursorprepare" => {
                let sql = text(&call, 2);
                let mut exec = Exec::silent(sql.as_str());
                exec.prepares = Some(Prepared {
                    sql: sql.into(),
                    names: rpc::declared(&text(&call, 1)),
                    fresh: true,
                });
                return exec;
            }
            "sp_execute" | "sp_cursorexecute" => {
                let values = if name == "sp_execute" { 1 } else { 5 };
                let handle = text(&call, 0);
                let mut exec = Exec::new("/* unknown statement */", Protocol::Extended);
                let mut declared = Vec::new();
                if let Some(prepared) = self.prepared.get_mut(&handle) {
                    exec.sql = prepared.sql.clone();
                    exec.parsed = std::mem::take(&mut prepared.fresh);
                    declared.clone_from(&prepared.names);
                }
                bind(&mut exec, call, values, &declared);
                return exec;
            }
            "sp_unprepare" | "sp_cursorunprepare" => {
                self.prepared.remove(&text(&call, 0));
                return Exec::silent(format!("EXEC {name}"));
            }
            // Drivers ask this before each statement when column encryption is on. Its parameters
            // are SQL text, which value masking does not read.
            "sp_describe_parameter_encryption"
            | "sp_cursor"
            | "sp_cursorfetch"
            | "sp_cursoroption"
            | "sp_cursorclose" => {
                return Exec::silent(format!("EXEC {name}"));
            }
            _ => {
                for (i, p) in call.params.iter_mut().enumerate() {
                    if p.name.is_empty() {
                        p.name = format!("@p{}", i + 1);
                    }
                }
                let args: Vec<_> = call
                    .params
                    .iter()
                    .map(|p| {
                        let output = if p.output { " OUTPUT" } else { "" };
                        format!("{0} = {0}{output}", p.name)
                    })
                    .collect();
                let sql = format!("EXEC {} {}", call.name, args.join(", "));
                let mut exec = Exec::new(sql.trim_end(), Protocol::Extended);
                bind(&mut exec, call, 0, &[]);
                return exec;
            }
        };
        let mut exec = Exec::new(text(&call, sql), Protocol::Extended);
        let names = rpc::declared(&text(&call, declaration));
        if matches!(name, "sp_prepexec" | "sp_cursorprepexec") {
            // A handle passed in is replaced by the new one.
            self.prepared.remove(&text(&call, 0));
            exec.parsed = true;
            exec.prepares = Some(Prepared {
                sql: exec.sql.clone(),
                names: names.clone(),
                fresh: false,
            });
        }
        bind(&mut exec, call, values, &names);
        exec
    }

    fn on_server(
        &mut self,
        stream: &mut Stream,
        data: &[u8],
        emit: &mut impl FnMut(Event),
    ) -> Result<(), DecodeError> {
        let mut tokens = Vec::new();
        let result = stream.tokens.push(data, &mut tokens);
        for token in tokens {
            self.on_token(stream, token, emit);
            if self.stopped {
                return Ok(());
            }
        }
        result
    }

    fn on_token(&mut self, stream: &mut Stream, token: Token, emit: &mut impl FnMut(Event)) {
        let mut exec = stream.pending.front_mut();
        match token {
            Token::LoggedIn(version) => {
                self.logged_in = true;
                if version < OLDEST_VERSION {
                    self.pass_through(
                        "The client uses a protocol from before SQL Server 2005, which is forwarded without being decoded.",
                        emit,
                    );
                    self.stop();
                }
            }
            Token::Change(kind, _) => match kind {
                // A transaction began, or the session joined one.
                8 | 11 => {
                    let started = exec.as_ref().map_or_else(SystemTime::now, |e| e.started_at);
                    self.txn_started = Some(started);
                    if let Some(exec) = exec {
                        exec.txn_started = Some(started);
                    }
                }
                // It committed, rolled back or ended another way, or the session left it.
                9 | 10 | 12 | 17 => self.txn_started = None,
                _ => {}
            },
            Token::Redirect(..) => {}
            Token::Columns(names) => {
                if let Some(exec) = exec {
                    exec.result_sets += 1;
                    exec.returns_rows = true;
                    // Rows of a later set have other columns, and masking goes by column name.
                    if exec.result_sets == 1 {
                        exec.columns = names;
                    }
                }
            }
            Token::Row { bytes, cells } => {
                if let Some(exec) = exec {
                    exec.data_rows += 1;
                    exec.bytes += bytes;
                    match cells {
                        Some(cells) if exec.result_sets == 1 => exec.rows.push(cells),
                        _ => exec.rows_truncated = true,
                    }
                }
            }
            Token::Output(value) => {
                if let Some(exec) = exec
                    && let Some(prepared) = exec.prepares.take()
                    && let Some(handle) = value
                {
                    self.prepared.insert(handle, prepared);
                }
            }
            Token::Error(error) => {
                if let Some(exec) = exec {
                    exec.error.get_or_insert(error);
                }
            }
            Token::Done(done) => {
                if let Some(exec) = &mut exec
                    && !std::mem::take(&mut exec.returns_rows)
                {
                    exec.affected += done.rows.unwrap_or(0);
                }
                // The last call of a batch ends with the response.
                if done.call && stream.pending.len() > 1 {
                    self.finish(stream, emit);
                }
            }
            Token::End(spid) => {
                if self.logged_in && !self.opened {
                    self.login_done(spid, emit);
                }
                // A failed call can end a batch before its later calls ran.
                if !stream.pending.is_empty() {
                    self.finish(stream, emit);
                    stream.pending.clear();
                    self.idle_since = self.txn_started.map(|_| Instant::now());
                }
            }
        }
    }

    fn login_done(&mut self, spid: u16, emit: &mut impl FnMut(Event)) {
        self.opened = true;
        if self.mars {
            self.mux = Some(Default::default());
        }
        emit(Event::BackendKey {
            listener: self.listener,
            connection: self.connection,
            pid: spid.into(),
        });
    }

    /// Reports the oldest pending statement, unless a masking rule drops it.
    fn finish(&mut self, stream: &mut Stream, emit: &mut impl FnMut(Event)) {
        let Some(mut exec) = stream.pending.pop_front() else {
            return;
        };
        if let Some(next) = stream.pending.front_mut() {
            next.started = Instant::now();
            next.started_at = SystemTime::now();
            next.txn_started = self.txn_started;
        }
        if exec.cancelled {
            exec.error.get_or_insert_with(|| DbError {
                severity: "ERROR".into(),
                code: "cancelled".into(),
                message: "The client cancelled this statement.".into(),
            });
        }
        if !exec.report && exec.error.is_none() {
            return;
        }
        let rows = if exec.error.is_some() {
            None
        } else if exec.result_sets > 0 {
            Some(exec.data_rows)
        } else {
            Some(exec.affected)
        };
        let command = exec.error.is_none().then(|| command_tag(&exec.sql, rows));
        let response = (self.responses && exec.result_sets > 0).then(|| {
            self.capture.response(
                Some(std::mem::take(&mut exec.columns)),
                std::mem::take(&mut exec.rows),
                exec.rows_truncated,
            )
        });
        let params_hash = hash_params(&exec.params);
        let Some((sql, params)) =
            self.capture
                .query_named(Dialect::SqlServer, exec.sql, exec.params, &exec.names)
        else {
            return;
        };
        emit(Event::Query(QueryEvent {
            listener: self.listener,
            connection: self.connection,
            started_at_ms: to_ms(exec.started_at),
            duration_us: exec.started.elapsed().as_micros() as u64,
            sql,
            param_names: if params.is_empty() {
                Vec::new()
            } else {
                exec.names
            },
            params,
            rows,
            response,
            command,
            error: exec.error,
            protocol: exec.protocol,
            bytes: exec.bytes,
            txn_started_at_ms: exec.txn_started.map(to_ms),
            idle_in_txn_ms: exec.idle_in_txn_ms,
            params_hash,
            parsed: exec.parsed,
        }));
    }
}

fn row_limit(responses: bool) -> usize {
    if responses { MAX_RESPONSE_ROWS } else { 0 }
}

/// Fills in the values from `first` on, named by the client or else by position.
fn bind(exec: &mut Exec, call: Call, first: usize, declared: &[String]) {
    for (i, p) in call.params.into_iter().skip(first).enumerate() {
        let mut name = match declared.get(i) {
            Some(name) if p.name.is_empty() => name.clone(),
            _ => p.name,
        };
        if let Some(kind) = p.text_type.filter(|_| !name.is_empty()) {
            name.push(' ');
            name.push_str(kind);
        }
        exec.names.push(name);
        exec.params.push(p.value);
    }
}

/// The request after its headers, which carry the transaction and query notifications.
fn after_headers(data: &[u8]) -> Result<&[u8], Stop> {
    let n = Reader(data).u32()? as usize;
    data.get(n.max(4)..).ok_or(Stop::Short)
}

fn batch(message: &Message) -> Exec {
    let sql = match after_headers(&message.data) {
        Ok(text) if message.complete => utf16(text),
        _ => "/* query too large to capture */".into(),
    };
    Exec::new(sql, Protocol::Simple)
}

/// A transaction request, which drivers send in place of SQL.
fn transaction(data: &[u8]) -> Exec {
    let mut r = Reader(after_headers(data).unwrap_or_default());
    let kind = r.u16();
    // The end of a transaction has a name and a flag that starts the next one right away.
    let mut begins = || {
        let name = r.u8()?;
        r.bytes(name.into())?;
        r.u8().map(|flags| flags & 1 != 0)
    };
    let sql = match kind {
        Ok(5) => "BEGIN TRANSACTION",
        Ok(7) if begins().unwrap_or(false) => "COMMIT TRANSACTION; BEGIN TRANSACTION",
        Ok(8) if begins().unwrap_or(false) => "ROLLBACK TRANSACTION; BEGIN TRANSACTION",
        Ok(7) => "COMMIT TRANSACTION",
        Ok(8) => "ROLLBACK TRANSACTION",
        Ok(9) => "SAVE TRANSACTION",
        _ => return Exec::silent("/* distributed transaction */"),
    };
    Exec::new(sql, Protocol::Simple)
}

#[cfg(test)]
mod tests;
