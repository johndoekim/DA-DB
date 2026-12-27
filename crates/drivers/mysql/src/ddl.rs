//! DDL과 관계 정보(#69).
//!
//! DDL은 서버의 `SHOW CREATE …` 글이다. `SHOW CREATE`와 `mysqldump`처럼 이름에 DB를 붙이지 않으므로, 지금 DB에서
//! 실행한다. 앞의 소유자(`DEFINER=…`)는 뺀다: 다른 서버나 사용자에게 옮겨 실행할 때 걸리고, 객체 정보 화면에서
//! 보일 것은 정의다. 인덱스와 제약은 따로 된 문장이 없어 `SHOW CREATE TABLE` 글의 그 줄로
//! `ALTER TABLE 관계 ADD 줄`을 만든다.
//!
//! 있는지는 `information_schema`에서 먼저 본다(이름을 바이트로 비교해 대소문자만 다른 이름을 가른다, [`name_literal`]).
//! 그 뒤 `SHOW`가 권한이 없다는 에러를 내면 [`DdlGap::NoPrivilege`], 없다는 에러를 내면(그 사이 지워졌다)
//! [`Ddl::Missing`]이다.

use std::borrow::Cow;

use dadb_core::{
    ColumnDetail, ColumnSource, Ddl, DdlGap, DdlTarget, IdentityKind, ObjectGroup, ObjectScope,
    QueryError, RelationDetails, RelationSizes, SqlDialect, TableShape, qualified_name,
    quote_identifier, shown_columns,
};

use crate::catalog::{TextRow, cell, column_meta, name_literal, text_rows};
use crate::connection::MySqlConnection;
use crate::handshake::Flavor;

/// 권한이 없다는 에러: DB(1044), 테이블(1142), 열(1143), 그 밖의 권한(1227), 루틴(1370).
const DENIED_CODES: [i32; 5] = [1044, 1142, 1143, 1227, 1370];

/// 대상이 없다는 에러: DB(1049), 테이블(1146), 루틴(1305), 트리거(1360), MariaDB 시퀀스(4089, 4091).
const GONE_CODES: [i32; 6] = [1049, 1146, 1305, 1360, 4089, 4091];

pub(crate) async fn ddl(
    conn: &mut MySqlConnection,
    target: DdlTarget<'_>,
) -> Result<Ddl, QueryError> {
    match find(conn, target).await {
        Err(QueryError::Server(err))
            if err
                .native_code
                .is_some_and(|code| DENIED_CODES.contains(&code)) =>
        {
            Ok(Ddl::Unavailable(DdlGap::NoPrivilege))
        }
        Err(QueryError::Server(err))
            if err
                .native_code
                .is_some_and(|code| GONE_CODES.contains(&code)) =>
        {
            Ok(Ddl::Missing)
        }
        other => other,
    }
}

async fn find(conn: &mut MySqlConnection, target: DdlTarget<'_>) -> Result<Ddl, QueryError> {
    match target {
        DdlTarget::Relation { schema, name, .. } => relation_ddl(conn, schema, name).await,
        DdlTarget::Object {
            scope: ObjectScope::Schema(schema),
            group,
            name,
            ..
        } => match group {
            ObjectGroup::Functions => routine_ddl(conn, schema, name, "FUNCTION").await,
            ObjectGroup::Procedures => routine_ddl(conn, schema, name, "PROCEDURE").await,
            ObjectGroup::Sequences => sequence_ddl(conn, schema, name).await,
            // 스키마에 없는 묶음(인덱스 등).
            ObjectGroup::Constraints | ObjectGroup::Indexes | ObjectGroup::Triggers => {
                Ok(Ddl::Missing)
            }
        },
        DdlTarget::Object {
            scope: ObjectScope::Relation { schema, relation },
            group,
            name,
            ..
        } => match group {
            ObjectGroup::Indexes => key_ddl(conn, schema, relation, name, Keys::Index).await,
            ObjectGroup::Constraints => {
                key_ddl(conn, schema, relation, name, Keys::Constraint).await
            }
            ObjectGroup::Triggers => trigger_ddl(conn, schema, relation, name).await,
            // 관계에 없는 묶음(함수 등).
            ObjectGroup::Functions | ObjectGroup::Procedures | ObjectGroup::Sequences => {
                Ok(Ddl::Missing)
            }
        },
    }
}

fn qualified(schema: &str, name: &str) -> String {
    qualified_name(schema, name, SqlDialect::MySql)
}

/// 결과의 첫 행.
async fn first_row(conn: &mut MySqlConnection, sql: &str) -> Result<Option<TextRow>, QueryError> {
    Ok(text_rows(conn, sql).await?.into_iter().next())
}

/// `SHOW CREATE …` 결과 첫 행의 `column`번째 열. 행이 없거나 NULL이면 `None`이다.
async fn shown(
    conn: &mut MySqlConnection,
    sql: &str,
    column: usize,
) -> Result<Option<String>, QueryError> {
    Ok(first_row(conn, sql)
        .await?
        .and_then(|row| cell(&row, column).map(str::to_owned)))
}

/// 관계의 `TABLE_TYPE`. 없으면 `None`이다.
async fn table_type(
    conn: &mut MySqlConnection,
    schema: &str,
    name: &str,
) -> Result<Option<String>, QueryError> {
    let sql = format!(
        "SELECT TABLE_TYPE FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {}",
        name_literal(schema),
        name_literal(name)
    );
    Ok(first_row(conn, &sql)
        .await?
        .map(|row| cell(&row, 0).unwrap_or_default().to_owned()))
}

/// 뷰는 `SHOW CREATE VIEW`, 테이블은 `SHOW CREATE TABLE` 뒤에 그 테이블의 트리거다. 트리거는 같은 때·같은 사건끼리
/// 실행 순서(`ACTION_ORDER`)대로 두어, 차례로 만들면 순서가 같다.
async fn relation_ddl(
    conn: &mut MySqlConnection,
    schema: &str,
    name: &str,
) -> Result<Ddl, QueryError> {
    let target = qualified(schema, name);
    match table_type(conn, schema, name).await?.as_deref() {
        None | Some("SEQUENCE") => Ok(Ddl::Missing),
        Some("VIEW" | "SYSTEM VIEW") => Ok(shown(conn, &format!("SHOW CREATE VIEW {target}"), 1)
            .await?
            .map_or(Ddl::Missing, |create| {
                Ddl::from_statements(SqlDialect::MySql, [without_definer(&create)])
            })),
        Some(_) => {
            let Some(table) = shown(conn, &format!("SHOW CREATE TABLE {target}"), 1).await? else {
                return Ok(Ddl::Missing);
            };
            let sql = format!(
                "SELECT TRIGGER_NAME FROM information_schema.TRIGGERS \
                 WHERE EVENT_OBJECT_SCHEMA = {} AND EVENT_OBJECT_TABLE = {} \
                 ORDER BY EVENT_MANIPULATION, ACTION_TIMING, ACTION_ORDER",
                name_literal(schema),
                name_literal(name)
            );
            let triggers = text_rows(conn, &sql).await?;
            let mut statements = vec![table];
            for trigger in triggers.iter().filter_map(|row| cell(row, 0)) {
                let sql = format!("SHOW CREATE TRIGGER {}", qualified(schema, trigger));
                if let Some(create) = shown(conn, &sql, 2).await? {
                    statements.push(without_definer(&create).into_owned());
                }
            }
            Ok(Ddl::from_statements(SqlDialect::MySql, statements))
        }
    }
}

/// 함수나 프로시저. `kind`는 `FUNCTION`이나 `PROCEDURE`다. MySQL 서버는 소유자가 아니고 루틴을 볼 권한도 없는
/// 사용자에게 글을 NULL로 준다.
async fn routine_ddl(
    conn: &mut MySqlConnection,
    schema: &str,
    name: &str,
    kind: &str,
) -> Result<Ddl, QueryError> {
    let sql = format!(
        "SELECT 1 FROM information_schema.ROUTINES \
         WHERE ROUTINE_SCHEMA = {} AND ROUTINE_NAME = {} AND ROUTINE_TYPE = '{kind}'",
        name_literal(schema),
        name_literal(name)
    );
    if first_row(conn, &sql).await?.is_none() {
        return Ok(Ddl::Missing);
    }
    let sql = format!("SHOW CREATE {kind} {}", qualified(schema, name));
    Ok(match shown(conn, &sql, 2).await? {
        Some(create) => Ddl::from_statements(SqlDialect::MySql, [without_definer(&create)]),
        None => Ddl::Unavailable(DdlGap::NoPrivilege),
    })
}

/// MariaDB 시퀀스. MySQL 서버에는 시퀀스가 없어 늘 없다.
async fn sequence_ddl(
    conn: &mut MySqlConnection,
    schema: &str,
    name: &str,
) -> Result<Ddl, QueryError> {
    if table_type(conn, schema, name).await?.as_deref() != Some("SEQUENCE") {
        return Ok(Ddl::Missing);
    }
    let sql = format!("SHOW CREATE SEQUENCE {}", qualified(schema, name));
    Ok(shown(conn, &sql, 1).await?.map_or(Ddl::Missing, |create| {
        Ddl::from_statements(SqlDialect::MySql, [create])
    }))
}

/// 인덱스나 제약: `SHOW CREATE TABLE` 글에서 그 이름의 줄마다 `ALTER TABLE 관계 ADD 줄`이다. 줄이 없는 제약은
/// 열 줄 안에 적힌 것이다(MariaDB 서버의 열 검사 제약). 따로 된 문장이 없다.
async fn key_ddl(
    conn: &mut MySqlConnection,
    schema: &str,
    relation: &str,
    name: &str,
    keys: Keys,
) -> Result<Ddl, QueryError> {
    let sql = format!("SHOW CREATE TABLE {}", qualified(schema, relation));
    let Some(create) = shown(conn, &sql, 1).await? else {
        return Ok(Ddl::Missing);
    };
    let statements = key_statements(&create, relation, keys, name);
    if !statements.is_empty() {
        return Ok(Ddl::from_statements(SqlDialect::MySql, statements));
    }
    // MySQL 서버는 `CONSTRAINT_NAME`의 정렬을 못박아 두어(`utf8mb3_tolower_ci`) 이름 리터럴과 바로 견줄 수 없다.
    if keys == Keys::Constraint {
        let sql = format!(
            "SELECT 1 FROM information_schema.TABLE_CONSTRAINTS \
             WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} \
               AND CONVERT(CONSTRAINT_NAME USING utf8mb4) COLLATE utf8mb4_bin = {}",
            name_literal(schema),
            name_literal(relation),
            name_literal(name)
        );
        if first_row(conn, &sql).await?.is_some() {
            return Ok(Ddl::Unavailable(DdlGap::PartOfTable));
        }
    }
    Ok(Ddl::Missing)
}

async fn trigger_ddl(
    conn: &mut MySqlConnection,
    schema: &str,
    relation: &str,
    name: &str,
) -> Result<Ddl, QueryError> {
    let sql = format!(
        "SELECT 1 FROM information_schema.TRIGGERS \
         WHERE TRIGGER_SCHEMA = {} AND TRIGGER_NAME = {} AND EVENT_OBJECT_TABLE = {}",
        name_literal(schema),
        name_literal(name),
        name_literal(relation)
    );
    if first_row(conn, &sql).await?.is_none() {
        return Ok(Ddl::Missing);
    }
    let sql = format!("SHOW CREATE TRIGGER {}", qualified(schema, name));
    Ok(shown(conn, &sql, 2).await?.map_or(Ddl::Missing, |create| {
        Ddl::from_statements(SqlDialect::MySql, [without_definer(&create)])
    }))
}

/// 고칠 테이블의 구조(#172). 열은 `SHOW CREATE TABLE`의 글에서 읽는다. `information_schema`에는 없는 속성도 다시 적어야
/// 한다.
pub(crate) async fn table_shape(
    conn: &mut MySqlConnection,
    schema: &str,
    table: &str,
) -> Result<Option<TableShape>, QueryError> {
    let sql = format!(
        "SELECT TABLE_COMMENT FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} \
           AND TABLE_TYPE IN ('BASE TABLE', 'SYSTEM VERSIONED')",
        name_literal(schema),
        name_literal(table)
    );
    let Some(row) = first_row(conn, &sql).await? else {
        return Ok(None);
    };
    let sql = format!("SHOW CREATE TABLE {}", qualified(schema, table));
    let Some(create) = shown(conn, &sql, 1).await? else {
        return Ok(None);
    };
    Ok(shown_columns(&create).map(|columns| TableShape {
        comment: non_empty(cell(&row, 0)),
        columns,
    }))
}

/// 관계 정보. 행 수 어림, 크기, 엔진, 주석은 테이블만 있다(뷰의 `TABLE_COMMENT`는 `VIEW`라는 글이다). 시퀀스는
/// 관계가 아니다.
pub(crate) async fn relation_details(
    conn: &mut MySqlConnection,
    flavor: Flavor,
    schema: &str,
    relation: &str,
) -> Result<Option<RelationDetails>, QueryError> {
    let schema_literal = name_literal(schema);
    let relation_literal = name_literal(relation);
    let sql = format!(
        "SELECT TABLE_TYPE, ENGINE, TABLE_ROWS, DATA_LENGTH, INDEX_LENGTH, TABLE_COMMENT \
         FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = {schema_literal} AND TABLE_NAME = {relation_literal}"
    );
    let Some(row) = first_row(conn, &sql).await? else {
        return Ok(None);
    };
    let table = match cell(&row, 0) {
        Some("SEQUENCE") => return Ok(None),
        Some("VIEW" | "SYSTEM VIEW") => false,
        _ => true,
    };
    let sql = format!(
        "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, \
                COLUMN_DEFAULT, EXTRA, GENERATION_EXPRESSION, COLUMN_COMMENT \
         FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = {schema_literal} AND TABLE_NAME = {relation_literal} \
         ORDER BY ORDINAL_POSITION"
    );
    let columns = text_rows(conn, &sql)
        .await?
        .iter()
        .filter_map(|row| {
            Some(ColumnDetail {
                meta: column_meta(row, cell(row, 5).unwrap_or_default())?,
                source: column_source(
                    flavor,
                    cell(row, 4),
                    cell(row, 5).unwrap_or_default(),
                    cell(row, 6).unwrap_or_default(),
                ),
                comment: non_empty(cell(row, 7)),
            })
        })
        .collect();
    if !table {
        return Ok(Some(RelationDetails {
            columns,
            estimated_rows: None,
            sizes: None,
            storage: None,
            comment: None,
        }));
    }
    let number = |index| cell(&row, index).and_then(|text| text.parse::<u64>().ok());
    let sizes = match (number(3), number(4)) {
        (None, None) => None,
        (table, indexes) => {
            let (table, indexes) = (table.unwrap_or(0), indexes.unwrap_or(0));
            Some(RelationSizes {
                table,
                indexes,
                total: table.saturating_add(indexes),
            })
        }
    };
    Ok(Some(RelationDetails {
        columns,
        estimated_rows: number(2),
        sizes,
        storage: non_empty(cell(&row, 1)),
        comment: non_empty(cell(&row, 5)),
    }))
}

pub(crate) fn non_empty(text: Option<&str>) -> Option<Box<str>> {
    text.filter(|text| !text.is_empty()).map(Into::into)
}

/// 열의 값이 어디서 오는지. `COLUMN_DEFAULT`, `EXTRA`, `GENERATION_EXPRESSION`으로 본다. MariaDB 서버는 기본값이
/// 없는 열의 `COLUMN_DEFAULT`를 `NULL`이라는 글로 주고 글자 기본값은 따옴표로 감싼다(MySQL 서버는 SQL NULL과
/// 감싸지 않은 글).
pub(crate) fn column_source(
    flavor: Flavor,
    default: Option<&str>,
    extra: &str,
    expression: &str,
) -> Option<ColumnSource> {
    let extra = extra.to_ascii_lowercase();
    if extra.contains("auto_increment") {
        return Some(ColumnSource::Identity(IdentityKind::AutoIncrement));
    }
    let stored = if extra.contains("virtual generated") {
        Some(false)
    } else if extra.contains("stored generated") || extra.contains("persistent generated") {
        Some(true)
    } else {
        None
    };
    if let Some(stored) = stored {
        return Some(ColumnSource::Generated {
            expression: expression.into(),
            stored,
        });
    }
    match default {
        None => None,
        Some("NULL") if flavor == Flavor::MariaDb => None,
        Some(default) => Some(ColumnSource::Default(default.into())),
    }
}

/// 인덱스와 제약 중 무엇을 찾는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keys {
    Index,
    Constraint,
}

/// `SHOW CREATE TABLE` 글의 키·제약 줄 하나.
#[derive(Debug, PartialEq, Eq)]
enum KeyLine {
    /// `PRIMARY KEY (…)`. 인덱스와 제약 모두 이름이 `PRIMARY`다.
    Primary,
    /// `[UNIQUE |FULLTEXT |SPATIAL |VECTOR ]KEY `이름` (…)`. 고유 인덱스는 제약이기도 하다.
    Index { name: String, unique: bool },
    /// `CONSTRAINT `이름` …`(외래 키, 검사 제약).
    Constraint { name: String },
}

impl KeyLine {
    fn is(&self, keys: Keys, wanted: &str) -> bool {
        match (self, keys) {
            (Self::Primary, _) => wanted == "PRIMARY",
            (Self::Index { name, .. }, Keys::Index)
            | (Self::Index { name, unique: true } | Self::Constraint { name }, Keys::Constraint) => {
                name == wanted
            }
            (Self::Index { .. } | Self::Constraint { .. }, _) => false,
        }
    }
}

/// `create`(`SHOW CREATE TABLE` 글)에서 `wanted`인 인덱스나 제약의 줄마다 `ALTER TABLE 관계 ADD 줄`. 종류가 다른
/// 제약은 이름이 같을 수 있어(고유 키와 외래 키) 맞는 줄을 모두 낸다.
fn key_statements(create: &str, relation: &str, keys: Keys, wanted: &str) -> Vec<String> {
    let relation = quote_identifier(relation, SqlDialect::MySql);
    key_lines(create)
        .filter(|(key, _)| key.is(keys, wanted))
        .map(|(_, line)| format!("ALTER TABLE {relation} ADD {line}"))
        .collect()
}

/// 첫 줄(`CREATE TABLE 이름 (`) 뒤부터 `)`로 시작하는 줄 앞까지에서 키·제약 줄과 그 글(끝의 `,`를 뺀). 열 줄은
/// 이름(따옴표)으로 시작해 건너뛴다. 서버는 주석과 식 안의 줄바꿈을 `\n`으로 적어 한 줄이 한 항목이다.
fn key_lines(create: &str) -> impl Iterator<Item = (KeyLine, &str)> {
    create
        .lines()
        .skip(1)
        .map(str::trim)
        .take_while(|line| !line.starts_with(')'))
        .filter_map(|line| {
            let line = line.strip_suffix(',').unwrap_or(line);
            Some((key_line(line)?, line))
        })
}

fn key_line(line: &str) -> Option<KeyLine> {
    if line.starts_with("PRIMARY KEY ") {
        return Some(KeyLine::Primary);
    }
    if let Some(rest) = line.strip_prefix("CONSTRAINT ") {
        let (name, _) = quoted_name(rest)?;
        return Some(KeyLine::Constraint { name });
    }
    let (unique, rest) = match line.strip_prefix("UNIQUE ") {
        Some(rest) => (true, rest),
        None => (
            false,
            ["FULLTEXT ", "SPATIAL ", "VECTOR "]
                .iter()
                .find_map(|kind| line.strip_prefix(kind))
                .unwrap_or(line),
        ),
    };
    let (name, _) = quoted_name(rest.strip_prefix("KEY ")?)?;
    Some(KeyLine::Index { name, unique })
}

/// 따옴표로 감싼 이름(안의 따옴표는 둘)과 그 뒤. 서버는 백틱으로 감싸고, `sql_mode`에 `ANSI_QUOTES`가 있으면
/// 큰따옴표로 감싼다.
fn quoted_name(text: &str) -> Option<(String, &str)> {
    let quote = text
        .chars()
        .next()
        .filter(|first| matches!(first, '`' | '"'))?;
    let end = quoted_end(text, quote)?;
    let name = text
        .get(1..end - 1)?
        .replace(&format!("{quote}{quote}"), &quote.to_string());
    Some((name, text.get(end..)?))
}

/// `quote`로 시작하는 `text`에서 닫는 따옴표 바로 뒤의 위치. 안의 따옴표는 둘이다.
fn quoted_end(text: &str, quote: char) -> Option<usize> {
    let mut from = 1;
    loop {
        let found = from + text.get(from..)?.find(quote)?;
        if text.get(found + 1..)?.starts_with(quote) {
            from = found + 2;
        } else {
            return Some(found + 1);
        }
    }
}

/// 앞의 ` DEFINER=사용자[@호스트]`를 뺀 글. 이름이나 본문 안의 같은 글자는 건드리지 않게, 그 앞에 따옴표가 없을
/// 때만 뺀다(`CREATE ALGORITHM=… DEFINER=… SQL SECURITY … VIEW`, `CREATE DEFINER=… TRIGGER`).
fn without_definer(sql: &str) -> Cow<'_, str> {
    const KEY: &str = " DEFINER=";
    let Some(start) = sql.find(KEY) else {
        return Cow::Borrowed(sql);
    };
    if sql[..start].contains(['`', '\'', '"']) {
        return Cow::Borrowed(sql);
    }
    let account = &sql[start + KEY.len()..];
    let Some(mut end) = account_part(account) else {
        return Cow::Borrowed(sql);
    };
    if let Some(host) = account[end..].strip_prefix('@') {
        let Some(host_end) = account_part(host) else {
            return Cow::Borrowed(sql);
        };
        end += 1 + host_end;
    }
    Cow::Owned(format!("{}{}", &sql[..start], &account[end..]))
}

/// 계정의 사용자나 호스트 하나(따옴표로 감쌌거나 맨 글자)의 길이.
fn account_part(text: &str) -> Option<usize> {
    let first = text.chars().next()?;
    if matches!(first, '`' | '\'' | '"') {
        return quoted_end(text, first);
    }
    let end = text
        .find(|ch: char| ch.is_whitespace() || ch == '@')
        .unwrap_or(text.len());
    (end > 0).then_some(end)
}

#[cfg(test)]
mod tests {
    use dadb_core::{ColumnSource, IdentityKind};

    use super::{
        KeyLine, Keys, column_source, key_line, key_lines, key_statements, quoted_name,
        without_definer,
    };
    use crate::handshake::Flavor;

    const CREATE: &str = "CREATE TABLE `a``b` (\n\
        \x20 `id` int NOT NULL AUTO_INCREMENT,\n\
        \x20 `KEY x` int DEFAULT NULL COMMENT 'it''s\\nCONSTRAINT `c`',\n\
        \x20 `qty` int DEFAULT NULL CHECK (`qty` >= 0),\n\
        \x20 PRIMARY KEY (`id`),\n\
        \x20 UNIQUE KEY `fk_p` (`qty`),\n\
        \x20 KEY `한글 키` (`qty`) COMMENT 'a,',\n\
        \x20 KEY `k``1` (`id`),\n\
        \x20 FULLTEXT KEY `ft` (`KEY x`),\n\
        \x20 CONSTRAINT `fk_p` FOREIGN KEY (`qty`) REFERENCES `p` (`id`),\n\
        \x20 CONSTRAINT `c,1` CHECK ((`qty` > ','))\n\
        ) ENGINE=InnoDB COMMENT='KEY `z` (`id`),'\n\
        /*!50100 PARTITION BY HASH (`id`) */";

    #[test]
    fn key_lines_skip_columns_and_unwrap_names() {
        let keys: Vec<_> = key_lines(CREATE).collect();
        assert_eq!(
            keys,
            [
                (KeyLine::Primary, "PRIMARY KEY (`id`)"),
                (
                    KeyLine::Index {
                        name: "fk_p".into(),
                        unique: true
                    },
                    "UNIQUE KEY `fk_p` (`qty`)"
                ),
                (
                    KeyLine::Index {
                        name: "한글 키".into(),
                        unique: false
                    },
                    "KEY `한글 키` (`qty`) COMMENT 'a,'"
                ),
                (
                    KeyLine::Index {
                        name: "k`1".into(),
                        unique: false
                    },
                    "KEY `k``1` (`id`)"
                ),
                (
                    KeyLine::Index {
                        name: "ft".into(),
                        unique: false
                    },
                    "FULLTEXT KEY `ft` (`KEY x`)"
                ),
                (
                    KeyLine::Constraint {
                        name: "fk_p".into()
                    },
                    "CONSTRAINT `fk_p` FOREIGN KEY (`qty`) REFERENCES `p` (`id`)"
                ),
                (
                    KeyLine::Constraint { name: "c,1".into() },
                    "CONSTRAINT `c,1` CHECK ((`qty` > ','))"
                ),
            ]
        );
    }

    #[test]
    fn key_statements_add_the_lines_of_that_name() {
        let statements = |keys, name| key_statements(CREATE, "a`b", keys, name);
        assert_eq!(
            statements(Keys::Index, "PRIMARY"),
            ["ALTER TABLE `a``b` ADD PRIMARY KEY (`id`)"]
        );
        assert_eq!(
            statements(Keys::Constraint, "PRIMARY"),
            ["ALTER TABLE `a``b` ADD PRIMARY KEY (`id`)"]
        );
        // 같은 이름의 고유 키와 외래 키: 인덱스는 하나, 제약은 둘이다.
        assert_eq!(
            statements(Keys::Index, "fk_p"),
            ["ALTER TABLE `a``b` ADD UNIQUE KEY `fk_p` (`qty`)"]
        );
        assert_eq!(
            statements(Keys::Constraint, "fk_p"),
            [
                "ALTER TABLE `a``b` ADD UNIQUE KEY `fk_p` (`qty`)",
                "ALTER TABLE `a``b` ADD CONSTRAINT `fk_p` FOREIGN KEY (`qty`) REFERENCES `p` (`id`)"
            ]
        );
        assert_eq!(
            statements(Keys::Index, "k`1"),
            ["ALTER TABLE `a``b` ADD KEY `k``1` (`id`)"]
        );
        // 고유하지 않은 인덱스는 제약이 아니고, 검사 제약은 인덱스가 아니다.
        assert_eq!(
            statements(Keys::Constraint, "한글 키"),
            Vec::<String>::new()
        );
        assert_eq!(statements(Keys::Index, "c,1"), Vec::<String>::new());
        // 열 줄 안의 검사 제약과 테이블 주석 안의 글은 줄이 아니다.
        assert_eq!(statements(Keys::Constraint, "qty"), Vec::<String>::new());
        assert_eq!(statements(Keys::Index, "z"), Vec::<String>::new());
        assert_eq!(statements(Keys::Index, "nope"), Vec::<String>::new());
        assert_eq!(
            key_statements(CREATE, "orders", Keys::Index, "ft"),
            ["ALTER TABLE orders ADD FULLTEXT KEY `ft` (`KEY x`)"]
        );
    }

    #[test]
    fn key_line_needs_a_quoted_name() {
        assert_eq!(key_line("`KEY` int"), None);
        assert_eq!(key_line("KEY k (`a`)"), None);
        assert_eq!(key_line("CONSTRAINT `open"), None);
        assert_eq!(
            key_line("SPATIAL KEY `g` (`geo`)"),
            Some(KeyLine::Index {
                name: "g".into(),
                unique: false
            })
        );
        assert_eq!(
            key_line("VECTOR KEY `v` (`e`) M=8"),
            Some(KeyLine::Index {
                name: "v".into(),
                unique: false
            })
        );
        assert_eq!(quoted_name("`a``b` rest"), Some(("a`b".into(), " rest")));
        assert_eq!(quoted_name("``"), Some((String::new(), "")));
        assert_eq!(quoted_name("a"), None);
    }

    /// `sql_mode`에 `ANSI_QUOTES`가 있으면 `SHOW CREATE TABLE`이 이름을 큰따옴표로 감싼다. 그래도 키 줄을 찾는다.
    #[test]
    fn key_lines_read_ansi_quoted_names() {
        let create = "CREATE TABLE \"t\" (\n\
            \x20 \"KEY x\" int DEFAULT NULL,\n\
            \x20 PRIMARY KEY (\"id\"),\n\
            \x20 UNIQUE KEY \"a\"\"b\" (\"KEY x\"),\n\
            \x20 KEY \"idx_email\" (\"email\"),\n\
            \x20 CONSTRAINT \"fk_x\" FOREIGN KEY (\"KEY x\") REFERENCES \"p\" (\"id\")\n\
            )";
        let names: Vec<_> = key_lines(create).map(|(key, _)| key).collect();
        assert_eq!(
            names,
            [
                KeyLine::Primary,
                KeyLine::Index {
                    name: "a\"b".into(),
                    unique: true
                },
                KeyLine::Index {
                    name: "idx_email".into(),
                    unique: false
                },
                KeyLine::Constraint {
                    name: "fk_x".into()
                },
            ]
        );
        assert_eq!(
            key_statements(create, "t", Keys::Index, "idx_email"),
            ["ALTER TABLE t ADD KEY \"idx_email\" (\"email\")"]
        );
        assert_eq!(quoted_name("'a' rest"), None);
    }

    #[test]
    fn definer_is_dropped_from_the_head_only() {
        let cases = [
            (
                "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER VIEW `v` AS select 1",
                "CREATE ALGORITHM=UNDEFINED SQL SECURITY DEFINER VIEW `v` AS select 1",
            ),
            (
                "CREATE DEFINER=`a``b`@`local host` TRIGGER `t` BEFORE UPDATE ON `x` FOR EACH ROW SET @a = 1",
                "CREATE TRIGGER `t` BEFORE UPDATE ON `x` FOR EACH ROW SET @a = 1",
            ),
            (
                "CREATE DEFINER='u'@'h' FUNCTION `f`() RETURNS int\nRETURN 1",
                "CREATE FUNCTION `f`() RETURNS int\nRETURN 1",
            ),
            // MariaDB 역할(호스트 없음)과 따옴표 없는 계정
            (
                "CREATE DEFINER=`role` PROCEDURE `p`()\nBEGIN END",
                "CREATE PROCEDURE `p`()\nBEGIN END",
            ),
            (
                "CREATE DEFINER=root@localhost FUNCTION `f`() RETURNS int RETURN 1",
                "CREATE FUNCTION `f`() RETURNS int RETURN 1",
            ),
        ];
        for (sql, expected) in cases {
            assert_eq!(without_definer(sql), expected, "{sql}");
        }
        // 소유자가 없거나, 이름·본문 안에 같은 글자가 있다.
        for sql in [
            "CREATE SEQUENCE `seq` start with 1",
            "CREATE FUNCTION `x DEFINER=y`() RETURNS int RETURN 1",
            "CREATE TRIGGER `t` BEFORE INSERT ON `x` FOR EACH ROW SET @s = ' DEFINER=a'",
            "CREATE DEFINER=`open",
        ] {
            assert_eq!(without_definer(sql), sql);
        }
    }

    #[test]
    fn column_source_reads_extra_and_default() {
        let auto = column_source(Flavor::MySql, None, "auto_increment", "");
        assert_eq!(
            auto,
            Some(ColumnSource::Identity(IdentityKind::AutoIncrement))
        );
        for (extra, stored) in [
            ("VIRTUAL GENERATED", false),
            ("STORED GENERATED", true),
            ("PERSISTENT GENERATED", true),
            ("VIRTUAL GENERATED INVISIBLE", false),
        ] {
            assert_eq!(
                column_source(Flavor::MariaDb, Some("NULL"), extra, "`a` + 1"),
                Some(ColumnSource::Generated {
                    expression: "`a` + 1".into(),
                    stored
                }),
                "{extra}"
            );
        }
        // MySQL 서버의 식 기본값과 갱신 시각
        assert_eq!(
            column_source(
                Flavor::MySql,
                Some("CURRENT_TIMESTAMP"),
                "DEFAULT_GENERATED on update CURRENT_TIMESTAMP",
                ""
            ),
            Some(ColumnSource::Default("CURRENT_TIMESTAMP".into()))
        );
        assert_eq!(column_source(Flavor::MySql, None, "", ""), None);
        assert_eq!(column_source(Flavor::MariaDb, Some("NULL"), "", ""), None);
        // MySQL 서버의 `NULL`은 글자 기본값이다.
        assert_eq!(
            column_source(Flavor::MySql, Some("NULL"), "", ""),
            Some(ColumnSource::Default("NULL".into()))
        );
        assert_eq!(
            column_source(Flavor::MariaDb, Some("'a'"), "", ""),
            Some(ColumnSource::Default("'a'".into()))
        );
    }
}
