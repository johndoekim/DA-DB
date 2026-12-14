//! 표 칸에 PostgreSQL 출력 글 그대로 보이는 타입: 하드웨어 주소, 비트 문자열, WAL 위치, 기하 타입, `tsvector`(#75).
//!
//! 이진 형식은 PostgreSQL 함수 `macaddr_send`, `macaddr8_send`, `bit_send`, `pg_lsn_send`, `point_send` 등과
//! `tsvectorsend`다. 글은 같은 타입의 `*_out`과 같게 만든다. 값은 [`Value::Other`](dadb_core::Value::Other)로
//! 두어 고칠 때도 서버가 그 글을 타입으로 바꾼다.

use std::fmt::Write as _;

use dadb_core::display_float;

use super::DecodeError;

/// 글로 보이는 타입.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shown {
    MacAddr,
    MacAddr8,
    /// `bit`, `varbit`. 이진 형식이 같다.
    Bits,
    Lsn,
    Point,
    Line,
    Lseg,
    Box,
    Path,
    Polygon,
    Circle,
    TsVector,
}

impl Shown {
    fn type_name(self) -> &'static str {
        match self {
            Self::MacAddr => "macaddr",
            Self::MacAddr8 => "macaddr8",
            Self::Bits => "bit",
            Self::Lsn => "pg_lsn",
            Self::Point => "point",
            Self::Line => "line",
            Self::Lseg => "lseg",
            Self::Box => "box",
            Self::Path => "path",
            Self::Polygon => "polygon",
            Self::Circle => "circle",
            Self::TsVector => "tsvector",
        }
    }

    pub(crate) fn decode(self, raw: &[u8]) -> Result<Box<str>, DecodeError> {
        let mut reader = Reader {
            raw,
            type_name: self.type_name(),
        };
        let mut out = String::new();
        match self {
            Self::MacAddr => write_hex_bytes(&mut out, &reader.take::<6>()?),
            Self::MacAddr8 => write_hex_bytes(&mut out, &reader.take::<8>()?),
            Self::Bits => write_bits(&mut out, &mut reader)?,
            Self::Lsn => {
                let lsn = u64::from_be_bytes(reader.take()?);
                // `pg_lsn_out`: 위 32비트와 아래 32비트를 `%X/%X`로 쓴다.
                let _ = write!(out, "{:X}/{:X}", lsn >> 32, lsn & 0xFFFF_FFFF);
            }
            Self::Point => write_point(&mut out, &mut reader)?,
            Self::Line => {
                let [a, b, c] = [reader.f64()?, reader.f64()?, reader.f64()?];
                let _ = write!(
                    out,
                    "{{{},{},{}}}",
                    display_float(a),
                    display_float(b),
                    display_float(c)
                );
            }
            Self::Lseg => {
                out.push('[');
                write_point(&mut out, &mut reader)?;
                out.push(',');
                write_point(&mut out, &mut reader)?;
                out.push(']');
            }
            Self::Box => {
                // 서버는 위 오른쪽 꼭짓점을 먼저 보낸다. 출력도 그 차례다.
                write_point(&mut out, &mut reader)?;
                out.push(',');
                write_point(&mut out, &mut reader)?;
            }
            Self::Path => {
                let closed = reader.u8()? != 0;
                let (open, close) = if closed { ('(', ')') } else { ('[', ']') };
                write_points(&mut out, &mut reader, open, close)?;
            }
            Self::Polygon => write_points(&mut out, &mut reader, '(', ')')?,
            Self::Circle => {
                out.push('<');
                write_point(&mut out, &mut reader)?;
                let _ = write!(out, ",{}>", display_float(reader.f64()?));
            }
            Self::TsVector => write_tsvector(&mut out, &mut reader)?,
        }
        reader.finish()?;
        Ok(out.into())
    }
}

/// 바이트를 앞에서부터 읽는다. 모자라면 그 타입의 `Malformed`다.
struct Reader<'a> {
    raw: &'a [u8],
    type_name: &'static str,
}

impl<'a> Reader<'a> {
    const fn malformed(&self) -> DecodeError {
        DecodeError::Malformed {
            type_name: self.type_name,
        }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let (head, rest) = self.raw.split_first_chunk::<N>().ok_or(self.malformed())?;
        self.raw = rest;
        Ok(*head)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        self.take::<1>().map(|[byte]| byte)
    }

    fn u16(&mut self) -> Result<u16, DecodeError> {
        self.take().map(u16::from_be_bytes)
    }

    /// 0 이상의 수(점 수, 비트 수, 어휘 수).
    fn count(&mut self) -> Result<usize, DecodeError> {
        let count = i32::from_be_bytes(self.take()?);
        usize::try_from(count).map_err(|_| self.malformed())
    }

    fn f64(&mut self) -> Result<f64, DecodeError> {
        self.take().map(f64::from_be_bytes)
    }

    fn bytes(&mut self, len: usize) -> Result<&'a [u8], DecodeError> {
        let (head, rest) = self.raw.split_at_checked(len).ok_or(self.malformed())?;
        self.raw = rest;
        Ok(head)
    }

    /// 0 바이트로 끝나는 UTF-8 글(끝의 0은 뺀다).
    fn c_str(&mut self) -> Result<&'a str, DecodeError> {
        let end = self
            .raw
            .iter()
            .position(|&byte| byte == 0)
            .ok_or(self.malformed())?;
        let text = self.bytes(end + 1)?;
        std::str::from_utf8(&text[..end]).map_err(|_| DecodeError::InvalidUtf8)
    }

    fn finish(&self) -> Result<(), DecodeError> {
        if self.raw.is_empty() {
            Ok(())
        } else {
            Err(self.malformed())
        }
    }
}

/// `08:00:2b:01:02:03`
fn write_hex_bytes(out: &mut String, bytes: &[u8]) {
    for (ix, byte) in bytes.iter().enumerate() {
        if ix > 0 {
            out.push(':');
        }
        let _ = write!(out, "{byte:02x}");
    }
}

/// 비트 수(i32) 뒤에 비트를 앞에서부터 담은 바이트. 마지막 바이트의 남는 비트는 쓰지 않는다.
fn write_bits(out: &mut String, reader: &mut Reader<'_>) -> Result<(), DecodeError> {
    let bits = reader.count()?;
    let bytes = reader.bytes(bits.div_ceil(8))?;
    out.reserve(bits);
    for ix in 0..bits {
        let set = bytes[ix / 8] & (0x80 >> (ix % 8)) != 0;
        out.push(if set { '1' } else { '0' });
    }
    Ok(())
}

/// `(x,y)`
fn write_point(out: &mut String, reader: &mut Reader<'_>) -> Result<(), DecodeError> {
    let (x, y) = (reader.f64()?, reader.f64()?);
    let _ = write!(out, "({},{})", display_float(x), display_float(y));
    Ok(())
}

/// 점 수(i32) 뒤에 점들. `open`·`close`로 감싼다.
fn write_points(
    out: &mut String,
    reader: &mut Reader<'_>,
    open: char,
    close: char,
) -> Result<(), DecodeError> {
    // 점 수만큼 미리 잡지 않으므로 큰 점 수를 보내도 바이트가 모자라는 곳에서 멈춘다.
    let count = reader.count()?;
    out.push(open);
    for ix in 0..count {
        if ix > 0 {
            out.push(',');
        }
        write_point(out, reader)?;
    }
    out.push(close);
    Ok(())
}

/// 어휘 수(i32), 어휘마다 0으로 끝나는 글, 위치 수(u16), 위치마다 u16(위 2비트 가중치, 아래 14비트 위치).
/// 출력(`tsvectorout`)은 어휘를 작은따옴표로 감싸고(`'`와 `\`는 두 번 쓴다) 위치가 있으면 `:1A,2`처럼 붙인다.
fn write_tsvector(out: &mut String, reader: &mut Reader<'_>) -> Result<(), DecodeError> {
    let count = reader.count()?;
    for ix in 0..count {
        if ix > 0 {
            out.push(' ');
        }
        out.push('\'');
        for ch in reader.c_str()?.chars() {
            if ch == '\'' || ch == '\\' {
                out.push(ch);
            }
            out.push(ch);
        }
        out.push('\'');
        let positions = reader.u16()?;
        for nth in 0..positions {
            out.push(if nth == 0 { ':' } else { ',' });
            let entry = reader.u16()?;
            let _ = write!(out, "{}", entry & 0x3FFF);
            match entry >> 14 {
                3 => out.push('A'),
                2 => out.push('B'),
                1 => out.push('C'),
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{DecodeError, Shown};

    fn floats(values: &[f64]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect()
    }

    fn shown(kind: Shown, raw: &[u8]) -> Result<String, DecodeError> {
        kind.decode(raw).map(String::from)
    }

    #[test]
    fn hardware_addresses() {
        assert_eq!(
            shown(Shown::MacAddr, &[0x08, 0x00, 0x2b, 0x01, 0x02, 0x03]).as_deref(),
            Ok("08:00:2b:01:02:03")
        );
        assert_eq!(
            shown(
                Shown::MacAddr8,
                &[0x08, 0x00, 0x2b, 0xff, 0xfe, 0x01, 0x02, 0x03]
            )
            .as_deref(),
            Ok("08:00:2b:ff:fe:01:02:03")
        );
        assert_eq!(
            shown(Shown::MacAddr, &[1, 2, 3]),
            Err(DecodeError::Malformed {
                type_name: "macaddr"
            })
        );
    }

    #[test]
    fn bit_strings() {
        let bits = |count: i32, bytes: &[u8]| {
            let mut raw = count.to_be_bytes().to_vec();
            raw.extend_from_slice(bytes);
            shown(Shown::Bits, &raw)
        };
        assert_eq!(bits(3, &[0b1010_0000]).as_deref(), Ok("101"));
        assert_eq!(bits(10, &[0xff, 0b0100_0000]).as_deref(), Ok("1111111101"));
        assert_eq!(bits(0, &[]).as_deref(), Ok(""));
        // 비트 수만큼 바이트가 없거나 남으면 형식 오류다.
        assert!(bits(9, &[0xff]).is_err());
        assert!(bits(1, &[0x80, 0]).is_err());
        assert!(bits(-1, &[]).is_err());
    }

    #[test]
    fn wal_position() {
        let lsn = (0x16_u64 << 32) | 0xB374_D848;
        assert_eq!(
            shown(Shown::Lsn, &lsn.to_be_bytes()).as_deref(),
            Ok("16/B374D848")
        );
        assert_eq!(
            shown(Shown::Lsn, &0_u64.to_be_bytes()).as_deref(),
            Ok("0/0")
        );
    }

    #[test]
    fn geometric_shapes() {
        assert_eq!(
            shown(Shown::Point, &floats(&[1.0, 2.5])).as_deref(),
            Ok("(1,2.5)")
        );
        assert_eq!(
            shown(Shown::Point, &floats(&[1e20, -0.5])).as_deref(),
            Ok("(1e+20,-0.5)")
        );
        assert_eq!(
            shown(Shown::Line, &floats(&[1.0, -1.0, 0.0])).as_deref(),
            Ok("{1,-1,0}")
        );
        assert_eq!(
            shown(Shown::Lseg, &floats(&[0.0, 0.0, 1.0, 1.0])).as_deref(),
            Ok("[(0,0),(1,1)]")
        );
        assert_eq!(
            shown(Shown::Box, &floats(&[1.0, 1.0, 0.0, 0.0])).as_deref(),
            Ok("(1,1),(0,0)")
        );
        assert_eq!(
            shown(Shown::Circle, &floats(&[0.0, 0.0, 2.0])).as_deref(),
            Ok("<(0,0),2>")
        );
        assert!(shown(Shown::Point, &floats(&[1.0])).is_err());
    }

    #[test]
    fn paths_and_polygons() {
        let points = |prefix: &[u8], values: &[f64]| {
            let mut raw = prefix.to_vec();
            raw.extend_from_slice(&i32::try_from(values.len() / 2).unwrap().to_be_bytes());
            raw.extend_from_slice(&floats(values));
            raw
        };
        assert_eq!(
            shown(Shown::Path, &points(&[0], &[0.0, 0.0, 1.0, 1.0])).as_deref(),
            Ok("[(0,0),(1,1)]")
        );
        assert_eq!(
            shown(Shown::Path, &points(&[1], &[0.0, 0.0, 1.0, 1.0])).as_deref(),
            Ok("((0,0),(1,1))")
        );
        assert_eq!(
            shown(
                Shown::Polygon,
                &points(&[], &[0.0, 0.0, 1.0, 0.0, 1.0, 1.0])
            )
            .as_deref(),
            Ok("((0,0),(1,0),(1,1))")
        );
        // 점 수가 남은 바이트보다 크면 모자라는 곳에서 멈춘다.
        let mut huge = i32::MAX.to_be_bytes().to_vec();
        huge.extend_from_slice(&floats(&[0.0, 0.0]));
        assert!(shown(Shown::Polygon, &huge).is_err());
    }

    #[test]
    fn text_search_vectors() {
        let vector = |lexemes: &[(&str, &[u16])]| {
            let mut raw = i32::try_from(lexemes.len()).unwrap().to_be_bytes().to_vec();
            for (lexeme, positions) in lexemes {
                raw.extend_from_slice(lexeme.as_bytes());
                raw.push(0);
                raw.extend_from_slice(&u16::try_from(positions.len()).unwrap().to_be_bytes());
                for position in *positions {
                    raw.extend_from_slice(&position.to_be_bytes());
                }
            }
            shown(Shown::TsVector, &raw)
        };
        // 가중치: 위 2비트 3 = A, 2 = B, 1 = C, 0 = D(쓰지 않는다).
        assert_eq!(
            vector(&[("a", &[(3 << 14) | 1, 2]), ("b", &[])]).as_deref(),
            Ok("'a':1A,2 'b'")
        );
        assert_eq!(
            vector(&[("it's", &[(2 << 14) | 3, (1 << 14) | 4]), ("c\\d", &[])]).as_deref(),
            Ok("'it''s':3B,4C 'c\\\\d'")
        );
        assert_eq!(vector(&[("한글", &[5])]).as_deref(), Ok("'한글':5"));
        assert_eq!(vector(&[]).as_deref(), Ok(""));
        // 끝의 0이 없으면 형식 오류다.
        assert!(shown(Shown::TsVector, &[0, 0, 0, 1, b'a']).is_err());
    }
}
