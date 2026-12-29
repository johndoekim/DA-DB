//! 다른 DB로 옮길 열과, 그 열을 읽는 문장(#170).

use super::batch::{ImportColumn, TextInBinary};
use super::convert::{CopyBlock, CopyFit, kind_fit};
use super::limit::plain_type;
use super::target::TargetColumn;
use crate::ident::{qualified_name, quote_identifier};
use crate::result::{ColumnInfo, ColumnKind};
use crate::sql_check::SqlDialect;

/// 보내는 열 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyField {
    /// 열 이름.
    pub name: Box<str>,
    /// DB가 쓰는 타입 표기.
    pub type_name: Box<str>,
    /// 읽어 온 값의 종류.
    pub kind: ColumnKind,
    how: Reading,
}

/// 열의 값을 읽는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    Plain,
    /// `ClickHouse`의 `String`. 바이트를 담고, UTF-8이면 글자로 온다. 바이너리 열에는 그 바이트를 그대로 넣는다.
    ByteString,
    /// 서버가 글자로 바꿔 보낸다(`::text`).
    AsText,
    /// `MySQL`의 `TIMESTAMP`. 시점(UTC)을 담지만 세션의 시간대로 보인다. 받는 열도 시점을 담으면 [`Self::Instant`]로 읽는다.
    SessionTime,
    /// `+00:00`이 붙은 UTC의 시각을 글자로 받는다.
    Instant,
    /// 읽을 수 없다.
    Blocked(CopyBlock),
}

impl CopyField {
    /// 테이블에서 읽을 열들. 앱이 값을 다 읽지 못하는 `PostgreSQL` 타입은 글자로 바꿔 읽는다.
    #[must_use]
    pub fn of_table(columns: &[ColumnInfo], dialect: SqlDialect) -> Vec<Self> {
        let as_text = |kind| {
            dialect == SqlDialect::Postgres
                && matches!(
                    kind,
                    ColumnKind::Other
                        | ColumnKind::Array
                        | ColumnKind::Range
                        | ColumnKind::Multirange
                        | ColumnKind::Composite
                )
        };
        Self::of(columns, |column| {
            if as_text(column.kind) {
                Reading::AsText
            } else if is_session_time(column.kind, &column.db_type, dialect) {
                Reading::SessionTime
            } else {
                readable(column, dialect, CopyBlock::Unreadable)
            }
        })
    }

    /// 쿼리 결과의 열들. 쿼리는 쓴 그대로 실행하므로 글자로 바꿔 읽지 못한다.
    #[must_use]
    pub fn of_query(columns: &[ColumnInfo], dialect: SqlDialect) -> Vec<Self> {
        let block = match dialect {
            SqlDialect::Postgres => CopyBlock::NeedsText,
            _ => CopyBlock::Unreadable,
        };
        Self::of(columns, |column| readable(column, dialect, block))
    }

    fn of(columns: &[ColumnInfo], how: impl Fn(&ColumnInfo) -> Reading) -> Vec<Self> {
        columns
            .iter()
            .map(|column| {
                let how = how(column);
                Self {
                    name: column.name.clone(),
                    type_name: column.db_type.clone(),
                    kind: match how {
                        Reading::AsText => ColumnKind::Text,
                        _ => column.kind,
                    },
                    how,
                }
            })
            .collect()
    }

    /// 이 열을 `dialect` DB의 `to` 열에 옮기는 방법.
    #[must_use]
    pub fn fit(&self, to: &TargetColumn, dialect: SqlDialect) -> CopyFit {
        match (self.how, self.kind, to.kind) {
            (Reading::Blocked(block), ..) => CopyFit::Blocked(block),
            (Reading::ByteString, _, ColumnKind::Bytes) => CopyFit::Same,
            (_, ColumnKind::Bytes, _) if is_byte_string(&to.type_name, dialect) => CopyFit::Same,
            _ => kind_fit(self.kind, to.kind),
        }
    }

    /// `to` 열에 옮길 때 읽을 열과, 넣을 값의 종류. 두 열이 모두 시점을 담으면 세션과 PC의 시간대가 달라도 같은 시점을 옮긴다.
    fn toward(&self, to: &TargetColumn, dialect: SqlDialect) -> (Self, ColumnKind) {
        let instant =
            to.kind == ColumnKind::TimestampTz || is_session_time(to.kind, &to.type_name, dialect);
        if !instant {
            return (self.clone(), to.kind);
        }
        let read = match self.how {
            Reading::SessionTime => Self {
                kind: ColumnKind::Text,
                how: Reading::Instant,
                ..self.clone()
            },
            _ => self.clone(),
        };
        (read, ColumnKind::TimestampTz)
    }

    fn text_in_binary(&self) -> TextInBinary {
        match self.how {
            Reading::ByteString => TextInBinary::ItsBytes,
            _ => TextInBinary::Refused,
        }
    }
}

/// 바이트를 담는 글자 타입인지. `Enum`도 글자로 오지만 정해진 이름만 담는다.
fn is_byte_string(type_name: &str, dialect: SqlDialect) -> bool {
    let name = plain_type(type_name);
    dialect == SqlDialect::ClickHouse && (name == "String" || name.starts_with("FixedString("))
}

/// `MySQL`의 `TIMESTAMP`인지. `DATETIME`과 종류가 같아 타입 표기로 가른다.
fn is_session_time(kind: ColumnKind, type_name: &str, dialect: SqlDialect) -> bool {
    dialect == SqlDialect::MySql
        && kind == ColumnKind::Timestamp
        && type_name
            .get(.."timestamp".len())
            .is_some_and(|name| name.eq_ignore_ascii_case("timestamp"))
}

/// 읽을 열과 넣을 열.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyColumns {
    /// 읽을 열. 문장의 결과 열과 순서가 같다.
    pub reads: Vec<CopyField>,
    /// 넣을 열. `field`는 [`Self::reads`]의 번호다.
    pub writes: Vec<ImportColumn>,
}

impl CopyColumns {
    /// 테이블에서 이은 열만 읽는다([`copy_select`]). `dialect`는 받는 DB의 것이다.
    #[must_use]
    pub fn of_table(links: &[(&CopyField, &TargetColumn)], dialect: SqlDialect) -> Self {
        let mut reads: Vec<CopyField> = Vec::new();
        let writes = links
            .iter()
            .map(|(field, to)| {
                let (read, kind) = field.toward(to, dialect);
                let text = read.text_in_binary();
                let field = reads.iter().position(|known| *known == read);
                let field = field.unwrap_or_else(|| {
                    reads.push(read);
                    reads.len() - 1
                });
                written(to, kind, field, text)
            })
            .collect();
        Self { reads, writes }
    }

    /// 쿼리의 결과 열은 모두 온다. 이름이 같은 열이 있을 수 있어 번호로 잇는다.
    #[must_use]
    pub fn of_query(
        fields: Vec<CopyField>,
        links: &[(usize, &TargetColumn)],
        dialect: SqlDialect,
    ) -> Self {
        let writes = links
            .iter()
            .filter_map(|&(ix, to)| {
                let (read, kind) = fields.get(ix)?.toward(to, dialect);
                Some(written(to, kind, ix, read.text_in_binary()))
            })
            .collect();
        Self {
            reads: fields,
            writes,
        }
    }
}

fn written(to: &TargetColumn, kind: ColumnKind, field: usize, text: TextInBinary) -> ImportColumn {
    ImportColumn {
        kind,
        text,
        ..to.taking(field)
    }
}

/// 글자로 바꾸지 않고 읽는 방법.
fn readable(column: &ColumnInfo, dialect: SqlDialect, block: CopyBlock) -> Reading {
    if is_byte_string(&column.db_type, dialect) {
        Reading::ByteString
    } else {
        unreadable(column.kind, dialect, block)
    }
}

/// `Other`는 DB마다 뜻이 다르다. SQL Server의 `sql_variant`는 값마다 제 종류로 온다. 나머지는 값 대신 `(geometry)`처럼 타입
/// 이름이 올 수 있다.
fn unreadable(kind: ColumnKind, dialect: SqlDialect, block: CopyBlock) -> Reading {
    if kind == ColumnKind::Other && dialect != SqlDialect::SqlServer {
        Reading::Blocked(block)
    } else {
        Reading::Plain
    }
}

/// 테이블에서 `fields`를 그 순서로 읽는 문장.
#[must_use]
pub fn copy_select(
    (schema, relation): (&str, &str),
    fields: &[CopyField],
    dialect: SqlDialect,
) -> String {
    let columns: Vec<String> = fields
        .iter()
        .map(|field| {
            let name = quote_identifier(&field.name, dialect);
            match field.how {
                Reading::AsText => format!("{name}::text"),
                Reading::Instant => mysql_instant(&name),
                Reading::Plain
                | Reading::ByteString
                | Reading::SessionTime
                | Reading::Blocked(_) => name.into_owned(),
            }
        })
        .collect();
    format!(
        "SELECT {} FROM {}",
        columns.join(", "),
        qualified_name(schema, relation, dialect)
    )
}

/// `TIMESTAMP` 열이 담은 시점을 UTC의 시각으로 읽는 식. `UNIX_TIMESTAMP`는 세션의 시간대를 거치지 않는다. 담을 수 있는 시점은
/// 1초부터라 0은 `0000-00-00`뿐이고, 1970년으로 바꾸지 않고 그대로 보내 받는 쪽이 거절하게 한다.
fn mysql_instant(name: &str) -> String {
    format!(
        "IF(UNIX_TIMESTAMP({name}) = 0, CAST({name} AS CHAR), \
         CONCAT(TIMESTAMP'1970-01-01 00:00:00' + INTERVAL UNIX_TIMESTAMP({name}) SECOND, \
         '+00:00')) AS {name}"
    )
}

#[cfg(test)]
mod tests {
    use super::{CopyColumns, CopyField, copy_select};
    use crate::import::batch::{EmptyFields, IdentityValues, ImportPlan, ImportWriter, RowError};
    use crate::import::convert::{CopyBlock, CopyFit};
    use crate::import::target::{TargetColumn, TargetNull, TargetValue};
    use crate::result::{ColumnInfo, ColumnKind};
    use crate::sql_check::SqlDialect;
    use crate::value::{FixedOffset, Value};

    fn columns() -> Vec<ColumnInfo> {
        vec![
            ColumnInfo::new("id", "int4", ColumnKind::Int),
            ColumnInfo::new("Mac", "macaddr", ColumnKind::Other),
            ColumnInfo::new("tags", "_text", ColumnKind::Array),
        ]
    }

    #[test]
    fn unreadable_types_of_a_table_are_read_as_text() {
        let fields = CopyField::of_table(&columns(), SqlDialect::Postgres);
        let [id, mac, tags] = fields.as_slice() else {
            panic!("열이 셋이어야 한다");
        };
        assert_eq!(
            copy_select(
                ("app", "Items"),
                &[tags.clone(), id.clone(), mac.clone()],
                SqlDialect::Postgres
            ),
            "SELECT tags::text, id, \"Mac\"::text FROM app.\"Items\""
        );
        let fit =
            |field: &CopyField, kind| field.fit(&target("to", "", kind), SqlDialect::Postgres);
        assert_eq!(fit(mac, ColumnKind::Text), CopyFit::Same);
        assert_eq!(fit(tags, ColumnKind::Array), CopyFit::Converted);
        assert_eq!(
            fit(tags, ColumnKind::Bytes),
            CopyFit::Blocked(CopyBlock::Kinds)
        );
    }

    #[test]
    fn unreadable_types_of_a_query_are_blocked() {
        let fits = |dialect| -> Vec<CopyFit> {
            CopyField::of_query(&columns(), dialect)
                .iter()
                .map(|field| field.fit(&target("to", "", ColumnKind::Text), SqlDialect::MySql))
                .collect()
        };
        let (same, converted) = (CopyFit::Converted, CopyFit::Converted);
        assert_eq!(
            fits(SqlDialect::Postgres),
            [same, CopyFit::Blocked(CopyBlock::NeedsText), converted]
        );
        assert_eq!(
            fits(SqlDialect::MySql)[1],
            CopyFit::Blocked(CopyBlock::Unreadable)
        );
        assert_eq!(fits(SqlDialect::SqlServer)[1], CopyFit::Converted);
    }

    fn target(name: &str, type_name: &str, kind: ColumnKind) -> TargetColumn {
        TargetColumn {
            name: name.into(),
            type_name: type_name.into(),
            kind,
            otherwise: TargetValue::Default,
            null: TargetNull::Kept,
            limit: None,
        }
    }

    /// `ClickHouse`의 `String`은 바이트를 담아 바이너리 열과 서로 옮긴다. 다른 글자 열과 `Enum`은 아니다.
    #[test]
    fn byte_strings_and_binary_columns_hold_the_same() {
        use ColumnKind::{Bytes, Text};
        use SqlDialect::{ClickHouse, Postgres};
        let blocked = CopyFit::Blocked(CopyBlock::Kinds);
        let source = |type_name: &str, kind, dialect| {
            CopyField::of_table(&[ColumnInfo::new("c", type_name, kind)], dialect).remove(0)
        };
        for (type_name, expected) in [
            ("String", CopyFit::Same),
            ("Nullable(FixedString(16))", CopyFit::Same),
            ("LowCardinality(Nullable(String))", CopyFit::Same),
            ("Enum8('String' = 1)", blocked),
        ] {
            let from = source(type_name, Text, ClickHouse);
            let binary = target("c", "bytea", Bytes);
            assert_eq!(from.fit(&binary, Postgres), expected, "{type_name}에서");
            let from = source("bytea", Bytes, Postgres);
            let to = target("c", type_name, Text);
            assert_eq!(from.fit(&to, ClickHouse), expected, "{type_name}으로");
        }
        let text = source("text", Text, Postgres);
        assert_eq!(text.fit(&target("c", "bytea", Bytes), Postgres), blocked);
        let binary = source("bytea", Bytes, Postgres);
        assert_eq!(binary.fit(&target("c", "text", Text), Postgres), blocked);
    }

    /// UTF-8인 바이트는 글자로 오고 아닌 것은 바이트로 온다. 둘 다 원래 바이트로 들어간다.
    #[test]
    fn byte_strings_are_written_as_their_bytes() {
        let source = [ColumnInfo::new("c", "String", ColumnKind::Text)];
        let binary = target("c", "bytea", ColumnKind::Bytes);
        let written = |from| {
            let fields = CopyField::of_table(&source, from);
            let columns = CopyColumns::of_table(&[(&fields[0], &binary)], SqlDialect::Postgres);
            let mut writer = ImportWriter::new(ImportPlan {
                schema: "s".into(),
                relation: "t".into(),
                columns: columns.writes,
                width: columns.reads.len(),
                empty: EmptyFields::default(),
                null_text: None,
                identity: IdentityValues::default(),
                dialect: SqlDialect::Postgres,
            });
            for (number, value) in (1..).zip([
                Value::Text("가".into()),
                Value::Bytes([0, 0xFF].into()),
                Value::Text("".into()),
            ]) {
                writer.push_values(&[value], number, &FixedOffset::from_seconds(0))?;
            }
            Ok::<_, RowError>(writer.finish().map(|batch| batch.sql().to_owned()))
        };
        assert_eq!(
            written(SqlDialect::ClickHouse),
            Ok(Some(
                r"INSERT INTO s.t (c) VALUES (E'\\xeab080'), (E'\\x00ff'), (E'\\x')".to_owned()
            ))
        );
        assert!(written(SqlDialect::Sqlite).is_err(), "글자를 담는 타입이다");
    }

    /// `MySQL`의 `TIMESTAMP`는 시점을 담는 열로 갈 때만 UTC로 읽는다. 시간대가 없는 열에는 화면에 보이는 시각이 그대로 간다.
    #[test]
    fn session_times_move_as_instants_between_instants() {
        use ColumnKind::{Text, Timestamp, TimestampTz};
        let source = [
            ColumnInfo::new("made", "timestamp", Timestamp),
            ColumnInfo::new("due", "datetime", Timestamp),
        ];
        let fields = CopyField::of_table(&source, SqlDialect::MySql);
        let zoned = target("made", "timestamptz", TimestampTz);
        let shown = target("shown", "timestamp", Timestamp);
        let due = target("due", "timestamptz", TimestampTz);
        let columns = CopyColumns::of_table(
            &[
                (&fields[0], &zoned),
                (&fields[0], &shown),
                (&fields[1], &due),
                (&fields[1], &shown),
            ],
            SqlDialect::Postgres,
        );
        let written: Vec<_> = columns
            .writes
            .iter()
            .map(|column| (column.kind, column.field))
            .collect();
        assert_eq!(
            written,
            [
                (TimestampTz, 0),
                (Timestamp, 1),
                (TimestampTz, 2),
                (Timestamp, 2)
            ]
        );
        let kinds: Vec<_> = columns.reads.iter().map(|field| field.kind).collect();
        assert_eq!(kinds, [Text, Timestamp, Timestamp]);
        let select = copy_select(("app", "t"), &columns.reads, SqlDialect::MySql);
        assert!(select.contains("UNIX_TIMESTAMP(made)"), "{select}");
        assert!(
            select.ends_with(" AS made, made, due FROM app.t"),
            "{select}"
        );
    }

    #[test]
    fn instants_stay_instants_in_mysql() {
        use ColumnKind::{Timestamp, TimestampTz};
        let source = [
            ColumnInfo::new("at", "timestamptz", TimestampTz),
            ColumnInfo::new("at", "timestamp", Timestamp),
        ];
        let fields = CopyField::of_query(&source, SqlDialect::Postgres);
        let (instant, wall) = (
            target("a", "timestamp(6)", Timestamp),
            target("b", "datetime", Timestamp),
        );
        let columns = CopyColumns::of_query(
            fields.clone(),
            &[(0, &instant), (0, &wall), (1, &instant)],
            SqlDialect::MySql,
        );
        let written: Vec<_> = columns
            .writes
            .iter()
            .map(|column| (&*column.name, column.kind, column.field))
            .collect();
        assert_eq!(
            written,
            [
                ("a", TimestampTz, 0),
                ("b", Timestamp, 0),
                ("a", TimestampTz, 1)
            ]
        );
        assert_eq!(columns.reads, fields);
    }
}
