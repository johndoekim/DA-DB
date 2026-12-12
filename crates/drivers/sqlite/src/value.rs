//! SQLite 값과 열 정보를 core 타입으로 바꾼다. I/O가 없는 순수 함수다.
//!
//! SQLite 엔진은 값마다 타입이 있고 열의 선언 타입은 권장일 뿐이다. 값은 저장된 타입 그대로 두고, 열의 값 종류
//! ([`ColumnKind`], 화면이 열 너비와 정렬을 정할 때 쓴다)는 선언 타입으로, 모자라면 첫 행의 값으로 정한다.

use dadb_core::{ColumnInfo, ColumnKind, ColumnOrigin, OriginName, Value};
use rusqlite::types::ValueRef;

/// 저장된 값 그대로. SQLite 엔진은 글자가 UTF-8인지 검사하지 않으므로 아니면 바이트로 보인다.
pub(crate) fn value(stored: ValueRef<'_>) -> Value {
    match stored {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => Value::Int(number),
        ValueRef::Real(number) => Value::Float(number),
        ValueRef::Text(bytes) => str::from_utf8(bytes).map_or_else(
            |_| Value::Bytes(bytes.into()),
            |text| Value::Text(text.into()),
        ),
        ValueRef::Blob(bytes) => Value::Bytes(bytes.into()),
    }
}

/// 글자와 바이트열의 길이. 그 밖의 값은 0이다.
pub(crate) fn heap_bytes(value: &Value) -> usize {
    match value {
        Value::Text(text) => text.len(),
        Value::Bytes(bytes) => bytes.len(),
        _ => 0,
    }
}

/// 묶음 한도에 세는 값의 크기: 글자와 바이트열은 길이, 숫자는 8, NULL은 0.
pub(crate) fn wire_bytes(value: &Value) -> usize {
    match value {
        Value::Int(_) | Value::Float(_) => 8,
        other => heap_bytes(other),
    }
}

/// 열 이름, 선언 타입, 출처.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Described {
    pub(crate) name: Box<str>,
    pub(crate) declared: Option<Box<str>>,
    pub(crate) origin: Option<OriginName>,
}

/// 열 정보. `first`는 첫 행이다(없으면 행이 없는 결과다).
pub(crate) fn column_info(column: Described, first: Option<&Value>) -> ColumnInfo {
    let stored = first.and_then(stored_type);
    let kind = column
        .declared
        .as_deref()
        .and_then(declared_kind)
        .or(stored.map(|(_, kind)| kind))
        .unwrap_or(ColumnKind::Text);
    let db_type = column
        .declared
        .unwrap_or_else(|| stored.map_or("", |(name, _)| name).into());
    ColumnInfo::new(column.name, db_type, kind).with_origin(column.origin.map(ColumnOrigin::Named))
}

/// 값의 SQLite 타입 이름(`typeof()`와 같다)과 종류. NULL은 열을 알려 주지 않는다.
fn stored_type(value: &Value) -> Option<(&'static str, ColumnKind)> {
    match value {
        Value::Int(_) => Some(("integer", ColumnKind::Int)),
        Value::Float(_) => Some(("real", ColumnKind::Float)),
        Value::Text(_) => Some(("text", ColumnKind::Text)),
        Value::Bytes(_) => Some(("blob", ColumnKind::Bytes)),
        _ => None,
    }
}

/// 선언 타입의 값 종류. SQLite 엔진의 친화도 규칙(선언 글자에 든 낱말, 앞의 것이 먼저)이다. `DECIMAL`·`DATE`처럼 숫자
/// 친화도인 타입은 무엇이든 들어갈 수 있어 `None`이다.
fn declared_kind(declared: &str) -> Option<ColumnKind> {
    let declared = declared.to_ascii_uppercase();
    let has = |words: &[&str]| words.iter().any(|word| declared.contains(word));
    if has(&["INT"]) {
        Some(ColumnKind::Int)
    } else if has(&["CHAR", "CLOB", "TEXT"]) {
        Some(ColumnKind::Text)
    } else if has(&["BLOB"]) {
        Some(ColumnKind::Bytes)
    } else if has(&["REAL", "FLOA", "DOUB"]) {
        Some(ColumnKind::Float)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{ColumnInfo, ColumnKind, Value};

    use super::{Described, column_info, wire_bytes};

    fn info(declared: Option<&str>, first: Option<&Value>) -> ColumnInfo {
        let column = Described {
            name: "c".into(),
            declared: declared.map(Into::into),
            origin: None,
        };
        column_info(column, first)
    }

    #[test]
    fn declared_type_decides_first_then_the_first_value() {
        let text = Value::Text("a".into());
        let cases = [
            (Some("INTEGER"), Some(&text), "INTEGER", ColumnKind::Int),
            (
                Some("unsigned big int"),
                None,
                "unsigned big int",
                ColumnKind::Int,
            ),
            (Some("NVARCHAR(20)"), None, "NVARCHAR(20)", ColumnKind::Text),
            (Some("BLOB"), None, "BLOB", ColumnKind::Bytes),
            (
                Some("double precision"),
                None,
                "double precision",
                ColumnKind::Float,
            ),
            (
                Some("DECIMAL(10,2)"),
                Some(&Value::Int(1)),
                "DECIMAL(10,2)",
                ColumnKind::Int,
            ),
            (Some("DATETIME"), Some(&text), "DATETIME", ColumnKind::Text),
            (
                Some("DATETIME"),
                Some(&Value::Null),
                "DATETIME",
                ColumnKind::Text,
            ),
            (None, Some(&Value::Float(1.0)), "real", ColumnKind::Float),
            (
                None,
                Some(&Value::Bytes([1].into())),
                "blob",
                ColumnKind::Bytes,
            ),
            (None, Some(&Value::Null), "", ColumnKind::Text),
            (None, None, "", ColumnKind::Text),
        ];
        for (declared, first, db_type, kind) in cases {
            assert_eq!(
                info(declared, first),
                ColumnInfo::new("c", db_type, kind),
                "{declared:?} {first:?}"
            );
        }
    }

    #[test]
    fn wire_bytes_follow_the_value() {
        assert_eq!(wire_bytes(&Value::Null), 0);
        assert_eq!(wire_bytes(&Value::Int(1)), 8);
        assert_eq!(wire_bytes(&Value::Text("한글".into())), 6);
        assert_eq!(wire_bytes(&Value::Bytes([0; 3].into())), 3);
    }
}
