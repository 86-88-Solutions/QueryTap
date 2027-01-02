//! Writes captured parameter values into statements.

use crate::param_name;

/// Replaces the `@name` parameters of a T-SQL statement with their values. `names` are the entries
/// of [`crate::QueryEvent::param_names`]. Also says whether every parameter had a value.
pub fn inline_named(sql: &str, params: &[Option<String>], names: &[String]) -> (String, bool) {
    let b = sql.as_bytes();
    // `EXEC p @id = @id OUTPUT` names the procedure's own parameter first.
    let call = b.get(..5).is_some_and(|w| w.eq_ignore_ascii_case(b"exec "));
    let past = |from: usize, end: &str| sql[from..].find(end).map_or(b.len(), |n| from + n);
    // Variables of the statement's own are no parameters.
    let declares = sql.to_ascii_lowercase().contains("declare");
    let mut complete = true;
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
                let assigned = sql[i..].trim_start().starts_with('=');
                let Some((value, declared)) = value else {
                    complete &= declares || assigned || sql[start..].starts_with("@@");
                    continue;
                };
                if call && assigned {
                    continue;
                }
                if value.as_deref().is_some_and(|v| v.starts_with("/* table")) {
                    complete = false;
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
    (out, complete)
}

/// A captured value as SQL: a number stays bare, anything else is quoted.
pub fn literal(value: Option<&str>) -> String {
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

#[cfg(test)]
mod tests {
    use super::inline_named;

    #[test]
    fn says_whether_every_parameter_had_a_value() {
        let names = ["@id".to_owned(), "@rows".to_owned()];
        let params = [Some("5".to_owned()), Some("/* table, 2 rows */".to_owned())];
        let inline = |sql| inline_named(sql, &params, &names);
        assert_eq!(
            inline("select @@rowcount from t where id = @ID"),
            ("select @@rowcount from t where id = 5".to_owned(), true)
        );
        assert!(inline("DECLARE @n int = 1; select @n, @id").1);
        assert!(inline("EXEC p @id = @id, @other = 1").1);
        assert!(!inline("select @other").1);
        assert!(!inline("EXEC p @rows = @rows").1);
    }
}
