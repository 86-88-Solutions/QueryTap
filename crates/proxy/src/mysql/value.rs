//! Text and binary protocol values rendered as text.

use std::fmt::Write;

use super::packet::Reader;
use super::session::Column;
use crate::pg::DecodeError;

const MAX_CHARS: usize = 4096;
const MAX_BINARY_BYTES: usize = 64;

/// One value in the binary protocol, as sent in `COM_STMT_EXECUTE` and binary result rows.
pub fn binary(r: &mut Reader, kind: u8, unsigned: bool) -> Result<String, DecodeError> {
    Ok(match kind {
        // TINY
        0x01 => {
            let v = r.u8()?;
            if unsigned {
                v.to_string()
            } else {
                (v as i8).to_string()
            }
        }
        // SHORT, YEAR
        0x02 | 0x0D => {
            let v = r.u16()?;
            if unsigned || kind == 0x0D {
                v.to_string()
            } else {
                (v as i16).to_string()
            }
        }
        // LONG, INT24
        0x03 | 0x09 => {
            let v = r.u32()?;
            if unsigned {
                v.to_string()
            } else {
                (v as i32).to_string()
            }
        }
        // LONGLONG
        0x08 => {
            let v = r.u64()?;
            if unsigned {
                v.to_string()
            } else {
                (v as i64).to_string()
            }
        }
        0x04 => f32::from_bits(r.u32()?).to_string(),
        0x05 => f64::from_bits(r.u64()?).to_string(),
        0x06 => "NULL".into(),
        // TIMESTAMP, DATE, DATETIME
        0x07 | 0x0A | 0x0C => {
            let len = r.u8()?;
            let mut d = Reader(r.bytes(len.into())?);
            let (y, m, day) = if len >= 4 {
                (d.u16()?, d.u8()?, d.u8()?)
            } else {
                (0, 0, 0)
            };
            let mut s = format!("{y:04}-{m:02}-{day:02}");
            if kind != 0x0A {
                let (h, min, sec) = if len >= 7 {
                    (d.u8()?, d.u8()?, d.u8()?)
                } else {
                    (0, 0, 0)
                };
                let _ = write!(s, " {h:02}:{min:02}:{sec:02}");
                if len >= 11 {
                    let _ = write!(s, ".{:06}", d.u32()?);
                }
            }
            s
        }
        // TIME
        0x0B => {
            let len = r.u8()?;
            let mut d = Reader(r.bytes(len.into())?);
            if len < 8 {
                "00:00:00".into()
            } else {
                let negative = d.u8()? == 1;
                let days = d.u32()?;
                let (h, m, s) = (d.u8()?, d.u8()?, d.u8()?);
                let hours = u64::from(days) * 24 + u64::from(h);
                let mut out = format!(
                    "{}{hours:02}:{m:02}:{s:02}",
                    if negative { "-" } else { "" }
                );
                if len >= 12 {
                    let _ = write!(out, ".{:06}", d.u32()?);
                }
                out
            }
        }
        // BIT, TINY/MEDIUM/LONG BLOB, BLOB, GEOMETRY: may be binary.
        0x10 | 0xF9..=0xFC | 0xFF => bytes(r.lenenc_bytes()?.unwrap_or_default()),
        // DECIMAL, VARCHAR, JSON, NEWDECIMAL, ENUM, SET, VAR_STRING, STRING and anything else
        // sent as a length-encoded string.
        _ => text(r.lenenc_bytes()?.unwrap_or_default()),
    })
}

/// A text protocol result row.
pub fn text_row(payload: &[u8], columns: usize) -> Result<Vec<Option<String>>, DecodeError> {
    let mut r = Reader(payload);
    let mut row = Vec::with_capacity(columns);
    while !r.is_empty() {
        row.push(r.lenenc_bytes()?.map(text));
    }
    Ok(row)
}

/// A binary protocol result row: a 0x00 header, a NULL bitmap offset by two bits, then values.
pub fn binary_row(payload: &[u8], columns: &[Column]) -> Result<Vec<Option<String>>, DecodeError> {
    let mut r = Reader(payload);
    r.u8()?;
    let nulls = r.bytes((columns.len() + 9) / 8)?;
    columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let bit = i + 2;
            if nulls[bit / 8] & (1 << (bit % 8)) != 0 {
                Ok(None)
            } else {
                binary(&mut r, c.kind, c.unsigned).map(Some)
            }
        })
        .collect()
}

pub fn text(value: &[u8]) -> String {
    let s = String::from_utf8_lossy(value);
    match s.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => format!("{}…", &s[..end]),
        None => s.into_owned(),
    }
}

/// UTF-8 text as is, anything else as hex.
fn bytes(value: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(value)
        && !s.chars().any(|c| c.is_control() && !c.is_whitespace())
    {
        return text(value);
    }
    let mut s = String::from("0x");
    for b in value.iter().take(MAX_BINARY_BYTES) {
        let _ = write!(s, "{b:02x}");
    }
    if value.len() > MAX_BINARY_BYTES {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(kind: u8, unsigned: bool, data: &[u8]) -> String {
        binary(&mut Reader(data), kind, unsigned).unwrap()
    }

    #[test]
    fn renders_numbers() {
        assert_eq!(one(0x01, false, &[0xFF]), "-1");
        assert_eq!(one(0x01, true, &[0xFF]), "255");
        assert_eq!(one(0x03, false, &(-7i32).to_le_bytes()), "-7");
        assert_eq!(
            one(0x08, true, &u64::MAX.to_le_bytes()),
            u64::MAX.to_string()
        );
        assert_eq!(one(0x05, false, &1.5f64.to_le_bytes()), "1.5");
    }

    #[test]
    fn renders_dates_and_times() {
        let mut dt = vec![11];
        dt.extend_from_slice(&2026u16.to_le_bytes());
        dt.extend_from_slice(&[12, 9, 8, 7, 6]);
        dt.extend_from_slice(&5u32.to_le_bytes());
        assert_eq!(one(0x0C, false, &dt), "2026-12-09 08:07:06.000005");
        assert_eq!(one(0x0A, false, &[4, 0xEA, 0x07, 1, 2]), "2026-01-02");
        assert_eq!(one(0x0C, false, &[0]), "0000-00-00 00:00:00");
        let mut time = vec![8, 1];
        time.extend_from_slice(&1u32.to_le_bytes());
        time.extend_from_slice(&[2, 3, 4]);
        assert_eq!(one(0x0B, false, &time), "-26:03:04");
    }

    #[test]
    fn renders_strings_and_blobs() {
        assert_eq!(one(0xFD, false, b"\x05hello"), "hello");
        assert_eq!(one(0xFC, false, b"\x02\x00\x01"), "0x0001");
    }

    #[test]
    fn reads_rows() {
        assert_eq!(
            text_row(b"\x011\xFB\x02ab", 3).unwrap(),
            vec![Some("1".into()), None, Some("ab".into())]
        );
        let columns = [
            Column {
                name: "id".into(),
                kind: 0x03,
                unsigned: false,
            },
            Column {
                name: "note".into(),
                kind: 0xFD,
                unsigned: false,
            },
        ];
        // Second column NULL: bit 3 of the bitmap.
        let mut row = vec![0x00, 0b0000_1000];
        row.extend_from_slice(&9i32.to_le_bytes());
        assert_eq!(
            binary_row(&row, &columns).unwrap(),
            vec![Some("9".into()), None]
        );
    }
}
