//! 열의 타입. 엔진의 타입 설명을 한 번 읽어 나무로 옮겨 두고, 값은 이 나무를 보고 읽는다([`crate::vector`]).

use std::fmt::{self, Write as _};

use dadb_core::{ColumnKind, SqlDialect, quote_identifier};

use crate::engine::Engine;
use crate::ffi::Handle;

/// 중첩을 따라가는 깊이의 한도. 넘으면 읽지 않고 타입 이름만 보인다. 재귀로 스택이 넘치지 않게 한다.
const MAX_DEPTH: usize = 64;

/// 정수와 소수가 벡터에 놓인 크기.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Width {
    I8,
    I16,
    I32,
    I64,
    I128,
    U8,
    U16,
    U32,
    U64,
    U128,
}

/// 시각의 단위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Seconds,
    Millis,
    Micros,
    Nanos,
}

/// 열이나 중첩 값 안의 타입.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    Null,
    Bool,
    Int(Width),
    Float,
    Double,
    Decimal {
        precision: u8,
        scale: u8,
        width: Width,
    },
    Bignum,
    Text,
    Json,
    Blob,
    Bit,
    Uuid,
    Date,
    Time(Unit),
    TimeTz,
    Timestamp(Unit),
    TimestampTz(Unit),
    Interval,
    Enum {
        labels: Box<[Box<str>]>,
        width: Width,
        /// `CREATE TYPE`으로 만든 이름. 식에서 만든 것이면 없다.
        name: Option<Box<str>>,
    },
    List(Box<Kind>),
    Array(Box<Kind>, u64),
    Struct(Box<[(Box<str>, Kind)]>),
    Map(Box<(Kind, Kind)>),
    Union(Box<[(Box<str>, Kind)]>),
    /// 값을 읽지 않는 타입. 화면에는 타입 이름을 괄호로 감싸 보인다.
    Unread(Box<str>),
}

/// 엔진의 타입 설명 하나. 버릴 때 엔진에 돌려준다.
struct Described {
    engine: &'static Engine,
    handle: Handle,
}

impl Drop for Described {
    fn drop(&mut self) {
        // SAFETY: 이 설명을 한 번만 버린다.
        unsafe { (self.engine.api().destroy_logical_type)(&raw mut self.handle) };
    }
}

impl Kind {
    /// 엔진이 준 타입 설명 `handle`을 옮긴다. 설명은 여기서 버린다.
    pub(crate) fn take(engine: &'static Engine, handle: Handle) -> Self {
        Self::read(&Described { engine, handle }, 0)
    }

    #[expect(clippy::too_many_lines, reason = "타입마다 한 갈래인 표다")]
    fn read(described: &Described, depth: usize) -> Self {
        let Described { engine, handle } = *described;
        let api = engine.api();
        let child = |handle: Handle| Self::read(&Described { engine, handle }, depth + 1);
        // SAFETY: 아래 모든 호출에서 살아 있는 타입 설명이고, 타입마다 그 타입에 쓰라고 만든 함수만 부른다. 번호는 엔진이 알려 준
        // 개수보다 작다.
        let id = unsafe { (api.get_type_id)(handle) };
        if depth >= MAX_DEPTH {
            return Self::Unread("…".into());
        }
        match id {
            1 => Self::Bool,
            2 => Self::Int(Width::I8),
            3 => Self::Int(Width::I16),
            4 => Self::Int(Width::I32),
            5 => Self::Int(Width::I64),
            6 => Self::Int(Width::U8),
            7 => Self::Int(Width::U16),
            8 => Self::Int(Width::U32),
            9 => Self::Int(Width::U64),
            10 => Self::Float,
            11 => Self::Double,
            12 => Self::Timestamp(Unit::Micros),
            13 => Self::Date,
            14 => Self::Time(Unit::Micros),
            15 => Self::Interval,
            16 => Self::Int(Width::I128),
            17 => {
                // SAFETY: 위와 같다. 없으면 빈 포인터다.
                let alias = engine.take_text(unsafe { (api.logical_type_get_alias)(handle) });
                if alias.eq_ignore_ascii_case("JSON") {
                    Self::Json
                } else {
                    Self::Text
                }
            }
            18 => Self::Blob,
            19 => {
                // SAFETY: 위와 같다.
                let (precision, scale, stored) = unsafe {
                    (
                        (api.decimal_width)(handle),
                        (api.decimal_scale)(handle),
                        (api.decimal_internal_type)(handle),
                    )
                };
                match stored_width(stored) {
                    Some(width) => Self::Decimal {
                        precision,
                        scale,
                        width,
                    },
                    None => Self::Unread("DECIMAL".into()),
                }
            }
            20 => Self::Timestamp(Unit::Seconds),
            21 => Self::Timestamp(Unit::Millis),
            22 => Self::Timestamp(Unit::Nanos),
            23 => {
                // SAFETY: 위와 같다.
                let (size, stored) = unsafe {
                    (
                        (api.enum_dictionary_size)(handle),
                        (api.enum_internal_type)(handle),
                    )
                };
                let labels = (0..u64::from(size))
                    // SAFETY: 위와 같다.
                    .map(|index| unsafe { (api.enum_dictionary_value)(handle, index) })
                    .map(|label| engine.take_text(label).into())
                    .collect();
                // SAFETY: 위와 같다.
                let name = engine.take_text(unsafe { (api.logical_type_get_alias)(handle) });
                match stored_width(stored) {
                    Some(width) => Self::Enum {
                        labels,
                        width,
                        name: (!name.is_empty()).then(|| name.into()),
                    },
                    None => Self::Unread("ENUM".into()),
                }
            }
            // SAFETY: 위와 같다. 안쪽 타입의 설명은 `child`가 버린다.
            24 => Self::List(Box::new(child(unsafe {
                (api.list_type_child_type)(handle)
            }))),
            25 => {
                // SAFETY: 위와 같다.
                let count = unsafe { (api.struct_type_child_count)(handle) };
                Self::Struct(
                    (0..count)
                        .map(|index| {
                            // SAFETY: 위와 같다.
                            let (name, kind) = unsafe {
                                (
                                    (api.struct_type_child_name)(handle, index),
                                    (api.struct_type_child_type)(handle, index),
                                )
                            };
                            (engine.take_text(name).into(), child(kind))
                        })
                        .collect(),
                )
            }
            26 => {
                // SAFETY: 위와 같다.
                let (key, value) = unsafe {
                    (
                        (api.map_type_key_type)(handle),
                        (api.map_type_value_type)(handle),
                    )
                };
                Self::Map(Box::new((child(key), child(value))))
            }
            27 => Self::Uuid,
            28 => {
                // SAFETY: 위와 같다.
                let count = unsafe { (api.union_type_member_count)(handle) };
                Self::Union(
                    (0..count)
                        .map(|index| {
                            // SAFETY: 위와 같다.
                            let (name, kind) = unsafe {
                                (
                                    (api.union_type_member_name)(handle, index),
                                    (api.union_type_member_type)(handle, index),
                                )
                            };
                            (engine.take_text(name).into(), child(kind))
                        })
                        .collect(),
                )
            }
            29 => Self::Bit,
            30 => Self::TimeTz,
            31 => Self::TimestampTz(Unit::Micros),
            32 => Self::Int(Width::U128),
            33 => {
                // SAFETY: 위와 같다.
                let (kind, size) = unsafe {
                    (
                        (api.array_type_child_type)(handle),
                        (api.array_type_array_size)(handle),
                    )
                };
                Self::Array(Box::new(child(kind)), size)
            }
            35 => Self::Bignum,
            36 => Self::Null,
            39 => Self::Time(Unit::Nanos),
            40 => Self::Unread("GEOMETRY".into()),
            41 => Self::Unread("VARIANT".into()),
            42 => Self::TimestampTz(Unit::Nanos),
            other => Self::Unread(format!("type {other}").into()),
        }
    }

    /// 화면이 열 너비와 정렬, 편집을 정할 때 쓰는 값 종류.
    pub(crate) fn column_kind(&self) -> ColumnKind {
        match self {
            Self::Null | Self::Text | Self::Enum { .. } => ColumnKind::Text,
            Self::Bool => ColumnKind::Bool,
            Self::Int(Width::U64 | Width::I128 | Width::U128)
            | Self::Decimal { .. }
            | Self::Bignum => ColumnKind::Decimal,
            Self::Int(_) => ColumnKind::Int,
            Self::Float | Self::Double => ColumnKind::Float,
            Self::Json => ColumnKind::Json,
            Self::Blob => ColumnKind::Bytes,
            Self::Uuid => ColumnKind::Uuid,
            Self::Date => ColumnKind::Date,
            Self::Time(_) => ColumnKind::Time,
            Self::TimeTz => ColumnKind::TimeTz,
            Self::Timestamp(_) => ColumnKind::Timestamp,
            Self::TimestampTz(_) => ColumnKind::TimestampTz,
            Self::Interval => ColumnKind::Interval,
            Self::Bit
            | Self::List(_)
            | Self::Array(..)
            | Self::Struct(_)
            | Self::Map(_)
            | Self::Union(_)
            | Self::Unread(_) => ColumnKind::Other,
        }
    }
}

fn stored_width(id: i32) -> Option<Width> {
    Some(match id {
        3 => Width::I16,
        4 => Width::I32,
        5 => Width::I64,
        16 => Width::I128,
        6 => Width::U8,
        7 => Width::U16,
        8 => Width::U32,
        _ => return None,
    })
}

/// 엔진이 쓰는 타입 이름. `CREATE TABLE`에 그대로 쓸 수 있다.
impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Null => "NULL",
            Self::Bool => "BOOLEAN",
            Self::Int(width) => match width {
                Width::I8 => "TINYINT",
                Width::I16 => "SMALLINT",
                Width::I32 => "INTEGER",
                Width::I64 => "BIGINT",
                Width::I128 => "HUGEINT",
                Width::U8 => "UTINYINT",
                Width::U16 => "USMALLINT",
                Width::U32 => "UINTEGER",
                Width::U64 => "UBIGINT",
                Width::U128 => "UHUGEINT",
            },
            Self::Float => "FLOAT",
            Self::Double => "DOUBLE",
            Self::Decimal {
                precision, scale, ..
            } => return write!(f, "DECIMAL({precision},{scale})"),
            Self::Bignum => "BIGNUM",
            Self::Text => "VARCHAR",
            Self::Json => "JSON",
            Self::Blob => "BLOB",
            Self::Bit => "BIT",
            Self::Uuid => "UUID",
            Self::Date => "DATE",
            Self::Time(Unit::Nanos) => "TIME_NS",
            Self::Time(_) => "TIME",
            Self::TimeTz => "TIME WITH TIME ZONE",
            Self::Timestamp(unit) => match unit {
                Unit::Seconds => "TIMESTAMP_S",
                Unit::Millis => "TIMESTAMP_MS",
                Unit::Micros => "TIMESTAMP",
                Unit::Nanos => "TIMESTAMP_NS",
            },
            Self::TimestampTz(Unit::Nanos) => "TIMESTAMPTZ_NS",
            Self::TimestampTz(_) => "TIMESTAMP WITH TIME ZONE",
            Self::Interval => "INTERVAL",
            Self::Enum {
                name: Some(name), ..
            } => return f.write_str(name),
            Self::Enum { labels, .. } => {
                f.write_str("ENUM(")?;
                for (index, label) in labels.iter().enumerate() {
                    if index > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "'{}'", label.replace('\'', "''"))?;
                }
                return f.write_char(')');
            }
            Self::List(item) => return write!(f, "{item}[]"),
            Self::Array(item, size) => return write!(f, "{item}[{size}]"),
            Self::Struct(fields) => return write_fields(f, "STRUCT", fields),
            Self::Map(entry) => return write!(f, "MAP({}, {})", entry.0, entry.1),
            Self::Union(members) => return write_fields(f, "UNION", members),
            Self::Unread(name) => name,
        })
    }
}

fn write_fields(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    fields: &[(Box<str>, Kind)],
) -> fmt::Result {
    write!(f, "{name}(")?;
    for (index, (name, kind)) in fields.iter().enumerate() {
        if index > 0 {
            f.write_str(", ")?;
        }
        write!(f, "{} {kind}", quote_identifier(name, SqlDialect::DuckDb))?;
    }
    f.write_char(')')
}
