//! 서버에서 정렬(#82)과 필터(#159): 결과를 낸 문장을 감싸 `WHERE`와 `ORDER BY`를 붙인 글을 만든다.
//!
//! 받은 행만 보는 화면의 정렬·필터와 달리 DB가 모든 행을 본다. 글자의 순서와 대소문자는 DB의 콜레이션을 따른다. 앱 안의
//! 필터([`RowFilter`])와 다르게 걸릴 수 있으면 [`ServerMatching`]으로 알린다.

use std::fmt::Write as _;
use std::net::IpAddr;

use super::lexer::{TokenKind, tokenize};
use super::{SqlDialect, Statement, byte_span, clickhouse, code_tokens, duckdb, statements};
use crate::edit::{edit_value, write_compared};
use crate::filter::{FilterOp, RowFilter};
use crate::ident::quote_identifier;
use crate::result::{ColumnInfo, ColumnKind, SortDirection};
use crate::transaction::TransactionStatus;
use crate::value::{FixedOffset, UtcOffsetSource, Value, display_float, local_instant};
use crate::{tr, tr_format};

/// 감싼 조회의 별칭.
const ALIAS: &str = "dadb_result";

/// 서버가 모든 행에 거는 필터와 정렬. 열은 결과 열 번호(0부터)다.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ServerView {
    /// 모두 맞아야 하는 조건.
    pub filters: Vec<RowFilter>,
    /// 정렬할 열과 방향.
    pub sort: Option<(usize, SortDirection)>,
}

impl ServerView {
    /// 필터도 정렬도 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.filters.is_empty() && self.sort.is_none()
    }
}

/// 서버에 보낼 글([`server_view_sql`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSql {
    /// 실행할 글.
    pub sql: String,
    /// 조건이 앱 안의 필터와 같게 걸리는지.
    pub matching: ServerMatching,
}

/// 서버의 조건이 앱 안의 필터와 같게 걸리는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ServerMatching {
    /// 같은 행이 걸린다.
    Same,
    /// 글자나 날짜를 DB의 규칙으로 견주어 다른 행이 걸릴 수 있다.
    DatabaseRules,
}

/// 서버에서 정렬하거나 필터할 수 없는 까닭.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ServerViewGap {
    /// 감쌀 수 없는 문장이거나 결과에 없는 열이다.
    #[error("{}", tr!(
        "이 문장의 결과는 서버에서 다시 정렬하거나 필터할 수 없습니다",
        "The result of this statement cannot be sorted or filtered on the server"
    ))]
    Statement,
    /// 필터할 열과 이름이 같은 열이 결과에 더 있다.
    #[error("{}", tr_format!(
        "이름이 {column}인 열이 여럿이라 서버에서 필터할 수 없습니다. 문장에서 별칭을 붙이세요",
        "More than one column is named {column}, so the server cannot filter by it. Give the columns aliases"
    ))]
    SameName {
        /// 이름이 겹치는 열.
        column: Box<str>,
    },
    /// 시간대가 있는 열을 글자로 견주는 조건이다. 서버가 만드는 글자는 세션의 시간대를 따라 화면의 글자와 다르다.
    #[error("{}", tr_format!(
        "시간대가 있는 {column} 열은 서버에서 날짜로만 필터할 수 있습니다(예: ≥ 2026-12-26)",
        "Column {column} has a time zone, so the server can only filter it by date (for example, ≥ 2026-12-26)"
    ))]
    ZonedText {
        /// 시간대가 있는 열.
        column: Box<str>,
    },
}

/// 결과를 낸 `statement`를 감싸 서버에서 정렬하고 필터할 수 있는지.
///
/// 감싸는 문장은 문장 하나인 읽기 문장 중 `SELECT`, `VALUES`, `TABLE`과 이들을 본문으로 하는 `WITH`다. `SELECT … INTO`,
/// 행을 잠그는 `FOR UPDATE`·`FOR SHARE`(MySQL `LOCK IN SHARE MODE`), 괄호 안의 쓰기, `EXPLAIN`·`SHOW`·`PRAGMA`는
/// 감싸지 않는다. MySQL 서버는 감싼 조회의 열 이름이 겹치면 거절하므로(대소문자 무시) 그때도 감싸지 않는다.
///
/// T-SQL은 `SELECT`만 감싼다. 감싼 조회 안에 쓸 수 없는 절(`TOP` 없는 `ORDER BY`, `FOR XML`, `OPTION`)이 있거나 이름 없는
/// 열, 겹친 이름이 있으면 감싸지 않는다.
///
/// `ClickHouse`와 `DuckDB`는 `FROM`으로 시작하는 문장도 감싼다. `DuckDB`는 `PIVOT`과 `UNPIVOT`도 감싼다. `ClickHouse`는 맨
/// 바깥에만 쓸 수 있는 `FORMAT`이 있으면 감싸지 않는다.
#[must_use]
pub fn can_query_on_server(statement: &str, dialect: SqlDialect, columns: &[ColumnInfo]) -> bool {
    wrapped_body(statement, dialect, columns).is_some()
}

/// `statement`를 감싸 `view`대로 필터하고 정렬하는 글. `view`가 비었으면 문장 그대로다. 시간대가 없는 날짜는 `zone`(PC
/// 시간대)의 시각으로 읽는다.
///
/// 정렬할 열은 번호로 고른다(`ORDER BY 2`). 이름이 겹치거나 없는 열도 정렬할 수 있다. NULL 순서는 DB 기본값이다.
///
/// # Errors
///
/// 감쌀 수 없는 문장([`can_query_on_server`])이거나 서버로 옮길 수 없는 조건이면 그 까닭.
pub fn server_view_sql(
    statement: &str,
    dialect: SqlDialect,
    columns: &[ColumnInfo],
    view: &ServerView,
    zone: &dyn UtcOffsetSource,
) -> Result<ServerSql, ServerViewGap> {
    let body = wrapped_body(statement, dialect, columns).ok_or(ServerViewGap::Statement)?;
    if view.is_empty() {
        return Ok(ServerSql {
            sql: body.to_owned(),
            matching: ServerMatching::Same,
        });
    }
    let ServerSql { mut sql, matching } =
        wrapped("*", body, &view.filters, columns, dialect, zone)?;
    if let Some((col, direction)) = view.sort {
        if col >= columns.len() {
            return Err(ServerViewGap::Statement);
        }
        let order = match direction {
            SortDirection::Ascending => "ASC",
            SortDirection::Descending => "DESC",
        };
        let _ = write!(sql, " ORDER BY {} {order}", col + 1);
    }
    Ok(ServerSql { sql, matching })
}

/// `statement`의 결과 전체의 행 수를 세는 글(#160). `filters`가 있으면 맞는 행만 센다. 결과는 한 행 한 열이다.
///
/// # Errors
///
/// [`server_view_sql`]과 같다.
pub fn server_count_sql(
    statement: &str,
    dialect: SqlDialect,
    columns: &[ColumnInfo],
    filters: &[RowFilter],
    zone: &dyn UtcOffsetSource,
) -> Result<String, ServerViewGap> {
    let body = wrapped_body(statement, dialect, columns).ok_or(ServerViewGap::Statement)?;
    let count = match dialect {
        // `COUNT`는 `int`라 21억 행을 넘으면 실패한다.
        SqlDialect::SqlServer => "COUNT_BIG(*)",
        SqlDialect::Postgres
        | SqlDialect::MySql
        | SqlDialect::Sqlite
        | SqlDialect::ClickHouse
        | SqlDialect::DuckDb => "COUNT(*)",
    };
    wrapped(count, body, filters, columns, dialect, zone).map(|server| server.sql)
}

/// 트리 연결에서 센 행 수([`server_count_sql`])에 든 것. 에디터 연결의 열린 트랜잭션에서 바꾼 것은 다른 연결에 보이지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountScope {
    /// 커밋한 행. 에디터 연결에 열린 트랜잭션이 없어 다시 실행한 결과와 같다.
    Committed,
    /// 커밋한 행. 에디터 연결에 열린 트랜잭션이 있어, 거기서 바꾼 것은 들지 않았다.
    WithoutOpenChanges,
    /// 커밋하지 않은 행까지 셌다. SQL Server의 트리 연결은 잠금을 기다리지 않으려고 그렇게 읽는다.
    WithUncommitted,
}

impl CountScope {
    /// 에디터 연결의 트랜잭션이 `editor`일 때 트리 연결에서 세는 범위.
    #[must_use]
    pub fn of(dialect: SqlDialect, editor: TransactionStatus) -> Self {
        match (dialect, editor) {
            (SqlDialect::SqlServer, _) => Self::WithUncommitted,
            (_, TransactionStatus::Idle) => Self::Committed,
            (_, TransactionStatus::InTransaction | TransactionStatus::Failed) => {
                Self::WithoutOpenChanges
            }
        }
    }
}

/// `SELECT <select> FROM (문장) AS … [WHERE 조건 …]`.
fn wrapped(
    select: &str,
    body: &str,
    filters: &[RowFilter],
    columns: &[ColumnInfo],
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Result<ServerSql, ServerViewGap> {
    // 가운데 줄 주석이 `)`를 삼키지 않게 줄을 바꾼다.
    let mut sql = format!("SELECT {select} FROM (\n{body}\n) AS {ALIAS}");
    let mut matching = ServerMatching::Same;
    for (index, filter) in filters.iter().enumerate() {
        let condition = condition(filter, columns, dialect, zone)?;
        sql.push_str(if index == 0 { " WHERE " } else { " AND " });
        sql.push_str(&condition.sql);
        matching = matching.max(condition.matching);
    }
    Ok(ServerSql { sql, matching })
}

/// 감쌀 수 있는 문장이면 감쌀 글(앞뒤 공백, 주석, `;`를 뺀 문장).
fn wrapped_body<'s>(
    statement: &'s str,
    dialect: SqlDialect,
    columns: &[ColumnInfo],
) -> Option<&'s str> {
    let named = match dialect {
        // DuckDB는 겹친 이름에 번호를 붙인다(`a`, `a_1`).
        SqlDialect::Postgres | SqlDialect::Sqlite | SqlDialect::ClickHouse | SqlDialect::DuckDb => {
            true
        }
        SqlDialect::MySql => !has_duplicate_names(columns),
        SqlDialect::SqlServer => {
            !has_duplicate_names(columns) && columns.iter().all(|column| !column.name.is_empty())
        }
    };
    if !named {
        return None;
    }
    let tokens = tokenize(statement, dialect);
    let [raw] = statements(statement, &tokens, dialect)[..] else {
        return None;
    };
    let code = code_tokens(raw);
    // 실행 주석(`/*! … */`)의 닫는 표시까지 넣으려고 거르기 전 토큰으로 범위를 정한다.
    Statement::new(statement, &code, dialect)
        .wraps()
        .then(|| &statement[byte_span(raw)])
}

fn has_duplicate_names(columns: &[ColumnInfo]) -> bool {
    columns
        .iter()
        .enumerate()
        .any(|(index, column)| repeats_name(&columns[..index], &column.name))
}

fn repeats_name(columns: &[ColumnInfo], name: &str) -> bool {
    columns
        .iter()
        .any(|column| column.name.eq_ignore_ascii_case(name))
}

/// 조건 하나를 옮긴 글.
struct Condition {
    sql: String,
    matching: ServerMatching,
}

fn condition(
    filter: &RowFilter,
    columns: &[ColumnInfo],
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Result<Condition, ServerViewGap> {
    let (before, column, after) = match columns.get(filter.col()) {
        Some(column) => (
            &columns[..filter.col()],
            column,
            &columns[filter.col() + 1..],
        ),
        None => return Err(ServerViewGap::Statement),
    };
    if repeats_name(before, &column.name) || repeats_name(after, &column.name) {
        return Err(ServerViewGap::SameName {
            column: column.name.clone(),
        });
    }
    // 별칭을 붙인다. SQLite는 맞는 이름이 없는 큰따옴표를 글자로 읽어 에러 없이 틀린 결과를 준다.
    let name = format!("{ALIAS}.{}", quote_identifier(&column.name, dialect));
    condition_on(filter, column, &name, dialect, zone)
}

/// `column`에 거는 `filter`의 글. `name`은 글에 쓸 열의 이름이다. 값 찾기(#168)가 쓴다. 시간대가 있는 열처럼 옮길 수 없으면
/// `None`이다.
pub(crate) fn server_condition(
    filter: &RowFilter,
    column: &ColumnInfo,
    name: &str,
    dialect: SqlDialect,
) -> Option<String> {
    // 날짜 열에는 쓰지 않아 시간대는 아무것이나 된다.
    condition_on(filter, column, name, dialect, &FixedOffset::UTC)
        .ok()
        .map(|condition| condition.sql)
}

/// `name`으로 쓴 `column`에 거는 조건.
fn condition_on(
    filter: &RowFilter,
    column: &ColumnInfo,
    name: &str,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Result<Condition, ServerViewGap> {
    let same = |sql| Condition {
        sql,
        matching: ServerMatching::Same,
    };
    let by_rules = |sql| Condition {
        sql,
        matching: ServerMatching::DatabaseRules,
    };
    let operator = match filter.op() {
        FilterOp::IsNull => return Ok(same(format!("{name} IS NULL"))),
        FilterOp::IsNotNull => return Ok(same(format!("{name} IS NOT NULL"))),
        FilterOp::Contains => "> 0",
        FilterOp::NotContains => "= 0",
        FilterOp::Equal => "=",
        FilterOp::NotEqual => "<>",
        FilterOp::Less => "<",
        FilterOp::LessOrEqual => "<=",
        FilterOp::Greater => ">",
        FilterOp::GreaterOrEqual => ">=",
    };
    let searches = matches!(filter.op(), FilterOp::Contains | FilterOp::NotContains);
    let equality = matches!(filter.op(), FilterOp::Equal | FilterOp::NotEqual);
    if !searches {
        if let Some((left, number)) = number_comparison(filter, column, name, dialect) {
            return Ok(same(format!("{left} {operator} {number}")));
        }
        // T-SQL은 `uniqueidentifier`를 끝 바이트부터, ClickHouse는 뒤쪽 절반부터 견준다. 크기는 글자로 견준다.
        let typed = column.kind != ColumnKind::Uuid
            || equality
            || !matches!(dialect, SqlDialect::SqlServer | SqlDialect::ClickHouse);
        if typed && let Some((value, matching)) = typed_operand(filter, column.kind, dialect, zone)
        {
            let value = literal(&value, dialect, zone);
            return Ok(Condition {
                sql: format!("{name} {operator} {value}"),
                matching,
            });
        }
    }
    if text_follows_session(column, dialect) {
        return Err(ServerViewGap::ZonedText {
            column: column.name.clone(),
        });
    }
    let text = text_of(column, name, dialect);
    // PostgreSQL은 `char(n)`을 글자로 바꿀 때 채운 공백을 뗀다. 화면에서 복사한 값에는 남아 있다.
    let operand = if dialect == SqlDialect::Postgres && &*column.db_type == "bpchar" {
        filter.operand().trim_end_matches(' ')
    } else {
        filter.operand()
    };
    let operand = literal(&Value::Text(operand.into()), dialect, zone);
    if searches {
        let found = match dialect {
            SqlDialect::Postgres | SqlDialect::DuckDb => {
                format!("STRPOS(LOWER({text}), LOWER({operand}))")
            }
            // `latin1`처럼 이 글자를 쓸 수 없는 열이면 서버가 거절한다. 열의 문자 집합은 결과에 오지 않아, 영문이 아니면
            // 늘 바꾼다.
            SqlDialect::MySql
                if column.kind == ColumnKind::Text && !filter.operand().is_ascii() =>
            {
                format!("INSTR(LOWER(CONVERT({text} USING utf8mb4)), LOWER({operand}))")
            }
            SqlDialect::MySql | SqlDialect::Sqlite => {
                format!("INSTR(LOWER({text}), LOWER({operand}))")
            }
            SqlDialect::SqlServer => format!("CHARINDEX(LOWER({operand}), LOWER({text}))"),
            SqlDialect::ClickHouse => format!("positionCaseInsensitiveUTF8({text}, {operand})"),
        };
        return Ok(by_rules(format!("{found} {operator}")));
    }
    let sql = format!("{text} {operator} {operand}");
    // PostgreSQL과 ClickHouse의 글자는 콜레이션과 상관없이 바이트가 같아야 같다.
    let by_bytes = matches!(dialect, SqlDialect::Postgres | SqlDialect::ClickHouse);
    Ok(if equality && column.kind == ColumnKind::Text && by_bytes {
        same(sql)
    } else {
        by_rules(sql)
    })
}

/// 수 열을 수로 견주면 (왼쪽 식, 수 글자).
///
/// 단정밀도 실수는 `0.1`과 같지 않다(`0.100000001…`). 화면에 보이는 값과 견주도록, 따옴표로 쓴 값을 열의 타입으로 바꾸는
/// DB에는 따옴표로 쓰고 MySQL 서버에는 열을 보이는 글자로 바꿔 견준다.
fn number_comparison(
    filter: &RowFilter,
    column: &ColumnInfo,
    name: &str,
    dialect: SqlDialect,
) -> Option<(String, String)> {
    let number = match (filter.number(), column.kind) {
        (Some(number), ColumnKind::Int | ColumnKind::Float | ColumnKind::Decimal) => {
            number.to_owned()
        }
        (None, ColumnKind::Float) => shown_float(filter.operand(), dialect)?,
        _ => return None,
    };
    Some(match (column.kind, dialect) {
        (
            ColumnKind::Float,
            SqlDialect::Postgres
            | SqlDialect::SqlServer
            | SqlDialect::ClickHouse
            | SqlDialect::DuckDb,
        ) => (name.to_owned(), format!("'{number}'")),
        (ColumnKind::Float, SqlDialect::MySql) if column.db_type.starts_with("float") => {
            (format!("(CAST({name} AS CHAR) + 0)"), number)
        }
        // `oid`는 소수와, `money`는 어떤 수와도 바로 견줄 수 없다.
        (ColumnKind::Int, SqlDialect::Postgres) if &*column.db_type == "oid" => {
            (format!("CAST({name} AS bigint)"), number)
        }
        (ColumnKind::Decimal, SqlDialect::Postgres) if &*column.db_type == "money" => {
            (format!("CAST({name} AS numeric)"), number)
        }
        _ => (name.to_owned(), number),
    })
}

/// 화면이 십진수가 아닌 꼴로 보이는 실수(`1e+20`, `NaN`)를 그대로 썼으면 서버에 쓸 수 글자. 앱 안의 필터는 이런 글을
/// 글자로 견주므로, 화면의 글자와 다르게 썼으면(`1e20`) `None`이다.
fn shown_float(operand: &str, dialect: SqlDialect) -> Option<String> {
    let value: f64 = operand.parse().ok()?;
    if display_float(value) != operand {
        return None;
    }
    // ClickHouse는 `NaN`이 자기와도 같지 않다.
    let reads = match dialect {
        SqlDialect::Postgres | SqlDialect::DuckDb => true,
        SqlDialect::ClickHouse => !value.is_nan(),
        SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::SqlServer => value.is_finite(),
    };
    if reads {
        Some(operand.to_owned())
    } else {
        // SQLite의 무한대. `NaN`은 PostgreSQL에만 있다.
        (dialect == SqlDialect::Sqlite && value.is_infinite())
            .then(|| if value > 0.0 { "9e999" } else { "-9e999" }.to_owned())
    }
}

/// 넣은 값을 열의 종류로 읽은 값. 읽지 못하거나 글자로 견줄 종류면 `None`.
fn typed_operand(
    filter: &RowFilter,
    kind: ColumnKind,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Option<(Value, ServerMatching)> {
    let operand = filter.operand().trim();
    let read = |text: &str, kind| {
        edit_value(text, kind, dialect)
            .ok()
            // SQLite 방언은 읽지 못한 글을 글자로 돌려준다.
            .filter(|value| !matches!(value, Value::Text(_)))
    };
    let value = match kind {
        ColumnKind::Bool
        | ColumnKind::Date
        | ColumnKind::Time
        | ColumnKind::TimeTz
        | ColumnKind::Uuid
        | ColumnKind::Bytes => read(operand, kind)?,
        // 크기는 글자와 주소의 순서가 달라 글자로 견준다.
        ColumnKind::Inet
            if matches!(filter.op(), FilterOp::Equal | FilterOp::NotEqual)
                && operand.parse::<IpAddr>().is_ok() =>
        {
            Value::Other(operand.into())
        }
        ColumnKind::Timestamp => read(operand, kind).or_else(|| read(&full_time(operand), kind))?,
        ColumnKind::TimestampTz => read(operand, kind).or_else(|| {
            match read(&full_time(operand), ColumnKind::Timestamp)? {
                Value::Timestamp(local) => {
                    local_instant(local.micros(), zone).map(Value::TimestampTz)
                }
                _ => None,
            }
        })?,
        _ => return None,
    };
    // 화면의 글자를 그대로 썼으면 앱 안의 필터도 같은 행을 고른다. 덜 쓴 날짜는 0시가 드는지가 다르고, SQL Server의
    // `datetimeoffset`은 값마다 오프셋이 달라 글자의 순서와 시점의 순서가 다르다.
    let mut shown = String::new();
    value.write_plain(&mut shown, zone);
    let mixed_offsets = kind == ColumnKind::TimestampTz && dialect == SqlDialect::SqlServer;
    let matching = if shown == operand && !mixed_offsets {
        ServerMatching::Same
    } else {
        ServerMatching::DatabaseRules
    };
    Some((value, matching))
}

/// 덜 쓴 시각을 0으로 채운다: `2026-12-26`, `2026-12-26 10:00`.
fn full_time(text: &str) -> String {
    match text.split_once(' ') {
        None => format!("{text} 00:00:00"),
        Some((_, time)) if time.matches(':').count() == 1 => format!("{text}:00"),
        Some(_) => text.to_owned(),
    }
}

/// 견줄 값의 SQL 글.
fn literal(value: &Value, dialect: SqlDialect, zone: &dyn UtcOffsetSource) -> String {
    let mut out = String::new();
    write_compared(&mut out, value, dialect, zone);
    out
}

/// 서버가 만드는 이 열의 글자가 세션의 시간대를 따르는지. 화면은 PC의 시간대로 보여 몇 시간씩 어긋난다. SQL Server의
/// `datetimeoffset`은 값에 든 오프셋으로 쓴다. `ClickHouse`는 열에 적은 시간대나 서버의 시간대로 쓴다.
fn text_follows_session(column: &ColumnInfo, dialect: SqlDialect) -> bool {
    match dialect {
        SqlDialect::Postgres => {
            column.kind == ColumnKind::TimestampTz
                || ["timestamptz", "tstz"]
                    .iter()
                    .any(|zoned| column.db_type.contains(zoned))
        }
        // `TIMESTAMP WITH TIME ZONE[]`처럼 안에 든 것도 세션의 시간대로 쓴다.
        SqlDialect::DuckDb => {
            column.kind == ColumnKind::TimestampTz
                || column.db_type.contains("TIMESTAMP WITH TIME ZONE")
        }
        SqlDialect::ClickHouse => column.kind == ColumnKind::TimestampTz,
        SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::SqlServer => false,
    }
}

/// 열을 글자로 바꾸는 식. 화면에 보이는 글자([`Value::write_plain`])와 될 수 있는 대로 같게 한다.
fn text_of(column: &ColumnInfo, name: &str, dialect: SqlDialect) -> String {
    match (dialect, column.kind) {
        (SqlDialect::SqlServer, ColumnKind::Text)
            if matches!(&*column.db_type, "text" | "ntext" | "xml") =>
        {
            format!("CAST({name} AS nvarchar(max))")
        }
        // enum에는 `LOWER`가 없고, 라벨에 없는 글과 견주면 오류가 난다. 도메인과 `citext`도 글자로 바꿔 앱처럼 견준다.
        (SqlDialect::Postgres, ColumnKind::Text)
            if !matches!(&*column.db_type, "text" | "varchar" | "bpchar" | "name") =>
        {
            format!("CAST({name} AS text)")
        }
        // 라벨에 없는 글과 견주면 오류가 나는 enum과, 길이만큼 채워진 `FixedString`은 글자로 바꾼다.
        (SqlDialect::ClickHouse, ColumnKind::Text)
            if ["Enum", "FixedString"]
                .iter()
                .any(|fixed| column.db_type.contains(fixed)) =>
        {
            format!("toString({name})")
        }
        (_, ColumnKind::Text) => name.to_owned(),
        (SqlDialect::ClickHouse, ColumnKind::Bytes) => {
            format!("concat('\\\\x', lower(hex({name})))")
        }
        (SqlDialect::ClickHouse, _) => format!("toString({name})"),
        // `CAST`는 `10.0.0.1`을 `10.0.0.1/32`로 쓴다. `FORMAT`은 화면처럼 쓰고 NULL은 빈 글자로 쓴다.
        (SqlDialect::Postgres, ColumnKind::Inet) => {
            format!("CASE WHEN {name} IS NOT NULL THEN FORMAT('%s', {name}) END")
        }
        // 서버는 `$1,234.50`으로 쓴다.
        (SqlDialect::Postgres, ColumnKind::Decimal) if &*column.db_type == "money" => {
            format!("CAST(CAST({name} AS numeric) AS text)")
        }
        (SqlDialect::Postgres, _) => format!("CAST({name} AS text)"),
        (SqlDialect::MySql, ColumnKind::Bytes) => {
            format!("CONCAT(_utf8mb4 X'5C78', LOWER(HEX({name})))")
        }
        (SqlDialect::MySql, _) => format!("CAST({name} AS CHAR)"),
        // SQLite의 `HEX(NULL)`은 빈 글자다.
        (SqlDialect::Sqlite, ColumnKind::Bytes) => {
            format!("CASE WHEN {name} IS NOT NULL THEN '\\x' || LOWER(HEX({name})) END")
        }
        (SqlDialect::Sqlite, _) => format!("CAST({name} AS TEXT)"),
        // 서버는 글자로 읽히는 바이트를 글자로 쓴다(`A\\xFF`).
        (SqlDialect::DuckDb, ColumnKind::Bytes) => format!("('\\x' || LOWER(HEX({name})))"),
        // 서버는 `1.0`으로, 화면은 `1`로 쓴다.
        (SqlDialect::DuckDb, ColumnKind::Float) => {
            format!("REGEXP_REPLACE(CAST({name} AS VARCHAR), '\\.0$', '')")
        }
        // 서버의 `2 months`를 화면은 `2 mons`로, `-1 day`는 `-1 days`로 쓴다.
        (SqlDialect::DuckDb, ColumnKind::Interval) => format!(
            "REPLACE(REGEXP_REPLACE(CAST({name} AS VARCHAR), '-1 (year|month|day)\\b', '-1 \\1s', 'g'), \
             'month', 'mon')"
        ),
        (SqlDialect::DuckDb, _) => format!("CAST({name} AS VARCHAR)"),
        (SqlDialect::SqlServer, ColumnKind::Bool) => {
            format!("CASE {name} WHEN 1 THEN 'true' WHEN 0 THEN 'false' END")
        }
        (SqlDialect::SqlServer, ColumnKind::Bytes) => {
            format!("('\\x' + LOWER(CONVERT(varchar(max), CAST({name} AS varbinary(max)), 2)))")
        }
        // 121은 `2026-12-26 10:00:00.000` 꼴이다. 기본 꼴은 `Dec 26 2026 10:00AM`이다.
        (
            SqlDialect::SqlServer,
            ColumnKind::Date | ColumnKind::Time | ColumnKind::Timestamp | ColumnKind::TimestampTz,
        ) => format!("CONVERT(nvarchar(50), {name}, 121)"),
        // 2는 소수 네 자리까지 쓴다. 기본 꼴은 두 자리다.
        (SqlDialect::SqlServer, ColumnKind::Decimal) if column.db_type.ends_with("money") => {
            format!("CONVERT(nvarchar(50), {name}, 2)")
        }
        (SqlDialect::SqlServer, _) => format!("CAST({name} AS nvarchar(4000))"),
    }
}

impl Statement<'_> {
    /// 감싸서 서버에서 정렬하고 필터할 수 있는 문장인지([`server_view_sql`]).
    fn wraps(&self) -> bool {
        if self.dialect == SqlDialect::SqlServer {
            return self.is(0, "SELECT") && self.is_read() && self.fits_tsql_subquery();
        }
        if self.dialect == SqlDialect::ClickHouse {
            return clickhouse::wraps(self);
        }
        let main = if self.is(0, "WITH") {
            match self.with_main(1, self.tokens.len()) {
                Some(main) => main,
                None => return false,
            }
        } else {
            0
        };
        let wrapped = self.is_any(main, &["SELECT", "VALUES", "TABLE"])
            || (self.dialect == SqlDialect::DuckDb
                && self.is_any(main, &duckdb::MAIN_STATEMENT_WORDS));
        wrapped && self.is_read() && !self.locks_rows()
    }

    /// T-SQL의 `SELECT`가 괄호 안에 들어갈 수 있는지. `ORDER BY`는 `TOP`이나 `OFFSET`과 함께만 쓸 수 있고, `FOR XML`·
    /// `FOR JSON`·`FOR BROWSE`와 `OPTION`은 쓸 수 없다. `FOR SYSTEM_TIME`은 테이블에 붙는 말이라 된다.
    fn fits_tsql_subquery(&self) -> bool {
        let outer = |word: &str| {
            self.same_depth(0, self.tokens.len())
                .any(|index| self.is(index, word))
        };
        let shapes_output = self
            .same_depth(0, self.tokens.len())
            .any(|index| self.is(index, "FOR") && !self.is(index + 1, "SYSTEM_TIME"));
        !shapes_output && !outer("OPTION") && (!outer("ORDER") || outer("TOP") || outer("OFFSET"))
    }

    /// 행을 잠그는 절(`FOR UPDATE`, `FOR NO KEY UPDATE`, `FOR SHARE`, `FOR KEY SHARE`, MySQL `LOCK IN SHARE MODE`)이
    /// 어디든 있는지.
    pub(super) fn locks_rows(&self) -> bool {
        (0..self.tokens.len()).any(|index| {
            (self.is(index, "FOR") && self.is_any(index + 1, &["UPDATE", "SHARE", "NO", "KEY"]))
                || (self.is(index, "LOCK")
                    && self.is(index + 1, "IN")
                    && self
                        .tokens
                        .get(index + 2)
                        .is_some_and(|token| token.kind == TokenKind::Word))
        })
    }
}
