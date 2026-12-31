use sqlparser::ast::{Query, SelectItem, SetExpr, Statement};
use sqlparser::tokenizer::{Token, Tokenizer};

use crate::{Dialect, tsql};

/// Normalises SQL so that the same query shape gives the same text: literals and
/// placeholders become `?`, lists of them collapse to one, unquoted words are lower
/// case, and whitespace and comments are folded. PostgreSQL syntax.
pub fn fingerprint(sql: &str) -> String {
    fingerprint_as(sql, Dialect::Postgres)
}

/// [`fingerprint`] for SQL in `dialect`.
pub fn fingerprint_as(sql: &str, dialect: Dialect) -> String {
    let Ok(tokens) = Tokenizer::new(dialect.parser(), sql).tokenize() else {
        return sql.split_whitespace().collect::<Vec<_>>().join(" ");
    };
    let mut parts: Vec<String> = Vec::with_capacity(tokens.len());
    let mut call = Vec::with_capacity(tokens.len());
    let mut tokens = tokens
        .into_iter()
        .filter(|t| !matches!(t, Token::Whitespace(_) | Token::EOF))
        .peekable();
    while let Some(token) = tokens.next() {
        // `EXEC find @id = 5` names the procedure's own parameter.
        let named = tokens.peek() == Some(&Token::Eq)
            && parts.first().is_some_and(|p| p == "exec" || p == "execute");
        let part = match token {
            Token::Word(w) if w.quote_style.is_some() => w.to_string(),
            Token::Word(ref w)
                if named || dialect != Dialect::SqlServer || !tsql::is_parameter(w) =>
            {
                w.value.to_lowercase()
            }
            Token::Word(_)
            | Token::Placeholder(_)
            | Token::Number(..)
            | Token::SingleQuotedString(_)
            | Token::DoubleQuotedString(_)
            | Token::DollarQuotedString(_)
            | Token::EscapedStringLiteral(_)
            | Token::NationalStringLiteral(_)
            | Token::HexStringLiteral(_)
            | Token::UnicodeStringLiteral(_) => {
                if parts.len() >= 2
                    && parts[parts.len() - 1] == ","
                    && parts[parts.len() - 2] == "?"
                {
                    parts.pop();
                    continue;
                }
                "?".into()
            }
            other => other.to_string(),
        };
        call.push(part == "(" && is_call(&parts));
        parts.push(part);
    }
    while parts.last().is_some_and(|p| p == ";") {
        parts.pop();
    }
    let mut out = String::with_capacity(sql.len());
    let mut glue = true;
    for (part, call) in parts.iter().zip(call) {
        if !glue && !call && !matches!(part.as_str(), "," | ")" | "." | "::" | "[" | "]") {
            out.push(' ');
        }
        out.push_str(part);
        glue = matches!(part.as_str(), "(" | "." | "::" | "[");
    }
    out
}

fn is_call(parts: &[String]) -> bool {
    let [.., before, name] = parts else {
        return false;
    };
    name.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '"' | '['))
        && !SPACED.contains(&name.as_str())
        && before != "into"
}

const SPACED: &[&str] = &[
    "all",
    "and",
    "any",
    "as",
    "by",
    "case",
    "else",
    "except",
    "exists",
    "filter",
    "from",
    "in",
    "intersect",
    "is",
    "join",
    "lateral",
    "not",
    "on",
    "or",
    "over",
    "recursive",
    "returning",
    "select",
    "set",
    "some",
    "table",
    "then",
    "union",
    "using",
    "values",
    "when",
    "where",
    "with",
    "within",
];

/// True for a top-level `SELECT *` (or `t.*`) with no `LIMIT`, `TOP` or `FETCH`.
pub fn select_star_without_limit(sql: &str, dialect: Dialect) -> bool {
    match dialect.parse(sql).as_slice() {
        [Statement::Query(query)] => unbounded_star(query),
        _ => false,
    }
}

fn unbounded_star(query: &Query) -> bool {
    if query.limit_clause.is_some() || query.fetch.is_some() {
        return false;
    }
    match query.body.as_ref() {
        SetExpr::Select(select) => {
            select.top.is_none()
                && select.projection.iter().any(|item| {
                    matches!(
                        item,
                        SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(..)
                    )
                })
        }
        SetExpr::Query(inner) => unbounded_star(inner),
        _ => false,
    }
}

/// True for a top-level `SELECT` with no `LIMIT`, `TOP` or `FETCH`.
pub fn select_without_limit(sql: &str, dialect: Dialect) -> bool {
    match dialect.parse(sql).as_slice() {
        [Statement::Query(query)] => unbounded(query),
        _ => false,
    }
}

fn unbounded(query: &Query) -> bool {
    if query.limit_clause.is_some() || query.fetch.is_some() {
        return false;
    }
    match query.body.as_ref() {
        SetExpr::Query(inner) => unbounded(inner),
        SetExpr::Select(select) => select.top.is_none(),
        _ => true,
    }
}
