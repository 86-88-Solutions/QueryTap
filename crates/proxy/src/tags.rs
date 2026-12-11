//! Request tags that applications append to SQL as block comments, such as
//! `/*route='%2Forders',action='show'*/`. Keys and values are URL-encoded.

use std::ops::Range;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub key: String,
    pub value: String,
}

/// The tags in every tag comment of the statement, in order of appearance.
pub fn parse_tags(sql: &str) -> Vec<Tag> {
    scan(sql).into_iter().map(|(tag, _)| tag).collect()
}

/// Replaces the value of each tag for which `hide` returns true.
pub(crate) fn mask_tags(sql: &str, hide: impl Fn(&str) -> bool, mask: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut at = 0;
    for (tag, span) in scan(sql) {
        if hide(&tag.value) {
            out.push_str(&sql[at..span.start]);
            out.push_str(mask);
            at = span.end;
        }
    }
    out.push_str(&sql[at..]);
    out
}

/// Tags with the byte range of their raw value, skipping comments that are not tag lists.
fn scan(sql: &str) -> Vec<(Tag, Range<usize>)> {
    let b = sql.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            q @ (b'\'' | b'"') => {
                i += 1;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                i += 1;
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let start = i + 2;
                let end = sql[start..].find("*/").map_or(b.len(), |e| start + e);
                found.extend(entries(sql, start..end).unwrap_or_default());
                i = end + 2;
            }
            _ => i += 1,
        }
    }
    found
}

/// Parses `key='value',key='value'`; `None` when the comment has any other shape.
fn entries(sql: &str, body: Range<usize>) -> Option<Vec<(Tag, Range<usize>)>> {
    let mut out = Vec::new();
    let mut rest = body.start;
    let trimmed_end = body.start + sql[body.clone()].trim_end().len();
    rest += sql[body.clone()].len() - sql[body.clone()].trim_start().len();
    while rest < trimmed_end {
        let eq = rest + sql[rest..trimmed_end].find("='")?;
        let value_start = eq + 2;
        let value_end = value_start + sql[value_start..trimmed_end].find('\'')?;
        let key = sql[rest..eq].trim();
        if key.is_empty() || key.contains(|c: char| c.is_whitespace() || c == ',') {
            return None;
        }
        out.push((
            Tag {
                key: decode(key),
                value: decode(&sql[value_start..value_end]),
            },
            value_start..value_end,
        ));
        rest = value_end + 1;
        if rest < trimmed_end {
            if sql.as_bytes()[rest] != b',' {
                return None;
            }
            rest += 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| {
                s.get(i + 1..i + 3)
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            })
            .flatten();
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(sql: &str) -> Vec<(String, String)> {
        parse_tags(sql)
            .into_iter()
            .map(|t| (t.key, t.value))
            .collect()
    }

    #[test]
    fn parses_and_decodes_trailing_tags() {
        let sql = "select 1 /*action='show',route='%2Forders%2F%3Aid',traceparent='00-abc-01'*/";
        assert_eq!(
            pairs(sql),
            [
                ("action".into(), "show".into()),
                ("route".into(), "/orders/:id".into()),
                ("traceparent".into(), "00-abc-01".into()),
            ]
        );
    }

    #[test]
    fn reads_leading_comments_and_spaced_lists() {
        assert_eq!(
            pairs("/* a='1', b='2' */ select 1;"),
            [("a".into(), "1".into()), ("b".into(), "2".into())]
        );
        assert_eq!(pairs("/*k='%E2%9C%93 %zz'*/ select 1")[0].1, "✓ %zz");
    }

    #[test]
    fn ignores_other_comments_and_quoted_text() {
        assert!(pairs("select 1 /* just a note */").is_empty());
        assert!(pairs("select '/*a=''b''*/' -- /*a='b'*/\n from t").is_empty());
        assert!(pairs("select 1 /*a='1' junk*/").is_empty());
        assert!(pairs("select 1 /*a='1").is_empty());
    }

    #[test]
    fn masks_selected_values_only() {
        let sql = "select 1 /*a='x%20y',b='keep'*/";
        assert_eq!(
            mask_tags(sql, |v| v.starts_with('x'), "***"),
            "select 1 /*a='***',b='keep'*/"
        );
    }
}
