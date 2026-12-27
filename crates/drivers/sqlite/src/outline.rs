//! 스키마 전체의 구조(#174). 파일을 읽는 것이라 테이블마다 읽는다.
//!
//! 표 모양의 `PRAGMA`가 알려 주지 않는 것(검사 제약, 정렬 규칙, 제약의 `ON CONFLICT`와 `DEFERRABLE`, 인덱스의 식과 조건)은 저장된 `CREATE`
//! 글에서 읽는다.

use std::collections::HashMap;

use dadb_core::{
    ForeignTarget, OutlinedColumn, OutlinedPart, OutlinedRelation, PartKind, RelationInfo,
    RelationKind, SchemaOutline, SqlDialect, create_index_condition, create_table_clauses,
    create_table_columns, created_body, foreign_key_text, key_text, quote_identifier,
};
use rusqlite::{Connection, ErrorCode};

use crate::catalog::{
    RELATIONS_SQL, index_columns, index_list, name, primary_key, relation_kind, schema_table, text,
};
use crate::ddl::column_details;

const DIALECT: SqlDialect = SqlDialect::Sqlite;

/// 외래 키의 열과 규칙. 줄의 차례는 `catalog::FOREIGN_KEYS_SQL`과 같다.
const FOREIGN_KEYS_SQL: &str = "SELECT id, \"table\", \"from\", \"to\", on_delete, on_update \
     FROM pragma_foreign_key_list(?2, ?1) ORDER BY id DESC, seq";

/// 인덱스 키의 방향과 정렬 규칙.
const INDEX_ORDER_SQL: &str =
    "SELECT name, desc, coll FROM pragma_index_xinfo(?2, ?1) WHERE key = 1 ORDER BY seqno";

/// 목록을 읽는 문장을 연 채로 관계를 읽는다. 취소는 도는 문장이 있는 동안에만 남는다(`catalog::find_names`와 같다).
pub(crate) fn schema_outline(
    conn: &Connection,
    schema: &str,
    relation: Option<&str>,
) -> rusqlite::Result<SchemaOutline> {
    let mut statement = conn.prepare(RELATIONS_SQL)?;
    let mut rows = statement.query([schema])?;
    // 없는 스키마에는 읽을 목록이 없어 첫 관계를 만났을 때 읽는다.
    let mut stored: Option<Stored> = None;
    let mut relations = Vec::new();
    while let Some(row) = rows.next()? {
        let (name, listed) = (name(row, 0)?, row.get_ref(1)?.as_str()?);
        if relation.is_none_or(|wanted| name.eq_ignore_ascii_case(wanted)) {
            let stored = match &mut stored {
                Some(stored) => stored,
                empty => empty.insert(Stored::read(conn, schema, relation)?),
            };
            let kind = relation_kind(listed);
            let is_plain = listed == "table";
            let info = RelationInfo { name, kind };
            relations.push(read(conn, schema, stored, info, is_plain)?);
        }
    }
    Ok(SchemaOutline {
        relations,
        collation: None,
    })
}

/// 저장된 `CREATE` 글. 테이블과 인덱스마다 찾으면 그때마다 목록 전체를 훑어, 수가 늘수록 느려진다.
struct Stored {
    /// 테이블과 뷰.
    relations: HashMap<Box<str>, Box<str>>,
    /// `CREATE INDEX`로 만든 인덱스.
    indexes: HashMap<Box<str>, Box<str>>,
}

impl Stored {
    fn read(conn: &Connection, schema: &str, relation: Option<&str>) -> rusqlite::Result<Self> {
        let sql = format!(
            "SELECT type, name, sql FROM {} \
             WHERE sql IS NOT NULL AND (?1 IS NULL OR tbl_name = ?1 COLLATE NOCASE)",
            schema_table(schema)
        );
        let mut stored = Self {
            relations: HashMap::new(),
            indexes: HashMap::new(),
        };
        let mut statement = conn.prepare(&sql)?;
        let mut rows = statement.query([relation])?;
        while let Some(row) = rows.next()? {
            let kept = match row.get_ref(0)?.as_str()? {
                "table" | "view" => &mut stored.relations,
                "index" => &mut stored.indexes,
                _ => continue,
            };
            kept.insert(name(row, 1)?, name(row, 2)?);
        }
        Ok(stored)
    }
}

/// 관계 하나. `is_plain`은 가상 테이블이 아닌 테이블인지다.
fn read(
    conn: &Connection,
    schema: &str,
    stored: &Stored,
    info: RelationInfo,
    is_plain: bool,
) -> rusqlite::Result<OutlinedRelation> {
    let create = stored.relations.get(&info.name).map(|sql| &**sql);
    let mut relation = OutlinedRelation::bare(info);
    relation.columns = match columns(conn, schema, &relation.name, create) {
        Ok(columns) => columns,
        Err(err) if err.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) => {
            return Err(err);
        }
        // 없어진 테이블을 가리키는 뷰, 이 앱에 없는 모듈로 만든 가상 테이블은 열을 읽지 못한다. 본문은 견준다.
        Err(_) => Vec::new(),
    };
    if relation.kind == RelationKind::View {
        relation.definition = create
            .and_then(|sql| created_body(sql, "VIEW", DIALECT))
            .map(Into::into);
        return Ok(relation);
    }
    if !is_plain {
        // 모듈과 그 인자(`USING fts5(a, b)`).
        relation.options = create
            .and_then(|sql| created_body(sql, "TABLE", DIALECT))
            .map(Into::into);
        return Ok(relation);
    }
    let clauses = create
        .and_then(|sql| create_table_clauses(sql, DIALECT))
        .unwrap_or_default();
    relation.options = (!clauses.options.is_empty()).then(|| {
        let options: Vec<String> = clauses
            .options
            .iter()
            .map(|option| option.to_ascii_uppercase())
            .collect();
        options.join(", ").into()
    });
    relation.parts = keys_and_indexes(conn, schema, stored, &relation.name)?;
    relation
        .parts
        .extend(foreign_keys(conn, schema, &relation.name)?);
    relation.parts.extend(
        clauses
            .checks
            .iter()
            .map(|check| unnamed(PartKind::Check, format!("CHECK ({check})").into())),
    );
    relation.parts.sort_unstable();
    Ok(relation)
}

/// 이름 없는 제약. SQLite 엔진은 적은 이름도 알려 주지 않는다.
fn unnamed(kind: PartKind, text: Box<str>) -> OutlinedPart {
    OutlinedPart {
        kind,
        name: None,
        text,
    }
}

fn columns(
    conn: &Connection,
    schema: &str,
    relation: &str,
    create: Option<&str>,
) -> rusqlite::Result<Vec<OutlinedColumn>> {
    let details = column_details(conn, schema, relation, create)?;
    // 저장된 글에서 읽은 열 정의. 수가 다르면(읽지 못함) 쓰지 않는다.
    let clauses = create
        .and_then(|sql| create_table_columns(sql, DIALECT))
        .filter(|clauses| clauses.len() == details.len())
        .unwrap_or_default();
    Ok(details
        .into_iter()
        .enumerate()
        .map(|(position, mut detail)| {
            // 타입은 적은 글 그대로 온다. 엔진은 대소문자를 가리지 않는다.
            detail.meta.type_name = detail.meta.type_name.to_ascii_uppercase().into();
            OutlinedColumn {
                detail,
                collation: clauses
                    .get(position)
                    .and_then(|clause| clause.collation)
                    .map(|name| name.to_ascii_uppercase().into()),
                extra: None,
            }
        })
        .collect())
}

/// 기본 키, 고유 제약, 인덱스.
fn keys_and_indexes(
    conn: &Connection,
    schema: &str,
    stored: &Stored,
    relation: &str,
) -> rusqlite::Result<Vec<OutlinedPart>> {
    let quoted = |names: &[Box<str>]| -> Vec<Box<str>> {
        names
            .iter()
            .map(|name| quote_identifier(name, DIALECT).into())
            .collect()
    };
    let mut parts = Vec::new();
    let primary = primary_key(conn, schema, relation)?;
    if !primary.is_empty() {
        let text = key_text("PRIMARY KEY", &quoted(&primary));
        parts.push(unnamed(PartKind::PrimaryKey, text));
    }
    for (index, unique, origin) in index_list(conn, schema, relation)? {
        match &*origin {
            // 기본 키는 위에서 담았다. 정수 하나인 기본 키에는 인덱스가 없다.
            "pk" => {}
            "u" => {
                let columns = index_columns(conn, schema, &index)?;
                parts.push(unnamed(
                    PartKind::Unique,
                    key_text("UNIQUE", &quoted(&columns)),
                ));
            }
            _ => {
                let text = index_text(conn, schema, stored, &index, unique)?;
                parts.push(OutlinedPart {
                    kind: PartKind::Index,
                    name: Some(index),
                    text,
                });
            }
        }
    }
    Ok(parts)
}

/// `CREATE INDEX`로 만든 인덱스의 정의: `UNIQUE INDEX (a DESC, lower(b)) WHERE a > 0`.
fn index_text(
    conn: &Connection,
    schema: &str,
    stored: &Stored,
    index: &str,
    unique: bool,
) -> rusqlite::Result<Box<str>> {
    // 식 항목은 글이고 이름이 NULL이다.
    let terms = index_columns(conn, schema, index)?;
    let orders: Vec<(bool, bool, Option<Box<str>>)> = conn
        .prepare(INDEX_ORDER_SQL)?
        .query_map([schema, index], |row| {
            Ok((text(row, 0)?.is_some(), row.get(1)?, text(row, 2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let terms: Vec<Box<str>> = terms
        .iter()
        .zip(orders)
        .map(|(term, (is_column, descending, collation))| {
            let mut text = if is_column {
                quote_identifier(term, DIALECT).into_owned()
            } else {
                term.to_string()
            };
            if let Some(collation) = collation.filter(|name| !name.eq_ignore_ascii_case("BINARY")) {
                text.push_str(" COLLATE ");
                text.push_str(&collation.to_ascii_uppercase());
            }
            if descending {
                text.push_str(" DESC");
            }
            text.into()
        })
        .collect();
    let keyword = if unique { "UNIQUE INDEX" } else { "INDEX" };
    let body = key_text(keyword, &terms);
    let create = stored.indexes.get(index);
    Ok(create
        .and_then(|sql| create_index_condition(sql, DIALECT))
        .map_or(body.clone(), |condition| {
            format!("{body} WHERE {condition}").into()
        }))
}

/// 모으는 중인 외래 키: 번호, 대상 테이블, 규칙, 열, 대상 열.
type OpenKey = (i64, Box<str>, [Box<str>; 2], Vec<Box<str>>, Vec<Box<str>>);

/// 외래 키. 대상 열을 적지 않은 것은 대상의 기본 키를 가리킨다.
fn foreign_keys(
    conn: &Connection,
    schema: &str,
    relation: &str,
) -> rusqlite::Result<Vec<OutlinedPart>> {
    let mut keys: Vec<OpenKey> = Vec::new();
    let mut statement = conn.prepare(FOREIGN_KEYS_SQL)?;
    let mut rows = statement.query([schema, relation])?;
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        let (from, to) = (name(row, 2)?, text(row, 3)?);
        match keys.last_mut() {
            Some((last, _, _, columns, targets)) if *last == id => {
                columns.push(from);
                targets.extend(to);
            }
            _ => {
                let rules = [name(row, 4)?, name(row, 5)?];
                let targets = to.into_iter().collect();
                keys.push((id, name(row, 1)?, rules, vec![from], targets));
            }
        }
    }
    keys.into_iter()
        .map(|(_, table, [on_delete, on_update], columns, targets)| {
            let target = ForeignTarget {
                schema: schema.into(),
                columns: if targets.is_empty() {
                    primary_key(conn, schema, &table)?
                } else {
                    targets.into()
                },
                relation: table,
            };
            let rules = [&*on_delete, &*on_update];
            let text = foreign_key_text(&columns, &target, rules, schema, DIALECT);
            Ok(unnamed(PartKind::ForeignKey, text))
        })
        .collect()
}
