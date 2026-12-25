//! 행 읽기. 열 하나씩 이어 읽고, 긴 값(`max` 타입, `text`, `xml`)은 조각마다 쌓는다. 바이트가 모자라 멈춰도 읽은 열과 조각을
//! 다시 읽지 않는다.

use dadb_core::tr;

use crate::cursor::{Cursor, ReadError};
use crate::token::RowKind;
use crate::types::{Column, Layout, Long, Type};

/// 값의 바이트를 어떻게 할지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// 값을 쓴다.
    Values,
    /// 버린다. 긴 값을 쌓지 않는다.
    Nothing,
}

/// 읽는 중인 행 하나.
#[derive(Debug)]
pub(crate) struct RowReader {
    kind: RowKind,
    /// NULL 비트. 아직 읽지 않았으면 `None`이다.
    nulls: Option<Box<[u8]>>,
    /// 다음에 읽을 열.
    column: usize,
    long: Option<LongValue>,
}

/// 읽는 중인 긴 값.
#[derive(Debug)]
struct LongValue {
    bytes: Vec<u8>,
    /// 지금 조각에서 아직 받지 않은 길이.
    chunk_left: usize,
    /// 조각이 더 올 수 있다. 옛 긴 타입은 조각이 하나다.
    chunked: bool,
}

impl RowReader {
    pub(crate) fn new(kind: RowKind) -> Self {
        Self {
            kind,
            nulls: None,
            column: 0,
            long: None,
        }
    }

    /// 행을 끝까지 읽으며 열마다 `cell`에 값의 바이트(NULL이면 `None`)를 준다. 모자라면 [`ReadError::Short`]이고, 커서에
    /// 확정한 만큼 지나간 뒤 더 받아 다시 부르면 이어 간다.
    pub(crate) fn read(
        &mut self,
        columns: &[Column],
        cursor: &mut Cursor<'_>,
        keep: Keep,
        mut cell: impl FnMut(&Column, Option<&[u8]>),
    ) -> Result<(), ReadError> {
        if self.kind == RowKind::Nulls && self.nulls.is_none() {
            self.nulls = Some(cursor.take(columns.len().div_ceil(8))?.into());
            cursor.commit();
        }
        while let Some(column) = columns.get(self.column) {
            if self.is_null(self.column) {
                cell(column, None);
            } else if let Some(how) = long_layout(&column.ty) {
                match self.read_long(how, cursor, keep)? {
                    Value::Null => cell(column, None),
                    Value::Whole(bytes) => cell(column, Some(bytes)),
                    Value::Joined(bytes) => cell(column, Some(&bytes)),
                }
            } else {
                let bytes = short_value(&column.ty, cursor)?;
                cell(column, bytes);
            }
            self.column += 1;
            cursor.commit();
        }
        Ok(())
    }

    fn is_null(&self, column: usize) -> bool {
        self.nulls
            .as_ref()
            .and_then(|bits| bits.get(column / 8))
            .is_some_and(|byte| byte >> (column % 8) & 1 == 1)
    }

    fn read_long<'a>(
        &mut self,
        how: LongLayout,
        cursor: &mut Cursor<'a>,
        keep: Keep,
    ) -> Result<Value<'a>, ReadError> {
        let mut long = match self.long.take() {
            Some(long) => long,
            None => match start_long(how, cursor)? {
                Start::Null => return Ok(Value::Null),
                Start::Whole(bytes) => return Ok(Value::Whole(bytes)),
                Start::Parts(long) => long,
            },
        };
        let done = long.read(cursor, keep);
        match done {
            Ok(()) => Ok(Value::Joined(long.bytes)),
            Err(err) => {
                self.long = Some(long);
                Err(err)
            }
        }
    }
}

impl LongValue {
    /// 남은 조각을 쌓는다. 쌓은 만큼 커서를 확정한다.
    fn read(&mut self, cursor: &mut Cursor<'_>, keep: Keep) -> Result<(), ReadError> {
        loop {
            while self.chunk_left > 0 {
                let part = cursor.take(self.chunk_left.min(cursor.left()))?;
                if part.is_empty() {
                    return Err(ReadError::Short);
                }
                if keep == Keep::Values {
                    self.bytes.extend_from_slice(part);
                }
                self.chunk_left -= part.len();
                cursor.commit();
            }
            if !self.chunked {
                return Ok(());
            }
            self.chunk_left = length(cursor.u32()?)?;
            cursor.commit();
            if self.chunk_left == 0 {
                return Ok(());
            }
        }
    }
}

enum Value<'a> {
    Null,
    /// 받은 버퍼에 통째로 있다.
    Whole(&'a [u8]),
    /// 조각을 이어 붙였다.
    Joined(Vec<u8>),
}

enum Start<'a> {
    Null,
    Whole(&'a [u8]),
    Parts(LongValue),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LongLayout {
    Chunked,
    Pointer,
}

fn long_layout(ty: &Type) -> Option<LongLayout> {
    match ty {
        Type::Xml | Type::Udt { .. } => Some(LongLayout::Chunked),
        Type::Text { long, .. } | Type::Binary { long, .. } => match long {
            Long::Short => None,
            Long::Chunked => Some(LongLayout::Chunked),
            Long::Pointer => Some(LongLayout::Pointer),
        },
        _ => None,
    }
}

/// 긴 값의 머리를 읽는다. 커서는 머리 뒤에서 확정한다.
fn start_long<'a>(how: LongLayout, cursor: &mut Cursor<'a>) -> Result<Start<'a>, ReadError> {
    const NULL: u64 = u64::MAX;
    let chunk_left = match how {
        LongLayout::Chunked => {
            // 전체 길이는 모를 수도 있다(`u64::MAX - 1`). 조각의 길이만 쓴다.
            if cursor.u64()? == NULL {
                return Ok(Start::Null);
            }
            length(cursor.u32()?)?
        }
        LongLayout::Pointer => {
            let pointer = usize::from(cursor.u8()?);
            if pointer == 0 {
                return Ok(Start::Null);
            }
            // 포인터와 시각(8바이트).
            cursor.take(pointer + 8)?;
            length(cursor.u32()?)?
        }
    };
    let chunked = how == LongLayout::Chunked;
    // 작은 값은 조각 하나로 온다. 버퍼에 다 있으면 옮기지 않는다.
    let mut ahead = cursor.clone();
    if let Ok(bytes) = ahead.take(chunk_left)
        && (!chunked || chunk_left == 0 || ahead.u32() == Ok(0))
    {
        *cursor = ahead;
        return Ok(Start::Whole(bytes));
    }
    cursor.commit();
    Ok(Start::Parts(LongValue {
        bytes: Vec::new(),
        chunk_left,
        chunked,
    }))
}

/// 조각의 길이. SQL Server의 값은 `2^31 - 1`바이트를 넘지 않는다.
fn length(len: u32) -> Result<usize, ReadError> {
    i32::try_from(len)
        .ok()
        .and_then(|len| usize::try_from(len).ok())
        .ok_or(ReadError::Invalid(tr!(
            "값의 길이가 2 GiB를 넘습니다",
            "The value is longer than 2 GiB"
        )))
}

/// 짧은 값의 바이트. NULL이면 `None`이다.
fn short_value<'a>(ty: &Type, cursor: &mut Cursor<'a>) -> Result<Option<&'a [u8]>, ReadError> {
    let fixed = match ty {
        Type::Null => return Ok(None),
        Type::Bit(Layout::Fixed) => Some(1),
        Type::Int { size, layout }
        | Type::Float { size, layout }
        | Type::Money { size, layout }
        | Type::DateTime { size, layout }
            if *layout == Layout::Fixed =>
        {
            Some(usize::from(*size))
        }
        _ => None,
    };
    if let Some(len) = fixed {
        return cursor.take(len).map(Some);
    }
    let len = match ty {
        Type::Text { .. } | Type::Binary { .. } => match cursor.u16()? {
            0xFFFF => return Ok(None),
            len => usize::from(len),
        },
        Type::Variant => match length(cursor.u32()?)? {
            0 => return Ok(None),
            len => len,
        },
        _ => match cursor.u8()? {
            0 => return Ok(None),
            len => usize::from(len),
        },
    };
    cursor.take(len).map(Some)
}
