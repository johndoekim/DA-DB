//! 스키마 전체의 구조(#174). 테이블이 몇 개든 일곱 번 묻는다: 관계, 뷰의 본문, 열, 인덱스, 외래 키의 열과 규칙, 검사 제약.
//!
//! 표끼리 SQL로 잇지 않고 받아서 묶는다. `information_schema`의 이름 칸은 서버와 버전마다 정렬이 달라 대소문자만 다른 이름이
//! 섞인다. 줄의 순서도 같은 까닭에 테이블 이름의 바이트로 정한다.

use std::collections::HashMap;
use std::fmt::Write as _;

use dadb_core::{
    ColumnDetail, ColumnSource, ForeignTarget, OutlinedColumn, OutlinedPart, OutlinedRelation,
    PartKind, QueryError, RelationInfo, RelationKind, SchemaOutline, SqlDialect, foreign_key_text,
    quote_identifier, without_home,
};

use crate::catalog::{
    IndexExpressions, TextRow, cell, column_meta, name_literal, relation_kind, runs, text_rows,
};
use crate::connection::MySqlConnection;
use crate::ddl::{column_source, non_empty};
use crate::handshake::Flavor;

const DIALECT: SqlDialect = SqlDialect::MySql;

/// 서버마다 있거나 없는 칸과 표.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Offered {
    flavor: Flavor,
    expressions: IndexExpressions,
    /// 공간 열의 좌표계. MySQL 8.0.3부터다.
    srid: &'static str,
    /// 옵티마이저가 쓰지 않는 인덱스인지. 쓰지 않으면 이 식이 참이다.
    hidden_index: &'static str,
    checks: Checks,
}

/// 검사 제약을 읽는 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Checks {
    /// 테이블은 `TABLE_CONSTRAINTS`에 있다(MySQL 8.0.16부터).
    BesideTables,
    /// `CHECK_CONSTRAINTS`에 테이블도 있다(MariaDB 10.2.22부터).
    WithTables,
    /// 서버에 검사 제약이 없거나 알려 주지 않는다.
    Absent,
}

impl Offered {
    pub(crate) fn of(flavor: Flavor, version: (u16, u16, u16)) -> Self {
        let mysql = flavor == Flavor::MySql;
        Self {
            flavor,
            expressions: IndexExpressions::of(flavor, version),
            srid: if mysql && version >= (8, 0, 3) {
                "SRS_ID"
            } else {
                "NULL"
            },
            hidden_index: match flavor {
                Flavor::MySql if version >= (8, 0, 0) => "IS_VISIBLE = 'NO'",
                Flavor::MariaDb if version >= (10, 6, 0) => "IGNORED = 'YES'",
                _ => "0",
            },
            checks: match flavor {
                Flavor::MySql if version >= (8, 0, 16) => Checks::BesideTables,
                Flavor::MariaDb if version >= (10, 2, 22) => Checks::WithTables,
                _ => Checks::Absent,
            },
        }
    }
}

pub(crate) async fn schema_outline(
    conn: &mut MySqlConnection,
    offered: Offered,
    schema: &str,
    relation: Option<&str>,
) -> Result<SchemaOutline, QueryError> {
    // 표마다 스키마와 테이블의 칸 이름이 같다.
    let scope = match relation {
        Some(relation) => format!(
            "TABLE_SCHEMA = {} AND TABLE_NAME = {}",
            name_literal(schema),
            name_literal(relation)
        ),
        None => format!("TABLE_SCHEMA = {}", name_literal(schema)),
    };
    let home = |text: &str| -> Box<str> { without_home(text, schema, DIALECT).into() };
    let relations = relations(conn, &scope, &home).await?;
    if relations.is_empty() {
        return Ok(SchemaOutline::default());
    }

    let sql = format!(
        "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT, EXTRA, \
                GENERATION_EXPRESSION, COLUMN_COMMENT, COLLATION_NAME, {}, TABLE_NAME \
         FROM information_schema.COLUMNS WHERE {scope} ORDER BY ORDINAL_POSITION",
        offered.srid
    );
    let columns = text_rows(conn, &sql).await?;
    let columns = columns
        .iter()
        .filter_map(|row| Some((cell(row, 10)?.into(), column(row, offered.flavor, &home)?)));

    let mut parts = indexes(conn, offered, &scope).await?;
    parts.extend(foreign_keys(conn, schema, &scope).await?);
    parts.extend(checks(conn, offered.checks, schema, relation, &home).await?);
    Ok(SchemaOutline::of(relations, columns, parts))
}

async fn relations(
    conn: &mut MySqlConnection,
    scope: &str,
    home: &impl Fn(&str) -> Box<str>,
) -> Result<Vec<OutlinedRelation>, QueryError> {
    let sql = format!(
        "SELECT TABLE_NAME, TABLE_TYPE, TABLE_COMMENT, ENGINE, CREATE_OPTIONS \
         FROM information_schema.TABLES WHERE {scope} ORDER BY TABLE_NAME, CAST(TABLE_NAME AS BINARY)"
    );
    let mut relations: Vec<OutlinedRelation> = text_rows(conn, &sql)
        .await?
        .iter()
        .filter_map(|row| {
            let stored = cell(row, 1).unwrap_or_default();
            let kind = relation_kind(stored)?;
            let mut relation = OutlinedRelation::bare(RelationInfo {
                name: cell(row, 0)?.into(),
                kind,
            });
            // 뷰의 `TABLE_COMMENT`는 `VIEW`라는 글이다.
            if kind == RelationKind::Table {
                relation.comment = non_empty(cell(row, 2));
                let versioned = stored == "SYSTEM VERSIONED";
                let options = [
                    cell(row, 3).map(|engine| format!("ENGINE = {engine}")),
                    versioned.then(|| "WITH SYSTEM VERSIONING".to_owned()),
                    // `partitioned`, `row_format=COMPRESSED` 등. 적은 것만 있다.
                    non_empty(cell(row, 4)).map(String::from),
                ];
                let options: Vec<String> = options.into_iter().flatten().collect();
                relation.options = (!options.is_empty()).then(|| options.join(", ").into());
            }
            Some(relation)
        })
        .collect();
    if relations
        .iter()
        .all(|found| found.kind != RelationKind::View)
    {
        return Ok(relations);
    }
    let sql = format!(
        "SELECT TABLE_NAME, VIEW_DEFINITION, CHECK_OPTION, SECURITY_TYPE \
         FROM information_schema.VIEWS WHERE {scope}"
    );
    for row in text_rows(conn, &sql).await? {
        // 볼 권한(`SHOW VIEW`)이 없으면 빈 글이다.
        let body = non_empty(cell(&row, 1));
        let view = relations
            .iter_mut()
            .find(|found| Some(&*found.name) == cell(&row, 0));
        let (Some(view), Some(body)) = (view, body) else {
            continue;
        };
        let mut options = Vec::new();
        if cell(&row, 3) == Some("INVOKER") {
            options.push("SQL SECURITY INVOKER".to_owned());
        }
        if let Some(check @ ("CASCADED" | "LOCAL")) = cell(&row, 2) {
            options.push(format!("WITH {check} CHECK OPTION"));
        }
        view.options = (!options.is_empty()).then(|| options.join(", ").into());
        view.definition = Some(home(&body));
    }
    Ok(relations)
}

/// 열 하나. 칸의 순서는 [`schema_outline`]의 조회와 같다.
fn column(
    row: &TextRow,
    flavor: Flavor,
    home: &impl Fn(&str) -> Box<str>,
) -> Option<OutlinedColumn> {
    let extra = cell(row, 5).unwrap_or_default();
    let expression = home(cell(row, 6).unwrap_or_default());
    let mut source = column_source(flavor, cell(row, 4), extra, &expression);
    let extra = extra.to_ascii_uppercase();
    if let Some(ColumnSource::Default(value)) = &mut source
        && extra.contains("DEFAULT_GENERATED")
        && !value.to_ascii_uppercase().starts_with("CURRENT_TIMESTAMP")
    {
        // MySQL 서버는 식(`uuid()`)과 글자(`'uuid()'`)를 같은 글로 준다. 식은 괄호로 감싸 적는다.
        *value = format!("({value})").into();
    }
    Some(OutlinedColumn {
        detail: ColumnDetail {
            meta: column_meta(row, &extra)?,
            source,
            comment: non_empty(cell(row, 7)),
        },
        collation: cell(row, 8).map(Into::into),
        extra: rest_of_extra(&extra, cell(row, 9)),
    })
}

/// `EXTRA`에서 값이 오는 곳([`column_source`])을 뺀 나머지(`ON UPDATE CURRENT_TIMESTAMP`, `INVISIBLE` 등)와 좌표계.
fn rest_of_extra(extra: &str, srid: Option<&str>) -> Option<Box<str>> {
    const TOLD: [&str; 5] = [
        "DEFAULT_GENERATED",
        "AUTO_INCREMENT",
        "VIRTUAL GENERATED",
        "STORED GENERATED",
        "PERSISTENT GENERATED",
    ];
    let mut rest = TOLD
        .iter()
        .fold(extra.to_owned(), |rest, told| rest.replace(told, " "));
    if let Some(srid) = srid {
        let _ = write!(rest, " SRID {srid}");
    }
    let words: Vec<&str> = rest
        .split([' ', ','])
        .filter(|word| !word.is_empty())
        .collect();
    (!words.is_empty()).then(|| words.join(" ").into())
}

type Parts = Vec<(Box<str>, OutlinedPart)>;

/// 인덱스. 이 서버에서는 기본 키와 고유 제약도 인덱스다.
async fn indexes(
    conn: &mut MySqlConnection,
    offered: Offered,
    scope: &str,
) -> Result<Parts, QueryError> {
    let expression = match offered.expressions {
        IndexExpressions::Listed => "EXPRESSION",
        IndexExpressions::Absent => "NULL",
    };
    let sql = format!(
        "SELECT TABLE_NAME, INDEX_NAME, NON_UNIQUE, INDEX_TYPE, INDEX_COMMENT, \
                CASE WHEN {} THEN 'HIDDEN' END, COLUMN_NAME, {expression}, COLLATION, SUB_PART \
         FROM information_schema.STATISTICS WHERE {scope} \
         ORDER BY CAST(TABLE_NAME AS BINARY), INDEX_NAME, SEQ_IN_INDEX",
        offered.hidden_index
    );
    let rows = text_rows(conn, &sql).await?;
    Ok(runs(&rows, |row| Some((cell(row, 0)?, cell(row, 1)?)))
        .into_iter()
        .map(|((table, name), members)| (table.into(), index(name, &members, offered.flavor)))
        .collect())
}

/// 인덱스 하나의 줄들. 뒤의 네 칸만 줄마다 다르다.
fn index(name: &str, members: &[&TextRow], flavor: Flavor) -> OutlinedPart {
    let shared = |at: usize| members.first().and_then(|row| cell(row, at));
    // `BTREE`, `HASH`, `RTREE`, `FULLTEXT`, `SPATIAL`, `VECTOR`.
    let method = shared(3).unwrap_or("BTREE");
    let by_method = matches!(method, "BTREE" | "HASH" | "RTREE");
    let kind = if name == "PRIMARY" {
        PartKind::PrimaryKey
    } else if shared(2) == Some("0") {
        PartKind::Unique
    } else {
        PartKind::Index
    };
    let terms: Vec<String> = members
        .iter()
        .map(|row| {
            let mut term = match (cell(row, 6), cell(row, 7)) {
                (Some(column), _) => quote_identifier(column, DIALECT).into_owned(),
                (None, expression) => format!("({})", expression.unwrap_or("?")),
            };
            // 공간 인덱스의 앞부분 길이는 서버가 채운 값이다.
            if let (Some(length), true) = (cell(row, 9), by_method) {
                let _ = write!(term, "({length})");
            }
            if cell(row, 8) == Some("D") {
                term.push_str(" DESC");
            }
            term
        })
        .collect();
    let mut text = match kind {
        PartKind::PrimaryKey => "PRIMARY KEY".to_owned(),
        PartKind::Unique => "UNIQUE KEY".to_owned(),
        _ if by_method => "KEY".to_owned(),
        _ => format!("{method} KEY"),
    };
    let _ = write!(text, " ({})", terms.join(", "));
    if by_method && method != "BTREE" {
        let _ = write!(text, " USING {method}");
    }
    if let Some(comment) = non_empty(shared(4)) {
        let _ = write!(text, " COMMENT '{}'", comment.replace('\'', "''"));
    }
    if shared(5).is_some() {
        text.push_str(match flavor {
            Flavor::MySql => " INVISIBLE",
            Flavor::MariaDb => " IGNORED",
        });
    }
    OutlinedPart {
        kind,
        // 기본 키의 이름은 늘 `PRIMARY`라 이름이 없는 것과 같다.
        name: (kind != PartKind::PrimaryKey).then(|| name.into()),
        text: text.into(),
    }
}

async fn foreign_keys(
    conn: &mut MySqlConnection,
    schema: &str,
    scope: &str,
) -> Result<Parts, QueryError> {
    let sql = format!(
        "SELECT TABLE_NAME, CONSTRAINT_NAME, COLUMN_NAME, \
                REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME \
         FROM information_schema.KEY_COLUMN_USAGE \
         WHERE {scope} AND REFERENCED_TABLE_NAME IS NOT NULL \
         ORDER BY CAST(TABLE_NAME AS BINARY), CONSTRAINT_NAME, ORDINAL_POSITION"
    );
    let rows = text_rows(conn, &sql).await?;
    if rows.is_empty() {
        return Ok(Parts::new());
    }
    // 이 표만 스키마의 칸 이름이 다르다.
    let sql = format!(
        "SELECT TABLE_NAME, CONSTRAINT_NAME, DELETE_RULE, UPDATE_RULE \
         FROM information_schema.REFERENTIAL_CONSTRAINTS WHERE {}",
        scope.replacen("TABLE_SCHEMA", "CONSTRAINT_SCHEMA", 1)
    );
    let rules = text_rows(conn, &sql).await?;
    let rules: HashMap<(&str, &str), [&str; 2]> = rules
        .iter()
        .filter_map(|row| {
            // 이 서버의 `RESTRICT`와 `NO ACTION`은 같은 동작이다. 적지 않으면 MySQL은 뒤의 것, MariaDB는 앞의 것으로 알려 준다.
            let rule = |at| match cell(row, at) {
                Some("RESTRICT") | None => "NO ACTION",
                Some(rule) => rule,
            };
            Some(((cell(row, 0)?, cell(row, 1)?), [rule(2), rule(3)]))
        })
        .collect();
    let names = |members: &[&TextRow], at: usize| -> Box<[Box<str>]> {
        members
            .iter()
            .filter_map(|row| cell(row, at))
            .map(Into::into)
            .collect()
    };
    Ok(runs(&rows, |row| Some((cell(row, 0)?, cell(row, 1)?)))
        .into_iter()
        .map(|(key, members)| {
            let target = ForeignTarget {
                schema: cell(members[0], 3).unwrap_or_default().into(),
                relation: cell(members[0], 4).unwrap_or_default().into(),
                columns: names(&members, 5),
            };
            let rules = rules.get(&key).copied().unwrap_or_default();
            let part = OutlinedPart {
                kind: PartKind::ForeignKey,
                name: Some(key.1.into()),
                text: foreign_key_text(&names(&members, 2), &target, rules, schema, DIALECT),
            };
            (key.0.into(), part)
        })
        .collect())
}

async fn checks(
    conn: &mut MySqlConnection,
    checks: Checks,
    schema: &str,
    relation: Option<&str>,
    home: &impl Fn(&str) -> Box<str>,
) -> Result<Parts, QueryError> {
    let schema = name_literal(schema);
    let only = |column: &str| {
        relation.map_or_else(String::new, |relation| {
            format!(" AND {column} = {}", name_literal(relation))
        })
    };
    let sql = match checks {
        Checks::Absent => return Ok(Parts::new()),
        Checks::BesideTables => format!(
            "SELECT t.TABLE_NAME, t.CONSTRAINT_NAME, c.CHECK_CLAUSE, t.ENFORCED \
             FROM information_schema.TABLE_CONSTRAINTS t \
             JOIN information_schema.CHECK_CONSTRAINTS c \
               ON c.CONSTRAINT_SCHEMA = {schema} AND c.CONSTRAINT_NAME = t.CONSTRAINT_NAME \
             WHERE t.TABLE_SCHEMA = {schema} AND t.CONSTRAINT_TYPE = 'CHECK'{}",
            only("t.TABLE_NAME")
        ),
        Checks::WithTables => format!(
            "SELECT TABLE_NAME, CONSTRAINT_NAME, CHECK_CLAUSE, 'YES' \
             FROM information_schema.CHECK_CONSTRAINTS WHERE CONSTRAINT_SCHEMA = {schema}{}",
            only("TABLE_NAME")
        ),
    };
    Ok(text_rows(conn, &sql)
        .await?
        .iter()
        .filter_map(|row| {
            let clause = home(cell(row, 2)?);
            // MySQL 서버의 글은 괄호로 감싸여 있고 MariaDB 서버의 글은 아니다.
            let mut text = match checks {
                Checks::WithTables => format!("CHECK ({clause})"),
                Checks::BesideTables | Checks::Absent => format!("CHECK {clause}"),
            };
            if cell(row, 3) == Some("NO") {
                text.push_str(" NOT ENFORCED");
            }
            let part = OutlinedPart {
                kind: PartKind::Check,
                name: Some(cell(row, 1)?.into()),
                text: text.into(),
            };
            Some((cell(row, 0)?.into(), part))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::rest_of_extra;

    #[test]
    fn extra_keeps_what_the_source_does_not_tell() {
        let rest = |extra, srid| rest_of_extra(extra, srid).map(String::from);
        for told in [
            "",
            "AUTO_INCREMENT",
            "DEFAULT_GENERATED",
            "VIRTUAL GENERATED",
            "STORED GENERATED",
        ] {
            assert_eq!(rest(told, None), None, "{told}");
        }
        assert_eq!(
            rest("DEFAULT_GENERATED ON UPDATE CURRENT_TIMESTAMP(3)", None).as_deref(),
            Some("ON UPDATE CURRENT_TIMESTAMP(3)")
        );
        assert_eq!(
            rest("STORED GENERATED INVISIBLE", Some("4326")).as_deref(),
            Some("INVISIBLE SRID 4326")
        );
        // MariaDB 서버는 쉼표로 잇기도 한다.
        assert_eq!(
            rest("ON UPDATE CURRENT_TIMESTAMP(), INVISIBLE", None).as_deref(),
            Some("ON UPDATE CURRENT_TIMESTAMP() INVISIBLE")
        );
    }
}
