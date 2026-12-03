//! 스키마 트리 조회. SQLite 엔진의 표 모양 `PRAGMA`(`pragma_table_list` 등)를 읽는다.

use dadb_core::{ColumnKey, ColumnMeta, Nullability, RelationInfo, RelationKind, SchemaInfo};
use rusqlite::{Connection, Row};

/// 붙인 DB. 임시 테이블이 사는 `temp`는 뺀다.
const SCHEMAS_SQL: &str = "SELECT name FROM pragma_database_list WHERE name <> 'temp' ORDER BY seq";

/// `sqlite_`로 시작하는 이름은 SQLite 엔진이 쓰는 내부 테이블이고, 그림자 테이블(`shadow`)은 가상 테이블의 속이다.
const RELATIONS_SQL: &str = "SELECT name, type FROM pragma_table_list \
     WHERE schema = ?1 COLLATE NOCASE AND type IN ('table', 'virtual', 'view') \
       AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
     ORDER BY name COLLATE NOCASE, name";

/// 숨은 열(`hidden` 1, 가상 테이블의 명령용 열)은 빼고 생성 열(2, 3)은 넣는다.
const COLUMNS_SQL: &str = "SELECT name, type, \"notnull\", pk FROM pragma_table_xinfo(?2, ?1) \
     WHERE hidden <> 1 ORDER BY cid";

const SCHEMA_EXISTS_SQL: &str =
    "SELECT EXISTS (SELECT 1 FROM pragma_database_list WHERE name = ?1 COLLATE NOCASE)";

/// 이름 칸. SQLite 엔진은 이름이 UTF-8인지 검사하지 않으므로 깨진 글자는 `U+FFFD`로 바꾼다. 하나 때문에 목록 전체가
/// 실패하면 안 된다.
fn name(row: &Row<'_>, index: usize) -> rusqlite::Result<Box<str>> {
    let bytes = row.get_ref(index)?.as_bytes()?;
    Ok(String::from_utf8_lossy(bytes).into())
}

pub(crate) fn schemas(conn: &Connection) -> rusqlite::Result<Vec<SchemaInfo>> {
    conn.prepare(SCHEMAS_SQL)?
        .query_map([], |row| {
            Ok(SchemaInfo {
                name: name(row, 0)?,
            })
        })?
        .collect()
}

pub(crate) fn relations(conn: &Connection, schema: &str) -> rusqlite::Result<Vec<RelationInfo>> {
    conn.prepare(RELATIONS_SQL)?
        .query_map([schema], |row| {
            let kind: Box<str> = row.get(1)?;
            Ok(RelationInfo {
                name: name(row, 0)?,
                kind: if &*kind == "view" {
                    RelationKind::View
                } else {
                    RelationKind::Table
                },
            })
        })?
        .collect()
}

pub(crate) fn columns(
    conn: &Connection,
    schema: &str,
    relation: &str,
) -> rusqlite::Result<Vec<ColumnMeta>> {
    // 없는 스키마를 넣으면 빈 결과가 아니라 에러(`unknown database`)다.
    if !conn.query_row(SCHEMA_EXISTS_SQL, [schema], |row| row.get::<_, bool>(0))? {
        return Ok(Vec::new());
    }
    let mut found: Vec<ColumnMeta> = conn
        .prepare(COLUMNS_SQL)?
        .query_map([schema, relation], |row| {
            Ok(ColumnMeta {
                name: name(row, 0)?,
                type_name: name(row, 1)?,
                nullability: if row.get(2)? {
                    Nullability::NotNull
                } else {
                    Nullability::Nullable
                },
                key: if row.get::<_, i64>(3)? > 0 {
                    ColumnKey::Primary
                } else {
                    ColumnKey::Plain
                },
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    mark_rowid_key(&mut found);
    Ok(found)
}

/// `INTEGER PRIMARY KEY` 하나짜리 기본 키는 rowid라 NULL이 들어가지 않는다. 그 밖의 기본 키 열은 SQLite 엔진이 NULL을 받으므로
/// (`WITHOUT ROWID` 제외, 그때는 `notnull`이 1이다) 그대로 둔다.
fn mark_rowid_key(columns: &mut [ColumnMeta]) {
    let mut keys = columns
        .iter_mut()
        .filter(|column| column.key == ColumnKey::Primary);
    if let (Some(key), None) = (keys.next(), keys.next())
        && key.type_name.eq_ignore_ascii_case("INTEGER")
    {
        key.nullability = Nullability::NotNull;
    }
}
