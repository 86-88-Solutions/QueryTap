//! What a listener keeps of each query, and the masking that runs before anything is reported.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::event::{Response, param_name};

mod rules;

use rules::Rules;
pub use rules::{Action, MaskConfig, MaskRule, Match, Preset};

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

/// A listener's capture level and compiled masking rules.
#[derive(Debug)]
pub struct Capture {
    level: CaptureLevel,
    masker: Option<Masker>,
}

#[derive(Debug)]
struct Masker {
    /// Mask mode All: every value, whatever the rules say.
    all: bool,
    rules: Rules,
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

/// What masking did to one statement, for the test box.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskTrace {
    pub sql: String,
    pub params: Vec<Option<String>>,
    /// The statement would not be reported.
    pub dropped: bool,
    /// The labels of the rules that fired, in rule order.
    pub fired: Vec<String>,
}

/// How a statement is masked: for capture, a Drop rule drops it; for readers of stored rows,
/// it masks every value instead.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Capture,
    Reread,
}

impl Capture {
    /// Rules from every scope apply, as for readers of stored rows.
    pub fn new(level: CaptureLevel, mask: &MaskConfig) -> Result<Arc<Self>, String> {
        Self::for_listener(level, mask, None)
    }

    /// Only the rules scoped to all listeners or to `listener` apply.
    pub fn for_listener(
        level: CaptureLevel,
        mask: &MaskConfig,
        listener: Option<u64>,
    ) -> Result<Arc<Self>, String> {
        let masker = match mask.mode {
            MaskMode::Off => None,
            mode => Some(Masker {
                all: mode == MaskMode::All,
                rules: Rules::new(mask, listener)?,
            }),
        };
        Ok(Arc::new(Self { level, masker }))
    }

    pub fn level(&self) -> CaptureLevel {
        self.level
    }

    /// Text the database reported, with literals masked the way captured statements are.
    pub fn mask_sql(&self, sql: &str) -> String {
        let mask = |dialect, sql: &str| {
            self.mask(dialect, sql.into(), Vec::new(), &[], Use::Reread, None)
                .map(|(sql, _)| sql.to_string())
                .unwrap_or_default()
        };
        let masked = mask(Dialect::Postgres, sql);
        // The text may be T-SQL, where `[email]` is a column.
        if masked.contains('[') {
            mask(Dialect::SqlServer, &masked)
        } else {
            masked
        }
    }

    /// A stored statement, its parameters and rows masked again, for readers who must not see
    /// values that capture kept.
    pub fn remask(
        &self,
        engine: crate::Engine,
        sql: &str,
        params: Vec<Option<String>>,
        names: &[String],
        response: Option<Response>,
    ) -> (String, Vec<Option<String>>, Option<Response>) {
        let (sql, params) = self
            .mask(
                dialect(engine),
                sql.into(),
                params,
                names,
                Use::Reread,
                None,
            )
            .unwrap_or_default();
        let response = response.map(|r| {
            let names = (!r.columns.is_empty()).then_some(r.columns);
            self.response(names, r.rows, r.truncated)
        });
        (sql.to_string(), params, response)
    }

    /// A stored statement as these rules would capture it now. `None` when a Drop rule drops it.
    pub fn rewrite(
        &self,
        engine: crate::Engine,
        sql: &str,
        params: Vec<Option<String>>,
        names: &[String],
        response: Option<Response>,
    ) -> Option<(String, Vec<Option<String>>, Option<Response>)> {
        let (sql, params) = self.mask(
            dialect(engine),
            sql.into(),
            params,
            names,
            Use::Capture,
            None,
        )?;
        let response = response.map(|r| {
            let names = (!r.columns.is_empty()).then_some(r.columns);
            self.response(names, r.rows, r.truncated)
        });
        Some((sql.to_string(), params, response))
    }

    /// What capture would store for a statement, and which rules fired.
    pub fn trace(
        &self,
        engine: crate::Engine,
        sql: &str,
        params: Vec<Option<String>>,
    ) -> MaskTrace {
        let names = parameter_names(engine, sql);
        let mut fired = Vec::new();
        let masked = self.mask(
            dialect(engine),
            sql.into(),
            params,
            &names,
            Use::Capture,
            Some(&mut fired),
        );
        fired.sort_unstable();
        fired.dedup();
        let fired = match &self.masker {
            Some(m) => fired.iter().map(|&i| m.rules.label(i).to_owned()).collect(),
            None => Vec::new(),
        };
        match masked {
            Some((sql, params)) => MaskTrace {
                sql: sql.to_string(),
                params,
                dropped: false,
                fired,
            },
            None => MaskTrace {
                dropped: true,
                fired,
                ..MaskTrace::default()
            },
        }
    }

    /// The statement and parameters to report, or `None` when a Drop rule drops it.
    pub(crate) fn query(
        &self,
        sql: Arc<str>,
        params: Vec<Option<String>>,
    ) -> Option<(Arc<str>, Vec<Option<String>>)> {
        self.query_as(Dialect::Postgres, sql, params)
    }

    /// [`Capture::query`] for statements written in `dialect`.
    pub(crate) fn query_as(
        &self,
        dialect: Dialect,
        sql: Arc<str>,
        params: Vec<Option<String>>,
    ) -> Option<(Arc<str>, Vec<Option<String>>)> {
        self.query_named(dialect, sql, params, &[])
    }

    /// [`Capture::query_as`] for parameters the statement refers to by name, such as `@id`.
    pub(crate) fn query_named(
        &self,
        dialect: Dialect,
        sql: Arc<str>,
        params: Vec<Option<String>>,
        names: &[String],
    ) -> Option<(Arc<str>, Vec<Option<String>>)> {
        self.mask(dialect, sql, params, names, Use::Capture, None)
    }

    fn mask(
        &self,
        dialect: Dialect,
        sql: Arc<str>,
        params: Vec<Option<String>>,
        names: &[String],
        purpose: Use,
        mut fired: Option<&mut Vec<usize>>,
    ) -> Option<(Arc<str>, Vec<Option<String>>)> {
        let keep_params = self.level != CaptureLevel::Statements;
        let Some(masker) = &self.masker else {
            return Some((sql, if keep_params { params } else { Vec::new() }));
        };
        let toks = tokenize(&sql, dialect, names);
        // A comment rule, or mask mode All, covers every value of the statement.
        let blanket = if masker.all {
            Some(Action::Mask)
        } else {
            masker.rules.comment(comments(&sql, &toks)).map(|rule| {
                if let Some(fired) = fired.as_deref_mut() {
                    fired.push(rule);
                }
                masker.rules.action(rule)
            })
        };
        let blanket = match (blanket, purpose) {
            (Some(Action::Drop), Use::Capture) => return None,
            (Some(Action::Drop), Use::Reread) => Some(Action::Mask),
            (b, _) => b,
        };
        let mut drop = false;
        let mut decide = |rule: usize| -> Action {
            if let Some(fired) = fired.as_deref_mut() {
                fired.push(rule);
            }
            match masker.rules.action(rule) {
                Action::Drop => {
                    drop = true;
                    Action::Mask
                }
                action => action,
            }
        };
        let (out, mut hidden) = masker.sql(&sql, &toks, blanket, &mut decide);
        // A parameter named after a column holds that column's value, as in `EXEC p @email`.
        for (i, name) in names.iter().enumerate() {
            if let Some(rule) = masker
                .rules
                .column(param_name(name).trim_start_matches('@'))
            {
                let at = hidden.entry(i).or_insert(rule);
                *at = (*at).min(rule);
            }
        }
        let out = crate::tags::mask_tags(
            &out,
            |v| blanket.is_some() || masker.rules.value(v).is_some(),
            MASK,
        );
        let params = if keep_params {
            params
                .into_iter()
                .enumerate()
                .map(|(i, p)| {
                    p.map(|p| {
                        let action = blanket.or_else(|| {
                            let column = hidden.get(&i).copied();
                            rules::earliest(column, masker.rules.value(&p)).map(&mut decide)
                        });
                        match action {
                            Some(action) => masker.rules.apply(action, &p),
                            None => p,
                        }
                    })
                })
                .collect()
        } else {
            // Parameters aren't kept, but a column rule that names one still fires, so a drop
            // rule on that column drops the statement.
            let mut rules: Vec<usize> = hidden.into_values().collect();
            rules.sort_unstable();
            rules.dedup();
            for rule in rules {
                decide(rule);
            }
            Vec::new()
        };
        if drop && purpose == Use::Capture {
            return None;
        }
        Some((out.into(), params))
    }

    /// The captured rows, masked. `names` is `None` when the column names were not seen.
    pub(crate) fn response(
        &self,
        names: Option<Vec<String>>,
        mut rows: Vec<Vec<Option<String>>>,
        truncated: bool,
    ) -> Response {
        if let Some(masker) = &self.masker {
            let rules = &masker.rules;
            let by_column: Vec<Option<usize>> = match &names {
                Some(names) => names.iter().map(|n| rules.column(n)).collect(),
                None => Vec::new(),
            };
            let blind = names.is_none() && rules.has_columns();
            for row in &mut rows {
                for (i, value) in row.iter_mut().enumerate() {
                    let Some(v) = value.as_deref() else { continue };
                    let action = if masker.all || blind {
                        Some(Action::Mask)
                    } else {
                        let column = by_column.get(i).copied().flatten();
                        rules::earliest(column, rules.value(v)).map(|r| rules.action(r))
                    };
                    if let Some(action) = action {
                        *value = Some(rules.apply(action, v));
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

/// The `@name` parameters of a SQL Server statement, in the order they appear.
fn parameter_names(engine: crate::Engine, sql: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if engine == crate::Engine::SqlServer {
        for tok in tokenize(sql, Dialect::SqlServer, &[]) {
            let name = &sql[tok.start..tok.end];
            if name.starts_with('@')
                && !name.starts_with("@@")
                && !names.iter().any(|n| n.eq_ignore_ascii_case(name))
            {
                names.push(name.into());
            }
        }
    }
    names
}

fn dialect(engine: crate::Engine) -> Dialect {
    match engine {
        crate::Engine::Postgres => Dialect::Postgres,
        crate::Engine::MySql => Dialect::MySql,
        crate::Engine::SqlServer => Dialect::SqlServer,
    }
}

/// The comments of a statement: the text between tokens that is not whitespace.
fn comments<'a>(sql: &'a str, toks: &[Tok]) -> impl Iterator<Item = &'a str> + Clone + use<'a> {
    let mut gaps = Vec::new();
    let mut at = 0;
    for tok in toks {
        gaps.push((at, tok.start));
        at = tok.end;
    }
    gaps.push((at, sql.len()));
    gaps.into_iter()
        .map(move |(a, b)| sql[a..b].trim())
        .filter(|g| !g.is_empty())
}

impl Masker {
    /// Replaces the literals to hide and returns, for the zero-based parameters that sit in a
    /// column a rule names, that column rule. `decide` turns the rule that wins for a literal
    /// into the action to take: the earliest rule that matches, column or value.
    fn sql(
        &self,
        sql: &str,
        toks: &[Tok],
        blanket: Option<Action>,
        decide: &mut impl FnMut(usize) -> Action,
    ) -> (String, std::collections::HashMap<usize, usize>) {
        use std::collections::HashMap;
        // The column rule for each value token that belongs to a named column.
        let mut by_column: HashMap<usize, usize> = HashMap::new();
        if blanket.is_none() && self.rules.has_columns() {
            let linked: Vec<(String, usize)> = (0..toks.len())
                .filter(|&i| toks[i].kind.is_value())
                .filter_map(|i| column_of(toks, i).map(|c| (c, i)))
                .chain(in_lists(toks))
                .chain(insert_values(toks))
                .collect();
            for (column, i) in linked {
                if by_column.contains_key(&i) {
                    continue;
                }
                if let Some(rule) = self.rules.column(&column) {
                    by_column.insert(i, rule);
                }
            }
        }
        let mut hide: HashMap<usize, Action> = HashMap::new();
        let mut params: HashMap<usize, usize> = HashMap::new();
        for (i, tok) in toks.iter().enumerate() {
            if !tok.kind.is_value() {
                continue;
            }
            if let Some(action) = blanket {
                hide.insert(i, action);
                continue;
            }
            let column = by_column.get(&i).copied();
            let value = match tok.kind {
                Kind::Str => self.rules.value(literal(sql, tok)),
                Kind::Num => self.rules.value(&sql[tok.start..tok.end]),
                Kind::Param(n) => {
                    // The parameter's own value is checked once it is known.
                    if let Some(rule) = column {
                        let at = params.entry(n - 1).or_insert(rule);
                        *at = (*at).min(rule);
                    }
                    continue;
                }
                _ => None,
            };
            if let Some(rule) = rules::earliest(column, value) {
                hide.insert(i, decide(rule));
            }
        }
        let mut out = String::with_capacity(sql.len());
        let mut at = 0;
        for (i, tok) in toks.iter().enumerate() {
            if let Some(&action) = hide.get(&i)
                && !matches!(tok.kind, Kind::Param(_))
            {
                let value = match tok.kind {
                    Kind::Str => literal(sql, tok),
                    _ => &sql[tok.start..tok.end],
                };
                out.push_str(&sql[at..tok.start]);
                out.push('\'');
                out.push_str(&self.rules.apply(action, value).replace('\'', "''"));
                out.push('\'');
                at = tok.end;
            }
        }
        out.push_str(&sql[at..]);
        (out, params)
    }
}

/// The text inside a string literal's quotes.
fn literal<'a>(sql: &'a str, tok: &Tok) -> &'a str {
    &sql[tok.start + 1..tok.end.max(tok.start + 2) - 1]
}

/// SQL syntax the tokenizer follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    Postgres,
    /// Backtick identifiers, `#` comments, `?` placeholders, double-quoted strings and
    /// backslash escapes.
    MySql,
    /// Bracketed identifiers and `@name` parameters.
    SqlServer,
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

/// `names` are the parameters a SQL Server statement was sent with, in order.
fn tokenize<'a>(sql: &'a str, dialect: Dialect, names: &[String]) -> Vec<Tok<'a>> {
    let mysql = dialect == Dialect::MySql;
    let mssql = dialect == Dialect::SqlServer;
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
            b'[' if mssql => {
                i += 1;
                while i < b.len() && (b[i] != b']' || b.get(i + 1) == Some(&b']')) {
                    i += if b[i] == b']' { 2 } else { 1 };
                }
                i = (i + 1).min(b.len());
                Kind::Word
            }
            b'@' if mssql => {
                while i < b.len()
                    && (b[i].is_ascii_alphanumeric()
                        || matches!(b[i], b'@' | b'_' | b'$' | b'#')
                        || b[i] >= 0x80)
                {
                    i += 1;
                }
                let name = &sql[start..i];
                match names
                    .iter()
                    .position(|n| param_name(n).eq_ignore_ascii_case(name))
                {
                    Some(n) => Kind::Param(n + 1),
                    None => Kind::Word,
                }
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
            b'$' if dialect == Dialect::Postgres
                && b.get(i + 1).is_some_and(u8::is_ascii_digit) =>
            {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                match sql[start + 1..i].parse::<usize>() {
                    Ok(n) if n > 0 => Kind::Param(n),
                    _ => Kind::Punct(c),
                }
            }
            b'$' if dialect == Dialect::Postgres => match dollar_tag(&sql[i..]) {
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
            Kind::Word if mssql => sql[start..i]
                .trim_matches(['"', '[', ']', '@'])
                .to_lowercase()
                .into(),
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
mod rule_tests;
#[cfg(test)]
mod tests;
