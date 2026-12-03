//! 타입 대응: 표시가 서버 문자열(`CAST(… AS CHAR)`)과 같은지, 다르게 정한 값은 정한 대로 보이는지.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{Connection, FixedOffset, Value};

use common::{MARIADB_LATEST, MYSQL_LATEST, Server, all_rows, command, connect, start};

enum Expect {
    /// 서버 문자열과 같게 보인다.
    Server,
    /// 서버와 다르게, 이렇게 보인다(수행계획서 3.6절).
    Shown(&'static str),
    /// 이 값이다(서버 문자열과 견줄 수 없는 바이트·공간 타입).
    Is(Value),
}

fn shown(value: &Value) -> String {
    value.display_text(1_000, &FixedOffset::UTC)
}

fn cases() -> Vec<(&'static str, &'static str, Expect)> {
    use Expect::{Is, Server, Shown};
    vec![
        ("TINYINT", "127", Server),
        ("SMALLINT UNSIGNED", "65535", Server),
        ("INT", "-2147483648", Server),
        ("BIGINT", "-9223372036854775808", Server),
        ("BIGINT UNSIGNED", "18446744073709551615", Server),
        ("DECIMAL(10,2)", "12.5", Server),
        ("DECIMAL(65,30)", "-12345678901234567890.123456789", Server),
        ("DOUBLE", "0.1", Server),
        ("FLOAT", "1.5", Server),
        // 지수 표기는 core 규칙(PostgreSQL float8 출력과 같은 꼴)이다. 서버는 "1e20", "0.00000015"를 보인다.
        ("DOUBLE", "1e20", Shown("1e+20")),
        ("DOUBLE", "1.5e-7", Shown("1.5e-07")),
        ("VARCHAR(20)", "'한글😀'", Server),
        ("CHAR(3)", "'ab'", Server),
        ("TEXT", "'긴 글'", Server),
        ("ENUM('a','b')", "'b'", Server),
        ("SET('x','y')", "'x,y'", Server),
        ("JSON", r#"'{"a": 1}'"#, Server),
        ("DATE", "'2026-12-02'", Server),
        ("DATE", "'0000-00-00'", Server),
        ("DATETIME", "'2026-12-02 10:20:30'", Server),
        (
            "DATETIME(6)",
            "'2026-12-02 10:20:30.5'",
            Shown("2026-12-02 10:20:30.5"),
        ),
        ("TIMESTAMP", "'2026-12-02 10:20:30'", Server),
        ("TIME", "'10:20:30'", Server),
        ("TIME", "'25:00:00'", Server),
        ("TIME", "'-01:00:00'", Server),
        ("YEAR", "2026", Server),
        ("YEAR", "0", Shown("0")),
        (
            "VARBINARY(4)",
            "X'00FF'",
            Is(Value::Bytes(vec![0, 255].into())),
        ),
        ("BIT(8)", "b'101'", Is(Value::Bytes(vec![5].into()))),
        (
            "GEOMETRY",
            "ST_GeomFromText('POINT(1 2)')",
            Is(Value::Other("(geometry)".into())),
        ),
        ("INT", "NULL", Is(Value::Null)),
    ]
}

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let conn: &mut dyn Connection = conn.as_mut();
    // 0이 든 날짜를 넣으려고 세션의 엄격한 모드를 끈다.
    command(conn, "SET SESSION sql_mode = ''").await;

    let mut mismatches = Vec::new();
    for (index, (column_type, literal, expect)) in cases().into_iter().enumerate() {
        command(conn, &format!("CREATE TABLE t{index} (v {column_type})")).await;
        command(conn, &format!("INSERT INTO t{index} VALUES ({literal})")).await;
        // 서버 문자열과 견주지 않는 값은 CAST하지 않는다(MariaDB는 GEOMETRY를 CAST하지 못한다).
        let server_column = match expect {
            Expect::Is(_) => "NULL",
            Expect::Server | Expect::Shown(_) => "CAST(v AS CHAR)",
        };
        let rows = all_rows(conn, &format!("SELECT v, {server_column} FROM t{index}")).await;
        let [row] = rows.as_slice() else {
            panic!("{column_type}: 행이 하나여야 한다");
        };
        let (value, server_text) = (&row[0], &row[1]);
        let ok = match &expect {
            Expect::Server => match server_text {
                Value::Text(text) => shown(value) == **text,
                other => panic!("{column_type}: 서버 문자열이 Text가 아니다: {other:?}"),
            },
            Expect::Shown(expected) => shown(value) == *expected,
            Expect::Is(expected) => value == expected,
        };
        if !ok {
            mismatches.push(format!(
                "{column_type} {literal}: 값 {value:?} 표시 {:?}, 서버 {server_text:?}",
                shown(value)
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{server:?}\n{}",
        mismatches.join("\n")
    );
}

#[tokio::test]
async fn mysql_latest() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

/// 4바이트 UTF-8(이모지)과 한글 값이 그대로 온다.
#[tokio::test]
async fn utf8mb4_text_round_trips() {
    let running = start(Server::MySql(MYSQL_LATEST)).await;
    let mut conn = connect(&running.config().await).await;
    let text = "한글 😀 𝄞 ㄱ";

    let rows = all_rows(conn.as_mut(), &format!("SELECT '{text}' AS t")).await;

    assert_eq!(rows, [[Value::Text(text.into())]]);
}
