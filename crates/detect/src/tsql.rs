//! Transact-SQL the parser needs help with.

use sqlparser::ast::Statement;
use sqlparser::dialect::MsSqlDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, Tokenizer, Word};

/// Words that start a statement with an effect of its own, unlike `SET` or `DECLARE`.
const VERBS: &[&str] = &[
    "select", "with", "insert", "update", "delete", "merge", "exec", "execute",
];

/// The statements in `sql`, without the setup drivers and ORMs put in front, such as
/// `SET NOCOUNT ON`.
pub(crate) fn parse(sql: &str) -> Vec<Statement> {
    let Ok(tokens) = Tokenizer::new(&MsSqlDialect {}, sql).tokenize() else {
        return Vec::new();
    };
    let mut statements = Parser::new(&MsSqlDialect {})
        .with_tokens(rewrite(tokens))
        .parse_statements()
        .unwrap_or_default();
    statements.retain(|s| {
        !matches!(
            s,
            Statement::Set(_) | Statement::Declare { .. } | Statement::Use(_) | Statement::Print(_)
        )
    });
    statements
}

/// Rewrites syntax the parser rejects to a form it reads the same way.
fn rewrite(tokens: Vec<Token>) -> Vec<Token> {
    let tokens: Vec<Token> = tokens
        .into_iter()
        .filter(|t| !matches!(t, Token::Whitespace(_)))
        .collect();
    let is = |i: usize, word: &str| tokens.get(i).is_some_and(|t| is_word(t, word));
    let opens = |i: usize| tokens.get(i) == Some(&Token::LParen);
    let mut out: Vec<Token> = Vec::with_capacity(tokens.len() + 2);
    let (mut depth, mut setup, mut i) = (0usize, false, 0);
    while i < tokens.len() {
        let token = &tokens[i];
        match token {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            Token::SemiColon => setup = false,
            _ => {}
        }
        if depth == 0 {
            if setup && VERBS.iter().any(|v| is_word(token, v)) {
                out.push(Token::SemiColon);
                setup = false;
            }
            let starts = matches!(out.last(), None | Some(Token::SemiColon));
            setup |= starts && (is(i, "set") || is(i, "declare"));
            if is(i, "option") && opens(i + 1) {
                i = closing(&tokens, i + 1) + 1;
                continue;
            }
        }
        out.push(token.clone());
        i += 1;
        if is_word(token, "delete") || is_word(token, "update") {
            // `limits_write` reads the TOP from the text.
            if is(i, "top") && opens(i + 1) {
                i = closing(&tokens, i + 1) + 1;
                i += usize::from(is(i, "percent"));
            }
            if is_word(token, "delete") {
                if is(i, "from") && is(i + 2, "from") {
                    // `DELETE FROM o FROM orders AS o`
                    i += 1;
                } else if !is(i, "from") && !has_from(&tokens[i..]) {
                    out.push(Token::make_keyword("FROM"));
                }
            }
        } else if (is_word(token, "next") || is_word(token, "first"))
            && let Some(Token::Word(w)) = tokens.get(i)
            && w.value.starts_with('@')
        {
            // `FETCH NEXT @n ROWS`
            out.push(Token::Placeholder(w.value.clone()));
            i += 1;
        }
    }
    out
}

/// Whether `DELETE x` goes on with `FROM`, as in `DELETE o FROM orders o`.
fn has_from(rest: &[Token]) -> bool {
    rest.iter()
        .take_while(|t| matches!(t, Token::Word(_) | Token::Period))
        .take_while(|t| !is_word(t, "where") && !is_word(t, "output"))
        .any(|t| is_word(t, "from"))
}

/// Whether the statement writes at most `TOP (n)` rows.
pub(crate) fn limits_write(sql: &str) -> bool {
    let Ok(tokens) = Tokenizer::new(&MsSqlDialect {}, sql).tokenize() else {
        return false;
    };
    let words: Vec<&Token> = tokens
        .iter()
        .filter(|t| !matches!(t, Token::Whitespace(_)))
        .collect();
    words
        .windows(2)
        .any(|w| (is_word(w[0], "delete") || is_word(w[0], "update")) && is_word(w[1], "top"))
}

/// How many different `@name` parameters or variables `sql` uses.
pub(crate) fn parameters(sql: &str) -> usize {
    let Ok(tokens) = Tokenizer::new(&MsSqlDialect {}, sql).tokenize() else {
        return 0;
    };
    let names: std::collections::HashSet<_> = tokens
        .iter()
        .filter_map(|t| match t {
            Token::Word(w) if is_parameter(w) => Some(w.value.to_lowercase()),
            _ => None,
        })
        .collect();
    names.len()
}

/// `@name`, but not a server value such as `@@rowcount`.
pub(crate) fn is_parameter(word: &Word) -> bool {
    word.quote_style.is_none() && word.value.starts_with('@') && !word.value.starts_with("@@")
}

/// The fingerprint from its first real statement on, after any `SET` or `DECLARE`.
pub(crate) fn verb(fingerprint: &str) -> &str {
    if !fingerprint.starts_with("set ") && !fingerprint.starts_with("declare ") {
        return fingerprint;
    }
    let (mut depth, mut at) = (0i32, 0);
    for word in fingerprint.split(' ') {
        if depth == 0 && VERBS.contains(&word) {
            return &fingerprint[at..];
        }
        depth += word.matches('(').count() as i32 - word.matches(')').count() as i32;
        at += word.len() + 1;
    }
    fingerprint
}

fn is_word(token: &Token, word: &str) -> bool {
    matches!(token, Token::Word(w) if w.quote_style.is_none() && w.value.eq_ignore_ascii_case(word))
}

/// The index of the parenthesis that closes the one at `open`.
fn closing(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::LParen => depth += 1,
            Token::RParen => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return i;
        }
    }
    tokens.len()
}
