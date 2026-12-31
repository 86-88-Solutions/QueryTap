//! Writes captured queries as JSON, CSV or Markdown, and inlines bound parameters into SQL.
//! Nothing here depends on the database engine. Values masked at capture time are already masked in
//! the stored records, so they stay masked in every export.

use std::collections::HashMap;
use std::io::Write;

use querytap_proxy::param_name;
use serde::{Deserialize, Serialize};

use crate::{QueryFilter, QueryRecord, Result};

const PAGE: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Json,
    Csv,
    Markdown,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Json => "json",
            Format::Csv => "csv",
            Format::Markdown => "md",
        }
    }
}

#[derive(Serialize)]
struct Row<'a> {
    time: String,
    duration_us: u64,
    connection: u64,
    listener: &'a str,
    statement: &'a str,
    parameters: &'a [Option<String>],
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    parameter_names: &'a [String],
    rows: Option<u64>,
    error: Option<&'a querytap_proxy::DbError>,
    issues: &'a [querytap_detect::Issue],
}

const CSV_HEAD: &str =
    "time,duration_us,connection,listener,statement,parameters,rows,error,issues\r\n";

/// Streams records to `out` one at a time.
pub struct Exporter<W: Write> {
    out: W,
    format: Format,
    names: HashMap<u64, String>,
    count: usize,
}

impl<W: Write> Exporter<W> {
    /// `names` maps listener ids to names; unknown listeners show their id.
    pub fn new(mut out: W, format: Format, names: HashMap<u64, String>) -> Result<Self> {
        match format {
            Format::Json => out.write_all(b"[")?,
            Format::Csv => out.write_all(CSV_HEAD.as_bytes())?,
            Format::Markdown => out.write_all(b"# QueryTap query log\n")?,
        }
        Ok(Self {
            out,
            format,
            names,
            count: 0,
        })
    }

    pub fn push(&mut self, q: &QueryRecord) -> Result<()> {
        let listener = self
            .names
            .get(&q.listener)
            .cloned()
            .unwrap_or_else(|| q.listener.to_string());
        let row = Row {
            time: iso_time(q.started_at_ms),
            duration_us: q.duration_us,
            connection: q.connection,
            listener: &listener,
            statement: &q.sql,
            parameters: &q.params,
            parameter_names: &q.param_names,
            rows: q.rows,
            error: q.error.as_ref(),
            issues: &q.issues,
        };
        match self.format {
            Format::Json => {
                self.out
                    .write_all(if self.count == 0 { b"\n" } else { b",\n" })?;
                serde_json::to_writer(&mut self.out, &row)?;
            }
            Format::Csv => self.out.write_all(csv_line(&row)?.as_bytes())?,
            Format::Markdown => self.out.write_all(markdown_entry(&row).as_bytes())?,
        }
        self.count += 1;
        Ok(())
    }

    /// Closes the file and returns how many queries were written.
    pub fn finish(mut self) -> Result<usize> {
        if self.format == Format::Json {
            self.out.write_all(b"\n]\n")?;
        }
        self.out.flush()?;
        Ok(self.count)
    }
}

/// Writes the queries matching `filter`, newest first, in pages so a large log never sits in
/// memory. `ids` limits the export to those queries; empty means the whole view. `page` reads one
/// page from the store, so the caller can lock it for each page only.
pub fn export_queries<W: Write>(
    out: W,
    format: Format,
    names: HashMap<u64, String>,
    filter: &QueryFilter,
    ids: &[i64],
    mut page: impl FnMut(&QueryFilter) -> Result<Vec<QueryRecord>>,
) -> Result<usize> {
    let mut filter = QueryFilter {
        limit: PAGE,
        ..filter.clone()
    };
    if let (Some(&min), Some(&max)) = (ids.iter().min(), ids.iter().max()) {
        filter.before = Some(filter.before.map_or(max + 1, |b| b.min(max + 1)));
        filter.after = Some(filter.after.map_or(min - 1, |a| a.max(min - 1)));
    }
    let mut exporter = Exporter::new(out, format, names)?;
    loop {
        let batch = page(&filter)?;
        let Some(last) = batch.last() else { break };
        filter.before = Some(last.id);
        let full = batch.len() == PAGE;
        for q in batch
            .iter()
            .filter(|q| ids.is_empty() || ids.contains(&q.id))
        {
            exporter.push(q)?;
        }
        if !full {
            break;
        }
    }
    exporter.finish()
}

fn csv_line(row: &Row) -> Result<String> {
    let error = row
        .error
        .map(|e| format!("{} {}", e.code, e.message))
        .unwrap_or_default();
    let issues = row
        .issues
        .iter()
        .map(|i| i.rule.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    let fields = [
        row.time.clone(),
        row.duration_us.to_string(),
        row.connection.to_string(),
        row.listener.to_owned(),
        row.statement.to_owned(),
        serde_json::to_string(row.parameters)?,
        row.rows.map(|n| n.to_string()).unwrap_or_default(),
        error,
        issues,
    ];
    let quoted: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
    Ok(quoted.join(",") + "\r\n")
}

fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

fn markdown_entry(row: &Row) -> String {
    let mut out = format!(
        "\n## {} on {}, connection {}\n\nDuration {} µs, rows {}.\n\n",
        row.time,
        row.listener,
        row.connection,
        row.duration_us,
        row.rows.map_or("none".into(), |n| n.to_string()),
    );
    out += &fenced("sql", row.statement);
    if !row.parameters.is_empty() {
        out += "\nParameters:\n\n";
        for (i, p) in row.parameters.iter().enumerate() {
            let value = p.as_deref().map_or("NULL".into(), fenced_inline);
            out += &format!("{}. `${}` = {value}\n", i + 1, i + 1);
        }
    }
    if let Some(e) = row.error {
        out += &format!(
            "\nError {} {}: {}\n",
            e.severity,
            e.code,
            e.message.replace('\n', " ")
        );
    }
    for issue in row.issues {
        out += &format!(
            "\nIssue `{}`: {}\n",
            issue.rule.as_str(),
            issue.detail.replace('\n', " ")
        );
    }
    out
}

/// A fenced block whose fence is longer than any backtick run inside.
fn fenced(lang: &str, text: &str) -> String {
    let fence = "`".repeat(longest_run(text).max(2) + 1);
    format!("{fence}{lang}\n{text}\n{fence}\n")
}

fn fenced_inline(value: &str) -> String {
    let fence = "`".repeat(longest_run(value) + 1);
    let single_line = value.replace(['\r', '\n'], " ");
    format!("{fence} {single_line} {fence}")
}

fn longest_run(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// `2026-12-11T10:52:41.123Z`
pub fn iso_time(ms: u64) -> String {
    let secs = ms / 1000;
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let s = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        s / 3600,
        s % 3600 / 60,
        s % 60,
        ms % 1000
    )
}

/// Replaces `$1`, `$2`, ... in PostgreSQL text, or `?` in MySQL text, with the bound values as
/// SQL literals, so the statement runs as is in a console. Placeholders inside strings, quoted
/// names, comments and dollar-quoted bodies are left alone, as are placeholders without a value.
/// Text with no `$n` placeholder and with values is read as MySQL. `names` are the `@name`
/// parameters of a SQL Server statement, empty for other engines.
pub fn inline_params(sql: &str, params: &[Option<String>], names: &[String]) -> String {
    if !names.is_empty() {
        return inline_named(sql, params, names);
    }
    let b = sql.as_bytes();
    let mysql = !params.is_empty() && !b.windows(2).any(|w| w[0] == b'$' && w[1].is_ascii_digit());
    let mut next = 0;
    let (mut out, mut last, mut i) = (String::with_capacity(sql.len()), 0, 0);
    while i < b.len() {
        match b[i] {
            b'?' if mysql => {
                if let Some(value) = params.get(next) {
                    out += &sql[last..i];
                    out += &literal(value.as_deref());
                    last = i + 1;
                }
                next += 1;
                i += 1;
            }
            b'#' if mysql => {
                i += b[i..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .unwrap_or(b.len() - i);
            }
            q @ (b'\'' | b'"' | b'`') => {
                let escapes = (mysql && q != b'`')
                    || (q == b'\'' && i > 0 && matches!(b[i - 1], b'e' | b'E'));
                i += 1;
                while i < b.len() {
                    if escapes && b[i] == b'\\' {
                        i += 1;
                    } else if b[i] == q {
                        if b.get(i + 1) != Some(&q) {
                            break;
                        }
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                i += b[i..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .unwrap_or(b.len() - i);
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let mut depth = 1;
                i += 2;
                while i < b.len() && depth > 0 {
                    match (b[i], b.get(i + 1)) {
                        (b'/', Some(b'*')) => (depth, i) = (depth + 1, i + 1),
                        (b'*', Some(b'/')) => (depth, i) = (depth - 1, i + 1),
                        _ => {}
                    }
                    i += 1;
                }
            }
            b'$' if !mysql => {
                let rest = &b[i + 1..];
                let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
                if digits > 0 {
                    let n: usize = sql[i + 1..i + 1 + digits].parse().unwrap_or(0);
                    if let Some(value) = n.checked_sub(1).and_then(|n| params.get(n)) {
                        out += &sql[last..i];
                        out += &literal(value.as_deref());
                        last = i + 1 + digits;
                    }
                    i += 1 + digits;
                } else {
                    let tag = rest
                        .iter()
                        .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                        .count();
                    let starts_ok = tag == 0 || !rest[0].is_ascii_digit();
                    if starts_ok && rest.get(tag) == Some(&b'$') {
                        let delimiter = &sql[i..i + tag + 2];
                        i = sql[i + tag + 2..]
                            .find(delimiter)
                            .map_or(b.len(), |p| i + tag + 2 + p + delimiter.len());
                    } else {
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
    }
    out += &sql[last.min(sql.len())..];
    out
}

/// The T-SQL side of [`inline_params`].
fn inline_named(sql: &str, params: &[Option<String>], names: &[String]) -> String {
    let b = sql.as_bytes();
    // `EXEC p @id = @id OUTPUT` names the procedure's own parameter first.
    let call = b.get(..5).is_some_and(|w| w.eq_ignore_ascii_case(b"exec "));
    let past = |from: usize, end: &str| sql[from..].find(end).map_or(b.len(), |n| from + n);
    let (mut out, mut last, mut i) = (String::with_capacity(sql.len()), 0, 0);
    while i < b.len() {
        match b[i] {
            // A doubled closing quote starts the next quoted part, which reads the same.
            b'\'' => i = past(i + 1, "'") + 1,
            b'"' => i = past(i + 1, "\"") + 1,
            b'[' => i = past(i + 1, "]") + 1,
            b'-' if b.get(i + 1) == Some(&b'-') => i = past(i, "\n"),
            b'/' if b.get(i + 1) == Some(&b'*') => i = past(i + 2, "*/") + 2,
            b'@' => {
                let start = i;
                while i < b.len()
                    && (b[i].is_ascii_alphanumeric()
                        || matches!(b[i], b'@' | b'_' | b'$' | b'#')
                        || b[i] >= 0x80)
                {
                    i += 1;
                }
                let value = names
                    .iter()
                    .position(|n| param_name(n).eq_ignore_ascii_case(&sql[start..i]))
                    .and_then(|n| Some((params.get(n)?, &names[n])));
                let Some((value, declared)) = value else {
                    continue;
                };
                let table = value.as_deref().is_some_and(|v| v.starts_with("/* table"));
                if table || (call && sql[i..].trim_start().starts_with('=')) {
                    continue;
                }
                out += &sql[last..start];
                match value.as_deref() {
                    Some(v) if declared.contains(' ') || !v.is_ascii() => {
                        if !declared.ends_with(" varchar") || !v.is_ascii() {
                            out.push('N');
                        }
                        out += &quoted(v);
                    }
                    v => out += &literal(v),
                }
                if call && sql[i..].starts_with(" OUTPUT") {
                    i += " OUTPUT".len();
                }
                last = i;
            }
            _ => i += 1,
        }
    }
    out += &sql[last..];
    out
}

fn literal(value: Option<&str>) -> String {
    let Some(v) = value else { return "NULL".into() };
    let digits = v.strip_prefix('-').unwrap_or(v);
    let (whole, frac) = digits.split_once('.').unwrap_or((digits, "0"));
    let numeric = !whole.is_empty()
        && whole.len() <= 15
        && frac.len() <= 15
        && (whole == "0" || !whole.starts_with('0'))
        && (whole.bytes().chain(frac.bytes())).all(|c| c.is_ascii_digit())
        && !v.ends_with('.');
    if numeric && v.starts_with('-') {
        format!("({v})")
    } else if numeric {
        v.to_owned()
    } else {
        quoted(v)
    }
}

fn quoted(v: &str) -> String {
    format!("'{}'", v.replace('\'', "''"))
}
