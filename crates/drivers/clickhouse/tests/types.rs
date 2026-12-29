//! 서버의 타입마다 값이 서버가 글로 쓴 것과 같다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{LATEST, PREVIOUS, all_rows, command, connect, start};
use dadb_core::{ColumnKind, Connection, Execution, FixedOffset, Value};

#[tokio::test(flavor = "multi_thread")]
async fn values_match_the_server_latest() {
    values_match_the_server(LATEST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn values_match_the_server_previous() {
    values_match_the_server(PREVIOUS).await;
}

/// 식과 열의 종류. 화면의 글이 서버의 `toString`과 같아야 한다.
const SAME: &[(&str, ColumnKind)] = &[
    ("true", ColumnKind::Bool),
    ("toInt8(-128)", ColumnKind::Int),
    ("toUInt8(255)", ColumnKind::Int),
    ("toInt16(-32768)", ColumnKind::Int),
    ("toUInt16(65535)", ColumnKind::Int),
    ("toInt32(-2147483648)", ColumnKind::Int),
    ("toUInt32(4294967295)", ColumnKind::Int),
    ("toInt64(-9223372036854775808)", ColumnKind::Int),
    ("toUInt64(18446744073709551615)", ColumnKind::Int),
    (
        "toInt128('-170141183460469231731687303715884105728')",
        ColumnKind::Decimal,
    ),
    (
        "toUInt128('340282366920938463463374607431768211455')",
        ColumnKind::Decimal,
    ),
    (
        "toInt256('-57896044618658097711785492504343953926634992332820282019728792003956564819968')",
        ColumnKind::Decimal,
    ),
    (
        "toUInt256('115792089237316195423570985008687907853269984665640564039457584007913129639935')",
        ColumnKind::Decimal,
    ),
    ("toDecimal32('-1.50', 4)", ColumnKind::Decimal),
    ("toDecimal64('0.001', 6)", ColumnKind::Decimal),
    (
        "toDecimal128('12345678901234567890.123', 10)",
        ColumnKind::Decimal,
    ),
    (
        "toDecimal256('-99999999999999999999999999999999999999999999.9', 20)",
        ColumnKind::Decimal,
    ),
    ("toFloat32(0.1)", ColumnKind::Float),
    ("toFloat64(-1234.5678)", ColumnKind::Float),
    ("toBFloat16(1.5)", ColumnKind::Float),
    ("'한글 \\'따옴표\\''", ColumnKind::Text),
    ("toFixedString('abcd', 4)", ColumnKind::Text),
    ("toDate('2149-06-06')", ColumnKind::Date),
    ("toDate32('1900-01-01')", ColumnKind::Date),
    ("toDate32('2299-12-31')", ColumnKind::Date),
    (
        "toUUID('61f0c404-5cb3-11e7-907b-a6006ad3dba0')",
        ColumnKind::Uuid,
    ),
    ("toIPv4('255.0.1.2')", ColumnKind::Inet),
    ("toIPv6('2001:db8::ff00:42:8329')", ColumnKind::Inet),
    (
        "CAST('b', 'Enum8(\\'a\\' = -1, \\'b\\' = 2)')",
        ColumnKind::Text,
    ),
    (
        "CAST('가,)', 'Enum16(\\'가,)\\' = 1000)')",
        ColumnKind::Text,
    ),
    ("toLowCardinality('low')", ColumnKind::Text),
    ("toNullable(5)", ColumnKind::Int),
    ("toIntervalDay(3)", ColumnKind::Int),
    ("[1, 2, 3]::Array(Int64)", ColumnKind::Array),
    ("emptyArrayString()", ColumnKind::Array),
    ("['a\\'\\\\\\n\\t\\0', '한']", ColumnKind::Array),
    ("[[1, 2], [], [NULL]]", ColumnKind::Array),
    (
        "[toFloat64(1e21), 1e20, 1e-6, 1e-7, 0.1, -0.0, 123456789.125, nan, inf]",
        ColumnKind::Array,
    ),
    ("[toFloat32(0.1), 1e10, 3.4e38, 1.2e-7]", ColumnKind::Array),
    ("[toBFloat16(0.1), 1000]", ColumnKind::Array),
    (
        "[toDecimal64('1.500', 3), toDecimal64('-0.05', 3), toDecimal64(100, 3)]",
        ColumnKind::Array,
    ),
    (
        "[toUUID('61f0c404-5cb3-11e7-907b-a6006ad3dba0')]",
        ColumnKind::Array,
    ),
    ("[toIPv4('1.2.3.4')]", ColumnKind::Array),
    ("[toIPv6('::ffff:1.2.3.4')]", ColumnKind::Array),
    ("[toDate('2026-01-02')]", ColumnKind::Array),
    ("[true, false]", ColumnKind::Array),
    ("[toFixedString('ab', 4)]", ColumnKind::Array),
    ("map('k', 1, 'l', 2)", ColumnKind::Composite),
    ("map(1, map('x', [1, 2]))", ColumnKind::Composite),
    ("(1, 'a', NULL)", ColumnKind::Composite),
    ("tuple('one')", ColumnKind::Composite),
    (
        "CAST((1, 'x'), 'Tuple(id UInt8, `이름 (x)` String)')",
        ColumnKind::Composite,
    ),
    ("(1.5, -2)::Point", ColumnKind::Composite),
    ("[(0, 0), (1, 1)]::Ring", ColumnKind::Array),
];

fn shown(value: &Value) -> String {
    let mut text = String::new();
    value.write_plain(&mut text, &FixedOffset::UTC);
    text
}

async fn value(conn: &mut dyn Connection, sql: &str) -> Value {
    let mut rows = all_rows(conn, sql).await;
    assert_eq!(rows.len(), 1, "{sql}");
    rows.remove(0).remove(0)
}

async fn values_match_the_server(tag: &str) {
    let server = start(tag).await;
    let mut conn = connect(&server.config().await).await;
    let conn = &mut *conn;

    for (expr, kind) in SAME {
        // 상수를 접지 않은 열도 같게 온다.
        for expr in [(*expr).to_owned(), format!("materialize({expr})")] {
            let sql = format!("SELECT {expr} AS v, toString(v)");
            let Execution::Rows(mut stream) = conn.execute(&sql).await.expect(&sql) else {
                panic!("열 있는 결과여야 한다: {sql}");
            };
            assert_eq!(stream.columns()[0].kind, *kind, "{sql}");
            let rows = common::remaining_rows(stream.as_mut()).await;
            assert_eq!(shown(&rows[0][0]), shown(&rows[0][1]), "{sql}");
        }
    }

    // 화면이 다른 DB와 같은 모양으로 보이는 것.
    for (expr, text) in [
        (
            "toDateTime('2026-01-02 03:04:05', 'Asia/Seoul')",
            "2026-01-01 18:04:05+00",
        ),
        (
            "toDateTime64('2026-01-02 03:04:05.123456789', 9, 'UTC')",
            "2026-01-02 03:04:05.123456789+00",
        ),
        (
            "toDateTime64('1900-01-01 00:00:00.5', 3, 'UTC')",
            "1900-01-01 00:00:00.5+00",
        ),
        (
            "[toDateTime64('2026-01-02 03:04:05.120', 3, 'UTC')]",
            "['2026-01-02 03:04:05.12+00']",
        ),
    ] {
        assert_eq!(
            shown(&value(conn, &format!("SELECT {expr}")).await),
            text,
            "{expr}"
        );
    }
    assert_eq!(value(conn, "SELECT NULL").await, Value::Null);
    assert_eq!(
        value(conn, "SELECT CAST(NULL, 'Nullable(String)')").await,
        Value::Null
    );
    assert_eq!(shown(&value(conn, "SELECT nan").await), "NaN");
    assert_eq!(
        value(conn, "SELECT unhex('ff00')").await,
        Value::Bytes(Box::new([0xFF, 0]))
    );

    newer_types(conn).await;
    stored_columns(conn).await;
}

/// 켜야 쓸 수 있거나 요즘 생긴 타입.
async fn newer_types(conn: &mut dyn Connection) {
    for (setting, expr, text) in [
        (
            "allow_experimental_variant_type = 1, use_variant_as_common_type = 1",
            "array(1, 'a', NULL)",
            "[1,'a',NULL]",
        ),
        (
            "allow_experimental_dynamic_type = 1",
            "CAST('x', 'Dynamic')",
            "x",
        ),
        (
            "allow_experimental_dynamic_type = 1",
            "CAST([1, 2]::Array(UInt16), 'Dynamic')",
            "[1,2]",
        ),
        (
            "allow_experimental_dynamic_type = 1",
            "[CAST(1.5, 'Dynamic'), CAST(map('k', toUUID('61f0c404-5cb3-11e7-907b-a6006ad3dba0')), 'Dynamic')]",
            "[1.5,{'k':'61f0c404-5cb3-11e7-907b-a6006ad3dba0'}]",
        ),
        (
            "allow_experimental_json_type = 1",
            r#"CAST('{"a":{"b":1},"c":["x"]}', 'JSON')"#,
            r#"{"a":{"b":"1"},"c":["x"]}"#,
        ),
        (
            "enable_time_time64_type = 1",
            "CAST('12:34:56', 'Time')",
            "12:34:56",
        ),
        (
            "enable_time_time64_type = 1",
            "CAST('-100:00:01', 'Time')",
            "-100:00:01",
        ),
        (
            "enable_time_time64_type = 1",
            "[CAST('12:34:56.120', 'Time64(3)')]",
            "['12:34:56.120']",
        ),
    ] {
        let sql = format!("SELECT {expr} SETTINGS {setting}");
        let found = value(conn, &sql).await;
        // 정수를 글로 쓰는지는 서버의 설정에 달렸다.
        let found = shown(&found).replace(r#""b":1"#, r#""b":"1""#);
        assert_eq!(found, text, "{sql}");
    }
}

/// 테이블에 저장한 열. 별칭과 기본값, 행마다 다른 값.
async fn stored_columns(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE stored (id UInt32, tags Array(LowCardinality(Nullable(String))), \
         price Nullable(Decimal(10, 2)), at DateTime64(6, 'Asia/Seoul'), \
         state Enum8('new' = 1, 'done' = 2), items Nested(sku String, qty UInt16)) \
         ENGINE = MergeTree ORDER BY id",
    )
    .await;
    command(
        conn,
        "INSERT INTO stored VALUES \
         (1, ['a', NULL], 12.5, '2026-01-02 09:00:00.000001', 'done', ['x', 'y'], [1, 2]), \
         (2, [], NULL, '1970-01-01 09:00:00', 'new', [], [])",
    )
    .await;
    let rows = all_rows(conn, "SELECT * FROM stored ORDER BY id").await;
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(shown).collect())
        .collect();
    assert_eq!(
        rows,
        [
            [
                "1",
                "['a',NULL]",
                "12.5",
                "2026-01-02 00:00:00.000001+00",
                "done",
                "['x','y']",
                "[1,2]"
            ],
            ["2", "[]", "", "1970-01-01 00:00:00+00", "new", "[]", "[]"],
        ]
    );
}
