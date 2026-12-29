//! 결과 행을 바꾸는 SQL(#70). 화면(#71)이 사용자에게 보이고 실행한다.
//!
//! 테이블은 출처의 스키마와 이름을 [`quote_identifier`]로 쓰고, 값은 서버 설정과 상관없는 표기
//! ([`Escapes::ModeIndependent`])로 쓴다. 문장 끝에 `;`를 붙이지 않는다.

use super::{AutoKey, EditTarget};
use crate::catalog::ColumnFill;
use crate::complete::same_name;
use crate::export::{Escapes, insert_prefix, write_literal};
use crate::ident::{qualified_name, quote_identifier};
use crate::make_sql::ListWriter;
use crate::sql_check::SqlDialect;
use crate::value::{UtcOffsetSource, Value};
use crate::{tr, tr_format};

#[cfg(test)]
mod tests;

/// 바꾸는 SQL을 만들 수 없는 까닭. 모두 부르는 쪽이 고칠 수 없는 열을 고쳤거나 값을 잘못 넘긴 경우다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditSqlError {
    /// `UPDATE`에 바꿀 값이 없다.
    #[error("{}", tr!("바꿀 값이 없습니다", "There is no value to change"))]
    NothingToChange,
    /// 가리킬 행이 없다.
    #[error("{}", tr!("선택한 행이 없습니다", "No rows are selected"))]
    NoRows,
    /// 테이블 열에서 오지 않은 결과 열이거나 결과에 없는 열 번호다.
    #[error("{}", tr_format!(
        "결과의 {}번째 열은 테이블 열이 아니어서 편집할 수 없습니다",
        "Result column {} is not a table column, so it cannot be edited",
        col + 1
    ))]
    ReadOnlyColumn {
        /// 결과 열 번호(0부터).
        col: usize,
    },
    /// 한 테이블 열에 값을 두 번 줬다(같은 열이 결과에 두 번 나온다).
    #[error("{}", tr_format!(
        "열 {column}에 값을 두 번 줬습니다",
        "Column {column} was given two values"
    ))]
    SameColumnTwice {
        /// 테이블 열 이름.
        column: Box<str>,
    },
    /// 키 열의 값이 NULL이라 행을 가리킬 수 없다(SQLite 엔진은 기본 키 열에 NULL을 받는다).
    #[error("{}", tr_format!(
        "키 열 {column}의 값이 NULL이라 행을 특정할 수 없습니다",
        "Key column {column} is NULL, so the row cannot be identified"
    ))]
    NullKey {
        /// 테이블 열 이름.
        column: Box<str>,
    },
    /// 결과 행의 값 개수가 결과 열 수와 다르다.
    #[error("{}", tr_format!(
        "결과 행의 값은 {expected}개여야 하는데 {actual}개입니다",
        "A result row should have {expected} values but has {actual}"
    ))]
    RowWidth {
        /// 결과 열 수.
        expected: usize,
        /// 받은 값 개수.
        actual: usize,
    },
}

/// 새 행을 넣는 문장과 넣은 행을 다시 읽는 방법(#104). 다시 읽은 행의 값은 [`EditTarget::reread_columns`]의 결과 열
/// 차례다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertSql {
    /// `INSERT`. [`Reread::Returning`]이면 끝에 `RETURNING …`이 있다.
    pub insert: String,
    /// 넣은 행을 다시 읽는 방법.
    pub reread: Reread,
}

/// 넣은 행을 다시 읽는 방법(#104).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reread {
    /// `INSERT … RETURNING`이 넣은 행을 돌려준다(`PostgreSQL`·`SQLite` 방언). 키를 서버가 정해도(시퀀스, 기본값 식,
    /// 트리거) 읽는다.
    Returning,
    /// `INSERT` 바로 뒤에 보낼 `SELECT`(`MySQL`·`SQL Server` 방언). 키를 모두 줬으면 그 키로, 키가 자동 번호 열 하나이고
    /// 주지 않았으면(NULL도) 서버가 방금 매긴 번호(`LAST_INSERT_ID()`, `SCOPE_IDENTITY()`)로 가리킨다. 행이 하나가 아니면
    /// 다시 읽지 못한 것이다.
    ///
    /// SQL Server의 `OUTPUT INSERTED`는 쓰지 않는다. 트리거가 있는 테이블에서 `INSERT`가 실패한다(에러 334).
    Select(String),
    /// 키를 서버가 정해(기본값 식 등) 다시 읽을 수 없다(`MySQL`·`SQL Server` 방언).
    Unavailable,
}

/// 지금 값을 읽은 뒤 그 행에 할 일(#121).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowChange {
    /// 칸을 바꾼다.
    Update,
    /// 행을 지운다.
    Delete,
}

impl EditTarget {
    /// 결과 행의 지금 값을 읽는 `SELECT`(#121). 저장하는 트랜잭션 안에서 바꾸기 전에 보내고, 받은 값과
    /// [`sameness`](crate::sameness)로 견준다. `row`는 받은 행이고, 읽은 행의 값은 `columns`(결과 열 번호) 차례다.
    ///
    /// 읽은 뒤 바꾸기 전에 다른 세션이 그 행을 바꾸지 못하게 한다.
    /// - `PostgreSQL`: `FOR NO KEY UPDATE`(키가 아닌 열을 바꾸는 `UPDATE`가 잡는 잠금이다). 지울 행에는 쓰지 않는다. 이 잠금에는
    ///   `UPDATE` 권한이 있어야 해, `DELETE` 권한만 있는 사용자가 지우지 못하게 된다. 그 행만 짧은 틈이 남는다.
    /// - `MySQL`: `FOR UPDATE`. 잠그지 않고 읽으면 트랜잭션이 시작할 때의 값을 보인다.
    /// - SQL Server: `REPEATABLEREAD`. `UPDLOCK`은 메모리 최적화 테이블에 쓸 수 없다.
    /// - `SQLite`: 읽은 뒤 다른 연결이 쓰면 이 연결의 쓰기가 실패하므로 필요 없다.
    ///
    /// # Errors
    ///
    /// 테이블 열에서 오지 않은 열이면 [`EditSqlError::ReadOnlyColumn`], 그 밖은 [`EditTarget::delete_sql`]과 같다.
    pub fn current_sql(
        &self,
        row: &[Value],
        columns: &[usize],
        change: RowChange,
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> Result<String, EditSqlError> {
        let list = columns
            .iter()
            .map(|&col| {
                self.columns
                    .get(col)
                    .and_then(Option::as_deref)
                    .map(|name| quote_identifier(name, dialect))
                    .ok_or(EditSqlError::ReadOnlyColumn { col })
            })
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        let mut out = format!("SELECT {list} FROM {}", self.table(dialect));
        if dialect == SqlDialect::SqlServer {
            out.push_str(" WITH (REPEATABLEREAD)");
        }
        self.write_where(&mut out, row, dialect, zone)?;
        match (dialect, change) {
            (SqlDialect::Postgres, RowChange::Update) => out.push_str(" FOR NO KEY UPDATE"),
            (SqlDialect::MySql, _) => out.push_str(" FOR UPDATE"),
            (SqlDialect::Postgres, RowChange::Delete)
            | (
                SqlDialect::Sqlite
                | SqlDialect::SqlServer
                | SqlDialect::ClickHouse
                | SqlDialect::DuckDb,
                _,
            ) => {}
        }
        Ok(out)
    }

    /// 다시 읽을 결과 열: 테이블 열에서 온 결과 열이고, 같은 테이블 열이 두 번 나오면 앞의 것이다. 결과 열 차례다.
    #[must_use]
    pub fn reread_columns(&self, dialect: SqlDialect) -> Vec<usize> {
        self.columns
            .iter()
            .enumerate()
            .filter_map(|(col, name)| {
                let name = name.as_deref()?;
                let first = self.columns[..col]
                    .iter()
                    .flatten()
                    .all(|earlier| !same_name(earlier, name, dialect));
                first.then_some(col)
            })
            .collect()
    }

    /// 새 행 하나를 넣고 다시 읽는 문장(#104). `values`는 [`EditTarget::insert_sql`]과 같다.
    ///
    /// # Errors
    ///
    /// [`EditTarget::insert_sql`]과 같다.
    pub fn insert_row_sql(
        &self,
        values: &[(usize, &Value)],
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> Result<InsertSql, EditSqlError> {
        let mut insert = self.insert_sql(values, dialect, zone)?;
        let list = self
            .reread_columns(dialect)
            .into_iter()
            .filter_map(|col| self.columns.get(col).and_then(Option::as_deref))
            .map(|name| quote_identifier(name, dialect))
            .collect::<Vec<_>>()
            .join(", ");
        let reread = match dialect {
            SqlDialect::Postgres | SqlDialect::Sqlite | SqlDialect::DuckDb => {
                insert.push_str(" RETURNING ");
                insert.push_str(&list);
                Reread::Returning
            }
            SqlDialect::MySql => {
                self.reread_select(values, &list, "LAST_INSERT_ID()", (dialect, zone))
            }
            SqlDialect::SqlServer => {
                self.reread_select(values, &list, "SCOPE_IDENTITY()", (dialect, zone))
            }
            // 이 DB의 결과는 고치지 않는다([`NotEditable::Unsupported`](crate::NotEditable::Unsupported)).
            SqlDialect::ClickHouse => Reread::Unavailable,
        };
        Ok(InsertSql { insert, reread })
    }

    /// 넣은 행을 다시 읽는 `SELECT`. `list`는 다시 읽을 열 목록 글, `last_number`는 서버가 방금 매긴 번호를 주는 함수다.
    fn reread_select(
        &self,
        values: &[(usize, &Value)],
        list: &str,
        last_number: &str,
        (dialect, zone): (SqlDialect, &dyn UtcOffsetSource),
    ) -> Reread {
        // 키 열마다 준 값. 같은 테이블 열이 결과에 두 번 나와도 이름으로 찾는다.
        let given: Vec<(&str, Option<&Value>)> = self
            .key
            .iter()
            .map(|&key| {
                let name = self.columns[key]
                    .as_deref()
                    .expect("키 열은 테이블 열에서 온 결과 열이다(edit_target)");
                let value = values.iter().find_map(|&(col, value)| {
                    self.columns
                        .get(col)
                        .and_then(Option::as_deref)
                        .is_some_and(|column| same_name(column, name, dialect))
                        .then_some(value)
                });
                (name, value.filter(|value| !matches!(value, Value::Null)))
            })
            .collect();
        let mut out = format!("SELECT {list} FROM {}", self.table(dialect));
        if let Some(pairs) = given
            .iter()
            .map(|&(name, value)| Some((name, value?)))
            .collect::<Option<Vec<_>>>()
        {
            write_key(&mut out, &pairs, dialect, zone, KeyMatch::Bytes);
            return Reread::Select(out);
        }
        match (self.auto_key, given.as_slice()) {
            (AutoKey::Single, [(name, None)]) => {
                out.push_str(" WHERE ");
                out.push_str(&quote_identifier(name, dialect));
                out.push_str(" = ");
                out.push_str(last_number);
                Reread::Select(out)
            }
            _ => Reread::Unavailable,
        }
    }

    /// 결과 행 하나를 바꾸는 `UPDATE … SET … WHERE <키>`. `row`는 바꾸기 전 결과 행(결과 열 순서)이고, `changes`는 (결과 열
    /// 번호, 새 값)이다. 키 열을 바꿔도 `WHERE`는 `row`의 원래 값이다.
    ///
    /// # Errors
    ///
    /// `changes`가 비었으면 [`EditSqlError::NothingToChange`], 고칠 수 없는 열이면 [`EditSqlError::ReadOnlyColumn`], 한 열에
    /// 두 값이면 [`EditSqlError::SameColumnTwice`], 그 밖은 [`EditTarget::delete_sql`]과 같다.
    pub fn update_sql(
        &self,
        row: &[Value],
        changes: &[(usize, &Value)],
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> Result<String, EditSqlError> {
        if changes.is_empty() {
            return Err(EditSqlError::NothingToChange);
        }
        let names = self.assigned(changes)?;
        let mut out = format!("UPDATE {} SET ", self.table(dialect));
        for (index, (name, (_, value))) in names.iter().zip(changes).enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            out.push_str(&quote_identifier(name, dialect));
            out.push_str(" = ");
            write_literal(&mut out, value, dialect, zone, Escapes::ModeIndependent);
        }
        self.write_where(&mut out, row, dialect, zone)?;
        Ok(out)
    }

    /// 결과 행 하나를 지우는 `DELETE FROM … WHERE <키>`.
    ///
    /// # Errors
    ///
    /// `row`의 값 개수가 결과 열 수와 다르면 [`EditSqlError::RowWidth`], 키 값이 NULL이면 [`EditSqlError::NullKey`].
    pub fn delete_sql(
        &self,
        row: &[Value],
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> Result<String, EditSqlError> {
        let mut out = format!("DELETE FROM {}", self.table(dialect));
        self.write_where(&mut out, row, dialect, zone)?;
        Ok(out)
    }

    /// 행 하나를 넣는 `INSERT`. `values`는 (결과 열 번호, 값)이고, 주지 않은 열은 DB 기본값이다. 값이 없으면 기본값만으로 된
    /// 행이다(`MySQL` 방언은 `() VALUES ()`, 다른 방언은 `DEFAULT VALUES`).
    ///
    /// # Errors
    ///
    /// 고칠 수 없는 열이면 [`EditSqlError::ReadOnlyColumn`], 한 열에 두 값이면 [`EditSqlError::SameColumnTwice`].
    pub fn insert_sql(
        &self,
        values: &[(usize, &Value)],
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> Result<String, EditSqlError> {
        let names = self.assigned(values)?;
        let table = self.table(dialect);
        if names.is_empty() {
            return Ok(default_row_sql(&table, dialect));
        }
        let mut out = insert_prefix(&table, names.iter().copied(), dialect);
        for (index, (_, value)) in values.iter().enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            write_literal(&mut out, value, dialect, zone, Escapes::ModeIndependent);
        }
        out.push(')');
        Ok(out)
    }

    /// 결과 행들을 테이블에서 읽는 문장(#164): `SELECT * FROM … WHERE <키>`. 키가 한 열이면 `IN`, 여러 열이면 행마다 괄호로
    /// 묶어 `OR`로 잇는다. `rows`는 받은 행(결과 열 순서)이다.
    ///
    /// # Errors
    ///
    /// 행이 없으면 [`EditSqlError::NoRows`](조건이 없으면 모든 행을 읽는다), 그 밖은 [`EditTarget::delete_sql`]과 같다.
    pub fn select_rows_sql<'v>(
        &self,
        rows: impl IntoIterator<Item = &'v [Value]>,
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> Result<String, EditSqlError> {
        let mut out = format!("SELECT * FROM {}\nWHERE ", self.table(dialect));
        let rows = rows
            .into_iter()
            .map(|row| self.key_pairs(row))
            .collect::<Result<Vec<_>, _>>()?;
        match rows.as_slice() {
            [] => return Err(EditSqlError::NoRows),
            [pairs] => write_conditions(&mut out, pairs, dialect, zone, KeyMatch::Bytes),
            [first, ..] if first.len() == 1 => {
                let (name, _) = first[0];
                out.push_str(&quote_identifier(name, dialect));
                let texts = rows
                    .iter()
                    .flatten()
                    .any(|(_, value)| matches!(value, Value::Text(_)));
                if dialect == SqlDialect::Sqlite && texts {
                    out.push_str(BINARY);
                }
                out.push_str(" IN ");
                let mut list = ListWriter::open(&mut out);
                let mut item = String::new();
                for (_, value) in rows.iter().flatten() {
                    item.clear();
                    write_compared(&mut item, value, dialect, zone);
                    list.push(&mut out, &item);
                }
                out.push(')');
            }
            _ => {
                for (index, pairs) in rows.iter().enumerate() {
                    out.push_str(if index == 0 { "(" } else { "\n   OR (" });
                    write_conditions(&mut out, pairs, dialect, zone, KeyMatch::Bytes);
                    out.push(')');
                }
            }
        }
        Ok(out)
    }

    /// 결과 `col`열을 `UPDATE … SET`에 넣는지(#164): 테이블 열에서 왔고, 키가 아니고, 서버가 정하지 않는다. 같은 테이블 열이
    /// 결과에 두 번 나오면 앞의 것만이다.
    #[must_use]
    pub fn settable(&self, col: usize) -> bool {
        let Some(Some(name)) = self.columns.get(col) else {
            return false;
        };
        let is_key = self
            .key
            .iter()
            .any(|&key| self.columns[key].as_ref() == Some(name));
        let repeated = self.columns[..col]
            .iter()
            .flatten()
            .any(|seen| seen == name);
        !is_key && !repeated && self.fills.get(col) == Some(&ColumnFill::Client)
    }

    /// `스키마.테이블`. 출처에 DB가 있으면 `DB.스키마.테이블`이다. 결과를 받은 뒤 연결의 DB가 바뀌었으면(`USE`) 이름이 같은 다른 DB의
    /// 테이블을 고치게 된다.
    fn table(&self, dialect: SqlDialect) -> String {
        let name = qualified_name(&self.table.schema, &self.table.relation, dialect);
        match &self.table.database {
            Some(database) => format!("{}.{name}", quote_identifier(database, dialect)),
            None => name,
        }
    }

    /// 값을 줄 결과 열마다 테이블 열 이름.
    fn assigned(&self, values: &[(usize, &Value)]) -> Result<Vec<&str>, EditSqlError> {
        let mut names: Vec<&str> = Vec::with_capacity(values.len());
        for &(col, _) in values {
            let name = self
                .columns
                .get(col)
                .and_then(Option::as_deref)
                .ok_or(EditSqlError::ReadOnlyColumn { col })?;
            if names.contains(&name) {
                return Err(EditSqlError::SameColumnTwice {
                    column: name.into(),
                });
            }
            names.push(name);
        }
        Ok(names)
    }

    /// ` WHERE <키 열> = <값> AND …`. 값은 `row`의 키 열 값이다.
    ///
    /// `SQLite` 방언의 글자 키 값에는 `COLLATE BINARY`를 붙인다. SQLite 엔진은 고유 제약에 열과 다른 정렬을 줄 수 있어
    /// (`code TEXT COLLATE NOCASE, UNIQUE (code COLLATE BINARY)`), 열의 정렬로 견주면 `'abc'`와 `'ABC'`가 같이 걸린다(#70 최종
    /// 검토). 바이트가 같은 글자는 어떤 정렬에서도 같으므로 붙여도 가리키는 행이 늘지 않는다.
    fn write_where(
        &self,
        out: &mut String,
        row: &[Value],
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> Result<(), EditSqlError> {
        let pairs = self.key_pairs(row)?;
        write_key(out, &pairs, dialect, zone, KeyMatch::Bytes);
        Ok(())
    }

    /// 키 열의 이름과 `row`의 그 값.
    fn key_pairs<'v>(&self, row: &'v [Value]) -> Result<Vec<(&str, &'v Value)>, EditSqlError> {
        if row.len() != self.columns.len() {
            return Err(EditSqlError::RowWidth {
                expected: self.columns.len(),
                actual: row.len(),
            });
        }
        self.key
            .iter()
            .map(|&col| {
                let name = self.columns[col]
                    .as_deref()
                    .expect("키 열은 테이블 열에서 온 결과 열이다(edit_target)");
                let value = &row[col];
                if matches!(value, Value::Null) {
                    return Err(EditSqlError::NullKey {
                        column: name.into(),
                    });
                }
                Ok((name, value))
            })
            .collect()
    }
}

/// 기본값만으로 된 행 하나를 넣는 문장. `table`은 따옴표까지 붙인 이름이다.
pub(crate) fn default_row_sql(table: &str, dialect: SqlDialect) -> String {
    match dialect {
        SqlDialect::MySql => format!("INSERT INTO {table} () VALUES ()"),
        // ClickHouse에는 이런 문장이 없지만, 값을 넣을 열이 하나도 없는 테이블도 없어 쓸 일이 없다.
        SqlDialect::Postgres
        | SqlDialect::Sqlite
        | SqlDialect::SqlServer
        | SqlDialect::ClickHouse
        | SqlDialect::DuckDb => format!("INSERT INTO {table} DEFAULT VALUES"),
    }
}

/// `SQLite` 방언에서 글자를 바이트로 견주게 한다.
const BINARY: &str = " COLLATE BINARY";

/// `SQLite` 방언에서 글자 값을 견주는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyMatch {
    /// 바이트로 견준다(`COLLATE BINARY`). 행 하나를 가리킬 때 쓴다([`EditTarget`]의 `write_where`).
    Bytes,
    /// 열의 정렬로 견준다. 외래 키가 그렇게 견준다(#158).
    Column,
}

/// ` WHERE <키 열> = <값> AND …`. `SQLite` 방언의 글자 값은 `matching`대로 견준다. 값은 [`write_compared`]로 쓴다.
pub(crate) fn write_key(
    out: &mut String,
    pairs: &[(&str, &Value)],
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
    matching: KeyMatch,
) {
    out.push_str(" WHERE ");
    write_conditions(out, pairs, dialect, zone, matching);
}

/// `<키 열> = <값> AND …`.
fn write_conditions(
    out: &mut String,
    pairs: &[(&str, &Value)],
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
    matching: KeyMatch,
) {
    for (index, &(name, value)) in pairs.iter().enumerate() {
        if index > 0 {
            out.push_str(" AND ");
        }
        out.push_str(&quote_identifier(name, dialect));
        out.push_str(" = ");
        write_compared(out, value, dialect, zone);
        if let (SqlDialect::Sqlite, Value::Text(_), KeyMatch::Bytes) = (dialect, value, matching) {
            out.push_str(BINARY);
        }
    }
}

/// 열과 견줄 값을 쓴다.
///
/// 값은 열의 타입으로 바뀌게 쓴다.
/// - `PostgreSQL`, T-SQL, `ClickHouse`의 실수는 글자로 쓴다. `0.1`은 배정밀도로 견주어 `real` 열의 값과 다르다.
/// - T-SQL의 ASCII 글자에는 `N`을 붙이지 않는다. `varchar` 열을 `N'…'`과 견주면 서버가 열을 바꿔 가며 견주느라 정렬 규칙에 따라 인덱스를
///   쓰지 못하고 테이블을 다 읽는다.
pub(crate) fn write_compared(
    out: &mut String,
    value: &Value,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) {
    let start = out.len();
    write_literal(out, value, dialect, zone, Escapes::ModeIndependent);
    match (dialect, value) {
        (
            SqlDialect::Postgres
            | SqlDialect::SqlServer
            | SqlDialect::ClickHouse
            | SqlDialect::DuckDb,
            Value::Float(value),
        ) if value.is_finite() => {
            out.insert(start, '\'');
            out.push('\'');
        }
        (SqlDialect::SqlServer, Value::Text(text))
            if text.is_ascii() && out[start..].starts_with("N'") =>
        {
            out.remove(start);
        }
        _ => {}
    }
}
