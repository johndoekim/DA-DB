//! 서버에서 정렬(#82)과 필터(#159)할 글 테스트. 기대값은 모두 손으로 적은 값이다.

use super::ServerMatching::{self, DatabaseRules, Same};
use super::{
    CountScope, ServerView, ServerViewGap, SqlDialect, can_query_on_server, server_count_sql,
    server_view_sql,
};
use crate::filter::{FilterOp, FilterOp as Op, RowFilter};
use crate::result::{ColumnInfo, ColumnKind, ColumnKind as K, SortDirection};
use crate::transaction::TransactionStatus;
use crate::value::FixedOffset;

const PG: SqlDialect = SqlDialect::Postgres;
const MY: SqlDialect = SqlDialect::MySql;
const LITE: SqlDialect = SqlDialect::Sqlite;
const MS: SqlDialect = SqlDialect::SqlServer;
const CH: SqlDialect = SqlDialect::ClickHouse;
const DUCK: SqlDialect = SqlDialect::DuckDb;

const SEOUL: FixedOffset = FixedOffset::from_seconds(9 * 3600);

fn columns(names: &[&str]) -> Vec<ColumnInfo> {
    names
        .iter()
        .map(|name| ColumnInfo::new(*name, "text", ColumnKind::Text))
        .collect()
}

/// `col`번째 열로 정렬하는 글.
fn sorted(
    sql: &str,
    dialect: SqlDialect,
    columns: &[ColumnInfo],
    col: usize,
    direction: SortDirection,
) -> Option<String> {
    let view = ServerView {
        sort: Some((col, direction)),
        ..ServerView::default()
    };
    server_view_sql(sql, dialect, columns, &view, &SEOUL)
        .ok()
        .map(|server| server.sql)
}

#[test]
fn reads_are_wrapped_and_sorted_by_column_number() {
    let two = columns(&["id", "name"]);
    let ascending = |sql| sorted(sql, PG, &two, 0, SortDirection::Ascending);
    assert_eq!(
        sorted(
            "SELECT id, name FROM t",
            PG,
            &two,
            1,
            SortDirection::Descending
        )
        .as_deref(),
        Some("SELECT * FROM (\nSELECT id, name FROM t\n) AS dadb_result ORDER BY 2 DESC")
    );
    assert_eq!(
        ascending("  select 1, 2 ;  ").as_deref(),
        Some("SELECT * FROM (\nselect 1, 2\n) AS dadb_result ORDER BY 1 ASC"),
        "앞뒤 공백과 끝 `;`는 뺀다"
    );
    assert_eq!(
        ascending("SELECT 1, 2 -- 끝").as_deref(),
        Some("SELECT * FROM (\nSELECT 1, 2\n) AS dadb_result ORDER BY 1 ASC"),
        "끝 줄 주석은 문장 밖이다"
    );
    assert_eq!(
        ascending("SELECT 1, -- 가운데\n2").as_deref(),
        Some("SELECT * FROM (\nSELECT 1, -- 가운데\n2\n) AS dadb_result ORDER BY 1 ASC")
    );
    for sql in [
        "WITH x AS (SELECT 1 a, 2 b) SELECT * FROM x",
        "VALUES (1, 2), (3, 4)",
        "TABLE t",
        "SELECT a, b FROM t ORDER BY a LIMIT 10",
        "SELECT a, b FROM t UNION SELECT c, d FROM u",
    ] {
        assert!(can_query_on_server(sql, PG, &two), "{sql}");
    }
    for dialect in [MY, LITE, MS] {
        assert!(can_query_on_server("SELECT 1, 2", dialect, &two));
    }
}

#[test]
fn other_statements_are_not_wrapped() {
    let two = columns(&["a", "b"]);
    for sql in [
        "SELECT a, b INTO x FROM t",
        "SELECT a, b FROM t FOR UPDATE",
        "SELECT a, b FROM t FOR NO KEY UPDATE",
        "SELECT a, b FROM t FOR SHARE",
        "SELECT a, b FROM t FOR KEY SHARE",
        "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
        "WITH x AS (SELECT 1) INSERT INTO t SELECT * FROM x",
        "INSERT INTO t VALUES (1, 2) RETURNING *",
        "EXPLAIN SELECT 1",
        "SHOW search_path",
        "COPY t TO STDOUT",
        "SELECT 1; SELECT 2",
        "(SELECT 1, 2)",
        "",
    ] {
        assert!(!can_query_on_server(sql, PG, &two), "{sql}");
    }
    assert!(!can_query_on_server(
        "SELECT a, b FROM t LOCK IN SHARE MODE",
        MY,
        &two
    ));
    assert!(!can_query_on_server("PRAGMA table_info(t)", LITE, &two));
    assert_eq!(
        sorted("SELECT 1, 2", PG, &two, 2, SortDirection::Ascending),
        None,
        "결과 밖의 열"
    );
}

/// `col`번 열이 NULL인 행만.
fn null_only(col: usize) -> ServerView {
    ServerView {
        filters: vec![RowFilter::new(col, FilterOp::IsNull, "", ColumnKind::Text).unwrap()],
        sort: None,
    }
}

#[test]
fn repeated_names_are_refused_where_the_server_refuses_them() {
    let duplicated = columns(&["id", "ID"]);
    let sql = "SELECT a.id, b.id FROM a JOIN b";
    for dialect in [MY, MS] {
        assert!(!can_query_on_server(sql, dialect, &duplicated));
    }
    // PostgreSQL·SQLite는 감싼 조회의 이름이 겹쳐도 번호로 정렬할 수 있다. 필터는 어느 열인지 정할 수 없다.
    for dialect in [PG, LITE] {
        assert!(can_query_on_server(sql, dialect, &duplicated));
        assert_eq!(
            server_view_sql(sql, dialect, &duplicated, &null_only(0), &SEOUL),
            Err(ServerViewGap::SameName {
                column: "id".into()
            })
        );
    }
}

#[test]
fn mysql_executable_comment_stays_whole() {
    let one = columns(&["a"]);
    let ascending = |sql| sorted(sql, MY, &one, 0, SortDirection::Ascending);
    assert_eq!(
        ascending("SELECT /*!40001 SQL_NO_CACHE */ 1").as_deref(),
        Some("SELECT * FROM (\nSELECT /*!40001 SQL_NO_CACHE */ 1\n) AS dadb_result ORDER BY 1 ASC")
    );
    assert_eq!(
        ascending("/*!50001 SELECT 1 */").as_deref(),
        Some("SELECT * FROM (\n/*!50001 SELECT 1 */\n) AS dadb_result ORDER BY 1 ASC")
    );
}

/// T-SQL의 감싼 조회 안에 쓸 수 없는 절과 열이 있으면 감싸지 않는다.
#[test]
fn tsql_wraps_only_what_fits_in_a_subquery() {
    let two = columns(&["a", "b"]);
    for sql in [
        "SELECT * FROM dbo.t;",
        "SELECT TOP (10) a, b FROM t ORDER BY a",
        "SELECT a, b FROM t ORDER BY a OFFSET 5 ROWS FETCH NEXT 5 ROWS ONLY",
        "SELECT a, ROW_NUMBER() OVER (ORDER BY a) AS b FROM t",
        "SELECT a, b FROM t FOR SYSTEM_TIME AS OF '2026-01-01'",
        "SELECT a, b FROM t UNION ALL SELECT a, b FROM u",
    ] {
        assert!(can_query_on_server(sql, MS, &two), "{sql}");
    }
    for sql in [
        "SELECT a, b FROM t ORDER BY a",
        "WITH x AS (SELECT 1 AS a, 2 AS b) SELECT a, b FROM x",
        "SELECT a, b FROM t FOR JSON PATH",
        "SELECT a, b FROM t OPTION (RECOMPILE)",
        "SELECT a, b INTO #x FROM t",
        "EXEC sp_who",
        "DECLARE @n int = 1 SELECT @n AS a, 2 AS b",
    ] {
        assert!(!can_query_on_server(sql, MS, &two), "{sql}");
    }
    assert!(
        !can_query_on_server("SELECT a, 1 FROM t", MS, &columns(&["a", ""])),
        "이름 없는 열"
    );
}

fn filter(col: usize, op: FilterOp, operand: &str, column: &ColumnInfo) -> RowFilter {
    RowFilter::new(col, op, operand, column.kind).expect("만들 수 있는 조건")
}

/// 열 하나짜리 결과 `c`에 조건 하나를 건 `WHERE` 뒤의 글과, 앱 안의 필터와 같게 걸리는지.
fn condition(
    dialect: SqlDialect,
    db_type: &str,
    kind: ColumnKind,
    op: FilterOp,
    operand: &str,
) -> Result<(String, ServerMatching), ServerViewGap> {
    let columns = [ColumnInfo::new("c", db_type, kind)];
    let view = ServerView {
        filters: vec![filter(0, op, operand, &columns[0])],
        sort: None,
    };
    let server = server_view_sql("SELECT c FROM t", dialect, &columns, &view, &SEOUL)?;
    let condition = server
        .sql
        .strip_prefix("SELECT * FROM (\nSELECT c FROM t\n) AS dadb_result WHERE ")
        .expect("감싼 글")
        .to_owned();
    Ok((condition, server.matching))
}

#[test]
fn filters_and_sort_go_together() {
    let columns = [
        ColumnInfo::new("id", "int4", ColumnKind::Int),
        ColumnInfo::new("이름", "text", ColumnKind::Text),
        ColumnInfo::new("Order", "text", ColumnKind::Text),
    ];
    let view = ServerView {
        filters: vec![
            filter(0, FilterOp::GreaterOrEqual, " 10 ", &columns[0]),
            filter(1, FilterOp::Contains, "김", &columns[1]),
            filter(2, FilterOp::IsNotNull, "", &columns[2]),
        ],
        sort: Some((1, SortDirection::Ascending)),
    };
    assert_eq!(
        server_view_sql("SELECT * FROM t", PG, &columns, &view, &SEOUL)
            .expect("옮길 수 있다")
            .sql,
        "SELECT * FROM (\nSELECT * FROM t\n) AS dadb_result \
         WHERE dadb_result.id >= 10 \
         AND STRPOS(LOWER(dadb_result.\"이름\"), LOWER('김')) > 0 \
         AND dadb_result.\"Order\" IS NOT NULL ORDER BY 2 ASC"
    );
}

/// 아무것도 걸지 않으면 원래 문장이다(마지막 조건을 뺐을 때).
#[test]
fn empty_view_is_the_statement_itself() {
    let one = columns(&["a"]);
    let server = server_view_sql("SELECT a FROM t;", PG, &one, &ServerView::default(), &SEOUL)
        .expect("감쌀 수 있는 문장");
    assert_eq!(server.sql, "SELECT a FROM t");
    assert_eq!(
        server_view_sql("SHOW x", PG, &one, &ServerView::default(), &SEOUL),
        Err(ServerViewGap::Statement)
    );
}

/// 견주는 조건 하나와 기대하는 글: 방언, DB 타입, 열 종류, 조건, 값, 옮긴 글, 앱 안의 필터와 같은지.
type Case = (
    SqlDialect,
    &'static str,
    K,
    Op,
    &'static str,
    &'static str,
    ServerMatching,
);

const COMPARED: &[Case] = &[
    (
        PG,
        "int4",
        K::Int,
        Op::Less,
        "+3",
        "dadb_result.c < +3",
        Same,
    ),
    (
        PG,
        "numeric",
        K::Decimal,
        Op::Equal,
        "1.50",
        "dadb_result.c = 1.50",
        Same,
    ),
    // 단정밀도 `0.1`은 배정밀도 `0.1`과 다르다. 열의 타입으로 읽게 쓴다.
    (
        PG,
        "float4",
        K::Float,
        Op::Equal,
        "0.1",
        "dadb_result.c = '0.1'",
        Same,
    ),
    (
        MS,
        "real",
        K::Float,
        Op::Equal,
        "0.1",
        "dadb_result.c = '0.1'",
        Same,
    ),
    (
        MY,
        "float",
        K::Float,
        Op::Equal,
        "0.1",
        "(CAST(dadb_result.c AS CHAR) + 0) = 0.1",
        Same,
    ),
    (
        MY,
        "double",
        K::Float,
        Op::Equal,
        "0.1",
        "dadb_result.c = 0.1",
        Same,
    ),
    // 수가 아닌 값은 글자로 견준다.
    (
        PG,
        "float8",
        K::Float,
        Op::Equal,
        "abc",
        "CAST(dadb_result.c AS text) = 'abc'",
        DatabaseRules,
    ),
    // 화면이 십진수가 아닌 꼴로 보이는 실수는 수다.
    (
        PG,
        "float8",
        K::Float,
        Op::Equal,
        "NaN",
        "dadb_result.c = 'NaN'",
        Same,
    ),
    (
        LITE,
        "REAL",
        K::Float,
        Op::NotEqual,
        "1e+20",
        "dadb_result.c <> 1e+20",
        Same,
    ),
    (
        LITE,
        "REAL",
        K::Float,
        Op::Equal,
        "-Infinity",
        "dadb_result.c = -9e999",
        Same,
    ),
    (
        PG,
        "text",
        K::Text,
        Op::NotEqual,
        "it's",
        "dadb_result.c <> 'it''s'",
        Same,
    ),
    (
        PG,
        "text",
        K::Text,
        Op::Less,
        "b",
        "dadb_result.c < 'b'",
        DatabaseRules,
    ),
    (
        MY,
        "varchar",
        K::Text,
        Op::Equal,
        "Kim",
        "dadb_result.c = 'Kim'",
        DatabaseRules,
    ),
    // `varchar` 열의 인덱스를 쓰도록 ASCII에는 `N`을 붙이지 않는다.
    (
        MS,
        "varchar",
        K::Text,
        Op::Equal,
        "Kim",
        "dadb_result.c = 'Kim'",
        DatabaseRules,
    ),
    (
        MS,
        "nvarchar",
        K::Text,
        Op::Equal,
        "김",
        "dadb_result.c = N'김'",
        DatabaseRules,
    ),
    (
        MS,
        "ntext",
        K::Text,
        Op::Equal,
        "a",
        "CAST(dadb_result.c AS nvarchar(max)) = 'a'",
        DatabaseRules,
    ),
    (
        PG,
        "bool",
        K::Bool,
        Op::Equal,
        "true",
        "dadb_result.c = TRUE",
        Same,
    ),
    (
        MS,
        "bit",
        K::Bool,
        Op::Equal,
        "true",
        "dadb_result.c = 1",
        Same,
    ),
    (
        PG,
        "date",
        K::Date,
        Op::Greater,
        "2026-12-26",
        "dadb_result.c > '2026-12-26'",
        Same,
    ),
    // 다 쓰지 못한 날짜는 글자로 견준다.
    (
        PG,
        "date",
        K::Date,
        Op::Greater,
        "2026-12",
        "CAST(dadb_result.c AS text) > '2026-12'",
        DatabaseRules,
    ),
    (
        MY,
        "datetime",
        K::Timestamp,
        Op::LessOrEqual,
        "2026-12-26",
        "dadb_result.c <= '2026-12-26 00:00:00'",
        DatabaseRules,
    ),
    (
        MY,
        "datetime",
        K::Timestamp,
        Op::Less,
        "2026-12-26 10:30",
        "dadb_result.c < '2026-12-26 10:30:00'",
        DatabaseRules,
    ),
    (
        MS,
        "datetime2",
        K::Timestamp,
        Op::Equal,
        "2026-12-26 10:30:00",
        "dadb_result.c = N'2026-12-26T10:30:00'",
        Same,
    ),
    // 시간대가 있는 열의 날짜는 PC의 시간대로 읽는다.
    (
        PG,
        "timestamptz",
        K::TimestampTz,
        Op::GreaterOrEqual,
        "2026-12-26",
        "dadb_result.c >= '2026-12-26 00:00:00+09'",
        DatabaseRules,
    ),
    (
        PG,
        "timestamptz",
        K::TimestampTz,
        Op::Equal,
        "2026-12-26 10:00:00+09",
        "dadb_result.c = '2026-12-26 10:00:00+09'",
        Same,
    ),
    (
        PG,
        "jsonb",
        K::Json,
        Op::Equal,
        "{}",
        "CAST(dadb_result.c AS text) = '{}'",
        DatabaseRules,
    ),
    (
        MY,
        "blob",
        K::Bytes,
        Op::Equal,
        "\\x0aff",
        "dadb_result.c = X'0aff'",
        Same,
    ),
    (
        LITE,
        "INTEGER",
        K::Int,
        Op::Equal,
        "",
        "CAST(dadb_result.c AS TEXT) = ''",
        DatabaseRules,
    ),
];

#[test]
fn values_are_compared_as_the_column_type() {
    for &(dialect, db_type, kind, op, operand, sql, matching) in COMPARED {
        assert_eq!(
            condition(dialect, db_type, kind, op, operand),
            Ok((sql.to_owned(), matching)),
            "{dialect:?} {db_type} {op:?} {operand}"
        );
    }
}

#[test]
fn contains_searches_text_without_wildcards() {
    use FilterOp::{Contains, NotContains};
    for (dialect, db_type, kind, op, operand, sql) in [
        (
            PG,
            "text",
            K::Text,
            Contains,
            "50%_",
            "STRPOS(LOWER(dadb_result.c), LOWER('50%_')) > 0",
        ),
        (
            PG,
            "int4",
            K::Int,
            Contains,
            "12",
            "STRPOS(LOWER(CAST(dadb_result.c AS text)), LOWER('12')) > 0",
        ),
        // enum에는 `LOWER`가 없다.
        (
            PG,
            "mood",
            K::Text,
            Contains,
            "a",
            "STRPOS(LOWER(CAST(dadb_result.c AS text)), LOWER('a')) > 0",
        ),
        // 문자 집합이 다른 열이면 서버가 한글을 거절한다.
        (
            MY,
            "varchar",
            K::Text,
            Contains,
            "김",
            "INSTR(LOWER(CONVERT(dadb_result.c USING utf8mb4)), LOWER('김')) > 0",
        ),
        (
            MY,
            "varchar",
            K::Text,
            NotContains,
            "A",
            "INSTR(LOWER(dadb_result.c), LOWER('A')) = 0",
        ),
        (
            MY,
            "varchar",
            K::Text,
            Contains,
            "a\\b",
            "INSTR(LOWER(dadb_result.c), LOWER(_utf8mb4 X'615c62')) > 0",
        ),
        (
            MY,
            "blob",
            K::Bytes,
            Contains,
            "ff",
            "INSTR(LOWER(CONCAT(_utf8mb4 X'5C78', LOWER(HEX(dadb_result.c)))), LOWER('ff')) > 0",
        ),
        (
            LITE,
            "TEXT",
            K::Text,
            Contains,
            "a",
            "INSTR(LOWER(dadb_result.c), LOWER('a')) > 0",
        ),
        (
            MS,
            "nvarchar",
            K::Text,
            Contains,
            "김",
            "CHARINDEX(LOWER(N'김'), LOWER(dadb_result.c)) > 0",
        ),
        (
            MS,
            "datetime",
            K::Timestamp,
            Contains,
            "2026-12",
            "CHARINDEX(LOWER('2026-12'), LOWER(CONVERT(nvarchar(50), dadb_result.c, 121))) > 0",
        ),
    ] {
        assert_eq!(
            condition(dialect, db_type, kind, op, operand),
            Ok((sql.to_owned(), ServerMatching::DatabaseRules)),
            "{dialect:?} {db_type} {operand}"
        );
    }
}

/// `PostgreSQL`이 시간대가 있는 값을 글자로 바꾸면 세션의 시간대다. 화면의 글자와 달라 옮기지 않는다.
#[test]
fn text_conditions_on_zoned_columns_are_refused() {
    let refused = Err(ServerViewGap::ZonedText { column: "c".into() });
    for (db_type, kind, op, operand) in [
        (
            "timestamptz",
            ColumnKind::TimestampTz,
            FilterOp::Contains,
            "2026-12",
        ),
        (
            "timestamptz",
            ColumnKind::TimestampTz,
            FilterOp::Less,
            "2026",
        ),
        (
            "_timestamptz",
            ColumnKind::Array,
            FilterOp::Contains,
            "2026",
        ),
        ("tstzrange", ColumnKind::Range, FilterOp::Equal, "empty"),
    ] {
        assert_eq!(
            condition(PG, db_type, kind, op, operand),
            refused,
            "{db_type} {op:?}"
        );
    }
    // SQL Server의 `datetimeoffset`은 값에 든 오프셋으로 보이고 서버도 그렇게 쓴다.
    assert!(
        condition(
            MS,
            "datetimeoffset",
            ColumnKind::TimestampTz,
            FilterOp::Contains,
            "2026-12"
        )
        .is_ok()
    );
}

/// 결과에 없는 열의 조건은 옮기지 않는다.
#[test]
fn filter_outside_the_result_is_refused() {
    let one = columns(&["a"]);
    assert_eq!(
        server_view_sql("SELECT a FROM t", PG, &one, &null_only(1), &SEOUL),
        Err(ServerViewGap::Statement)
    );
}

/// 전체 행 수(#160)도 같은 문장을 감싸고 서버에 건 필터를 함께 건다.
#[test]
fn count_wraps_the_same_statement() {
    let one = columns(&["a"]);
    let only_null = null_only(0).filters;
    assert_eq!(
        server_count_sql("SELECT a FROM t ORDER BY a; -- 끝", PG, &one, &[], &SEOUL).as_deref(),
        Ok("SELECT COUNT(*) FROM (\nSELECT a FROM t ORDER BY a\n) AS dadb_result")
    );
    assert_eq!(
        server_count_sql("SELECT a FROM t", MS, &one, &only_null, &SEOUL).as_deref(),
        Ok(
            "SELECT COUNT_BIG(*) FROM (\nSELECT a FROM t\n) AS dadb_result WHERE dadb_result.a IS NULL"
        )
    );
    for (sql, dialect) in [("SHOW x", PG), ("SELECT a FROM t ORDER BY a", MS)] {
        assert_eq!(
            server_count_sql(sql, dialect, &one, &[], &SEOUL),
            Err(ServerViewGap::Statement)
        );
    }
}

/// 트리 연결은 에디터 연결의 열린 트랜잭션을 보지 못한다. SQL Server의 트리 연결만 커밋하지 않은 행을 읽는다.
#[test]
fn count_scope_tells_what_the_other_connection_sees() {
    use TransactionStatus::{Failed, Idle, InTransaction};
    for dialect in [PG, MY, LITE] {
        assert_eq!(CountScope::of(dialect, Idle), CountScope::Committed);
        assert_eq!(
            CountScope::of(dialect, InTransaction),
            CountScope::WithoutOpenChanges
        );
        assert_eq!(
            CountScope::of(dialect, Failed),
            CountScope::WithoutOpenChanges
        );
    }
    assert_eq!(CountScope::of(MS, Idle), CountScope::WithUncommitted);
    assert_eq!(
        CountScope::of(MS, InTransaction),
        CountScope::WithUncommitted
    );
}

/// `ClickHouse`는 `FROM`으로 시작하는 문장과 설정이 붙은 문장도 감싼다. 맨 바깥에만 쓰는 `FORMAT`과 `INTO OUTFILE`은 감싸지
/// 않는다.
#[test]
fn clickhouse_reads_are_wrapped() {
    let two = columns(&["count()", "b"]);
    for sql in [
        "SELECT count(), b FROM t FINAL SETTINGS max_threads = 1",
        "FROM t SELECT a, b",
        "WITH 1 AS x SELECT x, 2",
        "SELECT 1, 2 UNION ALL SELECT 3, 4",
    ] {
        assert!(can_query_on_server(sql, CH, &two), "{sql}");
    }
    for sql in [
        "SELECT 1, 2 FORMAT CSV",
        "SHOW TABLES",
        "INSERT INTO t SELECT 1, 2",
    ] {
        assert!(!can_query_on_server(sql, CH, &two), "{sql}");
    }
    assert_eq!(
        sorted("SELECT 1, 2", CH, &two, 1, SortDirection::Descending).as_deref(),
        Some("SELECT * FROM (\nSELECT 1, 2\n) AS dadb_result ORDER BY 2 DESC")
    );
    assert_eq!(
        server_count_sql("SELECT 1, 2", CH, &two, &[], &SEOUL).as_deref(),
        Ok("SELECT COUNT(*) FROM (\nSELECT 1, 2\n) AS dadb_result")
    );
}

/// 값은 열의 타입으로 견준다. 글자가 되는 열은 `toString`으로 바꿔 찾는다.
#[test]
fn clickhouse_filters() {
    let columns = [
        ColumnInfo::new("count()", "UInt64", K::Int),
        ColumnInfo::new("f", "Float32", K::Float),
        ColumnInfo::new("e", "Enum8('a' = 1)", K::Text),
        ColumnInfo::new("u", "UUID", K::Uuid),
        ColumnInfo::new("s", "String", K::Text),
    ];
    let condition = |col, op, text: &str| {
        let view = ServerView {
            filters: vec![filter(col, op, text, &columns[col])],
            ..ServerView::default()
        };
        server_view_sql("SELECT * FROM t", CH, &columns, &view, &SEOUL).map(|server| {
            let (_, condition) = server.sql.split_once(" WHERE ").expect("조건이 있다");
            (condition.to_owned(), server.matching)
        })
    };
    let ok = |text: &str, matching| Ok((text.to_owned(), matching));
    assert_eq!(
        condition(0, Op::Equal, "3"),
        ok("dadb_result.`count()` = 3", Same)
    );
    assert_eq!(
        condition(1, Op::Greater, "0.1"),
        ok("dadb_result.f > '0.1'", Same)
    );
    assert_eq!(
        condition(4, Op::Contains, "a'b"),
        ok(
            "positionCaseInsensitiveUTF8(dadb_result.s, 'a''b') > 0",
            DatabaseRules
        )
    );
    assert_eq!(
        condition(2, Op::Equal, "b"),
        ok("toString(dadb_result.e) = 'b'", Same)
    );
}

/// `DuckDB`는 `FROM`과 `PIVOT`으로 시작하는 문장도 괄호 안에 들어가고, 겹친 이름에 번호를 붙여 준다.
#[test]
fn duckdb_reads_are_wrapped() {
    let two = columns(&["a", "a"]);
    for sql in [
        "SELECT 1 a, 2 a",
        "FROM t",
        "WITH x AS (SELECT 1) FROM x",
        "PIVOT t ON b USING sum(c)",
        "TABLE t",
        "VALUES (1, 2)",
    ] {
        assert!(can_query_on_server(sql, DUCK, &two), "{sql}");
    }
    for sql in [
        "INSERT INTO t VALUES (1, 2) RETURNING *",
        "PRAGMA table_info('t')",
        "EXPLAIN SELECT 1",
        "COPY t TO 'a.csv'",
    ] {
        assert!(!can_query_on_server(sql, DUCK, &two), "{sql}");
    }
    assert_eq!(
        sorted("FROM t", DUCK, &two, 1, SortDirection::Descending).as_deref(),
        Some("SELECT * FROM (\nFROM t\n) AS dadb_result ORDER BY 2 DESC")
    );
    assert_eq!(
        server_count_sql("FROM t", DUCK, &two, &[], &SEOUL).as_deref(),
        Ok("SELECT COUNT(*) FROM (\nFROM t\n) AS dadb_result")
    );
}

#[test]
fn duckdb_filters() {
    let columns = [
        ColumnInfo::new("n", "BIGINT", K::Int),
        ColumnInfo::new("s", "VARCHAR", K::Text),
        ColumnInfo::new("l", "INTEGER[]", K::Other),
        ColumnInfo::new("b", "BLOB", K::Bytes),
    ];
    let condition = |col: usize, op, text: &str| {
        let view = ServerView {
            filters: vec![filter(col, op, text, &columns[col])],
            ..ServerView::default()
        };
        server_view_sql("FROM t", DUCK, &columns, &view, &SEOUL).map(|server| {
            let (_, condition) = server.sql.split_once(" WHERE ").expect("조건이 있다");
            (condition.to_owned(), server.matching)
        })
    };
    let ok = |text: &str, matching| Ok((text.to_owned(), matching));
    assert_eq!(condition(0, Op::Equal, "3"), ok("dadb_result.n = 3", Same));
    assert_eq!(
        condition(1, Op::Contains, "a'b"),
        ok(
            "STRPOS(LOWER(dadb_result.s), LOWER('a''b')) > 0",
            DatabaseRules
        )
    );
    assert_eq!(
        condition(2, Op::Equal, "[1, 2]"),
        ok("CAST(dadb_result.l AS VARCHAR) = '[1, 2]'", DatabaseRules)
    );
    assert_eq!(
        condition(3, Op::Equal, "\\x41"),
        ok("dadb_result.b = X'41'", Same)
    );
}
