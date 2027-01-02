//! The token stream of server responses. Rows carry no length, so every value has to be walked
//! to find where the next token starts. Values and rows span packets, and one value can be
//! larger than memory allows, so the parser stops and resumes anywhere.

use std::sync::Arc;

use super::packet::{Packets, RESPONSE, Reader, Res, Stop, bad};
use super::types::{Large, Place, Type, Value};
use crate::event::DbError;
use crate::pg::DecodeError;

/// How much of one large value is kept from a client's traffic, and from QueryTap's own queries.
const MAX_VALUE: usize = 64 << 10;
const MAX_OWN_VALUE: usize = 64 << 20;

const REDIRECT: u8 = 20;
const NO_METADATA: u16 = 0xFFFF;
const COLUMN_ENCRYPTED: u16 = 0x0800;

const FEATURE_COLUMN_ENCRYPTION: u8 = 0x04;
const FEATURE_CLASSIFICATION: u8 = 0x09;

#[derive(Debug, Clone)]
struct Column {
    name: String,
    kind: Type,
}

/// Login options that change the layout of later tokens.
#[derive(Debug, Clone, Copy, Default)]
pub struct Features {
    column_encryption: bool,
    classification: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Done {
    /// The end of a procedure call, not of a statement.
    pub call: bool,
    /// Rows changed or returned, when the server counted them.
    pub rows: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Token {
    /// A new result set. Has the column names when the rows that follow are kept.
    Columns(Vec<String>),
    Row {
        bytes: u64,
        /// `None` when the caller wants no more rows, or the row is too large.
        cells: Option<Vec<Option<String>>>,
    },
    /// An output parameter.
    Output(Option<String>),
    Done(Done),
    Error(DbError),
    /// The session's state changed. Carries the type of change, and the id of a new transaction
    /// or 0.
    Change(u8, u64),
    /// The login must go to another server: host and port.
    Redirect(String, u16),
    /// The login succeeded with this protocol version.
    LoggedIn(u32),
    /// The end of the response, from this server process.
    End(u16),
}

#[derive(Debug)]
struct Row {
    /// An output parameter, read like a row of one column.
    output: bool,
    columns: Arc<[Column]>,
    at: usize,
    nulls: Vec<u8>,
    keep: bool,
    max_value: usize,
    cells: Vec<Option<String>>,
    large: Option<Large>,
    value: Vec<u8>,
    bytes: u64,
    too_large: bool,
}

#[derive(Debug)]
pub struct Tokens {
    pub features: Features,
    /// How many rows to keep the values of, from the first result set of each call.
    limit: usize,
    max_value: usize,
    every_set: bool,
    room: usize,
    in_call: bool,
    packets: Packets,
    buffer: Vec<u8>,
    columns: Arc<[Column]>,
    row: Option<Row>,
}

impl Tokens {
    pub fn new(features: Features, limit: usize) -> Self {
        Self {
            features,
            limit,
            max_value: MAX_VALUE,
            every_set: false,
            room: 0,
            in_call: false,
            packets: Packets::default(),
            buffer: Vec::new(),
            columns: Arc::new([]),
            row: None,
        }
    }

    /// Keeps every row of every result set.
    pub fn keep_all() -> Self {
        Self {
            max_value: MAX_OWN_VALUE,
            every_set: true,
            ..Self::new(Features::default(), usize::MAX)
        }
    }

    pub fn push(&mut self, mut data: &[u8], out: &mut Vec<Token>) -> Result<(), DecodeError> {
        while let Some(piece) = self.packets.next(&mut data)? {
            if piece.header.kind != RESPONSE {
                return Err(DecodeError::new("unexpected packet from the server"));
            }
            self.buffer.extend_from_slice(piece.data);
            self.parse(out)?;
            if piece.end && piece.header.last() {
                if !self.buffer.is_empty() || self.row.is_some() {
                    return Err(DecodeError::new("the response ends inside a token"));
                }
                self.in_call = false;
                out.push(Token::End(piece.header.spid));
            }
        }
        Ok(())
    }

    fn parse(&mut self, out: &mut Vec<Token>) -> Result<(), DecodeError> {
        let buffer = std::mem::take(&mut self.buffer);
        let mut r = Reader(&buffer);
        let result = loop {
            if r.0.is_empty() && self.row.is_none() {
                break Ok(());
            }
            let before = r.clone();
            match self.step(&mut r, out) {
                Ok(()) => {}
                Err(Stop::Short) => {
                    // A row keeps its own progress; any other token starts over.
                    if self.row.is_none() {
                        r = before;
                    }
                    break Ok(());
                }
                Err(Stop::Bad(e)) => break Err(e),
            }
        };
        let left = r.0.len();
        self.buffer = buffer;
        self.buffer.drain(..self.buffer.len() - left);
        result
    }

    fn step(&mut self, r: &mut Reader, out: &mut Vec<Token>) -> Res<()> {
        if let Some(mut row) = self.row.take() {
            let before = r.0.len();
            let result = row.read(r);
            row.bytes += (before - r.0.len()) as u64;
            if let Err(e) = result {
                self.row = Some(row);
                return Err(e);
            }
            out.push(if row.output {
                Token::Output(row.cells.pop().flatten())
            } else {
                Token::Row {
                    bytes: row.bytes,
                    cells: (row.keep && !row.too_large).then_some(row.cells),
                }
            });
            return Ok(());
        }
        match r.u8()? {
            0x81 => {
                let count = r.u16()?;
                if count != NO_METADATA {
                    self.columns = self.metadata(r, count)?;
                }
                let first = !std::mem::replace(&mut self.in_call, true);
                self.room = if first || self.every_set {
                    self.limit
                } else {
                    0
                };
                out.push(Token::Columns(if self.room > 0 {
                    self.columns.iter().map(|c| c.name.clone()).collect()
                } else {
                    Vec::new()
                }));
            }
            0xD1 => self.begin_row(Vec::new()),
            0xD2 => {
                let nulls = r.bytes(self.columns.len().div_ceil(8))?.to_vec();
                self.begin_row(nulls);
            }
            kind @ (0xFD..=0xFF) => {
                let status = r.u16()?;
                r.u16()?;
                let rows = r.u64()?;
                self.in_call &= kind != 0xFE;
                out.push(Token::Done(Done {
                    call: kind == 0xFE,
                    rows: (status & 0x10 != 0).then_some(rows),
                }));
            }
            0xAA => {
                let n = r.u16()?;
                let mut r = Reader(r.bytes(n.into())?);
                out.push(Token::Error(error(&mut r)?));
            }
            0xE3 => {
                let n = r.u16()?;
                let body = r.bytes(n.into())?;
                out.extend(match body {
                    [REDIRECT, new @ ..] => redirect(new).map(|(h, p)| Token::Redirect(h, p)),
                    [kind, 8, id @ ..] => {
                        let id = id.first_chunk().map_or(0, |b| u64::from_le_bytes(*b));
                        Some(Token::Change(*kind, id))
                    }
                    _ => body.first().map(|&kind| Token::Change(kind, 0)),
                });
            }
            0xAD => {
                let n = r.u16()?;
                let b = r.bytes(n.into())?;
                let Some(&[a, b, c, d]) = b.get(1..5) else {
                    return bad("invalid login answer");
                };
                out.push(Token::LoggedIn(u32::from_be_bytes([a, b, c, d])));
            }
            0xAC => {
                r.u16()?;
                r.short_text()?;
                r.u8()?;
                let column = self.column(r, false)?;
                self.row = Some(Row::new(
                    Arc::new([column]),
                    true,
                    Vec::new(),
                    Some(self.max_value),
                ));
            }
            0x79 => {
                r.u32()?;
            }
            0xAE => {
                let mut features = self.features;
                loop {
                    let id = r.u8()?;
                    if id == 0xFF {
                        break;
                    }
                    let n = r.u32()?;
                    let data = r.bytes(n as usize)?;
                    match id {
                        FEATURE_COLUMN_ENCRYPTION => {
                            features.column_encryption = data.first().is_some_and(|&v| v > 0);
                        }
                        FEATURE_CLASSIFICATION if data.get(1) == Some(&1) => {
                            features.classification = data[0];
                        }
                        _ => {}
                    }
                }
                self.features = features;
            }
            0xA3 => self.classification(r)?,
            // INFO, ORDER, TABNAME, COLINFO and SSPI.
            0xAB | 0xA9 | 0xA4 | 0xA5 | 0xED => {
                let n = r.u16()?;
                r.bytes(n.into())?;
            }
            // SESSIONSTATE and FEDAUTHINFO.
            0xE4 | 0xEE => {
                let n = r.u32()?;
                r.bytes(n as usize)?;
            }
            other => return bad(format!("unknown token 0x{other:02x}")),
        }
        Ok(())
    }

    fn begin_row(&mut self, nulls: Vec<u8>) {
        let keep = self.room > 0;
        self.room -= usize::from(keep);
        self.row = Some(Row::new(
            self.columns.clone(),
            false,
            nulls,
            keep.then_some(self.max_value),
        ));
    }

    fn metadata(&self, r: &mut Reader, count: u16) -> Res<Arc<[Column]>> {
        if self.features.column_encryption {
            for _ in 0..r.u16()? {
                r.bytes(4 + 4 + 4 + 8)?;
                for _ in 0..r.u8()? {
                    let n = r.u16()?;
                    r.bytes(n.into())?;
                    r.short_text()?;
                    r.long_text()?;
                    r.short_text()?;
                }
            }
        }
        (0..count)
            .map(|_| {
                let mut column = self.column(r, true)?;
                column.name = r.short_text()?;
                Ok(column)
            })
            .collect()
    }

    /// A column description, up to its name.
    fn column(&self, r: &mut Reader, in_set: bool) -> Res<Column> {
        r.u32()?;
        let flags = r.u16()?;
        let kind = Type::parse(r, Place::Response)?;
        if in_set && kind.names_table() {
            for _ in 0..r.u8()? {
                r.long_text()?;
            }
        }
        if self.features.column_encryption && flags & COLUMN_ENCRYPTED != 0 {
            if in_set {
                r.u16()?;
            }
            r.u32()?;
            Type::parse(r, Place::Response)?;
            if r.u8()? == 0 {
                r.short_text()?;
            }
            r.bytes(2)?;
        }
        Ok(Column {
            name: String::new(),
            kind,
        })
    }

    fn classification(&self, r: &mut Reader) -> Res<()> {
        let ranked = self.features.classification > 1;
        // Labels, then information types.
        for _ in 0..2 {
            for _ in 0..r.u16()? {
                r.short_text()?;
                r.short_text()?;
            }
        }
        if ranked {
            r.u32()?;
        }
        for _ in 0..r.u16()? {
            for _ in 0..r.u16()? {
                r.bytes(if ranked { 8 } else { 4 })?;
            }
        }
        Ok(())
    }
}

impl Row {
    /// `max_value` is `None` when nobody wants the values.
    fn new(columns: Arc<[Column]>, output: bool, nulls: Vec<u8>, max_value: Option<usize>) -> Self {
        let keep = max_value.is_some();
        Self {
            max_value: max_value.unwrap_or_default(),
            output,
            cells: Vec::with_capacity(if keep { columns.len() } else { 0 }),
            columns,
            at: 0,
            nulls,
            keep,
            large: None,
            value: Vec::new(),
            bytes: 0,
            too_large: false,
        }
    }

    /// Reads as far as the bytes go. On [`Stop::Short`], call again with more.
    fn read(&mut self, r: &mut Reader) -> Res<()> {
        while let Some(column) = self.columns.get(self.at) {
            let kind = column.kind;
            if self.large.is_some() {
                self.read_large(r)?;
                self.large = None;
                let value = std::mem::take(&mut self.value);
                if self.keep {
                    self.cells.push(Some(kind.text(&value)));
                }
                self.at += 1;
                continue;
            }
            if self
                .nulls
                .get(self.at / 8)
                .is_some_and(|b| b & (1 << (self.at % 8)) != 0)
            {
                if self.keep {
                    self.cells.push(None);
                }
                self.at += 1;
                continue;
            }
            let before = r.clone();
            match kind.start(r) {
                Ok(Value::Whole(value)) => {
                    if self.keep {
                        self.cells.push(value.map(|b| kind.text(b)));
                    }
                    self.at += 1;
                }
                Ok(Value::Large(large)) => self.large = Some(large),
                Err(e) => {
                    *r = before;
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn read_large(&mut self, r: &mut Reader) -> Res<()> {
        loop {
            let left = match &mut self.large {
                None => return Ok(()),
                Some(Large::Bytes(left)) => left,
                Some(Large::Chunks(left)) => {
                    if *left == 0 {
                        *left = r.u32()? as usize;
                        if *left == 0 {
                            return Ok(());
                        }
                    }
                    left
                }
            };
            let n = (*left).min(r.0.len());
            *left -= n;
            let left = *left;
            let data = r.bytes(n)?;
            if self.keep {
                let room = self.max_value.saturating_sub(self.value.len()).min(n);
                self.value.extend_from_slice(&data[..room]);
                self.too_large |= room < n;
            }
            if left > 0 {
                return Err(Stop::Short);
            }
            if matches!(self.large, Some(Large::Bytes(_))) {
                return Ok(());
            }
        }
    }
}

/// An error message. The code is the SQL Server error number, such as `1205` for a deadlock.
fn redirect(value: &[u8]) -> Option<(String, u16)> {
    let mut r = Reader(value);
    let _length = r.u16().ok()?;
    // 0 is TCP, the only protocol there is.
    let (0, port) = (r.u8().ok()?, r.u16().ok()?) else {
        return None;
    };
    Some((r.long_text().ok()?, port))
}

fn error(r: &mut Reader) -> Res<DbError> {
    let code = r.u32()? as i32;
    let class = r.bytes(2)?[1];
    // The server closes the connection after an error of class 20 or up.
    let severity = if class >= 20 { "FATAL" } else { "ERROR" };
    Ok(DbError {
        severity: severity.into(),
        code: code.to_string(),
        message: r.long_text()?,
    })
}
