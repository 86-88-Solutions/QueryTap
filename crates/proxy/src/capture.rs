//! What a listener keeps of each query, and the masking that runs before anything is reported.

use std::collections::HashSet;
use std::sync::Arc;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::event::Response;

pub const MASK: &str = "***";
pub const MAX_RESPONSE_ROWS: usize = 100;

/// How much of each query a listener reports. Each level includes the one before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureLevel {
    Statements,
    #[default]
    Parameters,
    Responses,
}

impl CaptureLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Statements => "statements",
            Self::Parameters => "parameters",
            Self::Responses => "responses",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Self::Statements, Self::Parameters, Self::Responses]
            .into_iter()
            .find(|level| level.as_str() == name)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskMode {
    Off,
    /// Mask values that belong to a listed column or match a pattern.
    #[default]
    Rules,
    /// Mask every literal, parameter and response value.
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MaskConfig {
    pub mode: MaskMode,
    /// Column names. A column matches when its name contains an entry, ignoring case.
    pub columns: Vec<String>,
    /// Regular expressions tested against each value.
    pub patterns: Vec<String>,
}

impl Default for MaskConfig {
    fn default() -> Self {
        let words = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
        Self {
            mode: MaskMode::Rules,
            columns: words(&[
                "password", "passwd", "secret", "token", "api_key", "email", "ssn", "card",
            ]),
            patterns: words(&[r"\b(?:\d[ -]?){13,19}\b"]),
        }
    }
}

impl MaskConfig {
    pub fn validate(&self) -> Result<(), String> {
        for pattern in &self.patterns {
            Regex::new(pattern).map_err(|e| format!("The pattern {pattern} is not valid: {e}"))?;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct Masker {
    all: bool,
    columns: Vec<String>,
    patterns: Vec<Regex>,
}

/// A listener's capture level and compiled masking rules.
#[derive(Debug)]
pub struct Capture {
    level: CaptureLevel,
    masker: Option<Masker>,
}

impl Default for Capture {
    /// Reports parameters and masks nothing.
    fn default() -> Self {
        Self {
            level: CaptureLevel::default(),
            masker: None,
        }
    }
}

impl Capture {
    pub fn new(level: CaptureLevel, mask: &MaskConfig) -> Result<Arc<Self>, String> {
        let masker = match mask.mode {
            MaskMode::Off => None,
            mode => Some(Masker {
                all: mode == MaskMode::All,
                columns: mask.columns.iter().map(|c| c.to_lowercase()).collect(),
                patterns: mask
                    .patterns
                    .iter()
                    .map(|p| {
                        Regex::new(p).map_err(|e| format!("The pattern {p} is not valid: {e}"))
                    })
                    .collect::<Result<_, _>>()?,
            }),
        };
        Ok(Arc::new(Self { level, masker }))
    }

    pub fn level(&self) -> CaptureLevel {
        self.level
    }

    /// Text the database reported, with literals masked the way captured statements are.
    pub fn mask_sql(&self, sql: &str) -> String {
        self.query(sql.into(), Vec::new()).0.to_string()
    }

    /// A stored statement, its parameters and rows masked again, for readers who must not see
    /// values that capture kept.
    pub fn remask(
        &self,
        engine: crate::Engine,
        sql: &str,
        params: Vec<Option<String>>,
        response: Option<Response>,
    ) -> (String, Vec<Option<String>>, Option<Response>) {
        let dialect = match engine {
            crate::Engine::Postgres => Dialect::Postgres,
            crate::Engine::MySql => Dialect::MySql,
        };
        let (sql, params) = self.query_as(dialect, sql.into(), params);
        let response = response.map(|r| {
            let names = (!r.columns.is_empty()).then_some(r.columns);
            self.response(names, r.rows, r.truncated)
        });
        (sql.to_string(), params, response)
    }

    /// The statement and parameters to report.
    pub(crate) fn query(
        &self,
        sql: Arc<str>,
        params: Vec<Option<String>>,
    ) -> (Arc<str>, Vec<Option<String>>) {
        self.query_as(Dialect::Postgres, sql, params)
    }

    /// [`Capture::query`] for statements written in `dialect`.
    pub(crate) fn query_as(
        &self,
        dialect: Dialect,
        sql: Arc<str>,
        params: Vec<Option<String>>,
    ) -> (Arc<str>, Vec<Option<String>>) {
        let keep_params = self.level != CaptureLevel::Statements;
        let Some(masker) = &self.masker else {
            return (sql, if keep_params { params } else { Vec::new() });
        };
        let (sql, masked) = masker.sql(&sql, dialect);
        let sql = crate::tags::mask_tags(&sql, |v| masker.all || masker.matches(v), "***");
        let params = if keep_params {
            params
                .into_iter()
                .enumerate()
                .map(|(i, p)| {
                    p.map(|p| {
                        if masker.all || masked.contains(&i) || masker.matches(&p) {
                            MASK.into()
                        } else {
                            p
                        }
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        (sql.into(), params)
    }

    /// The captured rows, masked. `names` is `None` when the column names were not seen.
    pub(crate) fn response(
        &self,
        names: Option<Vec<String>>,
        mut rows: Vec<Vec<Option<String>>>,
        truncated: bool,
    ) -> Response {
        if let Some(masker) = &self.masker {
            let by_column: Vec<bool> = match &names {
                Some(names) => names.iter().map(|n| masker.column(n)).collect(),
                None => Vec::new(),
            };
            let blind = names.is_none() && !masker.columns.is_empty();
            for row in &mut rows {
                for (i, value) in row.iter_mut().enumerate() {
                    let hide = masker.all
                        || blind
                        || by_column.get(i).copied().unwrap_or(false)
                        || value.as_deref().is_some_and(|v| masker.matches(v));
                    if hide && value.is_some() {
                        *value = Some(MASK.into());
                    }
                }
            }
        }
        Response {
            columns: names.unwrap_or_default(),
            rows,
            truncated,
        }
    }
}

impl Masker {
    fn column(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.columns.iter().any(|c| name.contains(c.as_str()))
    }

    fn matches(&self, value: &str) -> bool {
        self.patterns.iter().any(|p| p.is_match(value))
    }

    /// Replaces the literals to hide and returns the zero-based parameters to hide.
    fn sql(&self, sql: &str, dialect: Dialect) -> (String, HashSet<usize>) {
        let toks = tokenize(sql, dialect);
        let mut hide: HashSet<usize> = HashSet::new();
        for (i, tok) in toks.iter().enumerate() {
            let by_value = match tok.kind {
                Kind::Str => self.matches(&sql[tok.start + 1..tok.end.max(tok.start + 2) - 1]),
                Kind::Num => self.matches(&sql[tok.start..tok.end]),
                _ => false,
            };
            if tok.kind.is_value() && (self.all || by_value) {
                hide.insert(i);
            }
        }
        if !self.columns.is_empty() {
            let linked = (0..toks.len())
                .filter(|&i| toks[i].kind.is_value())
                .filter_map(|i| column_of(&toks, i).map(|c| (c, i)))
                .chain(in_lists(&toks))
                .chain(insert_values(&toks));
            hide.extend(linked.filter(|(c, _)| self.column(c)).map(|(_, i)| i));
        }
        let params = hide
            .iter()
            .filter_map(|&i| match toks[i].kind {
                Kind::Param(n) => Some(n - 1),
                _ => None,
            })
            .collect();
        let mut out = String::with_capacity(sql.len());
        let mut at = 0;
        for (i, tok) in toks.iter().enumerate() {
            if hide.contains(&i) && !matches!(tok.kind, Kind::Param(_)) {
                out.push_str(&sql[at..tok.start]);
                out.push_str("'***'");
                at = tok.end;
            }
        }
        out.push_str(&sql[at..]);
        (out, params)
    }
}

/// SQL syntax the tokenizer follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    Postgres,
    /// Backtick identifiers, `#` comments, `?` placeholders, double-quoted strings and
    /// backslash escapes.
    MySql,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Str,
    Num,
    Param(usize),
    Op,
    Punct(u8),
}

impl Kind {
    fn is_value(self) -> bool {
        matches!(self, Kind::Str | Kind::Num | Kind::Param(_))
    }
}

#[derive(Debug, Clone)]
struct Tok<'a> {
    kind: Kind,
    start: usize,
    end: usize,
    /// Lowercased, without identifier quotes. Empty unless the token is a word.
    word: std::borrow::Cow<'a, str>,
}

fn tokenize(sql: &str, dialect: Dialect) -> Vec<Tok<'_>> {
    let mysql = dialect == Dialect::MySql;
    let b = sql.as_bytes();
    let mut toks = Vec::new();
    let mut placeholders = 0;
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        let kind = match c {
            _ if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            b'#' if mysql => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'\'' | b'"' if mysql => {
                i += 1;
                while i < b.len() {
                    if b[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if b[i] == c {
                        if b.get(i + 1) == Some(&c) {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i = (i + 1).min(b.len());
                Kind::Str
            }
            b'`' if mysql => {
                i += 1;
                while i < b.len() && b[i] != b'`' {
                    i += 1;
                }
                i = (i + 1).min(b.len());
                Kind::Word
            }
            b'?' if mysql => {
                i += 1;
                placeholders += 1;
                Kind::Param(placeholders)
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = sql[i + 2..].find("*/").map_or(b.len(), |n| i + 2 + n + 2);
                continue;
            }
            b'\'' => {
                i += 1;
                while i < b.len() {
                    if b[i] == b'\'' {
                        if b.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i = (i + 1).min(b.len());
                Kind::Str
            }
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += 1;
                }
                i = (i + 1).min(b.len());
                Kind::Word
            }
            b'$' if !mysql && b.get(i + 1).is_some_and(u8::is_ascii_digit) => {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                match sql[start + 1..i].parse::<usize>() {
                    Ok(n) if n > 0 => Kind::Param(n),
                    _ => Kind::Punct(c),
                }
            }
            b'$' if !mysql => match dollar_tag(&sql[i..]) {
                Some(tag) => {
                    let body = i + tag.len();
                    i = sql[body..]
                        .find(tag)
                        .map_or(b.len(), |n| body + n + tag.len());
                    Kind::Str
                }
                None => {
                    i += 1;
                    Kind::Punct(c)
                }
            },
            b'0'..=b'9' => {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                    i += 1;
                }
                Kind::Num
            }
            _ if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => {
                while i < b.len()
                    && (b[i].is_ascii_alphanumeric()
                        || b[i] == b'_'
                        || b[i] == b'$'
                        || b[i] >= 0x80)
                {
                    i += 1;
                }
                Kind::Word
            }
            b'=' | b'<' | b'>' | b'!' | b'~' => {
                while i < b.len() && matches!(b[i], b'=' | b'<' | b'>' | b'!' | b'~') {
                    i += 1;
                }
                Kind::Op
            }
            _ => {
                i += 1;
                Kind::Punct(c)
            }
        };
        let word = match kind {
            Kind::Word => sql[start..i].trim_matches(['"', '`']).to_lowercase().into(),
            _ => "".into(),
        };
        toks.push(Tok {
            kind,
            start,
            end: i,
            word,
        });
    }
    toks
}

/// The `$tag$` that opens a dollar-quoted string, if `s` starts with one.
fn dollar_tag(s: &str) -> Option<&str> {
    let end = s[1..].find('$')? + 2;
    let tag = &s[..end];
    tag[1..tag.len() - 1]
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        .then_some(tag)
}

fn is_word(toks: &[Tok], i: usize, word: &str) -> bool {
    toks.get(i)
        .is_some_and(|t| t.kind == Kind::Word && t.word == word)
}

/// The column a literal or parameter is compared with: `col = 'x'`, `col LIKE $1`, `'x' = col`.
fn column_of(toks: &[Tok], i: usize) -> Option<String> {
    let mut at = i;
    if toks[at].kind == Kind::Str
        && at > 0
        && toks[at - 1].kind == Kind::Word
        && toks[at - 1].end == toks[at].start
    {
        at -= 1;
    }
    if at >= 2 {
        let op = &toks[at - 1];
        if op.kind == Kind::Op || is_word(toks, at - 1, "like") || is_word(toks, at - 1, "ilike") {
            let col = at - 2 - usize::from(is_word(toks, at - 2, "not") && at >= 3);
            if toks[col].kind == Kind::Word {
                return Some(toks[col].word.to_string());
            }
        }
    }
    match (toks.get(i + 1), toks.get(i + 2)) {
        (Some(op), Some(col)) if op.kind == Kind::Op && col.kind == Kind::Word => {
            Some(col.word.to_string())
        }
        _ => None,
    }
}

/// Values in `col IN (...)`.
fn in_lists(toks: &[Tok]) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for i in 1..toks.len() {
        if !is_word(toks, i, "in") || toks.get(i + 1).map(|t| t.kind) != Some(Kind::Punct(b'(')) {
            continue;
        }
        let col = i - 1 - usize::from(is_word(toks, i - 1, "not") && i >= 2);
        if toks[col].kind != Kind::Word {
            continue;
        }
        let mut depth = 0;
        for (j, tok) in toks.iter().enumerate().skip(i + 1) {
            match tok.kind {
                Kind::Punct(b'(') => depth += 1,
                Kind::Punct(b')') => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                kind if kind.is_value() => out.push((toks[col].word.to_string(), j)),
                _ => {}
            }
        }
    }
    out
}

/// Values in `INSERT INTO t (a, b) VALUES (...), (...)`, matched to their column by position.
fn insert_values(toks: &[Tok]) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let Some(insert) = toks
        .iter()
        .position(|t| is_word(std::slice::from_ref(t), 0, "insert"))
    else {
        return out;
    };
    let Some(open) = toks[insert..]
        .iter()
        .position(|t| t.kind == Kind::Punct(b'('))
        .map(|p| insert + p)
    else {
        return out;
    };
    let mut columns = Vec::new();
    let mut i = open + 1;
    while i < toks.len() && toks[i].kind != Kind::Punct(b')') {
        if toks[i].kind == Kind::Word {
            columns.push(toks[i].word.to_string());
        }
        i += 1;
    }
    i += 1;
    if !is_word(toks, i, "values") {
        return out;
    }
    let (mut depth, mut position) = (0, 0);
    for (j, tok) in toks.iter().enumerate().skip(i + 1) {
        match tok.kind {
            Kind::Punct(b'(') => {
                depth += 1;
                if depth == 1 {
                    position = 0;
                }
            }
            Kind::Punct(b')') => depth -= 1,
            Kind::Punct(b',') if depth == 1 => position += 1,
            Kind::Punct(b',') => {}
            kind if depth == 1 && kind.is_value() => {
                if let Some(column) = columns.get(position) {
                    out.push((column.clone(), j));
                }
            }
            _ if depth == 0 => break,
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests;
