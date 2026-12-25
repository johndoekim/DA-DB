//! 결과 열의 타입(`TYPE_INFO`)과 화면에 보일 이름·종류.

use dadb_core::{ColumnKind, tr};

use crate::collation::Charset;
use crate::cursor::{Cursor, ReadError};

/// 결과의 열 하나.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Column {
    pub name: Box<str>,
    pub ty: Type,
    /// 서버가 제 쓸모로 붙여 보낸 열이라 보이지 않는다(커서의 `FETCH`가 주는 `ROWSTAT` 등). 열 뒤의 토큰이 알린다.
    pub hidden: bool,
}

/// 값의 타입. 길이가 고정된 옛 토큰(`INT4TYPE` 등)과 NULL을 담는 토큰(`INTNTYPE`)은 같은 타입이고 값의 앞에 길이가 있는지만
/// 다르다([`Layout`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Type {
    /// `NULL` 상수처럼 타입이 없는 값.
    Null,
    Bit(Layout),
    /// 길이 1·2·4·8바이트의 정수. 길이 1은 부호가 없다.
    Int {
        size: u8,
        layout: Layout,
    },
    Float {
        size: u8,
        layout: Layout,
    },
    Money {
        size: u8,
        layout: Layout,
    },
    /// `datetime`(8)과 `smalldatetime`(4).
    DateTime {
        size: u8,
        layout: Layout,
    },
    Decimal {
        name: &'static str,
        precision: u8,
        scale: u8,
    },
    Guid,
    Date,
    Time {
        scale: u8,
    },
    DateTime2 {
        scale: u8,
    },
    DateTimeOffset {
        scale: u8,
    },
    /// 글자. `wide`면 UTF-16이고 아니면 `charset`의 바이트다.
    Text {
        name: &'static str,
        long: Long,
        encoding: Encoding,
    },
    Binary {
        name: &'static str,
        long: Long,
    },
    Xml,
    /// CLR 타입(`geography`, `geometry`, `hierarchyid`, 사용자 정의). 이름은 서버가 준다.
    Udt {
        name: Box<str>,
    },
    Variant,
}

/// 값 앞에 길이가 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    /// 길이 없이 값만 온다. NULL일 수 없다.
    Fixed,
    /// 길이(1바이트)가 앞에 있고 0이면 NULL이다.
    Sized,
}

/// 긴 값을 보내는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Long {
    /// 길이(2바이트)가 앞에 있다. 8000바이트까지다.
    Short,
    /// 조각으로 나뉘어 온다(`max` 타입).
    Chunked,
    /// 옛 `text`·`ntext`·`image`. 포인터와 길이(4바이트)가 앞에 있다.
    Pointer,
}

/// 글자의 인코딩.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    Utf16,
    Bytes(Charset),
}

/// `COLMETADATA`의 열들. 열이 없으면 `None`.
pub(crate) fn columns(cursor: &mut Cursor<'_>) -> Result<Option<Vec<Column>>, ReadError> {
    const NO_METADATA: u16 = 0xFFFF;
    let count = cursor.u16()?;
    if count == NO_METADATA {
        return Ok(None);
    }
    // 열 수는 서버가 보낸 값이다. 메모리는 읽은 만큼 잡는다.
    let mut columns = Vec::new();
    for _ in 0..count {
        let _user_type = cursor.u32()?;
        let _flags = cursor.u16()?;
        let ty = type_info(cursor)?;
        if matches!(
            ty,
            Type::Text {
                long: Long::Pointer,
                ..
            } | Type::Binary {
                long: Long::Pointer,
                ..
            }
        ) {
            // 옛 긴 타입에는 테이블 이름이 따라온다.
            for _ in 0..cursor.u8()? {
                cursor.long_text()?;
            }
        }
        columns.push(Column {
            name: cursor.short_text()?,
            ty,
            hidden: false,
        });
    }
    Ok(Some(columns))
}

/// 타입 하나.
fn type_info(cursor: &mut Cursor<'_>) -> Result<Type, ReadError> {
    let token = cursor.u8()?;
    if let Some(ty) = fixed_type(token) {
        return Ok(ty);
    }
    Ok(match token {
        0x24 => {
            cursor.u8()?;
            Type::Guid
        }
        0x26 => Type::Int {
            size: cursor.u8()?,
            layout: Layout::Sized,
        },
        0x68 => {
            cursor.u8()?;
            Type::Bit(Layout::Sized)
        }
        0x6D => Type::Float {
            size: cursor.u8()?,
            layout: Layout::Sized,
        },
        0x6E => Type::Money {
            size: cursor.u8()?,
            layout: Layout::Sized,
        },
        0x6F => Type::DateTime {
            size: cursor.u8()?,
            layout: Layout::Sized,
        },
        0x6A => decimal("decimal", cursor)?,
        0x6C => decimal("numeric", cursor)?,
        0x28 => Type::Date,
        0x29 => Type::Time {
            scale: scale(cursor)?,
        },
        0x2A => Type::DateTime2 {
            scale: scale(cursor)?,
        },
        0x2B => Type::DateTimeOffset {
            scale: scale(cursor)?,
        },
        0xA5 => binary("varbinary", cursor)?,
        0xAD => binary("binary", cursor)?,
        0xA7 => text("varchar", cursor, bytes)?,
        0xAF => text("char", cursor, bytes)?,
        0xE7 => text("nvarchar", cursor, wide)?,
        0xEF => text("nchar", cursor, wide)?,
        0x23 => {
            cursor.u32()?;
            Type::Text {
                name: "text",
                long: Long::Pointer,
                encoding: bytes(cursor.array()?),
            }
        }
        0x63 => {
            cursor.u32()?;
            Type::Text {
                name: "ntext",
                long: Long::Pointer,
                encoding: wide(cursor.array()?),
            }
        }
        0x22 => {
            cursor.u32()?;
            Type::Binary {
                name: "image",
                long: Long::Pointer,
            }
        }
        0x62 => {
            cursor.u32()?;
            Type::Variant
        }
        0xF1 => {
            if cursor.u8()? != 0 {
                cursor.short_text()?;
                cursor.short_text()?;
                cursor.long_text()?;
            }
            Type::Xml
        }
        0xF0 => {
            cursor.u16()?;
            cursor.short_text()?;
            cursor.short_text()?;
            let name = cursor.short_text()?;
            cursor.long_text()?;
            Type::Udt { name }
        }
        _ => {
            return Err(ReadError::Invalid(tr!(
                "모르는 열 타입입니다",
                "Unknown column type"
            )));
        }
    })
}

/// 길이가 고정된 타입. `sql_variant` 안의 값에도 쓴다.
pub(crate) fn fixed_type(token: u8) -> Option<Type> {
    let layout = Layout::Fixed;
    Some(match token {
        0x1F => Type::Null,
        0x32 => Type::Bit(layout),
        0x30 => Type::Int { size: 1, layout },
        0x34 => Type::Int { size: 2, layout },
        0x38 => Type::Int { size: 4, layout },
        0x7F => Type::Int { size: 8, layout },
        0x3B => Type::Float { size: 4, layout },
        0x3E => Type::Float { size: 8, layout },
        0x7A => Type::Money { size: 4, layout },
        0x3C => Type::Money { size: 8, layout },
        0x3A => Type::DateTime { size: 4, layout },
        0x3D => Type::DateTime { size: 8, layout },
        _ => return None,
    })
}

fn decimal(name: &'static str, cursor: &mut Cursor<'_>) -> Result<Type, ReadError> {
    let _max = cursor.u8()?;
    Ok(Type::Decimal {
        name,
        precision: cursor.u8()?,
        scale: cursor.u8()?,
    })
}

/// 시각의 소수 자릿수(0~7).
pub(crate) fn scale(cursor: &mut Cursor<'_>) -> Result<u8, ReadError> {
    match cursor.u8()? {
        scale @ 0..=7 => Ok(scale),
        _ => Err(ReadError::Invalid(tr!(
            "시각의 소수 자릿수가 7을 넘습니다",
            "The time has more than 7 fractional digits"
        ))),
    }
}

fn long(cursor: &mut Cursor<'_>) -> Result<Long, ReadError> {
    const MAX: u16 = 0xFFFF;
    Ok(if cursor.u16()? == MAX {
        Long::Chunked
    } else {
        Long::Short
    })
}

fn binary(name: &'static str, cursor: &mut Cursor<'_>) -> Result<Type, ReadError> {
    long(cursor).map(|long| Type::Binary { name, long })
}

fn text(
    name: &'static str,
    cursor: &mut Cursor<'_>,
    encoding: fn([u8; 5]) -> Encoding,
) -> Result<Type, ReadError> {
    Ok(Type::Text {
        name,
        long: long(cursor)?,
        encoding: encoding(cursor.array()?),
    })
}

pub(crate) fn bytes(collation: [u8; 5]) -> Encoding {
    Encoding::Bytes(Charset::of(collation))
}

pub(crate) fn wide(_collation: [u8; 5]) -> Encoding {
    Encoding::Utf16
}

impl Type {
    /// 머리글에 보일 타입 이름. SQL에 쓰는 이름이고 길이와 정밀도는 빼 둔다(다른 드라이버와 같다).
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Null => "null",
            Self::Bit(_) => "bit",
            Self::Int { size: 1, .. } => "tinyint",
            Self::Int { size: 2, .. } => "smallint",
            Self::Int { size: 8, .. } => "bigint",
            Self::Int { .. } => "int",
            Self::Float { size: 4, .. } => "real",
            Self::Float { .. } => "float",
            Self::Money { size: 4, .. } => "smallmoney",
            Self::Money { .. } => "money",
            Self::DateTime { size: 4, .. } => "smalldatetime",
            Self::DateTime { .. } => "datetime",
            Self::Decimal { name, .. } | Self::Text { name, .. } | Self::Binary { name, .. } => {
                name
            }
            Self::Guid => "uniqueidentifier",
            Self::Date => "date",
            Self::Time { .. } => "time",
            Self::DateTime2 { .. } => "datetime2",
            Self::DateTimeOffset { .. } => "datetimeoffset",
            Self::Xml => "xml",
            Self::Udt { name } => name,
            Self::Variant => "sql_variant",
        }
    }

    pub(crate) fn kind(&self) -> ColumnKind {
        match self {
            Self::Bit(_) => ColumnKind::Bool,
            Self::Int { .. } => ColumnKind::Int,
            Self::Float { .. } => ColumnKind::Float,
            Self::Money { .. } | Self::Decimal { .. } => ColumnKind::Decimal,
            Self::DateTime { .. } | Self::DateTime2 { .. } => ColumnKind::Timestamp,
            Self::Guid => ColumnKind::Uuid,
            Self::Date => ColumnKind::Date,
            Self::Time { .. } => ColumnKind::Time,
            Self::DateTimeOffset { .. } => ColumnKind::TimestampTz,
            Self::Text { .. } | Self::Xml => ColumnKind::Text,
            Self::Binary { .. } | Self::Udt { .. } => ColumnKind::Bytes,
            Self::Null | Self::Variant => ColumnKind::Other,
        }
    }
}
