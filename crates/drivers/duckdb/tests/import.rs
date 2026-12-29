//! CSV 가져오기(#169)와 SQL INSERT로 내보낸 글(#83).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(
    dead_code,
    reason = "트랜잭션 안의 오류를 되돌리는 저장점과 자동 번호가 없는 DB다"
)]
#[path = "../../../core/tests/common/import.rs"]
mod shared;

use dadb_core::{FixedOffset, SqlDialect, Value, insert_prefix, write_sql_literal};

use common::{Db, all_rows, command, connect, run, single};

const DIALECT: SqlDialect = SqlDialect::DuckDb;

const BRING: &str =
    "CREATE TABLE bring(id INTEGER PRIMARY KEY, name VARCHAR, price DECIMAL(10,2), made DATE,
    \"at\" TIMESTAMP, seen TIME, ok BOOLEAN, bin BLOB, moment TIMESTAMPTZ)";

#[tokio::test]
async fn file_is_brought_in() {
    let db = Db::new(BRING).await;
    let mut conn = connect(&db.config()).await;
    let (plan, rows) = shared::values_go_in(conn.as_mut(), DIALECT, "main").await;
    assert_eq!(
        rows,
        [
            "1|가나 🙂|1.50|2026-01-05|2026-01-05 09:30:00|09:30:00|true|\\x00ff|2026-01-05 09:30:00+09",
            "2|it's \\ \"q\"\n2|-3.00|2026-02-03|2026-02-03 23:59:59.123456|23:59:59.5|false|\\xab|2026-01-05 09:30:00+09",
            "3|-|-|-|-|-|-|-|-",
            "4||0.10|2026-04-01|2026-04-01 00:00:00|00:00:00|true|-|2026-04-01 00:00:00+09",
        ]
    );
    // 틀린 묶음은 한 행도 남기지 않고, 까닭을 알린다.
    let file = "id,name\n1,a\n1,b\n";
    let plan = shared::plan(conn.as_mut(), DIALECT, (&plan.schema, &plan.relation), file).await;
    let batches = shared::batches(&plan, file);
    command(conn.as_mut(), "BEGIN").await;
    let refused = shared::insert(conn.as_mut(), batches[0].sql())
        .await
        .unwrap_err();
    assert!(refused.contains("duplicate key"), "{refused}");
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM bring").await,
        Value::Int(0)
    );
}

/// SQL INSERT로 내보낸 글(#83)을 다시 실행하면 같은 값이 들어간다.
#[tokio::test]
async fn insert_export_round_trips() {
    const TABLE: &str = "(id INTEGER, t VARCHAR, b BLOB, f DOUBLE, fl FLOAT, n DECIMAL(38, 10), h HUGEINT, uh UHUGEINT,
        flag BOOLEAN, d DATE, \"at\" TIMESTAMP, ns TIMESTAMP_NS, tz TIMESTAMPTZ, tm TIME, iv INTERVAL, u UUID,
        e ENUM('it''s', 'b'), tags VARCHAR[], nested INTEGER[][], arr INTEGER[2], m MAP(VARCHAR, DOUBLE[]),
        pair STRUCT(a INTEGER, \"b c\" VARCHAR), j JSON, bits BIT)";
    let db = Db::new(&format!(
        "CREATE TABLE src{TABLE}; CREATE TABLE dst{TABLE};
         INSERT INTO src VALUES (1, 'it''s \\ back' || chr(10) || '한글 😀', '\\x00\\xff\\x27\\x5c'::BLOB, 1.5, 0.1,
             1234567890123456789012345678.0123456789, -170141183460469231731687303715884105727,
             340282366920938463463374607431768211455, true, '2026-12-03', '2026-12-03 10:20:30.123456',
             '2026-12-03 10:20:30.123456789', '2026-12-03 10:20:30.5+09', '10:20:30.000001',
             INTERVAL '14 months 3 days 04:05:06.7', '61f0c404-5cb3-11e7-907b-a6006ad3dba0', 'it''s',
             ['a''b', NULL, 'x, y', 'NULL', ''], [[1, 2], []], [1, 2], MAP {{'k''': [1.5, 'nan'::DOUBLE]}},
             {{'a': 1, 'b c': 'x''y'}}, '{{\"a\": \"it''s\"}}', '0101'),
           (2, '', ''::BLOB, 'inf'::DOUBLE, '-inf'::FLOAT, -0.5, 0, 0, false, '0044-03-15 (BC)', 'infinity', NULL, '-infinity',
             '00:00:00', INTERVAL '-1 days', '00000000-0000-0000-0000-000000000000', 'b', [], [], [NULL, 0], MAP {{}},
             {{'a': NULL, 'b c': NULL}}, 'null', '1'),
           (3, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
             NULL, NULL, NULL, NULL, NULL)"
    ))
    .await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let names = all_rows(
        conn,
        "SELECT column_name FROM duckdb_columns() WHERE table_name = 'src' ORDER BY column_index",
    )
    .await;
    let names: Vec<String> = names
        .into_iter()
        .map(|row| match row.into_iter().next() {
            Some(Value::Text(name)) => name.into(),
            other => panic!("{other:?}"),
        })
        .collect();
    let prefix = insert_prefix("dst", names.iter().map(String::as_str), DIALECT);
    let zone = FixedOffset::from_seconds(9 * 3600);
    for row in all_rows(conn, "SELECT * FROM src").await {
        let mut sql = prefix.clone();
        for (ix, value) in row.iter().enumerate() {
            if ix > 0 {
                sql.push_str(", ");
            }
            write_sql_literal(&mut sql, value, DIALECT, &zone);
        }
        sql.push(')');
        run(conn, &sql)
            .await
            .unwrap_or_else(|err| panic!("{err}: {sql}"));
    }
    // NaN은 엔진에서 NaN과 같다.
    assert_eq!(
        single(conn, "SELECT count(*) FROM (FROM src EXCEPT ALL FROM dst)").await,
        Value::Int(0)
    );
    assert_eq!(
        single(conn, "SELECT count(*) FROM dst").await,
        Value::Int(3)
    );
}

#[tokio::test]
#[ignore = "시간을 잰다. --release로 돌린다"]
async fn import_time() {
    let db = Db::new(BRING).await;
    let mut conn = connect(&db.config()).await;
    println!(
        "{}",
        shared::import_time(conn.as_mut(), DIALECT, "main", 1_000_000).await
    );
}
