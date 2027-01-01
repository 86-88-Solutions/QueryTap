//! Remote procedure calls, the requests drivers use for parameters.

use super::packet::{Reader, Res, Stop, bad};
use super::types::{Place, TABLE, Type};

const BY_REFERENCE: u8 = 0x01;
const ENCRYPTED: u8 = 0x08;
const NO_COUNT: u16 = 0xFFFF;

/// The procedures drivers call by number.
const NAMES: [&str; 16] = [
    "",
    "sp_cursor",
    "sp_cursoropen",
    "sp_cursorprepare",
    "sp_cursorexecute",
    "sp_cursorprepexec",
    "sp_cursorunprepare",
    "sp_cursorfetch",
    "sp_cursoroption",
    "sp_cursorclose",
    "sp_executesql",
    "sp_prepare",
    "sp_execute",
    "sp_prepexec",
    "sp_prepexecrpc",
    "sp_unprepare",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Param {
    /// With its `@`, or empty when the client passed it by position.
    pub name: String,
    pub value: Option<String>,
    pub output: bool,
    /// `varchar` or `nvarchar`, for text.
    pub text_type: Option<&'static str>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Call {
    pub name: String,
    pub params: Vec<Param>,
}

/// The calls of one request. With `complete` unset the end is missing, and reading stops there.
pub fn calls(data: &[u8], complete: bool) -> Res<Vec<Call>> {
    let mut out = Vec::new();
    let mut r = Reader(data);
    while !r.0.is_empty() {
        let mut call = Call::default();
        let result = read(&mut r, &mut call);
        out.push(call);
        match result {
            Err(Stop::Short) if !complete => break,
            result => result?,
        }
    }
    Ok(out)
}

fn read(r: &mut Reader, call: &mut Call) -> Res<()> {
    call.name = match r.u16()? {
        0xFFFF => {
            let id = r.u16()?;
            match NAMES.get(usize::from(id)) {
                Some(name) => (*name).into(),
                None => return bad(format!("unknown procedure number {id}")),
            }
        }
        n => super::packet::utf16(r.bytes(usize::from(n) * 2)?),
    };
    r.u16()?;
    loop {
        // The next call starts after a separator, which is longer than any parameter name.
        match r.0.first() {
            None => return Ok(()),
            Some(0xFE | 0xFF) => {
                r.u8()?;
                return Ok(());
            }
            Some(_) => {}
        }
        let name = r.short_text()?;
        let flags = r.u8()?;
        let mut text_type = None;
        let value = if r.0.first() == Some(&TABLE) {
            r.u8()?;
            Some(table(r)?)
        } else {
            let kind = Type::parse(r, Place::Request)?;
            text_type = kind.text_type();
            kind.request_value(r)?
        };
        if flags & ENCRYPTED != 0 {
            Type::parse(r, Place::Request)?;
            if r.u8()? == 0 {
                r.short_text()?;
            }
            r.bytes(1 + 4 + 4 + 4 + 8 + 1)?;
        }
        call.params.push(Param {
            name,
            value,
            output: flags & BY_REFERENCE != 0,
            text_type,
        });
    }
}

/// Skips a table value and says how many rows it has.
fn table(r: &mut Reader) -> Res<String> {
    for _ in 0..3 {
        r.short_text()?;
    }
    let mut columns = Vec::new();
    match r.u16()? {
        NO_COUNT => {}
        n => {
            for _ in 0..n {
                r.u32()?;
                let flags = r.u16()?;
                let kind = Type::parse(r, Place::Request)?;
                r.short_text()?;
                // Columns that take their default send no value.
                if flags & 0x0200 == 0 {
                    columns.push(kind);
                }
            }
        }
    }
    let mut rows = 0u64;
    loop {
        match r.u8()? {
            0x00 => break,
            0x10 => {
                let n = r.u16()?;
                r.bytes(usize::from(n) * 3)?;
            }
            0x11 => {
                let n = r.u16()?;
                r.bytes(usize::from(n) * 2)?;
            }
            other => return bad(format!("unexpected table token 0x{other:02x}")),
        }
    }
    loop {
        match r.u8()? {
            0x00 => break,
            0x01 => {
                for kind in &columns {
                    kind.request_value(r)?;
                }
                rows += 1;
            }
            other => return bad(format!("unexpected table token 0x{other:02x}")),
        }
    }
    Ok(format!("/* table, {rows} rows */"))
}

/// The names in a parameter declaration such as `@id int, @price decimal(9, 2)`.
pub fn declared(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (i, c) in text.char_indices().chain([(text.len(), ',')]) {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 || i == text.len() => {
                if let Some(name) = text[start..i].split_whitespace().next() {
                    names.push(name.to_owned());
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn int(name: &str, flags: u8, n: i32) -> Vec<u8> {
        let mut out = vec![name.len() as u8];
        out.extend(text(name));
        out.extend_from_slice(&[flags, 0x26, 4, 4]);
        out.extend_from_slice(&n.to_le_bytes());
        out
    }

    #[test]
    fn reads_batched_calls() {
        let mut wire = vec![0xFF, 0xFF, 12, 0, 0, 0];
        wire.extend(int("", 0, 7));
        wire.extend(int("", 0, 1));
        wire.push(0xFF);
        wire.extend_from_slice(&[5, 0]);
        wire.extend(text("dbo.p"));
        wire.extend_from_slice(&[0, 0]);
        wire.extend(int("@id", 1, 2));
        let got = calls(&wire, true).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].name, "sp_execute");
        assert_eq!(got[0].params[1].value.as_deref(), Some("1"));
        assert_eq!(got[1].name, "dbo.p");
        assert_eq!(got[1].params[0].name, "@id");
        assert!(got[1].params[0].output);

        assert!(calls(&wire[..wire.len() - 1], true).is_err());
        let cut = calls(&wire[..wire.len() - 1], false).unwrap();
        assert_eq!(cut[1].name, "dbo.p");
        assert!(cut[1].params.is_empty());
    }

    #[test]
    fn counts_table_rows() {
        // One int column, two rows, then a plain parameter.
        let mut wire = vec![1, 0];
        wire.extend(text("p"));
        wire.extend_from_slice(&[0, 0]);
        wire.extend_from_slice(&[0, 0, TABLE, 0, 0, 0, 1, 0]);
        wire.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x26, 4, 0, 0]);
        wire.extend_from_slice(&[1, 4, 1, 0, 0, 0, 1, 0, 0]);
        wire.extend(int("@n", 0, 3));
        let got = calls(&wire, true).unwrap();
        assert_eq!(
            got[0].params[0].value.as_deref(),
            Some("/* table, 2 rows */")
        );
        assert_eq!(got[0].params[1].value.as_deref(), Some("3"));
    }

    #[test]
    fn declared_names() {
        assert_eq!(
            declared("@id int,@price decimal(9, 2), @n nvarchar(4000) output"),
            ["@id", "@price", "@n"]
        );
        assert!(declared("").is_empty());
    }
}
