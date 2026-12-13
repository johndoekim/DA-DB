//! 결과 행을 바꾸는 SQL(#70). 화면(#71)이 사용자에게 보이고 실행한다.
//!
//! 테이블은 출처의 스키마와 이름을 [`quote_identifier`]로 쓰고, 값은 서버 설정과 상관없는 표기
//! ([`Escapes::ModeIndependent`])로 쓴다. 문장 끝에 `;`를 붙이지 않는다.

use super::EditTarget;
use crate::export::{Escapes, insert_prefix, write_literal};
use crate::ident::{qualified_name, quote_identifier};
use crate::sql_check::SqlDialect;
use crate::value::{UtcOffsetSource, Value};

#[cfg(test)]
mod tests;

/// 바꾸는 SQL을 만들 수 없는 까닭. 모두 부르는 쪽이 고칠 수 없는 열을 고쳤거나 값을 잘못 넘긴 경우다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditSqlError {
    /// `UPDATE`에 바꿀 값이 없다.
    #[error("바꿀 값이 없다")]
    NothingToChange,
    /// 테이블 열에서 오지 않은 결과 열이거나 결과에 없는 열 번호다.
    #[error("결과의 {}번째 열은 테이블 열에서 오지 않아 고칠 수 없다", col + 1)]
    ReadOnlyColumn {
        /// 결과 열 번호(0부터).
        col: usize,
    },
    /// 한 테이블 열에 값을 두 번 줬다(같은 열이 결과에 두 번 나온다).
    #[error("열 {column}에 값을 두 번 줬다")]
    SameColumnTwice {
        /// 테이블 열 이름.
        column: Box<str>,
    },
    /// 키 열의 값이 NULL이라 행을 가리킬 수 없다(SQLite 엔진은 기본 키 열에 NULL을 받는다).
    #[error("키 열 {column}의 값이 NULL이라 행을 가리킬 수 없다")]
    NullKey {
        /// 테이블 열 이름.
        column: Box<str>,
    },
    /// 결과 행의 값 개수가 결과 열 수와 다르다.
    #[error("결과 행의 값은 {expected}개여야 하는데 {actual}개다")]
    RowWidth {
        /// 결과 열 수.
        expected: usize,
        /// 받은 값 개수.
        actual: usize,
    },
}

impl EditTarget {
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
    /// 행이다(`PostgreSQL`·`SQLite` 방언은 `DEFAULT VALUES`, `MySQL` 방언은 `() VALUES ()`).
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
            return Ok(match dialect {
                SqlDialect::MySql => format!("INSERT INTO {table} () VALUES ()"),
                SqlDialect::Postgres | SqlDialect::Sqlite => {
                    format!("INSERT INTO {table} DEFAULT VALUES")
                }
            });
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

    /// `스키마.테이블`.
    fn table(&self, dialect: SqlDialect) -> String {
        qualified_name(&self.schema, &self.relation, dialect)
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
        if row.len() != self.columns.len() {
            return Err(EditSqlError::RowWidth {
                expected: self.columns.len(),
                actual: row.len(),
            });
        }
        for (index, &col) in self.key.iter().enumerate() {
            let name = self.columns[col]
                .as_deref()
                .expect("키 열은 테이블 열에서 온 결과 열이다(edit_target)");
            let value = &row[col];
            if matches!(value, Value::Null) {
                return Err(EditSqlError::NullKey {
                    column: name.into(),
                });
            }
            out.push_str(if index == 0 { " WHERE " } else { " AND " });
            out.push_str(&quote_identifier(name, dialect));
            out.push_str(" = ");
            write_literal(out, value, dialect, zone, Escapes::ModeIndependent);
            if dialect == SqlDialect::Sqlite && matches!(value, Value::Text(_)) {
                out.push_str(" COLLATE BINARY");
            }
        }
        Ok(())
    }
}
