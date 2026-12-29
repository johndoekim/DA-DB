//! 만든 SQL(#164)을 실제 DB에서 실행해 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

pub mod read;

use dadb_core::{
    Connection, EditTarget, Execution, FixedOffset, ObjectGroup, ObjectScope, ResultRows,
    SqlDialect, StatementKind, Value, edit_relation, edit_target, in_list, row_keys,
    statement_template,
};
use read::read;

const ZONE: FixedOffset = FixedOffset::UTC;

/// 틀과 키로 찾는 문장이 맞는 행에만 듣는지 본다. `schema`에 테이블 셋이 비어 있어야 한다.
///
/// - `made`: 자동 번호인 기본 키 `id`, 글자 열 `이름`, 소수 열 `unit price`, 계산하는 열 `twice`
/// - `made_line`: 정수 열 `order_id`, `line`(둘이 기본 키), 글자 열 `note`
/// - `made_code`: 글자 기본 키 `code`
pub async fn made_sql_hits_its_rows(conn: &mut dyn Connection, dialect: SqlDialect, schema: &str) {
    templates(conn, dialect, schema).await;
    selects(conn, dialect, schema).await;
}

/// `INSERT` 틀로 두 행을 넣고, 한 행만 바꾸고, 한 행만 지운다.
pub async fn templates(conn: &mut dyn Connection, dialect: SqlDialect, schema: &str) {
    let columns = conn.columns(schema, "made").await.expect("열을 읽는다");
    let sql = |kind, values: &[(&str, &str)]| {
        fill(
            statement_template(kind, (schema, "made"), &columns, dialect),
            values,
        )
    };
    for (id, name, price) in [("1", "'a'", "1.5"), ("2", "'b'", "2.5")] {
        let mut values = vec![(":이름", name), (":unit_price", price)];
        // SQLite의 자동 번호는 값을 줄 수도 있는 열이라 틀에 있다. ClickHouse와 DuckDB에는 자동 번호가 없다.
        if matches!(
            dialect,
            SqlDialect::Sqlite | SqlDialect::ClickHouse | SqlDialect::DuckDb
        ) {
            values.push((":id", id));
        }
        command(conn, &sql(StatementKind::Insert, &values)).await;
    }
    command(
        conn,
        &sql(
            StatementKind::Update,
            &[(":이름", "'z'"), (":unit_price", "9.5"), (":id", "1")],
        ),
    )
    .await;
    let all = format!("SELECT * FROM {schema}.made ORDER BY id");
    assert_eq!(
        firsts(&read(conn, &all).await, 3),
        ["1 z 9.5", "2 b 2.5"],
        "키로 가리킨 행만 바뀐다"
    );

    command(conn, &sql(StatementKind::Delete, &[(":id", "2")])).await;
    assert_eq!(firsts(&read(conn, &all).await, 3), ["1 z 9.5"]);
}

/// 여러 열 키와 글자 키로 고른 행들만 읽는다.
async fn selects(conn: &mut dyn Connection, dialect: SqlDialect, schema: &str) {
    // SQL Server는 `N`이 없으면 한글을 DB의 코드 페이지로 바꾼다.
    let korean = if dialect == SqlDialect::SqlServer {
        "N'가'"
    } else {
        "'가'"
    };
    for (table, row) in [
        ("made_line", "1, 1, 'a'"),
        ("made_line", "1, 2, 'b'"),
        ("made_line", "2, 1, 'c'"),
        ("made_code", korean),
        ("made_code", "'it''s'"),
        ("made_code", "'z'"),
    ] {
        command(
            conn,
            &format!("INSERT INTO {schema}.{table} VALUES ({row})"),
        )
        .await;
    }

    let all = format!("SELECT * FROM {schema}.made_line ORDER BY order_id, line");
    let (target, rows) = editable(conn, dialect, &all).await;
    let chosen = [0, 2].map(|row| rows.row(row).expect("행"));
    let select = target
        .select_rows_sql(chosen, dialect, &ZONE)
        .expect("키가 있다");
    assert_eq!(
        firsts(
            &read(conn, &format!("{select}\nORDER BY order_id, line")).await,
            3
        ),
        ["1 1 a", "2 1 c"],
        "{select}"
    );

    let all = format!("SELECT code FROM {schema}.made_code ORDER BY code");
    let (target, rows) = editable(conn, dialect, &all).await;
    let is_z = |row: &&[Value]| matches!(&row[0], Value::Text(text) if &**text == "z");
    let chosen: Vec<&[Value]> = (0..rows.row_count())
        .filter_map(|row| rows.row(row))
        .filter(|row| !is_z(row))
        .collect();
    let select = target
        .select_rows_sql(chosen.iter().copied(), dialect, &ZONE)
        .expect("키가 있다");
    let list = in_list(chosen.iter().map(|row| &row[0]), dialect, &ZONE);
    let listed = format!(
        "SELECT code FROM {schema}.made_code WHERE code IN {}",
        list.text
    );
    for sql in [select, listed] {
        let mut found = firsts(&read(conn, &sql).await, 1);
        found.sort();
        assert_eq!(found, ["it's", "가"], "{sql}");
    }
}

/// 문장의 결과와 고칠 대상.
async fn editable(
    conn: &mut dyn Connection,
    dialect: SqlDialect,
    sql: &str,
) -> (EditTarget, ResultRows) {
    let rows = read(conn, sql).await;
    let origins = conn
        .column_origins(rows.columns())
        .await
        .expect("출처를 읽는다");
    let table = edit_relation(sql, dialect, &origins).expect("테이블 하나만 읽는다");
    let (schema, relation) = (&*table.schema.clone(), &*table.relation.clone());
    let columns = conn.columns(schema, relation).await.expect("열을 읽는다");
    let constraints = conn
        .objects(
            ObjectScope::Relation { schema, relation },
            ObjectGroup::Constraints,
        )
        .await
        .expect("제약을 읽는다");
    let keys = row_keys(&columns, &constraints);
    let target = edit_target(table, &origins, &keys, dialect).expect("기본 키가 있다");
    (target, rows)
}

/// 틀의 값 자리를 채운다.
fn fill(template: String, values: &[(&str, &str)]) -> String {
    let sql = values.iter().fold(template, |sql, (slot, value)| {
        assert!(sql.contains(slot), "{slot} 자리가 있어야 한다:\n{sql}");
        sql.replace(slot, value)
    });
    assert!(!sql.contains(':'), "남은 자리가 없어야 한다:\n{sql}");
    sql
}

/// 결과를 내지 않는 문장을 실행한다.
async fn command(conn: &mut dyn Connection, sql: &str) {
    let done = conn
        .execute(sql)
        .await
        .unwrap_or_else(|err| panic!("실행되어야 한다: {err:?}\n{sql}"));
    assert!(matches!(done, Execution::Command { .. }), "{sql}");
}

/// 행마다 앞의 `count`열을 한 칸 띄워 이은 글.
fn firsts(rows: &ResultRows, count: usize) -> Vec<String> {
    (0..rows.row_count())
        .filter_map(|row| rows.row(row))
        .map(|row| {
            let mut out = String::new();
            for (ix, value) in row.iter().take(count).enumerate() {
                if ix > 0 {
                    out.push(' ');
                }
                value.write_plain(&mut out, &ZONE);
            }
            out
        })
        .collect()
}
