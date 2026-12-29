//! 값: 타입마다 화면에 보이는 글이 엔진이 글로 바꾼 값과 같은지 견준다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{ColumnKind, Execution, FixedOffset, Value};

use common::{Db, all_rows, connect, run_all, single};

/// 화면에 보이는 글. NULL은 앱이 따로 그리므로 여기서 적는다.
fn plain(value: &Value) -> String {
    if *value == Value::Null {
        return "NULL".into();
    }
    let mut out = String::new();
    value.write_plain(&mut out, &FixedOffset::UTC);
    out
}

/// 엔진의 글과 같게 보이는 값.
const SAME: &[&str] = &[
    "true",
    "false",
    "(-128)::TINYINT",
    "32767::SMALLINT",
    "(-2147483648)::INTEGER",
    "9223372036854775807::BIGINT",
    "(-9223372036854775808)::BIGINT",
    "255::UTINYINT",
    "65535::USMALLINT",
    "4294967295::UINTEGER",
    "18446744073709551615::UBIGINT",
    "0::UBIGINT",
    "170141183460469231731687303715884105727::HUGEINT",
    "(-170141183460469231731687303715884105728)::HUGEINT",
    "340282366920938463463374607431768211455::UHUGEINT",
    "0::BIGNUM",
    "(-1)::BIGNUM",
    "1000000000::BIGNUM",
    "('9' || repeat('0', 60) || '7')::BIGNUM",
    "('-12' || repeat('3', 50))::BIGNUM",
    "1.5::DECIMAL(4,1)",
    "(-0.05)::DECIMAL(4,2)",
    "12345.678::DECIMAL(18,3)",
    "(-99999999999999999999.999999)::DECIMAL(38,6)",
    "7::DECIMAL(9,0)",
    "'한글 😀'::VARCHAR",
    "''::VARCHAR",
    "'0101100111'::BIT",
    "'1'::BIT",
    "'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::UUID",
    "'00000000-0000-0000-0000-000000000000'::UUID",
    "'ffffffff-ffff-ffff-ffff-ffffffffffff'::UUID",
    "DATE '2026-12-29'",
    "DATE '0001-01-01'",
    "DATE '1969-12-31'",
    "'infinity'::DATE",
    "'-infinity'::DATE",
    "TIME '23:59:59.123456'",
    "TIME '00:00:00'",
    "TIMESTAMP '2026-12-29 21:00:00'",
    "TIMESTAMP '1969-12-31 23:59:59.999999'",
    "TIMESTAMP_S '2026-12-29 21:00:01'",
    "TIMESTAMP_NS '2026-12-29 21:00:01.123456789'",
    "'infinity'::TIMESTAMP",
    "'-infinity'::TIMESTAMP",
    "'ok'::ENUM('bad', 'ok')",
    "[1, 2, NULL]",
    "[]::INTEGER[]",
    "[[1], [], NULL]",
    "[1, 2]::INTEGER[2]",
    "union_value(num := 7)",
    r"['a b', 'a,b', 'it''s', '\', '', ' a', 'a ', 'Null', 'true', NULL, '1', '한글', '=', '(', '}']",
    "['a' || chr(10), chr(9) || 'a', 'a' || chr(10) || 'b']",
    r"{'a': 1, 'b c': 'x', 'it''s': NULL, 'x\y': 'z:'}",
    "row(1, 'x', NULL)",
    "[row(1, 'a,b')]",
    "MAP {'k': 1, 'q=': 2}",
    "MAP {}::MAP(VARCHAR, INTEGER)",
    "MAP {[1]: {'a': MAP {1: 'x'}}}",
    "[{'a': ['x', 'y]']}]",
    "[union_value(num := 'a,b')]",
    "['a,b'::ENUM('a,b', 'c')]",
    r#"['{"a": [1, "x"]}'::JSON, NULL]"#,
    r#"['{"a": [1, "x"]}'::JSON]::JSON[1]"#,
    r#"{'j': '{"a": 1}'::JSON}"#,
    r"['\x00a,\x27~ \xFF'::BLOB, 'plain'::BLOB]",
    "['101'::BIT]",
    "[1.0, 0.1, -0.0, 1e15, 1e16, 1e17, 0.0001, 0.00001, 1.5e300, 123456789012345678]::DOUBLE[]",
    "['nan', 'inf', '-inf']::DOUBLE[]",
    "[1.0, 0.1, 16777216, 1e10, 1e16, 3.4e38, 1e-5, 0.0001]::FLOAT[]",
    "[1.50, 0.05]",
    "[12, -3]::BIGNUM[]",
    "[18446744073709551615]::UBIGINT[]",
    "[DATE '2026-12-29', DATE '0044-03-15 (BC)', 'infinity'::DATE]",
    "[TIMESTAMP '2026-12-29 21:00:00.5', TIMESTAMP '0044-03-15 (BC) 10:00:00']",
    "['-infinity'::TIMESTAMP]",
    "[TIME '10:00:00', TIME '10:00:00.000001']",
    "[TIMETZ '10:00:00+09']",
    "['a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::UUID]",
    "[INTERVAL '14 months 3 days 04:05:06.7', INTERVAL '-1 day', INTERVAL '0 days']",
    "[INTERVAL '-13 months -1 second', INTERVAL '100 hours']",
];

#[tokio::test]
async fn values_read_like_the_engine_writes_them() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    for expression in SAME {
        let sql = format!("SELECT x, x::VARCHAR FROM (SELECT {expression} AS x)");
        let rows = all_rows(conn.as_mut(), &sql).await;
        let [value, Value::Text(text)] = &rows[0][..] else {
            panic!("{expression}: {rows:?}");
        };
        assert_eq!(plain(value), **text, "{expression}: {value:?}");
    }
}

/// 엔진의 글과 다르게 두는 값. 앱의 다른 DB와 같은 모양이다.
#[tokio::test]
async fn values_shown_in_the_app_style() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    for (expression, shown) in [
        ("0.1::FLOAT", "0.1"),
        ("1e300::DOUBLE", "1e+300"),
        ("'NaN'::DOUBLE", "NaN"),
        (
            "TIMESTAMPTZ '2026-12-29 21:00:00+09'",
            "2026-12-29 12:00:00+00",
        ),
        ("TIMETZ '21:00:00+09'", "21:00:00+09"),
        (
            "TIMESTAMP_MS '2026-12-29 21:00:01.5'",
            "2026-12-29 21:00:01.5",
        ),
        (
            "INTERVAL '14 months 3 days 1 second'",
            "1 year 2 mons 3 days 00:00:01",
        ),
        ("NULL", "NULL"),
    ] {
        let value = single(conn.as_mut(), &format!("SELECT {expression}")).await;
        assert_eq!(plain(&value), shown, "{expression}: {value:?}");
    }
    assert_eq!(
        single(conn.as_mut(), r"SELECT '\xDE\xAD\x00'::BLOB").await,
        Value::Bytes([0xDE, 0xAD, 0x00].into())
    );
    assert_eq!(
        single(conn.as_mut(), r#"SELECT '{"a": 1}'::JSON"#).await,
        Value::Json(r#"{"a": 1}"#.into())
    );
}

#[tokio::test]
async fn columns_have_type_names_and_kinds() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let sql = "SELECT 1::INTEGER AS i, 1::HUGEINT AS h, 1.5::DECIMAL(5,2) AS d, 'x' AS t, \
         true AS b, DATE '2026-01-01' AS day, [1] AS l, {'a': 1, 'b c': 'x'} AS s, \
         MAP {'a': 1} AS m, 'a'::ENUM('a') AS e, '{}'::JSON AS j, '\\x00'::BLOB AS raw, \
         TIMESTAMPTZ '2026-01-01 00:00:00+00' AS tz, [1, 2]::INTEGER[2] AS arr";
    let Execution::Rows(stream) = conn.execute(sql).await.unwrap() else {
        panic!("열이 있어야 한다");
    };
    let columns: Vec<_> = stream
        .columns()
        .iter()
        .map(|column| (&*column.name, &*column.db_type))
        .collect();
    assert_eq!(
        columns,
        [
            ("i", "INTEGER"),
            ("h", "HUGEINT"),
            ("d", "DECIMAL(5,2)"),
            ("t", "VARCHAR"),
            ("b", "BOOLEAN"),
            ("day", "DATE"),
            ("l", "INTEGER[]"),
            ("s", "STRUCT(a INTEGER, \"b c\" VARCHAR)"),
            ("m", "MAP(VARCHAR, INTEGER)"),
            ("e", "ENUM('a')"),
            ("j", "JSON"),
            ("raw", "BLOB"),
            ("tz", "TIMESTAMP WITH TIME ZONE"),
            ("arr", "INTEGER[2]"),
        ]
    );
    assert_eq!(stream.columns()[0].kind, ColumnKind::Int);
    assert_eq!(stream.columns()[3].kind, ColumnKind::Text);
}

/// 엔진은 2,048행씩 준다. 그 경계와 앱의 묶음 경계에서 값이 섞이지 않아야 한다. NULL의 자리도 묶음마다 따로 온다.
#[tokio::test]
async fn nested_and_null_values_survive_chunk_boundaries() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    run_all(
        conn.as_mut(),
        "CREATE TABLE t AS SELECT i, CASE WHEN i % 3 = 0 THEN NULL ELSE 'v' || i END AS s, \
           CASE WHEN i % 5 = 0 THEN NULL ELSE [i, i + 1] END AS l, {'a': i, 'b': [i::VARCHAR]} AS r \
         FROM range(5000) t(i)",
    )
    .await;
    let rows = all_rows(conn.as_mut(), "SELECT * FROM t ORDER BY i").await;
    assert_eq!(rows.len(), 5_000);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row[0], Value::Int(i64::try_from(i).unwrap()));
        let text = if i % 3 == 0 {
            "NULL".into()
        } else {
            format!("v{i}")
        };
        assert_eq!(plain(&row[1]), text);
        let list = if i % 5 == 0 {
            "NULL".into()
        } else {
            format!("[{i}, {}]", i + 1)
        };
        assert_eq!(plain(&row[2]), list);
        assert_eq!(plain(&row[3]), format!("{{'a': {i}, 'b': [{i}]}}"));
    }
}
