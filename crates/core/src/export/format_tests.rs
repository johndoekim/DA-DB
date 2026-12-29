//! 형식별 값 쓰기(#83): CSV 구분자, JSON, SQL `INSERT`, XLSX, 테이블 이름 추정.

use super::json::is_json_number;
use super::{
    CsvSeparator, TextTable, XlsxCell, insert_prefix, json_keys, write_field, write_json_value,
    write_sql_literal, write_xlsx_cell, write_xlsx_header, xlsx_column_name, xlsx_workbook,
    xlsx_workbook_rels,
};
use crate::sql_check::{SqlDialect, source_relation};
use crate::value::{Date, FixedOffset, Time, Timestamp, TimestampTz, Value};

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn date(year: i32, month: u32, day: u32) -> Date {
    Date::from_ymd(year, month, day).unwrap()
}

fn time(hour: u32, minute: u32) -> Time {
    Time::from_hms_micro(hour, minute, 0, 0).unwrap()
}

/// 서울(UTC+9).
const SEOUL: FixedOffset = FixedOffset::from_seconds(9 * 3600);

#[test]
fn csv_separators_quote_only_their_own_character() {
    let field = |value: &str, separator| {
        let mut out = String::new();
        write_field(
            &mut out,
            &text(value),
            TextTable::Csv(separator),
            &FixedOffset::UTC,
        );
        out
    };

    assert_eq!(field("a;b", CsvSeparator::Semicolon), "\"a;b\"");
    assert_eq!(field("a,b", CsvSeparator::Semicolon), "a,b");
    assert_eq!(field("a\tb", CsvSeparator::Tab), "\"a\tb\"");
    assert_eq!(field("a|b", CsvSeparator::Pipe), "\"a|b\"");
    assert_eq!(field("a,b", CsvSeparator::Pipe), "a,b");
    assert_eq!(TextTable::Csv(CsvSeparator::Tab).line_end(), "\r\n");
    assert_eq!(
        CsvSeparator::ALL.map(CsvSeparator::char),
        [',', ';', '\t', '|']
    );
}

fn json(value: &Value) -> String {
    let mut out = String::new();
    write_json_value(&mut out, value, &SEOUL);
    out
}

#[test]
fn json_values_keep_numbers_and_escape_text() {
    assert_eq!(json(&Value::Null), "null");
    assert_eq!(json(&Value::Bool(true)), "true");
    assert_eq!(json(&Value::Int(-5)), "-5");
    assert_eq!(json(&Value::Float(1.5)), "1.5");
    assert_eq!(json(&Value::Float(6.02e23)), "6.02e+23");
    assert_eq!(json(&Value::Float(f64::NAN)), "\"NaN\"");
    assert_eq!(json(&Value::Float(f64::NEG_INFINITY)), "\"-Infinity\"");
    assert_eq!(json(&Value::Decimal("12.50".into())), "12.50");
    assert_eq!(json(&Value::Decimal("NaN".into())), "\"NaN\"");
    assert_eq!(
        json(&Value::Json("{\"a\": [1, 2]}".into())),
        "{\"a\": [1, 2]}"
    );
    assert_eq!(
        json(&text("a\"b\\c\nd\u{1}\t")),
        "\"a\\\"b\\\\c\\nd\\u0001\\t\""
    );
    assert_eq!(json(&text("한글")), "\"한글\"");
    assert_eq!(json(&Value::Date(date(2026, 12, 13))), "\"2026-12-13\"");
    assert_eq!(json(&Value::Bytes(Box::new([1, 2]))), "\"\\\\x0102\"");
    let utc = TimestampTz::from_utc(date(2026, 12, 13), time(1, 0)).unwrap();
    assert_eq!(json(&Value::TimestampTz(utc)), "\"2026-12-13 10:00:00+09\"");
}

#[test]
fn json_number_grammar() {
    for ok in ["0", "-0", "12", "-0.50", "1e5", "1E+5", "2.5e-3"] {
        assert!(is_json_number(ok), "{ok}");
    }
    for bad in [
        "", "-", "01", ".5", "1.", "1e", "+1", "NaN", "Infinity", "1 ", "0x1",
    ] {
        assert!(!is_json_number(bad), "{bad}");
    }
}

#[test]
fn json_keys_rename_repeated_names() {
    assert_eq!(json_keys(["a", "b"]), ["a", "b"]);
    assert_eq!(json_keys(["a", "a", "a_2"]), ["a", "a_3", "a_2"]);
    assert_eq!(
        json_keys(["?column?", "?column?", "?column?"]),
        ["?column?", "?column?_2", "?column?_3"]
    );
}

fn sql(value: &Value, dialect: SqlDialect) -> String {
    let mut out = String::new();
    write_sql_literal(&mut out, value, dialect, &SEOUL);
    out
}

#[test]
fn sql_literals_follow_dialect() {
    use SqlDialect::{MySql, Postgres, Sqlite};

    for dialect in [Postgres, MySql, Sqlite] {
        assert_eq!(sql(&Value::Null, dialect), "NULL");
        assert_eq!(sql(&Value::Bool(false), dialect), "FALSE");
        assert_eq!(sql(&Value::Int(42), dialect), "42");
        assert_eq!(sql(&Value::Float(-1.5), dialect), "-1.5");
        assert_eq!(sql(&Value::Decimal("-0.50".into()), dialect), "-0.50");
        assert_eq!(sql(&text("it's"), dialect), "'it''s'");
        assert_eq!(
            sql(&Value::Date(date(2026, 12, 13)), dialect),
            "'2026-12-13'"
        );
    }
    assert_eq!(sql(&Value::Decimal("NaN".into()), Postgres), "'NaN'");

    assert_eq!(sql(&text("a\\b"), Postgres), "'a\\b'");
    assert_eq!(sql(&text("a\\b"), Sqlite), "'a\\b'");
    assert_eq!(sql(&text("a\\b"), MySql), "'a\\\\b'");
    assert_eq!(sql(&text("x\0y"), MySql), "'x\\0y'");
    // SQLite는 따옴표 글자 안의 NUL에서 문장을 끊어 읽는다.
    assert_eq!(sql(&text("x\0y"), Sqlite), "'x' || char(0) || 'y'");
    assert_eq!(sql(&text("\0"), Sqlite), "'' || char(0) || ''");
    assert_eq!(sql(&text("줄\n바꿈"), Postgres), "'줄\n바꿈'");

    let bytes = Value::Bytes(Box::new([1, 255]));
    assert_eq!(sql(&bytes, Postgres), "'\\x01ff'");
    assert_eq!(sql(&bytes, MySql), "X'01ff'");
    assert_eq!(sql(&bytes, Sqlite), "X'01ff'");
    assert_eq!(sql(&Value::Bytes(Box::new([])), Sqlite), "X''");
    assert_eq!(sql(&Value::Bytes(Box::new([])), Postgres), "'\\x'");

    assert_eq!(sql(&Value::Float(f64::NAN), Postgres), "'NaN'");
    assert_eq!(sql(&Value::Float(f64::INFINITY), Postgres), "'Infinity'");
    assert_eq!(sql(&Value::Float(f64::INFINITY), Sqlite), "9e999");
    assert_eq!(sql(&Value::Float(f64::NEG_INFINITY), Sqlite), "-9e999");
    assert_eq!(sql(&Value::Float(f64::NAN), Sqlite), "NULL");
    // 타입 없는 SQLite 열에 넣어도 실수로 남게 소수점을 둔다.
    assert_eq!(sql(&Value::Float(2.0), Sqlite), "2.0");
    assert_eq!(sql(&Value::Float(-0.0), Sqlite), "-0.0");
    assert_eq!(sql(&Value::Float(1e300), Sqlite), "1e+300");
    assert_eq!(sql(&Value::Float(2.0), Postgres), "2");

    let utc = TimestampTz::from_utc(date(2026, 12, 13), time(1, 0)).unwrap();
    assert_eq!(
        sql(&Value::TimestampTz(utc), Postgres),
        "'2026-12-13 10:00:00+09'"
    );

    // MySQL 서버의 0000년(천문 연도 0년)은 0000으로 쓴다. 기원전 표기는 MySQL 서버가 0001년으로 읽는다.
    let year_zero = Value::Date(date(0, 1, 1));
    assert_eq!(sql(&year_zero, MySql), "'0000-01-01'");
    assert_eq!(sql(&year_zero, Postgres), "'0001-01-01 BC'");
    let midnight = Value::Timestamp(Timestamp::new(date(0, 3, 1), time(0, 0)).unwrap());
    assert_eq!(sql(&midnight, MySql), "'0000-03-01 00:00:00'");
    assert_eq!(sql(&Value::Date(date(-1, 1, 1)), MySql), "'0002-01-01 BC'");
}

/// SQL Server 리터럴(#76). 날짜와 시각은 서버의 언어 설정과 상관없이 읽히는 꼴이어야 한다.
#[test]
fn sqlserver_literals() {
    let ms = |value: &Value| sql(value, SqlDialect::SqlServer);
    assert_eq!(ms(&Value::Null), "NULL");
    assert_eq!(ms(&Value::Bool(true)), "1");
    assert_eq!(ms(&Value::Bool(false)), "0");
    assert_eq!(ms(&Value::Decimal("-0.50".into())), "-0.50");
    assert_eq!(ms(&text("it's 한글\\")), "N'it''s 한글\\'");
    // 서버가 `\`와 바로 뒤의 줄바꿈을 지우지 않게 쓴다.
    assert_eq!(ms(&text("가\\\n")), "CAST(0x00ac5c000a00 AS nvarchar(max))");
    assert!(ms(&text("a\\\r\n")).starts_with("CAST(0x"));
    assert_eq!(ms(&text("a\\ \n\\\rb")), "N'a\\ \n\\\rb'");
    assert_eq!(ms(&Value::Bytes(Box::new([1, 255]))), "0x01ff");
    assert_eq!(ms(&Value::Bytes(Box::new([]))), "0x");
    assert_eq!(ms(&Value::Date(date(2026, 12, 13))), "N'2026-12-13'");
    let local = Timestamp::new(date(2026, 12, 13), time(1, 5)).unwrap();
    assert_eq!(ms(&Value::Timestamp(local)), "N'2026-12-13T01:05:00'");
    let utc = TimestampTz::from_utc(date(2026, 12, 13), time(1, 0)).unwrap();
    assert_eq!(ms(&Value::TimestampTz(utc)), "N'2026-12-13T10:00:00+09:00'");
    assert_eq!(
        ms(&Value::TimestampTz(utc.with_offset_minutes(-210))),
        "N'2026-12-12T21:30:00-03:30'"
    );
    let tick = Time::from_ticks(time(1, 0).ticks() + 1).unwrap();
    assert_eq!(ms(&Value::Time(tick)), "N'01:00:00.0000001'");
    // 다른 DB에서 온 나노초는 이 DB가 읽는 자리까지만 쓴다.
    let nanos = Time::from_nanos(tick.nanos() + 89).unwrap();
    assert_eq!(ms(&Value::Time(nanos)), "N'01:00:00.0000001'");
    let utc = TimestampTz::from_utc(date(2026, 12, 13), nanos).unwrap();
    assert_eq!(
        ms(&Value::TimestampTz(utc)),
        "N'2026-12-13T10:00:00.0000001+09:00'"
    );
}

/// ClickHouse 리터럴(#185). 시점은 열이나 서버의 시간대와 상관없이 같은 시점이어야 한다.
#[test]
fn clickhouse_literals() {
    let ch = |value: &Value| sql(value, SqlDialect::ClickHouse);
    assert_eq!(ch(&Value::Null), "NULL");
    assert_eq!(ch(&Value::Bool(true)), "TRUE");
    assert_eq!(ch(&Value::Int(-42)), "-42");
    assert_eq!(ch(&Value::Float(0.1)), "0.1");
    assert_eq!(ch(&Value::Float(f64::NAN)), "nan");
    assert_eq!(ch(&Value::Float(f64::INFINITY)), "inf");
    assert_eq!(ch(&Value::Float(f64::NEG_INFINITY)), "-inf");
    assert_eq!(ch(&text("it's\\\n\0")), "'it''s\\\\\n\\0'");
    assert_eq!(ch(&Value::Bytes(Box::new([1, 255]))), "x'01ff'");
    assert_eq!(ch(&Value::Bytes(Box::new([]))), "x''");
    assert_eq!(ch(&Value::Date(date(2026, 12, 13))), "'2026-12-13'");
    let local = Timestamp::new(date(2026, 12, 13), time(1, 5)).unwrap();
    assert_eq!(ch(&Value::Timestamp(local)), "'2026-12-13 01:05:00'");
    let utc = TimestampTz::from_utc(date(2026, 12, 13), time(1, 0)).unwrap();
    for at in [utc, utc.with_offset_minutes(540)] {
        assert_eq!(
            ch(&Value::TimestampTz(at)),
            "toDateTime('2026-12-13 01:00:00', 'UTC')"
        );
    }
    // `DateTime`에 담지 못하는 시점이다.
    for (year, sql) in [
        (1969, "toDateTime64('1969-12-13 01:00:00', 0, 'UTC')"),
        (2107, "toDateTime64('2107-12-13 01:00:00', 0, 'UTC')"),
    ] {
        let utc = TimestampTz::from_utc(date(year, 12, 13), time(1, 0)).unwrap();
        assert_eq!(ch(&Value::TimestampTz(utc)), sql);
    }
    let micro = Time::from_micros(5_400_000_001).unwrap();
    let utc = TimestampTz::from_utc(date(2026, 12, 13), micro).unwrap();
    assert_eq!(
        ch(&Value::TimestampTz(utc)),
        "toDateTime64('2026-12-13 01:30:00.000001', 6, 'UTC')"
    );
    let nano = Time::from_nanos(5_400_000_000_001).unwrap();
    let utc = TimestampTz::from_utc(date(2026, 12, 13), nano).unwrap();
    assert_eq!(
        ch(&Value::TimestampTz(utc)),
        "toDateTime64('2026-12-13 01:30:00.000000001', 9, 'UTC')"
    );
}

/// DuckDB 리터럴(#186). 백슬래시는 보통 글자이고, 기원전은 연도 바로 뒤가 아니라 날짜 뒤에 적는다.
#[test]
fn duckdb_literals() {
    let duck = |value: &Value| sql(value, SqlDialect::DuckDb);
    assert_eq!(duck(&Value::Null), "NULL");
    assert_eq!(duck(&Value::Bool(true)), "TRUE");
    assert_eq!(duck(&Value::Float(0.1)), "0.1");
    assert_eq!(duck(&text("it's\\\n")), "'it''s\\\n'");
    assert_eq!(duck(&Value::Bytes(Box::new([1, 255]))), "X'01ff'");
    assert_eq!(duck(&Value::Bytes(Box::new([]))), "X''");
    assert_eq!(duck(&Value::Date(date(2026, 12, 13))), "'2026-12-13'");
    let local = Timestamp::new(date(2026, 12, 13), time(1, 5)).unwrap();
    assert_eq!(duck(&Value::Timestamp(local)), "'2026-12-13 01:05:00'");
    let utc = TimestampTz::from_utc(date(2026, 12, 13), time(1, 0)).unwrap();
    assert_eq!(duck(&Value::TimestampTz(utc)), "'2026-12-13 10:00:00+09'");
    // 기원전 44년은 -43년이다.
    let ides = date(-43, 3, 15);
    assert_eq!(duck(&Value::Date(ides)), "'0044-03-15 (BC)'");
    let at = Timestamp::new(ides, time(10, 0)).unwrap();
    assert_eq!(duck(&Value::Timestamp(at)), "'0044-03-15 (BC) 10:00:00'");
}

/// `MySQL`의 `TIMESTAMP`에는 세션의 시간대와 상관없이 같은 시점이 들어가야 한다.
#[test]
fn mysql_instants_do_not_depend_on_the_session() {
    let time = Time::from_micros(5_400_000_001).unwrap();
    let utc = TimestampTz::from_utc(date(2026, 12, 13), time).unwrap();
    for at in [utc, utc.with_offset_minutes(540)] {
        assert_eq!(
            sql(&Value::TimestampTz(at), SqlDialect::MySql),
            "FROM_UNIXTIME(1797125400.000001)"
        );
    }
}

#[test]
fn insert_prefix_quotes_column_names_only() {
    assert_eq!(
        insert_prefix("public.t", ["a", "select", "Mixed"], SqlDialect::Postgres),
        "INSERT INTO public.t (a, \"select\", \"Mixed\") VALUES ("
    );
    assert_eq!(
        insert_prefix("`t`", ["a b", "id"], SqlDialect::MySql),
        "INSERT INTO `t` (`a b`, id) VALUES ("
    );
}

#[test]
fn source_relation_reads_single_relation() {
    use SqlDialect::{MySql, Postgres, Sqlite};

    assert_eq!(
        source_relation("SELECT * FROM public.users u WHERE id > 1", Postgres),
        Some("public.users")
    );
    assert_eq!(
        source_relation("select a from \"My T\"", Postgres),
        Some("\"My T\"")
    );
    assert_eq!(
        source_relation("SELECT * FROM `db`.`t` AS x ORDER BY 1", MySql),
        Some("`db`.`t`")
    );
    assert_eq!(source_relation("TABLE t", Postgres), Some("t"));
    assert_eq!(source_relation("SELECT * FROM t;", Sqlite), Some("t"));
    assert_eq!(
        source_relation("SELECT * FROM t WHERE id IN (SELECT id FROM u)", Postgres),
        Some("t")
    );
    assert_eq!(
        source_relation("-- 주석\nSELECT * FROM t LIMIT 5", Postgres),
        Some("t")
    );

    let clickhouse = |sql| source_relation(sql, SqlDialect::ClickHouse);
    for sql in [
        "SELECT * FROM db.t FINAL",
        "SELECT * FROM db.t AS x FINAL PREWHERE a = 1",
        "SELECT * FROM db.t SAMPLE 0.1 SETTINGS max_threads = 1",
        "SELECT * FROM db.t FORMAT CSV",
    ] {
        assert_eq!(clickhouse(sql), Some("db.t"), "{sql}");
    }
    for sql in [
        "SELECT * FROM t ARRAY JOIN a",
        "SELECT * FROM t ANY LEFT JOIN u USING (a)",
        "SELECT * FROM t x GLOBAL JOIN u USING (a)",
        "SELECT * FROM numbers(3)",
    ] {
        assert_eq!(clickhouse(sql), None, "{sql}");
    }

    for none in [
        "SELECT * FROM a JOIN b ON true",
        "SELECT * FROM a x JOIN b y ON true",
        "SELECT * FROM a, b",
        "SELECT * FROM (SELECT 1) s",
        "SELECT * FROM generate_series(1, 3)",
        "SELECT 1 UNION SELECT a FROM t",
        "SELECT a FROM t UNION SELECT 1",
        "WITH x AS (SELECT 1) SELECT * FROM x",
        "VALUES (1)",
        "SELECT 1",
        "SELECT * FROM t; SELECT 2",
        "DELETE FROM t",
        "SELECT * INTO u FROM t",
    ] {
        assert_eq!(source_relation(none, Postgres), None, "{none}");
    }
}

fn cell(value: &Value) -> (String, XlsxCell) {
    let mut out = String::new();
    let written = write_xlsx_cell(&mut out, "A", 2, value, &SEOUL);
    (out, written)
}

fn text_cell(inner: &str) -> String {
    format!("<c r=\"A2\" t=\"inlineStr\"><is><t>{inner}</t></is></c>")
}

#[test]
fn xlsx_column_names() {
    let names: Vec<String> = [0, 25, 26, 51, 701, 702, 16_383]
        .into_iter()
        .map(xlsx_column_name)
        .collect();
    assert_eq!(names, ["A", "Z", "AA", "AZ", "ZZ", "AAA", "XFD"]);
}

#[test]
fn xlsx_numbers_keep_their_digits() {
    let mut out = String::new();
    write_xlsx_cell(&mut out, "B", 3, &Value::Int(42), &SEOUL);
    assert_eq!(out, "<c r=\"B3\"><v>42</v></c>");

    assert_eq!(
        cell(&Value::Int(1_234_567_890_123_456)).0,
        text_cell("1234567890123456")
    );
    assert_eq!(
        cell(&Value::Int(1_000_000_000_000_000_000)).0,
        "<c r=\"A2\"><v>1000000000000000000</v></c>"
    );
    assert_eq!(
        cell(&Value::Decimal("0.000123".into())).0,
        "<c r=\"A2\"><v>0.000123</v></c>"
    );
    assert_eq!(
        cell(&Value::Decimal("12.3456789012345678".into())).0,
        text_cell("12.3456789012345678")
    );
    assert_eq!(cell(&Value::Decimal("NaN".into())).0, text_cell("NaN"));
    assert_eq!(cell(&Value::Float(1.5)).0, "<c r=\"A2\"><v>1.5</v></c>");
    assert_eq!(cell(&Value::Float(f64::INFINITY)).0, text_cell("Infinity"));
    assert_eq!(
        cell(&Value::Bool(true)).0,
        "<c r=\"A2\" t=\"b\"><v>1</v></c>"
    );
    assert_eq!(cell(&Value::Null), (String::new(), XlsxCell::Empty));
}

#[test]
fn xlsx_dates_are_serial_numbers() {
    assert_eq!(
        cell(&Value::Date(date(2026, 12, 13))).0,
        "<c r=\"A2\" s=\"2\"><v>46369</v></c>"
    );
    assert_eq!(
        cell(&Value::Date(date(1900, 3, 1))).0,
        "<c r=\"A2\" s=\"2\"><v>61</v></c>"
    );
    assert_eq!(
        cell(&Value::Date(date(1900, 2, 28))).0,
        text_cell("1900-02-28")
    );
    let noon = Timestamp::new(date(2026, 12, 13), time(12, 0)).unwrap();
    assert_eq!(
        cell(&Value::Timestamp(noon)).0,
        "<c r=\"A2\" s=\"3\"><v>46369.5</v></c>"
    );
    // UTC 03:00은 서울 12:00이다.
    let utc = TimestampTz::from_utc(date(2026, 12, 13), time(3, 0)).unwrap();
    assert_eq!(
        cell(&Value::TimestampTz(utc)).0,
        "<c r=\"A2\" s=\"3\"><v>46369.5</v></c>"
    );
    assert_eq!(
        cell(&Value::Time(time(6, 0))).0,
        "<c r=\"A2\" s=\"4\"><v>0.25</v></c>"
    );
    // 값마다 오프셋이 다르면(SQL Server `datetimeoffset`) 일련번호로는 어느 시점인지 알 수 없다.
    assert_eq!(
        cell(&Value::TimestampTz(utc.with_offset_minutes(0))).0,
        text_cell("2026-12-13 03:00:00+00")
    );
    let end_of_day = Time::from_micros(86_400_000_000).unwrap();
    assert_eq!(cell(&Value::Time(end_of_day)).0, text_cell("24:00:00"));

    // 엑셀은 초로 반올림해 보이므로 9999-12-31 23:59:59.5부터는 10000년(`####`)이 된다. 그 시각은 글자로 쓴다.
    let last_second = Timestamp::new(
        date(9999, 12, 31),
        Time::from_hms_micro(23, 59, 59, 0).unwrap(),
    )
    .unwrap();
    assert!(
        cell(&Value::Timestamp(last_second))
            .0
            .contains("<v>2958465.99998")
    );
    let last_micro = Timestamp::new(
        date(9999, 12, 31),
        Time::from_micros(86_400_000_000 - 1).unwrap(),
    )
    .unwrap();
    assert_eq!(
        cell(&Value::Timestamp(last_micro)).0,
        text_cell("9999-12-31 23:59:59.999999")
    );
}

#[test]
fn xlsx_text_is_escaped() {
    assert_eq!(cell(&text("<&>")).0, text_cell("&lt;&amp;&gt;"));
    assert_eq!(
        cell(&text("a\u{1}b\rc\td")).0,
        text_cell("a_x0001_b_x000D_c\td")
    );
    assert_eq!(cell(&text("_x0041_")).0, text_cell("_x005F_x0041_"));
    assert_eq!(cell(&text("_x41_")).0, text_cell("_x41_"));
    assert_eq!(
        cell(&text(" a")).0,
        "<c r=\"A2\" t=\"inlineStr\"><is><t xml:space=\"preserve\"> a</t></is></c>"
    );
    assert_eq!(
        cell(&text("a\n")).0,
        "<c r=\"A2\" t=\"inlineStr\"><is><t xml:space=\"preserve\">a\n</t></is></c>"
    );

    let mut header = String::new();
    write_xlsx_header(&mut header, "C", "이름");
    assert_eq!(
        header,
        "<c r=\"C1\" s=\"1\" t=\"inlineStr\"><is><t>이름</t></is></c>"
    );
}

#[test]
fn xlsx_long_text_is_cut_at_cell_limit() {
    let fits = "a".repeat(32_767);
    assert_eq!(cell(&text(&fits)), (text_cell(&fits), XlsxCell::Written));

    let long = "a".repeat(32_768);
    assert_eq!(cell(&text(&long)), (text_cell(&fits), XlsxCell::Cut));

    // 이모지는 UTF-16 둘이다. 한도를 넘는 글자는 통째로 뺀다.
    let emoji = format!("{}😀", "a".repeat(32_766));
    assert_eq!(
        cell(&text(&emoji)),
        (text_cell(&"a".repeat(32_766)), XlsxCell::Cut)
    );
}

#[test]
fn xlsx_workbook_lists_sheets_and_styles() {
    let workbook = xlsx_workbook(&["결과".to_owned(), "결과 2".to_owned()]);
    assert!(
        workbook.contains(
            "<sheets><sheet name=\"결과\" sheetId=\"1\" r:id=\"rId1\"/>\
             <sheet name=\"결과 2\" sheetId=\"2\" r:id=\"rId2\"/></sheets>"
        ),
        "{workbook}"
    );
    let rels = xlsx_workbook_rels(2);
    assert!(rels.contains("Id=\"rId2\""), "{rels}");
    assert!(rels.contains("Target=\"worksheets/sheet2.xml\""), "{rels}");
    assert!(
        rels.contains("Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\""),
        "{rels}"
    );
}
