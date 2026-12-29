//! 셀 편집 1(#70): 결과를 고칠 수 있는지 가리고, 고칠 테이블과 행을 가리킬 키를 정한다.
//!
//! 화면(#71)은 다음 차례로 쓴다.
//!
//! 1. 결과 열의 출처 이름을 받는다([`Connection::column_origins`](crate::Connection::column_origins)).
//! 2. [`edit_relation`]: 문장이 테이블 하나만 읽고, 출처가 있는 결과 열이 모두 그 테이블에서 왔는지 본다.
//! 3. 그 테이블의 열([`Connection::columns`](crate::Connection::columns))과 제약
//!    ([`Connection::objects`](crate::Connection::objects))으로 [`row_keys`]를 만든다.
//! 4. [`edit_target`]: 결과에 열이 모두 있는 첫 키로 고칠 대상을 정한다.
//!
//! 문장이 테이블 하나만 읽어야 하는 까닭: 출처는 별칭을 가리지 못한다. 자기 조인(`SELECT a.id, b.name FROM t a JOIN t b
//! …`)에서 `b.name`을 `a.id`로 고치면 다른 행이 바뀐다. 테이블이 하나면 결과 행 하나가 테이블 행 하나에 대응한다(키가
//! 결과에 있으므로 `GROUP BY`·`DISTINCT`가 있어도 그렇다).

use crate::catalog::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, ConstraintKind, Nullability,
    ObjectDetail, ObjectInfo,
};
use crate::complete::same_name;
use crate::result::OriginName;
use crate::sql_check::{SqlDialect, source_relation_name};
use crate::{tr, tr_format};

mod check;
mod sql;
#[cfg(test)]
mod tests;
mod value;

pub use check::{Sameness, sameness, shows_type_only};
pub use sql::{EditSqlError, InsertSql, Reread, RowChange};
pub(crate) use sql::{KeyMatch, default_row_sql, write_compared, write_key};
pub use value::{EditValueError, edit_kind, edit_text, edit_value};

/// 고칠 테이블. 이름은 출처의 이름(DB가 준 원래 이름)이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditRelation {
    /// 테이블이 있는 DB([`OriginName::database`]). 있으면 바꾸는 SQL이 DB까지 적는다.
    pub database: Option<Box<str>>,
    /// 스키마(MySQL 서버는 데이터베이스, SQLite 엔진은 `main` 등).
    pub schema: Box<str>,
    /// 테이블.
    pub relation: Box<str>,
}

impl EditRelation {
    /// `origin`의 열이 이 테이블의 열인지.
    pub(crate) fn holds(&self, origin: &OriginName) -> bool {
        origin.database == self.database
            && origin.schema == self.schema
            && origin.relation == self.relation
    }
}

/// 결과를 고칠 테이블과 행을 가리키는 키. [`edit_target`]으로만 만든다. 키는 비어 있지 않고 키 열은 모두 테이블 열에서 온
/// 결과 열이다(바꾸는 SQL의 `WHERE`가 빠지지 않는다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditTarget {
    table: EditRelation,
    columns: Box<[Option<Box<str>>]>,
    key: Box<[usize]>,
    auto_key: AutoKey,
    /// 결과 열마다 새 행의 값을 누가 정하는지. [`EditTarget::with_fills`] 전에는 모두 넣는 쪽이다.
    fills: Box<[ColumnFill]>,
}

/// 키를 서버가 번호로 매기는지(#104). `MySQL` 방언은 이 키를 주지 않은 새 행을 `LAST_INSERT_ID()`로 다시 읽는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoKey {
    /// 모른다. 키가 여러 열이거나, 열 정보를 받지 않았거나, 키 열이 자동 번호가 아니다.
    Unknown,
    /// 키가 자동 번호 열 하나다.
    Single,
}

impl EditTarget {
    /// 테이블의 스키마.
    #[must_use]
    pub fn schema(&self) -> &str {
        &self.table.schema
    }

    /// 테이블.
    #[must_use]
    pub fn relation(&self) -> &str {
        &self.table.relation
    }

    /// 결과 열마다 그 열이 온 테이블 열 이름. 테이블 열에서 오지 않은 결과 열(식, 집계 등)은 `None`이고 고칠 수 없다. 같은
    /// 테이블 열이 결과에 두 번 나오면 둘 다 그 이름이다(같은 행의 같은 칸이다).
    #[must_use]
    pub fn columns(&self) -> &[Option<Box<str>>] {
        &self.columns
    }

    /// 행을 가리키는 키 열의 결과 열 번호(0부터). 키에 적은 열 순서이고, 같은 열이 결과에 두 번 나오면 앞의 것이다.
    #[must_use]
    pub fn key(&self) -> &[usize] {
        &self.key
    }

    /// 테이블 열 정보([`Connection::columns`](crate::Connection::columns))로 결과 열마다 새 행의 값을 누가 정하는지 적는다(#157).
    #[must_use]
    pub fn with_fills(mut self, columns: &[ColumnMeta], dialect: SqlDialect) -> Self {
        self.fills = self
            .columns
            .iter()
            .map(|name| {
                name.as_deref()
                    .and_then(|name| {
                        columns
                            .iter()
                            .find(|column| same_name(&column.name, name, dialect))
                    })
                    .map_or(ColumnFill::Client, |column| column.fill)
            })
            .collect();
        self
    }

    /// 행을 복제할 때 결과 `col`열의 값을 새 행에 옮기는지(#157).
    ///
    /// 서버가 정하는 열은 옮기지 않는다. 넣으면 서버가 거절하거나 번호가 겹친다. 한 열로 된 키도 옮기지 않는다. 그대로는 늘
    /// 겹친다. 여러 열로 된 키는 옮긴다. 대개 그 가운데 하나만 바꾼다. 같은 테이블 열이 결과에 두 번 나오면 앞 열로 묻는다.
    #[must_use]
    pub fn duplicates(&self, col: usize) -> bool {
        self.columns.get(col).is_some_and(Option::is_some)
            && self.fills.get(col) == Some(&ColumnFill::Client)
            && *self.key != [col]
    }

    /// 새 행을 다시 읽는 데 자동 번호 열을 알아야 하는지([`EditTarget::with_column_sources`]). `RETURNING`이 없는 방언이 그렇다.
    #[must_use]
    pub fn needs_column_sources(dialect: SqlDialect) -> bool {
        match dialect {
            SqlDialect::MySql | SqlDialect::SqlServer => true,
            SqlDialect::Postgres
            | SqlDialect::Sqlite
            | SqlDialect::ClickHouse
            | SqlDialect::DuckDb => false,
        }
    }

    /// 테이블 열 정보([`Connection::relation_details`](crate::Connection::relation_details)의 열)로 키가 자동 번호 열
    /// 하나인지 적는다(#104). 키가 한 열이고 그 열의 값이 자동 번호([`ColumnSource::Identity`])일 때만이다. 이름 비교는
    /// [`same_name`](crate::same_name)을 따른다.
    #[must_use]
    pub fn with_column_sources(mut self, columns: &[ColumnDetail], dialect: SqlDialect) -> Self {
        let auto = match *self.key {
            [key] => self
                .columns
                .get(key)
                .and_then(Option::as_deref)
                .is_some_and(|name| {
                    columns.iter().any(|column| {
                        same_name(&column.meta.name, name, dialect)
                            && matches!(column.source, Some(ColumnSource::Identity(_)))
                    })
                }),
            _ => false,
        };
        self.auto_key = if auto {
            AutoKey::Single
        } else {
            AutoKey::Unknown
        };
        self
    }
}

/// 결과를 고칠 수 없는 까닭. 화면에 그대로 보인다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotEditable {
    /// 이 DB의 테이블은 고치지 않는다. 저장하기 전에 되돌릴 수 있는 트랜잭션도, 행 하나를 가리킬 키도 없다(ClickHouse).
    #[error("{}", tr!(
        "이 데이터베이스의 테이블은 결과에서 편집할 수 없습니다. SQL로 바꾸세요",
        "Tables in this database cannot be edited from results. Change them with SQL"
    ))]
    Unsupported,
    /// 문장이 테이블 하나만 읽는 `SELECT`(나 `TABLE`)가 아니다.
    #[error("{}", tr!(
        "테이블 하나만 읽는 조회 결과만 편집할 수 있습니다(조인, 서브쿼리, UNION, WITH, 여러 \
         문장은 안 됩니다)",
        "Only the result of a query that reads a single table can be edited (no joins, subqueries, \
         UNION, WITH or multiple statements)"
    ))]
    NotOneRelation,
    /// 테이블 열에서 온 결과 열이 없다(식, 집계, 상수만 있다).
    #[error("{}", tr!("결과에 테이블 열이 없습니다", "The result has no table columns"))]
    NoTableColumns,
    /// 결과 열이 문장에 적은 테이블이 아닌 곳에서 왔다(다른 테이블을 읽는 뷰 등).
    #[error("{}", tr!(
        "결과 열이 문장에 적은 테이블의 열이 아닙니다(다른 테이블을 읽는 뷰 등)",
        "A result column does not belong to the table named in the statement (for example, a view \
         that reads another table)"
    ))]
    OtherRelation,
    /// 테이블에 행을 가리킬 키가 없다(뷰도 여기에 든다).
    #[error("{}", tr!(
        "테이블에 기본 키도, 열이 모두 NOT NULL인 고유 제약도 없습니다",
        "The table has neither a primary key nor a unique constraint whose columns are all NOT \
         NULL"
    ))]
    NoKey,
    /// 키 열이 결과에 모두 있지 않다. `key`는 첫 키(기본 키가 있으면 기본 키)의 열이다.
    #[error("{}", tr_format!(
        "행을 특정할 키 열이 결과에 모두 있어야 합니다: {}",
        "The result must include every key column that identifies a row: {}",
        key.join(", ")
    ))]
    KeyNotInResult {
        /// 첫 키의 열.
        key: Box<[Box<str>]>,
    },
}

/// `statement`의 결과를 고칠 테이블. `origins`는 결과 열마다 출처의 이름이다.
///
/// 문장이 테이블 하나만 읽고([`source_relation`](crate::source_relation)), 출처가 있는 결과 열이 하나 이상이며 모두 같은
/// 테이블에서 왔고, 그 테이블이 문장에 적은 이름(적었으면 스키마도)과 같아야 한다. 이름 비교는
/// [`same_name`](crate::same_name)을 따른다.
///
/// # Errors
///
/// 고칠 수 없으면 그 까닭([`NotEditable::Unsupported`], [`NotEditable::NotOneRelation`], [`NotEditable::NoTableColumns`],
/// [`NotEditable::OtherRelation`]).
pub fn edit_relation(
    statement: &str,
    dialect: SqlDialect,
    origins: &[Option<OriginName>],
) -> Result<EditRelation, NotEditable> {
    if !dialect.has_transactions() {
        return Err(NotEditable::Unsupported);
    }
    let (schema, relation) =
        source_relation_name(statement, dialect).ok_or(NotEditable::NotOneRelation)?;
    let mut found = origins.iter().flatten();
    let first = found.next().ok_or(NotEditable::NoTableColumns)?;
    let table = EditRelation {
        database: first.database.clone(),
        schema: first.schema.clone(),
        relation: first.relation.clone(),
    };
    let one_relation = found.all(|origin| table.holds(origin));
    let named = same_name(&relation, &first.relation, dialect)
        && schema
            .as_deref()
            .is_none_or(|schema| same_name(schema, &first.schema, dialect));
    if !(one_relation && named) {
        return Err(NotEditable::OtherRelation);
    }
    Ok(table)
}

/// 테이블 행을 하나로 가리킬 수 있는 키들. 기본 키(열 순서)가 먼저이고, 다음은 열이 모두 NOT NULL 열인 고유 제약이다(받은
/// 순서). 열 집합이 앞의 키와 같은 제약은 뺀다.
///
/// 고유 **인덱스**는 쓰지 않는다. 부분 인덱스(`WHERE …`)는 일부 행에서만 고유하고, 트리 정보에 부분 여부가 없다. 식이 든
/// 제약(MySQL 함수 키 부분)은 그 식 글자가 테이블 열이 아니어서 빠진다.
#[must_use]
pub fn row_keys(columns: &[ColumnMeta], constraints: &[ObjectInfo]) -> Vec<Box<[Box<str>]>> {
    let mut keys: Vec<Box<[Box<str>]>> = Vec::new();
    let primary: Box<[Box<str>]> = columns
        .iter()
        .filter(|column| column.key == ColumnKey::Primary)
        .map(|column| column.name.clone())
        .collect();
    if !primary.is_empty() {
        keys.push(primary);
    }
    let not_null = |name: &str| {
        columns
            .iter()
            .any(|column| &*column.name == name && column.nullability == Nullability::NotNull)
    };
    for object in constraints {
        let ObjectDetail::Constraint {
            kind: ConstraintKind::Unique,
            columns: key,
        } = &object.detail
        else {
            continue;
        };
        let seen = keys
            .iter()
            .any(|known| known.len() == key.len() && key.iter().all(|name| known.contains(name)));
        if !key.is_empty() && !seen && key.iter().all(|name| not_null(name)) {
            keys.push(key.clone());
        }
    }
    keys
}

/// 결과를 고칠 대상. `relation`은 [`edit_relation`]이 준 테이블, `keys`는 그 테이블의 [`row_keys`]다. 결과에 열이 모두 있는
/// 첫 키를 쓴다. 빈 키는 건너뛴다(빈 키로는 `WHERE` 없는 문장이 된다).
///
/// # Errors
///
/// 키가 없으면 [`NotEditable::NoKey`], 결과에 열이 모두 있는 키가 없으면 [`NotEditable::KeyNotInResult`].
pub fn edit_target(
    relation: EditRelation,
    origins: &[Option<OriginName>],
    keys: &[Box<[Box<str>]>],
    dialect: SqlDialect,
) -> Result<EditTarget, NotEditable> {
    let columns: Box<[Option<Box<str>>]> = origins
        .iter()
        .map(|origin| {
            origin
                .as_ref()
                .filter(|origin| relation.holds(origin))
                .map(|origin| origin.column.clone())
        })
        .collect();
    let position = |name: &str| {
        columns.iter().position(|column| {
            column
                .as_deref()
                .is_some_and(|column| same_name(name, column, dialect))
        })
    };
    let keys: Vec<&Box<[Box<str>]>> = keys.iter().filter(|key| !key.is_empty()).collect();
    let key = keys.iter().find_map(|key| {
        key.iter()
            .map(|name| position(name))
            .collect::<Option<Box<[usize]>>>()
    });
    match (key, keys.first()) {
        (Some(key), _) => Ok(EditTarget {
            fills: columns.iter().map(|_| ColumnFill::Client).collect(),
            table: relation,
            columns,
            key,
            auto_key: AutoKey::Unknown,
        }),
        (None, None) => Err(NotEditable::NoKey),
        (None, Some(&first)) => Err(NotEditable::KeyNotInResult { key: first.clone() }),
    }
}
