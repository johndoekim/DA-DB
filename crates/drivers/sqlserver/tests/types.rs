//! 타입마다 값이 어떻게 오는지를 실제 서버로 확인한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{MAIN, all_results, command, connect, remaining_rows, rows, scalar, start};
use dadb_core::{
    ColumnKind, Connection, Execution, FixedOffset, SqlDialect, Value, write_sql_literal,
};

/// 정렬 규칙에 없는 코드 페이지는 서버 버전마다 같다. 다르게 읽는 글자는 둘이다(우리, 서버): 태국어 코드 페이지의 정의되지 않은
/// 바이트와 번체의 `0xF9FE`. WHATWG의 표(`encoding_rs`)와 Windows의 표가 다르다.
const KNOWN_DIFFERENCES: [(char, char); 2] = [('\u{fffd}', '\u{f8c2}'), ('\u{ffed}', '\u{2593}')];

/// 정렬 규칙마다 `varchar`를 읽은 글이 서버가 `nvarchar`로 바꾼 글과 같다. 언어와 코드 페이지가 다른 정렬 규칙을 모두 본다.
async fn every_collation_is_decoded(conn: &mut dyn Connection) {
    // 코드 페이지가 0인 정렬 규칙은 `varchar`에 쓸 수 없다.
    // 코드 페이지들이 담는 글자. 그 코드 페이지에 없는 글자는 서버가 `?`나 비슷한 글자로 바꾼다.
    let sample: String = [
        '\u{a0}'..='\u{52f}',
        '\u{5d0}'..='\u{5ea}',
        '\u{60c}'..='\u{6d2}',
        '\u{e01}'..='\u{e5b}',
        '\u{1ea0}'..='\u{1ef9}',
        '\u{2010}'..='\u{2122}',
        '\u{2500}'..='\u{25cf}',
        '\u{3041}'..='\u{30fe}',
        '\u{4e00}'..='\u{4eff}',
        '\u{ac00}'..='\u{acff}',
        '\u{d700}'..='\u{d7a3}',
        '\u{ff61}'..='\u{ff9f}',
    ]
    .into_iter()
    .flatten()
    .collect();
    let names = rows(
        conn,
        "SELECT MIN(name) FROM sys.fn_helpcollations() \
         WHERE COLLATIONPROPERTY(name, 'CodePage') <> 0 \
         GROUP BY COLLATIONPROPERTY(name, 'CodePage'), COLLATIONPROPERTY(name, 'LCID'), \
         CASE WHEN name LIKE 'SQL[_]%' THEN name END",
    )
    .await;
    assert!(names.len() > 100, "{}", names.len());
    let names: Vec<_> = names
        .iter()
        .map(|row| match &row[0] {
            Value::Text(name) => name.to_string(),
            other => panic!("이름이어야 한다: {other:?}"),
        })
        .collect();
    let mut wrong = Vec::new();
    for names in names.chunks(20) {
        let statements: Vec<_> = names
            .iter()
            .map(|name| {
                format!(
                    "SELECT v, CAST(v AS nvarchar(max)), COLLATIONPROPERTY('{name}', 'CodePage') \
                     FROM (SELECT CAST(N'{sample}' COLLATE {name} AS varchar(max)) AS v) AS t"
                )
            })
            .collect();
        let sql = statements.join(";\n");
        let results = all_results(conn, &sql).await.expect("실행해야 한다");
        assert_eq!(results.len(), names.len());
        for (name, rows) in names.iter().zip(&results) {
            let (Value::Text(ours), Value::Text(theirs)) = (&rows[0][0], &rows[0][1]) else {
                panic!("글자여야 한다: {name}");
            };
            assert_eq!(ours.chars().count(), theirs.chars().count(), "{name}");
            let pairs: Vec<_> = ours
                .chars()
                .zip(theirs.chars())
                .filter(|pair| pair.0 != pair.1 && !KNOWN_DIFFERENCES.contains(pair))
                .collect();
            if !pairs.is_empty() {
                wrong.push(format!("{name}: {:?} {pairs:?}", rows[0][2]));
            }
        }
    }
    assert!(wrong.is_empty(), "{}개: {wrong:#?}", wrong.len());
}

/// 열의 타입, 넣는 글, 종류, 보이는 글. 머리글의 타입 이름은 열의 타입에서 길이와 정렬 규칙을 뺀 것이다.
type Case = (&'static str, &'static str, ColumnKind, &'static str);

fn number_cases() -> Vec<Case> {
    use ColumnKind::{Bool, Decimal, Float, Int};
    vec![
        ("bit", "1", Bool, "true"),
        ("tinyint", "255", Int, "255"),
        ("smallint", "-32768", Int, "-32768"),
        ("int", "-2147483648", Int, "-2147483648"),
        (
            "bigint",
            "-9223372036854775808",
            Int,
            "-9223372036854775808",
        ),
        // `f32`를 넓힌 값(0.10000000149011612)이 아니라 저장한 글이 보인다.
        ("real", "0.1", Float, "0.1"),
        ("float", "0.1", Float, "0.1"),
        ("float", "-1.5e300", Float, "-1.5e+300"),
        (
            "decimal(38, 0)",
            "99999999999999999999999999999999999999",
            Decimal,
            "99999999999999999999999999999999999999",
        ),
        (
            "numeric(38, 38)",
            "-0.5",
            Decimal,
            "-0.50000000000000000000000000000000000000",
        ),
        ("decimal(5, 2)", "0", Decimal, "0.00"),
        ("decimal(5, 2)", "-0.001", Decimal, "0.00"),
        ("decimal(19, 4)", "-1.05", Decimal, "-1.0500"),
        (
            "money",
            "-922337203685477.5808",
            Decimal,
            "-922337203685477.5808",
        ),
        ("smallmoney", "0.05", Decimal, "0.0500"),
    ]
}

fn time_cases() -> Vec<Case> {
    use ColumnKind::{Date, Time, Timestamp, TimestampTz};
    vec![
        ("date", "'0001-01-01'", Date, "0001-01-01"),
        ("date", "'9999-12-31'", Date, "9999-12-31"),
        ("time", "'23:59:59.9999999'", Time, "23:59:59.9999999"),
        ("time(0)", "'10:20:30'", Time, "10:20:30"),
        (
            "datetime2",
            "'0001-01-01T00:00:00'",
            Timestamp,
            "0001-01-01 00:00:00",
        ),
        (
            "datetime2",
            "'9999-12-31T23:59:59.9999999'",
            Timestamp,
            "9999-12-31 23:59:59.9999999",
        ),
        (
            "datetime2(3)",
            "'2026-12-19T10:20:30.123'",
            Timestamp,
            "2026-12-19 10:20:30.123",
        ),
        // 1/300초 단위라 서버가 .000, .003, .007로 맞춘다.
        (
            "datetime",
            "'1753-01-01T00:00:00.003'",
            Timestamp,
            "1753-01-01 00:00:00.003",
        ),
        (
            "datetime",
            "'2026-12-19T10:20:30.126'",
            Timestamp,
            "2026-12-19 10:20:30.127",
        ),
        (
            "datetime",
            "'9999-12-31T23:59:59.997'",
            Timestamp,
            "9999-12-31 23:59:59.997",
        ),
        (
            "smalldatetime",
            "'2079-06-06T23:59:00'",
            Timestamp,
            "2079-06-06 23:59:00",
        ),
        // 값에 든 오프셋 그대로 보인다.
        (
            "datetimeoffset",
            "'2026-12-19T01:20:30.1234567+09:00'",
            TimestampTz,
            "2026-12-19 01:20:30.1234567+09",
        ),
        (
            "datetimeoffset(0)",
            "'2026-12-19T10:20:30-03:30'",
            TimestampTz,
            "2026-12-19 10:20:30-03:30",
        ),
    ]
}

fn text_and_byte_cases() -> Vec<Case> {
    use ColumnKind::{Bytes, Text, Uuid};
    let guid = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
    vec![
        (
            "uniqueidentifier",
            "'6F9619FF-8B86-D011-B42D-00C04FC964FF'",
            Uuid,
            guid,
        ),
        ("char(4)", "'ab'", Text, "ab  "),
        ("varchar(10)", "''", Text, ""),
        (
            "varchar(20) COLLATE Korean_Wansung_CI_AS",
            "N'한글 뷁'",
            Text,
            "한글 뷁",
        ),
        ("varchar(max)", "''", Text, ""),
        ("nchar(3)", "N'한'", Text, "한  "),
        ("nvarchar(20)", "N'한글 😀'", Text, "한글 😀"),
        ("nvarchar(max)", "N'한글 😀'", Text, "한글 😀"),
        ("text", "'abc'", Text, "abc"),
        ("ntext", "N'한글 😀'", Text, "한글 😀"),
        ("xml", "N'<a b=\"1\">한글</a>'", Text, "<a b=\"1\">한글</a>"),
        // 순서 표시(BOM)로 시작하는 XML. 서버가 떼고 보낸다.
        ("xml", "0xFFFE3C0061002F003E00", Text, "<a/>"),
        ("binary(3)", "0x01", Bytes, "010000"),
        ("varbinary(8)", "0x", Bytes, ""),
        ("varbinary(max)", "0x00FF", Bytes, "00ff"),
        ("image", "0x00FF", Bytes, "00ff"),
        ("hierarchyid", "'/1/2/'", Bytes, "5b40"),
    ]
}

fn cases() -> impl Iterator<Item = Case> {
    number_cases()
        .into_iter()
        .chain(time_cases())
        .chain(text_and_byte_cases())
}

/// 2019부터 아는 UTF-8 정렬 규칙과 2025부터 아는 타입. 드라이버가 안다고 알리지 않은 것이라 서버가 `nvarchar`로 바꿔
/// 보낸다. 값은 그대로다.
fn newer_cases(version: &str) -> Vec<Case> {
    use ColumnKind::Text;
    let utf8 = (
        "varchar(40) COLLATE Latin1_General_100_CI_AS_SC_UTF8",
        "N'한글 😀'",
        Text,
        "한글 😀",
    );
    let json = ("json", "N'{\"a\":\"한글\"}'", Text, "{\"a\":\"한글\"}");
    let vector = (
        "vector(2)",
        "'[1,-0.5]'",
        Text,
        "[1.0000000e+000,-5.0000000e-001]",
    );
    match version {
        "2017-latest" => Vec::new(),
        "2025-latest" => vec![utf8, json, vector],
        _ => vec![utf8],
    }
}

/// 머리글에 보일 타입 이름.
fn base_name(column_type: &str) -> &str {
    column_type.split(['(', ' ']).next().unwrap_or(column_type)
}

fn shown(value: &Value) -> String {
    match value {
        Value::Bytes(bytes) => bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .concat(),
        other => other.display_text(1_000, &FixedOffset::UTC),
    }
}

/// NULL을 담는 열과 담지 못하는 열(서버가 다른 모양으로 보낸다), NULL 값이 타입마다 맞다.
async fn values_are_decoded(
    conn: &mut dyn Connection,
    cases: impl Iterator<Item = Case>,
    name_of: fn(&str) -> &str,
) {
    let mut wrong = Vec::new();
    for (index, (column_type, literal, kind, expected)) in cases.enumerate() {
        command(
            conn,
            &format!(
                "DROP TABLE IF EXISTS #t{index}; CREATE TABLE #t{index} \
                 (id int IDENTITY, a {column_type} NULL, b {column_type} NOT NULL); \
                 INSERT #t{index} VALUES ({literal}, {literal}), (NULL, {literal})"
            ),
        )
        .await;
        let Execution::Rows(mut stream) = conn
            .execute(&format!("SELECT a, b FROM #t{index} ORDER BY id"))
            .await
            .expect("조회해야 한다")
        else {
            panic!("열이 있는 결과여야 한다");
        };
        let columns = stream.columns();
        let types: Vec<_> = columns.iter().map(|c| (&*c.db_type, c.kind)).collect();
        if types != [(name_of(column_type), kind); 2] {
            wrong.push(format!("{column_type}: 타입 {types:?}"));
        }
        let rows = remaining_rows(stream.as_mut())
            .await
            .expect("행을 받아야 한다");
        let texts: Vec<_> = rows.iter().flatten().map(shown).collect();
        if texts[0] != expected
            || texts[1] != expected
            || rows[1][0] != Value::Null
            || texts[3] != expected
        {
            wrong.push(format!("{column_type} {literal}: {rows:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `sql_variant`는 안의 타입대로 읽는다.
async fn variants_show_inner_value(conn: &mut dyn Connection) {
    let mut wrong = Vec::new();
    for (column_type, literal, kind, expected) in cases() {
        // `max`와 옛 긴 타입, xml, CLR 타입은 담지 못한다.
        let fits = !["max", "text", "image", "xml", "hierarchyid"]
            .iter()
            .any(|long| column_type.contains(long));
        if !fits {
            continue;
        }
        let (base, collate) = column_type
            .split_once(" COLLATE ")
            .map_or((column_type, String::new()), |(base, name)| {
                (base, format!(" COLLATE {name}"))
            });
        let sql = format!("SELECT CAST(CAST({literal}{collate} AS {base}) AS sql_variant)");
        let value = scalar(conn, &sql).await;
        if shown(&value) != expected {
            wrong.push(format!("{column_type} {kind:?}: {value:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let all_null = rows(
        conn,
        "SELECT NULL, CAST(NULL AS sql_variant), CAST(NULL AS xml), CAST(NULL AS hierarchyid)",
    )
    .await;
    assert_eq!(
        all_null,
        [[Value::Null, Value::Null, Value::Null, Value::Null]]
    );
}

/// 8000바이트를 넘는 값은 조각으로 온다. 조각이 글자(UTF-16의 한 짝, 코드 페이지의 두 바이트)를 가르더라도 이어진다.
async fn long_values_are_joined(conn: &mut dyn Connection) {
    let text = "한글 😀 text. ".repeat(60_000);
    for (column_type, value) in [
        ("nvarchar(max)", text.as_str()),
        ("xml", text.trim_end()),
        ("varchar(max)", "가나다"),
    ] {
        let sql = match column_type {
            "varchar(max)" => "SELECT CAST(REPLICATE(CAST(N'가나다' COLLATE Korean_Wansung_CI_AS \
                               AS varchar(max)), 200001) AS varchar(max))"
                .to_owned(),
            other => format!("SELECT CAST(N'{value}' AS {other})"),
        };
        let expected = match column_type {
            "varchar(max)" => value.repeat(200_001),
            _ => value.to_owned(),
        };
        match scalar(conn, &sql).await {
            Value::Text(got) => assert!(*got == *expected, "{column_type}: {}", got.len()),
            other => panic!("글자여야 한다: {column_type}: {other:?}"),
        }
    }
    let bytes = scalar(
        conn,
        "SELECT CAST(REPLICATE(CAST(0x00010203 AS varbinary(max)), 300000) AS varbinary(max))",
    )
    .await;
    match bytes {
        Value::Bytes(got) => assert!(*got == [0, 1, 2, 3].repeat(300_000), "{}", got.len()),
        other => panic!("바이트열이어야 한다: {other:?}"),
    }
}

/// 내보낸 글자 리터럴을 서버가 같은 글로 읽는다. 서버는 리터럴 안의 `\`와 바로 뒤의 줄바꿈을 지운다.
async fn text_literals_round_trip(conn: &mut dyn Connection) {
    let long = "가나다\\\n".repeat(3_000);
    for text in ["it's", "a\\\nb\\\r\nc\\\\\nd\\\re\\", "\\\n", long.as_str()] {
        let value = Value::Text(text.into());
        let mut sql = String::from("SELECT ");
        write_sql_literal(&mut sql, &value, SqlDialect::SqlServer, &FixedOffset::UTC);
        assert_eq!(scalar(conn, &sql).await, value, "{sql:.60}");
    }
}

async fn checks(version: &str) {
    let running = start(version).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();

    values_are_decoded(conn, cases(), base_name).await;
    values_are_decoded(conn, newer_cases(version).into_iter(), |_| "nvarchar").await;
    variants_show_inner_value(conn).await;
    long_values_are_joined(conn).await;
    text_literals_round_trip(conn).await;
    every_collation_is_decoded(conn).await;
}

#[tokio::test]
async fn sqlserver_2022() {
    checks(MAIN).await;
}

#[tokio::test]
#[ignore = "이미지가 커서 CI에서는 2022만 돈다"]
async fn sqlserver_2025() {
    checks("2025-latest").await;
}

#[tokio::test]
#[ignore = "이미지가 커서 CI에서는 2022만 돈다"]
async fn sqlserver_2017() {
    checks("2017-latest").await;
}
