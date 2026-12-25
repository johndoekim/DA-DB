//! 결과 집합의 열 정의와 텍스트 행 해석. I/O가 없는 순수 함수다.

use std::io;

use dadb_core::{OriginName, tr};
use mysql_common::constants::{ColumnFlags, ColumnType};
use mysql_common::io::ParseBuf;
use mysql_common::packets::Column;

/// 결과 열 하나. 값을 해석하는 데 필요한 것만 든다.
#[derive(Debug, Clone)]
pub(crate) struct ColumnDef {
    pub name: Box<str>,
    pub column_type: ColumnType,
    pub flags: ColumnFlags,
    /// 문자셋(콜레이션) 번호. 63(`binary`)이면 바이트열이다.
    pub charset: u16,
    /// 원래 테이블 열(#70). 서버가 원래 이름을 보내지 않은 열(식, 집계 등)은 `None`이다.
    pub origin: Option<OriginName>,
}

/// 열 정의 패킷을 해석한다.
pub(crate) fn column_def(payload: &[u8]) -> io::Result<ColumnDef> {
    let column = ParseBuf(payload).parse::<Column>(())?;
    Ok(ColumnDef {
        name: column.name_str().into(),
        column_type: column.column_type(),
        flags: column.flags(),
        charset: column.character_set(),
        origin: origin(&column),
    })
}

/// 열 정의의 스키마, 원래 테이블, 원래 열 이름. 하나라도 비었거나 UTF-8이 아니면 `None`이다.
fn origin(column: &Column) -> Option<OriginName> {
    let text = |bytes: &[u8]| {
        std::str::from_utf8(bytes)
            .ok()
            .filter(|text| !text.is_empty())
            .map(Box::<str>::from)
    };
    Some(OriginName::new(
        text(column.schema_ref())?,
        text(column.org_table_ref())?,
        text(column.org_name_ref())?,
    ))
}

/// 길이 정수: (값, 쓴 바이트 수). NULL 표시(`0xFB`), 쓰지 않는 표시(`0xFF`), 모자란 입력은 `None`이다.
pub(crate) fn lenenc_int(bytes: &[u8]) -> Option<(u64, usize)> {
    let (&first, rest) = bytes.split_first()?;
    let width = match first {
        0..=0xFA => return Some((u64::from(first), 1)),
        0xFC => 2,
        0xFD => 3,
        0xFE => 8,
        _ => return None,
    };
    let raw = rest.get(..width)?;
    let mut buf = [0_u8; 8];
    buf[..width].copy_from_slice(raw);
    Some((u64::from_le_bytes(buf), 1 + width))
}

/// 텍스트 프로토콜 행 하나를 칸으로 나눠 차례로 넘긴다. NULL은 `None`이다. 칸 수가 `width`와 다르거나 길이가
/// 맞지 않으면 에러다.
pub(crate) fn split_row<'p>(
    payload: &'p [u8],
    width: usize,
    mut cell: impl FnMut(Option<&'p [u8]>),
) -> io::Result<()> {
    let bad_row = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            tr!("행의 길이가 맞지 않습니다", "The row length is not valid"),
        )
    };
    let mut at = 0;
    for _ in 0..width {
        if payload.get(at) == Some(&0xFB) {
            cell(None);
            at += 1;
            continue;
        }
        let (len, used) = lenenc_int(&payload[at..]).ok_or_else(bad_row)?;
        let start = at + used;
        let end = usize::try_from(len)
            .ok()
            .and_then(|len| start.checked_add(len))
            .filter(|&end| end <= payload.len())
            .ok_or_else(bad_row)?;
        cell(Some(&payload[start..end]));
        at = end;
    }
    if at == payload.len() {
        Ok(())
    } else {
        Err(bad_row())
    }
}

#[cfg(test)]
mod tests {
    use super::{lenenc_int, split_row};

    #[test]
    fn length_encoded_integers() {
        assert_eq!(lenenc_int(&[0xFA, 9]), Some((250, 1)));
        assert_eq!(lenenc_int(&[0xFC, 0x34, 0x12]), Some((0x1234, 3)));
        assert_eq!(lenenc_int(&[0xFD, 1, 2, 3]), Some((0x03_0201, 4)));
        assert_eq!(lenenc_int(&[0xFE, 1, 0, 0, 0, 0, 0, 0, 0]), Some((1, 9)));
        assert_eq!(lenenc_int(&[0xFC, 1]), None);
        assert_eq!(lenenc_int(&[]), None);
    }

    #[test]
    fn row_values_and_nulls() {
        let payload = [0xFB, 3, b'a', b'b', b'c', 0];
        let mut cells = Vec::new();

        split_row(&payload, 3, |cell| cells.push(cell.map(<[u8]>::to_vec))).unwrap();

        assert_eq!(cells, [None, Some(b"abc".to_vec()), Some(Vec::new())]);
    }

    #[test]
    fn short_or_long_rows_are_errors() {
        assert!(split_row(&[3, b'a'], 1, |_| {}).is_err());
        assert!(split_row(&[1, b'a'], 2, |_| {}).is_err());
        assert!(split_row(&[1, b'a', 1, b'b'], 1, |_| {}).is_err());
    }
}
