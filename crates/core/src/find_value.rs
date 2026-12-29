//! 고른 테이블에서 값 찾기(#168). 글자 열에는 `포함`, 숫자 열에는 `=` 조건을 걸어 맞는 행을 센다.
//!
//! 조건은 서버에서 거르는 필터(#159)와 같은 글이다. 값은 앱으로 가져오지 않고, 어느 열에 몇 행이 맞았는지만 받는다.

use std::fmt::Write as _;

use crate::filter::{FilterOp, RowFilter};
use crate::ident::{qualified_name, quote_identifier};
use crate::result::{ColumnInfo, ColumnKind};
use crate::sql_check::{SqlDialect, server_condition};

/// 테이블마다 찾는 최대 행 수. 이만큼 찾으면 서버가 더 읽지 않는다.
pub const VALUE_ROWS: u32 = 100;

/// 안쪽 조회의 별칭.
const ALIAS: &str = "dadb_found";

/// 테이블의 열을 알아낼 문장. 행은 읽지 않는다.
#[must_use]
pub fn columns_probe_sql(schema: &str, relation: &str, dialect: SqlDialect) -> String {
    let table = qualified_name(schema, relation, dialect);
    format!("SELECT * FROM {table} WHERE 1 = 0")
}

/// 테이블 하나에서 값을 찾는 글.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueSearch {
    table: String,
    /// 찾아볼 열과 그 조건.
    columns: Vec<(Box<str>, String)>,
    dialect: SqlDialect,
}

impl ValueSearch {
    /// `columns`([`columns_probe_sql`]의 결과 열) 가운데 `text`를 찾아볼 열을 고른다. 찾아볼 열이 없으면 `None`이다.
    ///
    /// 글자로 볼 수 있는 열은 그 글이 들었는지, 숫자 열은 `text`가 숫자일 때 값이 같은지 본다. 날짜, 시각, 참·거짓,
    /// 바이너리 열은 보지 않는다. 쓰는 형식이 DB와 설정마다 다르다.
    #[must_use]
    pub fn new(
        (schema, relation): (&str, &str),
        columns: &[ColumnInfo],
        text: &str,
        dialect: SqlDialect,
    ) -> Option<Self> {
        let columns: Vec<_> = columns
            .iter()
            .filter_map(|column| {
                let condition = condition(column, text, dialect)?;
                Some((column.name.clone(), condition))
            })
            .collect();
        (!columns.is_empty()).then(|| Self {
            table: qualified_name(schema, relation, dialect),
            columns,
            dialect,
        })
    }

    /// 맞는 행을 [`VALUE_ROWS`]개까지 찾아 세는 글. 결과는 한 행이다: 맞는 행 수, 그다음 찾아본 열마다 맞는 행 수.
    #[must_use]
    pub fn count_sql(&self) -> String {
        let (top, limit) = match self.dialect {
            SqlDialect::SqlServer => (format!("TOP ({VALUE_ROWS}) "), String::new()),
            SqlDialect::Postgres
            | SqlDialect::MySql
            | SqlDialect::Sqlite
            | SqlDialect::ClickHouse
            | SqlDialect::DuckDb => (String::new(), format!(" LIMIT {VALUE_ROWS}")),
        };
        let mut sql = "SELECT COUNT(*)".to_owned();
        for (_, condition) in &self.columns {
            let _ = write!(sql, ", COUNT(CASE WHEN {condition} THEN 1 END)");
        }
        let names: Vec<_> = self
            .columns
            .iter()
            .map(|(name, _)| quote_identifier(name, self.dialect))
            .collect();
        let _ = write!(
            sql,
            " FROM (SELECT {top}{} FROM {} WHERE {}{limit}) AS {ALIAS}",
            names.join(", "),
            self.table,
            any_of(self.columns.iter().map(|(_, condition)| condition.as_str())),
        );
        sql
    }

    /// [`ValueSearch::count_sql`]의 결과로 찾은 것을 정리한다. `counts`는 결과 행의 값이다. 열 수가 맞지 않으면
    /// `None`이다.
    #[must_use]
    pub fn found(&self, counts: &[u64]) -> Option<FoundRows> {
        let (&rows, counts) = counts.split_first()?;
        if counts.len() != self.columns.len() {
            return None;
        }
        let capped = rows >= u64::from(VALUE_ROWS);
        let matched: Vec<_> = self
            .columns
            .iter()
            .zip(counts)
            .filter(|(_, count)| **count > 0)
            .collect();
        // 다 세지 않았으면 나머지 행의 다른 열에도 있을 수 있다. 찾아본 열을 모두 건다.
        let conditions = if capped {
            any_of(self.columns.iter().map(|(_, condition)| condition.as_str()))
        } else {
            any_of(matched.iter().map(|((_, condition), _)| condition.as_str()))
        };
        Some(FoundRows {
            rows,
            capped,
            columns: matched
                .iter()
                .map(|((name, _), count)| (name.clone(), **count))
                .collect(),
            open_sql: format!("SELECT * FROM {} WHERE {conditions};", self.table),
        })
    }
}

/// 테이블 하나에서 찾은 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundRows {
    /// 맞는 행 수. [`VALUE_ROWS`]에서 멈춘다.
    pub rows: u64,
    /// [`VALUE_ROWS`]에서 멈췄다. 더 있을 수 있다.
    pub capped: bool,
    /// 맞은 열과 그 열이 맞은 행 수. 테이블의 열 순서다.
    pub columns: Vec<(Box<str>, u64)>,
    /// 맞는 행을 모두 여는 문장. `rows`가 0이면 쓸 일이 없다.
    pub open_sql: String,
}

fn any_of<'a>(conditions: impl Iterator<Item = &'a str>) -> String {
    conditions.collect::<Vec<_>>().join(" OR ")
}

/// `column`에서 `text`를 찾는 조건. 찾지 않을 열이면 `None`이다.
fn condition(column: &ColumnInfo, text: &str, dialect: SqlDialect) -> Option<String> {
    let op = match column.kind {
        ColumnKind::Int | ColumnKind::Float | ColumnKind::Decimal => FilterOp::Equal,
        ColumnKind::Text
        | ColumnKind::Json
        | ColumnKind::Uuid
        | ColumnKind::Inet
        | ColumnKind::Array
        | ColumnKind::Range
        | ColumnKind::Multirange
        | ColumnKind::Composite => FilterOp::Contains,
        // MySQL의 도형은 글자로 바꾸면 깨진 글자가 된다.
        ColumnKind::Other if dialect != SqlDialect::MySql => FilterOp::Contains,
        ColumnKind::Other
        | ColumnKind::Bool
        | ColumnKind::Bytes
        | ColumnKind::Date
        | ColumnKind::Time
        | ColumnKind::Timestamp
        | ColumnKind::TimestampTz
        | ColumnKind::TimeTz
        | ColumnKind::Interval => return None,
    };
    let filter = RowFilter::new(0, op, text, column.kind).ok()?;
    // 숫자가 아닌 글은 숫자 열의 어떤 값과도 같지 않다.
    if op == FilterOp::Equal && filter.number().is_none() {
        return None;
    }
    let name = quote_identifier(&column.name, dialect);
    server_condition(&filter, column, &name, dialect)
}

#[cfg(test)]
mod tests {
    use super::{ValueSearch, columns_probe_sql};
    use crate::result::{ColumnInfo, ColumnKind};
    use crate::sql_check::SqlDialect;

    fn columns() -> Vec<ColumnInfo> {
        [
            ("id", "int8", ColumnKind::Int),
            ("Name", "text", ColumnKind::Text),
            ("born", "date", ColumnKind::Date),
            ("raw", "bytea", ColumnKind::Bytes),
        ]
        .map(|(name, db_type, kind)| ColumnInfo::new(name, db_type, kind))
        .into()
    }

    fn search(text: &str, dialect: SqlDialect) -> ValueSearch {
        ValueSearch::new(("app", "users"), &columns(), text, dialect).unwrap()
    }

    #[test]
    fn counts_stop_at_the_limit() {
        assert_eq!(
            search("7", SqlDialect::Postgres).count_sql(),
            "SELECT COUNT(*), COUNT(CASE WHEN id = 7 THEN 1 END), \
             COUNT(CASE WHEN STRPOS(LOWER(\"Name\"), LOWER('7')) > 0 THEN 1 END) \
             FROM (SELECT id, \"Name\" FROM app.users \
             WHERE id = 7 OR STRPOS(LOWER(\"Name\"), LOWER('7')) > 0 LIMIT 100) AS dadb_found"
        );
        let tsql = search("o'x", SqlDialect::SqlServer).count_sql();
        assert!(tsql.contains("(SELECT TOP (100) "), "{tsql}");
        assert!(tsql.contains("o''x"), "{tsql}");
        assert!(!tsql.contains("LIMIT"), "{tsql}");
    }

    /// 숫자가 아닌 글은 숫자 열에서 찾지 않는다. 볼 열이 없으면 서버에 묻지 않는다.
    #[test]
    fn only_columns_that_can_match_are_searched() {
        let sql = search("kim", SqlDialect::Postgres).count_sql();
        assert!(!sql.contains("id"), "{sql}");
        let numbers = [ColumnInfo::new("id", "int8", ColumnKind::Int)];
        let none = |text| ValueSearch::new(("app", "t"), &numbers, text, SqlDialect::Postgres);
        assert_eq!(none("kim"), None);
        assert!(none("-2.50").is_some());
        assert_eq!(
            ValueSearch::new(
                ("app", "t"),
                &[ColumnInfo::new(
                    "at",
                    "timestamptz",
                    ColumnKind::TimestampTz
                )],
                "2026",
                SqlDialect::Postgres
            ),
            None
        );
    }

    /// 여는 문장은 맞은 열만 건다. 100행에서 멈췄으면 찾아본 열을 모두 건다.
    #[test]
    fn opening_uses_matched_columns_unless_capped() {
        let search = search("7", SqlDialect::Postgres);
        let found = search.found(&[3, 0, 3]).unwrap();
        assert_eq!((found.rows, found.capped), (3, false));
        assert_eq!(found.columns, [("Name".into(), 3)]);
        assert_eq!(
            found.open_sql,
            "SELECT * FROM app.users WHERE STRPOS(LOWER(\"Name\"), LOWER('7')) > 0;"
        );
        let found = search.found(&[100, 0, 100]).unwrap();
        assert!(found.capped);
        assert!(found.open_sql.contains("id = 7 OR STRPOS"));
        assert_eq!(search.found(&[1, 1]), None);
        assert_eq!(search.found(&[]), None);
    }

    #[test]
    fn probe_reads_no_rows() {
        assert_eq!(
            columns_probe_sql("My App", "users", SqlDialect::SqlServer),
            "SELECT * FROM [My App].users WHERE 1 = 0"
        );
    }
}
