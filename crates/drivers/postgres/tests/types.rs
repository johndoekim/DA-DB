#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{CHUNK, all_rows, command, connect, start_postgres};
use std::net::{IpAddr, Ipv4Addr};

use dadb_core::{
    Array, ArrayDim, ColumnKind, Execution, FixedOffset, Inet, InetKind, Interval, Time, TimeTz,
    Value,
};

/// 서버 세션의 시간대. 1945-10-15부터 +05:30 하나라 고정 오프셋과 비교할 수 있다. `timestamptz` 값은 그
/// 뒤 날짜만 쓴다.
const SERVER_TIME_ZONE: &str = "Asia/Kolkata";
/// [`SERVER_TIME_ZONE`]의 오프셋. 우리 표시에 넣는다.
const KOLKATA: FixedOffset = FixedOffset::from_seconds(19_800);

/// 우리 표시 문자열이 PostgreSQL 서버의 `::text` 결과와 같아야 하는 식.
const SAME_AS_TEXT: &[&str] = &[
    "true",
    "false",
    "(-32768)::int2",
    "2147483647::int4",
    "(-9223372036854775808)::int8",
    "4294967295::oid",
    "0.1::float4",
    "1.5::float8",
    "'NaN'::float8",
    "'-Infinity'::float8",
    "'0'::numeric",
    "'0.00'::numeric",
    "'-0.001'::numeric",
    "'12345.6789'::numeric",
    "'100000000000000000000'::numeric",
    "'0.0001'::numeric",
    "'-123456789.123456789'::numeric",
    "'1e-20'::numeric",
    "'NaN'::numeric",
    "'Infinity'::numeric",
    "'-Infinity'::numeric",
    "'안녕'::text",
    "''::text",
    "'abc'::varchar(5)",
    "'name'::name",
    r"'\x01ab'::bytea",
    "''::bytea",
    "'00010203-0405-0607-0809-0a0b0c0d0e0f'::uuid",
    r#"'{"a": 1}'::json"#,
    r#"'{"b":[1,2]}'::jsonb"#,
    "'2026-11-21'::date",
    "'1970-01-01'::date",
    "'1999-12-31'::date",
    "'0044-03-15 BC'::date",
    "'infinity'::date",
    "'-infinity'::date",
    "'00:00:00'::time",
    "'13:45:30.12'::time",
    "'24:00:00'::time",
    "'2026-11-21 02:02:53.123456'::timestamp",
    "'1969-12-31 23:59:59.5'::timestamp",
    "'0044-03-15 12:00:00 BC'::timestamp",
    "'infinity'::timestamp",
    "'294276-12-31 23:59:59.999999'::timestamp",
    "'294247-01-10 04:00:54.775808'::timestamp",
    "'2026-11-21 02:02:53.123456+00'::timestamptz",
    "'1990-07-01 00:00:00+00'::timestamptz",
    "'2026-11-21 23:59:59.5-05'::timestamptz",
    "pg_sleep(0)",
    "'1 year 2 mons 3 days 04:05:06.5'::interval",
    "'-1 days 2 hours'::interval",
    "'0'::interval",
    "'1 mon -1 day'::interval",
    "'100 hours'::interval",
    "'-1.5 seconds'::interval",
    "'1 day -1 second'::interval",
    "'infinity'::interval",
    "'-infinity'::interval",
    "ARRAY[1, 2, NULL]::int4[]",
    "ARRAY[[1, 2], [3, 4]]",
    r#"ARRAY['a b', '', 'NULL', 'x"y', E'b\\c', E'line\nbreak']"#,
    "'[0:1]={1,2}'::int4[]",
    "'{}'::int4[]",
    "ARRAY[true, false]",
    "ARRAY['2026-11-21 02:02:53+00'::timestamptz]",
    "ARRAY[1.5::float8, 'NaN']",
    r"ARRAY['\x01'::bytea]",
    r#"ARRAY['{"a": 1}'::jsonb]"#,
    "ARRAY['1 day'::interval]",
    "ARRAY['127.0.0.1'::inet]",
    "ARRAY[int4range(1, 2)]",
    "ARRAY[ROW(1, 'a')::pair]",
    "ARRAY['happy'::mood]",
    "int4range(1, 5)",
    "'empty'::int4range",
    "numrange(NULL, 5, '(]')",
    "daterange('2026-01-01', '2026-02-01')",
    "tstzrange('2026-01-01 00:00+00', NULL)",
    "'{[1,3),[5,7)}'::int4multirange",
    "'{}'::int4multirange",
    "ROW(1, 'x')::pair",
    "ROW(NULL, 'a b')::pair",
    "(SELECT r FROM r)",
    "ROW(1, 'a b', NULL::int4)",
    "ROW(ARRAY[1, 2], int4range(1, 2), '2026-11-21 02:02:53+00'::timestamptz)",
    "'12:00+09'::timetz",
    "'23:59:59.5-03:30'::timetz",
    "'00:00:00+00'::timetz",
    // 글로 보이는 타입(#75)
    "'08:00:2b:01:02:03'::macaddr",
    "'08:00:2b:ff:fe:01:02:03'::macaddr8",
    "B'101'",
    "B'1111111101'::varbit",
    "''::varbit",
    "'16/B374D848'::pg_lsn",
    "'0/0'::pg_lsn",
    "point(1, 2.5)",
    "point(1e20, -0.5)",
    "'{1,-1,0}'::line",
    "'[(0,0),(1,1)]'::lseg",
    "box(point(0, 0), point(1, 1))",
    "'[(0,0),(1,1)]'::path",
    "'((0,0),(1,1),(2,0))'::path",
    "'((0,0),(1,0),(1,1))'::polygon",
    "'<(0,0),2>'::circle",
    "to_tsvector('simple', 'Hello world hello')",
    "setweight(to_tsvector('simple', 'a b'), 'A')",
    r"$$'it''s':3B,4C 'c\\d' 한글$$::tsvector",
    "''::tsvector",
    "ARRAY['08:00:2b:01:02:03'::macaddr, NULL]",
    "ARRAY[point(1, 2), point(0.5, -3)]",
    "ROW(point(1, 2), B'01', '1/2'::pg_lsn)",
];

/// 우리 표시가 PostgreSQL 출력 함수(psql이 보이는 것, `format('%s', …)`)와 같아야 하는 식. `inet`의
/// `::text` 변환(`network_show`)은 접두사가 주소 길이여도 `/32`를 붙여 출력 함수와 다르다.
const SAME_AS_OUTPUT: &[&str] = &[
    "'127.0.0.1'::inet",
    "'192.168.1.5/24'::inet",
    "'10.0.0.0/8'::cidr",
    "'10.0.0.1/32'::cidr",
    "'::1'::inet",
    "'::'::inet",
    "'2001:db8::/32'::cidr",
    "'::ffff:1.2.3.4'::inet",
    "'::1.2.3.4'::inet",
    "'2001:db8:0:1:1:1:1:1'::inet",
    "'1:0:0:1:0:0:0:1'::inet",
    "'fe80::1/64'::inet",
];

#[tokio::test(flavor = "multi_thread")]
async fn values_display_like_postgres_text() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, &format!("SET TimeZone = '{SERVER_TIME_ZONE}'")).await;
    for setup in [
        "CREATE TYPE pair AS (a int4, b text)",
        "CREATE TYPE mood AS ENUM ('happy')",
        "CREATE TABLE r(a int4, b text)",
        "INSERT INTO r VALUES (1, 'x')",
    ] {
        command(&mut *conn, setup).await;
    }

    let to_text = SAME_AS_TEXT
        .iter()
        .map(|expr| (*expr, format!("SELECT {expr} AS v, ({expr})::text AS t")));
    let to_output = SAME_AS_OUTPUT.iter().map(|expr| {
        (
            *expr,
            format!("SELECT {expr} AS v, format('%s', {expr}) AS t"),
        )
    });
    let mut mismatches = Vec::new();
    for (expr, sql) in to_text.chain(to_output) {
        let rows = all_rows(&mut *conn, &sql).await;
        let [row] = rows.as_slice() else {
            panic!("{expr}: 행이 하나여야 한다: {rows:?}");
        };
        let [value, Value::Text(text)] = row.as_slice() else {
            panic!("{expr}: 값과 문자열이어야 한다: {row:?}");
        };
        let shown = value.display_text(200, &KOLKATA);
        // 화면 표시는 제어 문자(원소 안의 줄바꿈 등)를 공백 하나로 바꾼다. 서버 글자도 같게 바꿔 비교한다.
        let expected: String = text
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        if shown != expected {
            mismatches.push(format!(
                "{expr}: 우리 {shown:?}, PostgreSQL {text:?}, 값 {value:?}"
            ));
        }
    }

    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn values_without_text_equality_decode_as_expected() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, "CREATE TYPE mood AS ENUM ('happy')").await;
    command(&mut *conn, "CREATE DOMAIN posint AS int4 CHECK (VALUE > 0)").await;
    // char(4)는 ::text로 바꾸면 뒤 공백이 지워져서 위 비교에서 뺐다.
    let sql = "SELECT 'ab'::char(4), 'happy'::mood, 5::posint, '1 day'::interval, ARRAY[1, 2], \
               '12:00+09'::timetz, '127.0.0.1'::inet, NULL::int4, NULL::text";

    let Execution::Rows(mut stream) = conn.execute(sql).await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };
    let columns: Vec<_> = stream
        .columns()
        .iter()
        .map(|c| (c.db_type.to_string(), c.kind))
        .collect();
    let chunk = stream.next_chunk(CHUNK).await.unwrap().unwrap();

    assert_eq!(
        columns,
        vec![
            ("bpchar".into(), ColumnKind::Text),
            ("mood".into(), ColumnKind::Text),
            // 서버는 도메인 열을 바탕 타입으로 알려 준다.
            ("int4".into(), ColumnKind::Int),
            ("interval".into(), ColumnKind::Interval),
            ("_int4".into(), ColumnKind::Array),
            ("timetz".into(), ColumnKind::TimeTz),
            ("inet".into(), ColumnKind::Inet),
            ("int4".into(), ColumnKind::Int),
            ("text".into(), ColumnKind::Text),
        ]
    );
    assert_eq!(
        chunk.row(0).unwrap(),
        &[
            Value::Text("ab  ".into()),
            Value::Text("happy".into()),
            Value::Int(5),
            Value::Interval(Interval::new(0, 1, 0)),
            Value::Array(Box::new(
                Array::new(
                    vec![ArrayDim { lower: 1, len: 2 }],
                    vec![Value::Int(1), Value::Int(2)]
                )
                .unwrap()
            )),
            Value::TimeTz(TimeTz::new(Time::from_hms_micro(12, 0, 0, 0).unwrap(), 32_400).unwrap()),
            Value::Inet(Inet::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 32, InetKind::Inet).unwrap()),
            Value::Null,
            Value::Null,
        ][..]
    );
}

/// `"char"`(1바이트 타입)의 상위 비트 값은 PostgreSQL 15+처럼 8진수(`\ooo`)로 보인다. 결과가 실패하지
/// 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn char_values_display_like_postgres() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let rows = all_rows(
        &mut *conn,
        r#"SELECT '\200'::"char", 'a'::"char", ''::"char",
                  ('\200'::"char")::text, ('a'::"char")::text, (''::"char")::text"#,
    )
    .await;

    let [row] = rows.as_slice() else {
        panic!("행이 하나여야 한다: {rows:?}");
    };
    assert_eq!(
        row[..3],
        [
            Value::Text(r"\200".into()),
            Value::Text("a".into()),
            Value::Text("".into()),
        ]
    );
    assert_eq!(row[..3], row[3..], "서버 ::text와 같아야 한다");
}

/// money는 서버 locale의 소수 자리로 숫자만 보인다(통화 기호와 쉼표는 붙이지 않는다). 서버의
/// `::numeric::text`와 같다.
#[tokio::test(flavor = "multi_thread")]
async fn money_uses_server_scale() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let exprs = ["'1234.5'::money", "'-0.01'::money", "'0'::money"];

    for expr in exprs {
        let Execution::Rows(mut stream) = conn
            .execute(&format!("SELECT {expr} AS v, ({expr})::numeric::text AS t"))
            .await
            .unwrap()
        else {
            panic!("열이 있는 결과여야 한다");
        };
        assert_eq!(stream.columns()[0].kind, ColumnKind::Decimal, "{expr}");
        let chunk = stream.next_chunk(CHUNK).await.unwrap().unwrap();
        let [Value::Decimal(shown), Value::Text(text)] = chunk.row(0).unwrap() else {
            panic!("{expr}: 소수와 문자열이어야 한다: {:?}", chunk.row(0));
        };
        assert_eq!(shown, text, "{expr}");
    }
}

/// 1970년 기준 `i64` 마이크로초에 담기지 않는 `timestamptz`는 UTC 글로 보인다(#75). 결과는 실패하지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn timestamptz_beyond_i64_epoch_shows_utc_text() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let rows = all_rows(
        &mut *conn,
        "SELECT '294276-12-31 23:59:59.999999+00'::timestamptz, '2026-11-21 00:00:00+00'::timestamptz",
    )
    .await;

    let [row] = rows.as_slice() else {
        panic!("행이 하나여야 한다: {rows:?}");
    };
    assert_eq!(
        row[0],
        Value::Other("294276-12-31 23:59:59.999999+00".into())
    );
    assert!(matches!(row[1], Value::TimestampTz(_)));
}

/// 익명 `record`에 사용자 정의 타입이나 money 필드가 있으면 셀을 타입 이름으로 둔다. 해석하지 못하는 원소의
/// 배열도 타입 이름이다. 결과는 실패하지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn record_with_unknown_field_shows_type_name() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, "CREATE TYPE mood AS ENUM ('happy')").await;

    let rows = all_rows(
        &mut *conn,
        "SELECT ROW(1, 'happy'::mood), ROW(1::money), ARRAY['a & b'::tsquery]",
    )
    .await;

    assert_eq!(
        rows,
        vec![vec![
            Value::Other("(record)".into()),
            Value::Other("(record)".into()),
            Value::Other("(_tsquery)".into()),
        ]]
    );
}

/// 배열 안의 money도 서버에 소수 자리를 물어 해석한다.
#[tokio::test(flavor = "multi_thread")]
async fn money_inside_array_uses_server_scale() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let rows = all_rows(
        &mut *conn,
        "SELECT ARRAY['1'::money], ('1'::money)::numeric::text",
    )
    .await;

    let [row] = rows.as_slice() else {
        panic!("행이 하나여야 한다: {rows:?}");
    };
    let [Value::Array(array), Value::Text(one)] = row.as_slice() else {
        panic!("배열과 문자열이어야 한다: {row:?}");
    };
    assert_eq!(
        **array,
        Array::new(
            vec![ArrayDim { lower: 1, len: 1 }],
            vec![Value::Decimal(one.clone())]
        )
        .unwrap()
    );
}

/// 같은 연결에서 복합 타입의 필드를 바꿔도(`ALTER TYPE`) 서버가 보낸 대로 보인다. tokio-postgres는 복합
/// 타입의 필드를 연결 내내 캐시한다.
#[tokio::test(flavor = "multi_thread")]
async fn composite_after_alter_type_follows_the_server() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, "CREATE TYPE pair AS (a int4, b text)").await;
    let composite = |values: Vec<Value>| vec![vec![Value::Composite(values.into())]];

    let before = all_rows(&mut *conn, "SELECT ROW(1, 'x')::pair").await;
    command(&mut *conn, "ALTER TYPE pair ADD ATTRIBUTE c int4").await;
    let added = all_rows(&mut *conn, "SELECT ROW(1, 'x', 3)::pair").await;
    command(&mut *conn, "ALTER TYPE pair ALTER ATTRIBUTE b TYPE int4").await;
    let retyped = all_rows(&mut *conn, "SELECT ROW(1, 2, 3)::pair").await;

    assert_eq!(
        before,
        composite(vec![Value::Int(1), Value::Text("x".into())])
    );
    assert_eq!(
        added,
        composite(vec![Value::Int(1), Value::Text("x".into()), Value::Int(3)])
    );
    assert_eq!(
        retyped,
        composite(vec![Value::Int(1), Value::Int(2), Value::Int(3)])
    );
}
