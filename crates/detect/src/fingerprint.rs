use sqlparser::ast::{Query, SelectItem, SetExpr, Statement};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, Tokenizer};

/// Normalises SQL so that the same query shape gives the same text: literals and
/// placeholders become `?`, lists of them collapse to one, unquoted words are lower
/// case, and whitespace and comments are folded.
pub fn fingerprint(sql: &str) -> String {
    let Ok(tokens) = Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize() else {
        return sql.split_whitespace().collect::<Vec<_>>().join(" ");
    };
    let mut parts: Vec<String> = Vec::with_capacity(tokens.len());
    for token in tokens {
        let part = match token {
            Token::Whitespace(_) | Token::EOF => continue,
            Token::Word(w) if w.quote_style.is_some() => w.to_string(),
            Token::Word(w) => w.value.to_lowercase(),
            Token::Placeholder(_)
            | Token::Number(..)
            | Token::SingleQuotedString(_)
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
        parts.push(part);
    }
    while parts.last().is_some_and(|p| p == ";") {
        parts.pop();
    }
    let mut out = String::with_capacity(sql.len());
    let mut glue = true;
    for part in &parts {
        if !glue && !matches!(part.as_str(), "," | ")" | "." | "::" | "[" | "]") {
            out.push(' ');
        }
        out.push_str(part);
        glue = matches!(part.as_str(), "(" | "." | "::" | "[");
    }
    out
}

/// True for a top-level `SELECT *` (or `t.*`) with no `LIMIT` or `FETCH`.
pub fn select_star_without_limit(sql: &str) -> bool {
    match Parser::parse_sql(&PostgreSqlDialect {}, sql).as_deref() {
        Ok([Statement::Query(query)]) => unbounded_star(query),
        _ => false,
    }
}

fn unbounded_star(query: &Query) -> bool {
    if query.limit_clause.is_some() || query.fetch.is_some() {
        return false;
    }
    match query.body.as_ref() {
        SetExpr::Select(select) => select.projection.iter().any(|item| {
            matches!(
                item,
                SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(..)
            )
        }),
        SetExpr::Query(inner) => unbounded_star(inner),
        _ => false,
    }
}
