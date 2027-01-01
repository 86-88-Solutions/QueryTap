//! SQL Server data types: how each value is laid out on the wire, and its text form.

use super::packet::{Reader, Res, bad, utf16};

const GUID: u8 = 0x24;
const DATE: u8 = 0x28;
const TIME: u8 = 0x29;
const DATETIME2: u8 = 0x2A;
const DATETIMEOFFSET: u8 = 0x2B;
const VARIANT: u8 = 0x62;
const NTEXT: u8 = 0x63;
const FLOATN: u8 = 0x6D;
const MONEYN: u8 = 0x6E;
const DATETIMEN: u8 = 0x6F;
const NVARCHAR: u8 = 0xE7;
const NCHAR: u8 = 0xEF;
const UDT: u8 = 0xF0;
const XML: u8 = 0xF1;
pub const TABLE: u8 = 0xF3;
const JSON: u8 = 0xF4;

const NULL_16: u16 = 0xFFFF;
const NULL_32: u32 = 0xFFFF_FFFF;
const NULL_64: u64 = u64::MAX;
const UTF8_COLLATION: u32 = 1 << 26;
/// Days from 0001-01-01 to 1900-01-01.
const DAYS_TO_1900: i64 = 693_595;

/// How a value's length is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Size {
    Fixed(usize),
    /// One byte. Zero is NULL.
    Short,
    /// Two bytes.
    Long,
    /// Four bytes. Zero is NULL.
    Variant,
    /// `text`, `ntext` and `image`: four bytes, after a text pointer in rows.
    Text,
    /// Chunks: the `max` types, `xml`, `json` and CLR types.
    Chunked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Type {
    kind: u8,
    size: Size,
    scale: u8,
    utf8: bool,
}

/// Where a type is described. The layouts differ in places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Request,
    Response,
}

/// A value too long to wait for in one piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Large {
    /// This many bytes left.
    Bytes(usize),
    /// Chunks, with this many bytes left in the current one.
    Chunks(usize),
}

/// What comes first when reading a value from a row.
pub enum Value<'a> {
    Whole(Option<&'a [u8]>),
    Large(Large),
}

impl Type {
    pub fn parse(r: &mut Reader, place: Place) -> Res<Self> {
        let kind = r.u8()?;
        let mut scale = 0;
        let mut utf8 = false;
        let mut collation = |r: &mut Reader| -> Res<()> {
            utf8 = r.u32()? & UTF8_COLLATION != 0;
            r.u8()?;
            Ok(())
        };
        let size = match kind {
            0x1F => Size::Fixed(0),
            0x30 | 0x32 => Size::Fixed(1),
            0x34 => Size::Fixed(2),
            0x38 | 0x3A | 0x3B | 0x7A => Size::Fixed(4),
            0x3C | 0x3D | 0x3E | 0x7F => Size::Fixed(8),
            GUID | 0x25 | 0x26 | 0x27 | 0x2D | 0x2F | 0x68 | FLOATN | MONEYN | DATETIMEN => {
                r.u8()?;
                Size::Short
            }
            // decimal and numeric
            0x37 | 0x3F | 0x6A | 0x6C => {
                r.bytes(2)?;
                scale = r.u8()?;
                Size::Short
            }
            DATE => Size::Short,
            TIME | DATETIME2 | DATETIMEOFFSET => {
                scale = r.u8()?;
                Size::Short
            }
            // binary, varbinary, char, varchar, nvarchar and nchar
            0xAD | 0xA5 | 0xA7 | 0xAF | NVARCHAR | NCHAR => {
                let max = r.u16()?;
                if !matches!(kind, 0xAD | 0xA5) {
                    collation(r)?;
                }
                if max == NULL_16 {
                    Size::Chunked
                } else {
                    Size::Long
                }
            }
            // image, text and ntext
            0x22 | 0x23 | NTEXT => {
                r.u32()?;
                if kind != 0x22 {
                    collation(r)?;
                }
                Size::Text
            }
            VARIANT => {
                r.u32()?;
                Size::Variant
            }
            XML => {
                if r.u8()? != 0 {
                    r.short_text()?;
                    r.short_text()?;
                    r.long_text()?;
                }
                Size::Chunked
            }
            JSON => Size::Chunked,
            // vector
            0xF5 => {
                r.bytes(3)?;
                Size::Long
            }
            UDT => {
                if place == Place::Response {
                    r.u16()?;
                }
                for _ in 0..3 {
                    r.short_text()?;
                }
                if place == Place::Response {
                    r.long_text()?;
                }
                Size::Chunked
            }
            other => return bad(format!("unknown data type 0x{other:02x}")),
        };
        Ok(Self {
            kind,
            size,
            scale,
            utf8,
        })
    }

    /// The type of a text value, close enough to write it as a literal.
    pub fn text_type(self) -> Option<&'static str> {
        match self.kind {
            NVARCHAR | NCHAR | NTEXT => Some("nvarchar"),
            0x27 | 0x2F | 0xA7 | 0xAF | 0x23 => Some("varchar"),
            _ => None,
        }
    }

    /// Whether the column description ends with a table name.
    pub fn names_table(self) -> bool {
        self.size == Size::Text
    }

    /// Starts reading a value from a row. A large value is left for the caller to stream.
    pub fn start<'a>(self, r: &mut Reader<'a>) -> Res<Value<'a>> {
        Ok(match self.size {
            Size::Text => {
                let pointer = r.u8()?;
                if pointer == 0 {
                    return Ok(Value::Whole(None));
                }
                r.bytes(usize::from(pointer) + 8)?;
                Value::Large(Large::Bytes(r.u32()? as usize))
            }
            Size::Chunked => match r.u64()? {
                NULL_64 => Value::Whole(None),
                _ => Value::Large(Large::Chunks(0)),
            },
            _ => Value::Whole(self.small(r)?),
        })
    }

    fn small<'a>(self, r: &mut Reader<'a>) -> Res<Option<&'a [u8]>> {
        let len = match self.size {
            Size::Fixed(n) => n,
            Size::Short => match r.u8()? {
                0 => return Ok(None),
                n => n.into(),
            },
            Size::Long => match r.u16()? {
                NULL_16 => return Ok(None),
                n => n.into(),
            },
            _ => match r.u32()? {
                0 => return Ok(None),
                n => n as usize,
            },
        };
        r.bytes(len).map(Some)
    }

    /// The text of a value in a request.
    pub fn request_value(self, r: &mut Reader) -> Res<Option<String>> {
        let whole = match self.size {
            Size::Text => match r.u32()? {
                NULL_32 => None,
                n => Some(r.bytes(n as usize)?),
            },
            Size::Chunked => {
                if r.u64()? == NULL_64 {
                    return Ok(None);
                }
                let mut data = Vec::new();
                loop {
                    match r.u32()? {
                        0 => return Ok(Some(self.text(&data))),
                        n => data.extend_from_slice(r.bytes(n as usize)?),
                    }
                }
            }
            _ => self.small(r)?,
        };
        Ok(whole.map(|b| self.text(b)))
    }

    /// The text of a value's bytes, close to how SQL Server converts it to a string.
    pub fn text(self, b: &[u8]) -> String {
        self.try_text(b).unwrap_or_else(|| hex(b))
    }

    fn try_text(self, b: &[u8]) -> Option<String> {
        Some(match self.kind {
            0x1F => String::new(),
            0x30 | 0x26 | 0x34 | 0x38 | 0x7F => integer(b)?.to_string(),
            0x32 | 0x68 => u8::from(*b.first()? != 0).to_string(),
            0x3B | 0x3E | FLOATN => match b.len() {
                4 => f32::from_le_bytes(b.try_into().ok()?).to_string(),
                _ => f64::from_le_bytes(b.try_into().ok()?).to_string(),
            },
            0x3C | 0x7A | MONEYN => {
                let units = match b.len() {
                    4 => i64::from(i32::from_le_bytes(b.try_into().ok()?)),
                    // The high half comes first.
                    _ => {
                        let high = i32::from_le_bytes(b.get(..4)?.try_into().ok()?);
                        let low = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?);
                        i64::from(high) << 32 | i64::from(low)
                    }
                };
                decimal(units < 0, units.unsigned_abs().into(), 4)
            }
            0x3A | 0x3D | DATETIMEN => match b.len() {
                4 => {
                    let days = u16::from_le_bytes([b[0], b[1]]);
                    let minutes = u16::from_le_bytes([b[2], b[3]]);
                    let day = date(DAYS_TO_1900 + i64::from(days))?;
                    format!("{day} {:02}:{:02}:00", minutes / 60, minutes % 60)
                }
                _ => {
                    let days = i32::from_le_bytes(b.get(..4)?.try_into().ok()?);
                    let ticks = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?);
                    // Ticks are 1/300 of a second.
                    let ms = (u64::from(ticks) * 10 + 1) / 3;
                    let day = date(DAYS_TO_1900 + i64::from(days))?;
                    format!("{day} {}", clock(ms, 3))
                }
            },
            DATE => date(little(b).try_into().ok()?)?,
            TIME => clock(little(b), self.scale),
            DATETIME2 => {
                let (time, day) = b.split_at(b.len().checked_sub(3)?);
                let day = date(little(day).try_into().ok()?)?;
                format!("{day} {}", clock(little(time), self.scale))
            }
            DATETIMEOFFSET => {
                let (time, rest) = b.split_at(b.len().checked_sub(5)?);
                let offset = i64::from(i16::from_le_bytes([rest[3], rest[4]]));
                // The wire has UTC. SQL Server shows local time and the offset.
                let unit = 10i64.pow(self.scale.min(7).into());
                let day = i64::try_from(little(&rest[..3])).ok()?;
                let units = i64::try_from(little(time)).ok()? + offset * 60 * unit;
                let per_day = 86_400 * unit;
                let day = date(day + units.div_euclid(per_day))?;
                let time = clock(units.rem_euclid(per_day).unsigned_abs(), self.scale);
                let sign = if offset < 0 { '-' } else { '+' };
                let offset = offset.abs();
                format!("{day} {time} {sign}{:02}:{:02}", offset / 60, offset % 60)
            }
            0x37 | 0x3F | 0x6A | 0x6C => {
                let (&sign, digits) = b.split_first()?;
                let mut wide = [0; 16];
                wide.get_mut(..digits.len())?.copy_from_slice(digits);
                decimal(sign == 0, u128::from_le_bytes(wide), self.scale)
            }
            GUID => {
                let b: &[u8; 16] = b.try_into().ok()?;
                let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
                let mut out = String::with_capacity(36);
                for (i, at) in order.into_iter().enumerate() {
                    if matches!(i, 4 | 6 | 8 | 10) {
                        out.push('-');
                    }
                    out.push_str(&format!("{:02X}", b[at]));
                }
                out
            }
            NVARCHAR | NCHAR | NTEXT | XML => {
                // XML starts with a byte order mark.
                utf16(b.strip_prefix(&[0xFF, 0xFE]).unwrap_or(b))
            }
            JSON => String::from_utf8_lossy(b).into_owned(),
            0x23 | 0x27 | 0x2F | 0xA7 | 0xAF => match std::str::from_utf8(b) {
                Ok(text) => text.to_owned(),
                Err(_) if self.utf8 => String::from_utf8_lossy(b).into_owned(),
                // Close enough for the Western code pages most databases use.
                Err(_) => b.iter().map(|&c| char::from(c)).collect(),
            },
            VARIANT => {
                let (&kind, rest) = b.split_first()?;
                let (&props, rest) = rest.split_first()?;
                let (props, data) = rest.split_at_checked(props.into())?;
                let scale = match kind {
                    TIME | DATETIME2 | DATETIMEOFFSET => *props.first()?,
                    0x6A | 0x6C => *props.get(1)?,
                    VARIANT => return None,
                    _ => 0,
                };
                let inner = Self {
                    kind,
                    scale,
                    ..self
                };
                return inner.try_text(data);
            }
            _ => return None,
        })
    }
}

fn little(b: &[u8]) -> u64 {
    b.iter().rev().fold(0, |n, &byte| n << 8 | u64::from(byte))
}

fn integer(b: &[u8]) -> Option<i64> {
    Some(match *b {
        [a] => a.into(),
        [a, b] => i16::from_le_bytes([a, b]).into(),
        [a, b, c, d] => i32::from_le_bytes([a, b, c, d]).into(),
        _ => i64::from_le_bytes(b.try_into().ok()?),
    })
}

fn decimal(negative: bool, digits: u128, scale: u8) -> String {
    let scale = usize::from(scale);
    let mut out = format!("{digits:0width$}", width = scale + 1);
    if scale > 0 {
        out.insert(out.len() - scale, '.');
    }
    if negative && digits != 0 {
        out.insert(0, '-');
    }
    out
}

/// A time of day from a count of 10^-`scale` seconds.
fn clock(units: u64, scale: u8) -> String {
    let scale = scale.min(7);
    let unit = 10u64.pow(scale.into());
    let (seconds, part) = (units / unit, units % unit);
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match scale {
        0 => format!("{h:02}:{m:02}:{s:02}"),
        _ => format!("{h:02}:{m:02}:{s:02}.{part:0width$}", width = scale.into()),
    }
}

/// A date from the days since 0001-01-01.
fn date(days: i64) -> Option<String> {
    if !(0..=3_652_058).contains(&days) {
        return None;
    }
    // Civil from days, with years that start in March.
    let z = days + 306;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(2 + b.len() * 2);
    out.push_str("0x");
    for byte in b {
        let _ = write!(out, "{byte:02X}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8]) -> Option<String> {
        let mut r = Reader(bytes);
        let kind = Type::parse(&mut r, Place::Request).unwrap();
        let value = kind.request_value(&mut r).unwrap();
        assert!(r.0.is_empty(), "bytes left over");
        value
    }

    #[test]
    fn dates() {
        assert_eq!(date(0).unwrap(), "0001-01-01");
        assert_eq!(date(DAYS_TO_1900).unwrap(), "1900-01-01");
        assert_eq!(date(DAYS_TO_1900 + 36_583).unwrap(), "2000-02-29");
        assert_eq!(date(3_652_058).unwrap(), "9999-12-31");
        assert_eq!(date(3_652_059), None);
    }

    #[test]
    fn numbers() {
        assert_eq!(read(&[0x26, 4, 4, 0xFE, 0xFF, 0xFF, 0xFF]).unwrap(), "-2");
        assert_eq!(read(&[0x26, 1, 1, 200]).unwrap(), "200");
        assert_eq!(read(&[0x26, 4, 0]), None);
        assert_eq!(read(&[0x68, 1, 1, 1]).unwrap(), "1");
        // decimal(9, 2) -0.05
        assert_eq!(read(&[0x6A, 5, 9, 2, 5, 0, 5, 0, 0, 0]).unwrap(), "-0.05");
        // money -1.0000
        let money = (-10_000i64).to_le_bytes();
        let mut wire = vec![0x6E, 8, 8];
        wire.extend_from_slice(&money[4..]);
        wire.extend_from_slice(&money[..4]);
        assert_eq!(read(&wire).unwrap(), "-1.0000");
    }

    #[test]
    fn times() {
        // datetime 1900-01-02 00:00:01.007 (302 ticks)
        let wire = [0x6F, 8, 8, 1, 0, 0, 0, 46, 1, 0, 0];
        assert_eq!(read(&wire).unwrap(), "1900-01-02 00:00:01.007");
        // time(0) 01:02:03
        assert_eq!(read(&[0x29, 0, 3, 0x8B, 0x0E, 0]).unwrap(), "01:02:03");
        // datetimeoffset(0): 23:30 UTC on 0001-01-01 is 00:30 the next day at +01:00
        let units = (23 * 3600 + 30 * 60u32).to_le_bytes();
        let wire = [0x2B, 0, 8, units[0], units[1], units[2], 0, 0, 0, 60, 0];
        assert_eq!(read(&wire).unwrap(), "0001-01-02 00:30:00 +01:00");
    }

    #[test]
    fn chunked_text() {
        let mut wire = vec![NVARCHAR, 0xFF, 0xFF, 0, 0, 0, 0, 0];
        wire.extend_from_slice(&(u64::MAX - 1).to_le_bytes());
        for part in [&b"a\0"[..], b"b\0c\0"] {
            wire.extend_from_slice(&(part.len() as u32).to_le_bytes());
            wire.extend_from_slice(part);
        }
        wire.extend_from_slice(&[0; 4]);
        assert_eq!(read(&wire).unwrap(), "abc");
        wire.truncate(8);
        wire.extend_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(read(&wire), None);
    }

    #[test]
    fn unreadable_values_show_as_hex() {
        assert_eq!(read(&[0xA5, 8, 0, 2, 0, 0xAB, 1]).unwrap(), "0xAB01");
        // A decimal wider than any SQL Server sends.
        let mut wire = vec![0x6A, 18, 9, 2, 18];
        wire.extend_from_slice(&[1; 18]);
        assert!(read(&wire).unwrap().starts_with("0x"));
    }
}
