//! PostgreSQL 바이너리 값을 [`Value`]로 바꾼다. I/O가 없는 순수 함수다.
//!
//! 열마다 실행할 때 한 번 [`decoder_for`]로 [`Decoder`]를 정해 두고, 셀마다 [`Decoder::decode`]를
//! 부른다. 셀마다 타입을 다시 따지지 않기 위해서다.

use dadb_core::{ColumnKind, Value};
use tokio_postgres::types::Type;

/// 열 하나의 값을 바꾸는 방법.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decoder {
    Int4,
    Int8,
    Text,
    /// `pg_sleep` 같은 함수의 결과. psql처럼 빈칸으로 보여 준다.
    Void,
    /// 해석하지 않는 타입. 보여 줄 문자열(`(interval)` 꼴)을 미리 만들어 둔다.
    Unsupported(Box<str>),
}

/// 서버가 준 바이트가 그 타입의 형식과 맞지 않는다.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum DecodeError {
    #[error("{type_name} 값의 길이가 맞지 않습니다: {len}바이트")]
    BadLength { type_name: &'static str, len: usize },
    #[error("UTF-8이 아닌 문자열입니다")]
    InvalidUtf8,
}

pub(crate) fn decoder_for(ty: &Type) -> Decoder {
    match *ty {
        Type::INT4 => Decoder::Int4,
        Type::INT8 => Decoder::Int8,
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME => Decoder::Text,
        Type::VOID => Decoder::Void,
        _ => Decoder::Unsupported(format!("({})", ty.name()).into()),
    }
}

impl Decoder {
    pub(crate) fn kind(&self) -> ColumnKind {
        match self {
            Self::Int4 | Self::Int8 => ColumnKind::Int,
            Self::Text | Self::Void => ColumnKind::Text,
            Self::Unsupported(_) => ColumnKind::Other,
        }
    }

    /// `raw`가 `None`이면 NULL이다.
    pub(crate) fn decode(&self, raw: Option<&[u8]>) -> Result<Value, DecodeError> {
        let Some(raw) = raw else {
            return Ok(Value::Null);
        };
        match self {
            Self::Int4 => Ok(Value::Int(i64::from(i32::from_be_bytes(fixed(
                raw, "int4",
            )?)))),
            Self::Int8 => Ok(Value::Int(i64::from_be_bytes(fixed(raw, "int8")?))),
            Self::Text => text(raw).map(Value::Text),
            Self::Void => Ok(Value::Text("".into())),
            Self::Unsupported(shown) => Ok(Value::Other(shown.clone())),
        }
    }
}

fn fixed<const N: usize>(raw: &[u8], type_name: &'static str) -> Result<[u8; N], DecodeError> {
    raw.try_into().map_err(|_| DecodeError::BadLength {
        type_name,
        len: raw.len(),
    })
}

fn text(raw: &[u8]) -> Result<Box<str>, DecodeError> {
    std::str::from_utf8(raw)
        .map(Box::from)
        .map_err(|_| DecodeError::InvalidUtf8)
}
