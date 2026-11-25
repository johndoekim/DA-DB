#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{CHUNK_ROWS, all_rows, command, connect, start_postgres};
use dadb_core::{ColumnKind, Execution, FixedOffset, Value};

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
    "'2026-11-21 02:02:53.123456+00'::timestamptz",
    "'1990-07-01 00:00:00+00'::timestamptz",
    "'2026-11-21 23:59:59.5-05'::timestamptz",
    "pg_sleep(0)",
];

#[tokio::test(flavor = "multi_thread")]
async fn values_display_like_postgres_text() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, &format!("SET TimeZone = '{SERVER_TIME_ZONE}'")).await;

    let mut mismatches = Vec::new();
    for expr in SAME_AS_TEXT {
        let rows = all_rows(
            &mut *conn,
            &format!("SELECT {expr} AS v, ({expr})::text AS t"),
        )
        .await;
        let [row] = rows.as_slice() else {
            panic!("{expr}: 행이 하나여야 한다: {rows:?}");
        };
        let [value, Value::Text(text)] = row.as_slice() else {
            panic!("{expr}: 값과 문자열이어야 한다: {row:?}");
        };
        let shown = value.display_text(200, &KOLKATA);
        if shown != **text {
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
    let chunk = stream.next_chunk(CHUNK_ROWS).await.unwrap().unwrap();

    assert_eq!(
        columns,
        vec![
            ("bpchar".into(), ColumnKind::Text),
            ("mood".into(), ColumnKind::Text),
            // 서버는 도메인 열을 바탕 타입으로 알려 준다.
            ("int4".into(), ColumnKind::Int),
            ("interval".into(), ColumnKind::Other),
            ("_int4".into(), ColumnKind::Other),
            ("timetz".into(), ColumnKind::Other),
            ("inet".into(), ColumnKind::Other),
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
            Value::Other("(interval)".into()),
            Value::Other("(_int4)".into()),
            Value::Other("(timetz)".into()),
            Value::Other("(inet)".into()),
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
