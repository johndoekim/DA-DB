use crate::result::ColumnKind;
use crate::sql_check::SqlDialect;
use crate::value::{Date, FixedOffset, Time, TimeTz, Timestamp, TimestampTz, Value};

use super::{EditValueError, edit_kind, edit_text, edit_value};

fn date(year: i32, month: u32, day: u32) -> Date {
    Date::from_ymd(year, month, day).unwrap()
}

fn time(hour: u32, minute: u32, second: u32, micro: u32) -> Time {
    Time::from_hms_micro(hour, minute, second, micro).unwrap()
}

/// 종류마다 대표 값. 화면 꼴의 경계(기원전, 24:00:00, 분·초가 있는 오프셋, 특수 실수, 제어 문자가 든 글)를 넣는다.
fn samples() -> Vec<(ColumnKind, Value)> {
    vec![
        (ColumnKind::Bool, Value::Bool(true)),
        (ColumnKind::Bool, Value::Bool(false)),
        (ColumnKind::Int, Value::Int(i64::MIN)),
        (ColumnKind::Int, Value::Int(42)),
        (ColumnKind::Float, Value::Float(0.1)),
        (ColumnKind::Float, Value::Float(-1.5e-19)),
        (ColumnKind::Float, Value::Float(6.02e23)),
        (ColumnKind::Float, Value::Float(f64::INFINITY)),
        (ColumnKind::Float, Value::Float(f64::NEG_INFINITY)),
        (ColumnKind::Decimal, Value::Decimal("-12.50".into())),
        (ColumnKind::Decimal, Value::Decimal("NaN".into())),
        (ColumnKind::Text, Value::Text(String::new().into())),
        (
            ColumnKind::Text,
            Value::Text("  앞뒤 공백\t탭\n줄\r\n".into()),
        ),
        (
            ColumnKind::Json,
            Value::Json("{\n  \"a\": [1, 2]\n}".into()),
        ),
        (ColumnKind::Bytes, Value::Bytes(Box::new([]))),
        (
            ColumnKind::Bytes,
            Value::Bytes(Box::new([0x00, 0xab, 0xff])),
        ),
        (
            ColumnKind::Uuid,
            Value::Uuid([
                0x12, 0x3e, 0x45, 0x67, 0xe8, 0x9b, 0x12, 0xd3, 0xa4, 0x56, 0x42, 0x66, 0x14, 0x17,
                0x40, 0x00,
            ]),
        ),
        (ColumnKind::Date, Value::Date(date(2026, 2, 28))),
        (ColumnKind::Date, Value::Date(date(-43, 3, 15))),
        (ColumnKind::Date, Value::Date(date(12_345, 1, 1))),
        (ColumnKind::Time, Value::Time(time(0, 0, 0, 0))),
        (ColumnKind::Time, Value::Time(time(13, 45, 30, 120_000))),
        (
            ColumnKind::Time,
            Value::Time(Time::from_micros(86_400_000_000).unwrap()),
        ),
        (
            ColumnKind::Timestamp,
            Value::Timestamp(Timestamp::new(date(2026, 11, 21), time(11, 2, 53, 123_456)).unwrap()),
        ),
        (
            ColumnKind::Timestamp,
            Value::Timestamp(Timestamp::new(date(-43, 3, 15), time(12, 0, 0, 1)).unwrap()),
        ),
        (
            ColumnKind::TimestampTz,
            Value::TimestampTz(
                TimestampTz::from_utc(date(2026, 11, 21), time(2, 2, 53, 5)).unwrap(),
            ),
        ),
        (
            ColumnKind::TimestampTz,
            Value::TimestampTz(
                TimestampTz::from_utc(date(-43, 3, 15), time(23, 30, 0, 0)).unwrap(),
            ),
        ),
        (
            ColumnKind::TimeTz,
            Value::TimeTz(TimeTz::new(time(23, 59, 59, 500_000), -(3 * 3600 + 30 * 60)).unwrap()),
        ),
        (
            ColumnKind::TimeTz,
            Value::TimeTz(TimeTz::new(time(12, 0, 0, 0), 19 * 60 + 32).unwrap()),
        ),
    ]
}

#[test]
fn edit_text_reads_back_to_same_value() {
    // 오프셋 셋: 시만, 분까지, 초까지(LMT).
    let zones = [
        FixedOffset::from_seconds(9 * 3600),
        FixedOffset::from_seconds(5 * 3600 + 30 * 60),
        FixedOffset::from_seconds(-(19 * 60 + 32)),
    ];
    for zone in zones {
        for (kind, value) in samples() {
            let text = edit_text(&value, &zone);
            let back = edit_value(&text, kind, SqlDialect::Postgres);
            assert_eq!(back, Ok(value.clone()), "{kind:?} {text:?}");
        }
    }
}

#[test]
fn nan_reads_back_to_nan() {
    let text = edit_text(&Value::Float(f64::NAN), &FixedOffset::UTC);
    assert!(
        matches!(edit_value(&text, ColumnKind::Float, SqlDialect::Postgres), Ok(Value::Float(x)) if x.is_nan())
    );
}

#[test]
fn null_edit_text_is_empty() {
    assert_eq!(edit_text(&Value::Null, &FixedOffset::UTC), "");
}

#[test]
fn edit_value_rejects_bad_text() {
    let cases = [
        ("abc", ColumnKind::Int, EditValueError::Int),
        ("9223372036854775808", ColumnKind::Int, EditValueError::Int),
        ("", ColumnKind::Int, EditValueError::Empty),
        ("   ", ColumnKind::Date, EditValueError::Empty),
        ("", ColumnKind::Json, EditValueError::Empty),
        ("", ColumnKind::Interval, EditValueError::Empty),
        ("yes", ColumnKind::Bool, EditValueError::Bool),
        ("1.2.3", ColumnKind::Float, EditValueError::Float),
        ("1e5", ColumnKind::Decimal, EditValueError::Decimal),
        ("12", ColumnKind::Bytes, EditValueError::Bytes),
        ("\\xabc", ColumnKind::Bytes, EditValueError::Bytes),
        ("\\xzz", ColumnKind::Bytes, EditValueError::Bytes),
        (
            "123e4567-e89b-12d3-a456",
            ColumnKind::Uuid,
            EditValueError::Uuid,
        ),
        (
            "123e4567e89b-12d3-a456-426614174000",
            ColumnKind::Uuid,
            EditValueError::Uuid,
        ),
        ("2026-02-30", ColumnKind::Date, EditValueError::Date),
        ("26-02-03", ColumnKind::Date, EditValueError::Date),
        ("0000-01-01 BC", ColumnKind::Date, EditValueError::Date),
        ("24:00:01", ColumnKind::Time, EditValueError::Time),
        ("12:00:00.1234567", ColumnKind::Time, EditValueError::Time),
        ("12:00", ColumnKind::Time, EditValueError::Time),
        (
            "2026-01-01",
            ColumnKind::Timestamp,
            EditValueError::Timestamp,
        ),
        (
            "2026-01-01 12:00:00",
            ColumnKind::TimestampTz,
            EditValueError::TimestampTz,
        ),
        (
            "2026-01-01 12:00:00+9",
            ColumnKind::TimestampTz,
            EditValueError::TimestampTz,
        ),
        (
            "2026-01-01 12:00:00+09:60",
            ColumnKind::TimestampTz,
            EditValueError::TimestampTz,
        ),
        ("12:00:00", ColumnKind::TimeTz, EditValueError::TimeTz),
        ("12:00:00+16", ColumnKind::TimeTz, EditValueError::TimeTz),
    ];
    for (text, kind, error) in cases {
        assert_eq!(
            edit_value(text, kind, SqlDialect::Postgres),
            Err(error),
            "{text:?} {kind:?}"
        );
    }
}

/// SQL Server의 시각은 7자리 소수 초와 값마다 다른 오프셋을 담는다(#76). 고치지 않은 글은 같은 값으로 돌아온다.
#[test]
fn sqlserver_times_read_back_to_same_value() {
    let at = Time::from_ticks(time(12, 34, 56, 123_456).ticks() + 7).unwrap();
    let day = date(2026, 12, 19);
    let instant = TimestampTz::from_utc(day, at).unwrap();
    for (kind, value, shown) in [
        (ColumnKind::Time, Value::Time(at), "12:34:56.1234567"),
        (
            ColumnKind::Timestamp,
            Value::Timestamp(Timestamp::new(day, at).unwrap()),
            "2026-12-19 12:34:56.1234567",
        ),
        (
            ColumnKind::TimestampTz,
            Value::TimestampTz(instant.with_offset_minutes(330)),
            "2026-12-19 18:04:56.1234567+05:30",
        ),
        (
            ColumnKind::TimestampTz,
            Value::TimestampTz(instant.with_offset_minutes(0)),
            "2026-12-19 12:34:56.1234567+00",
        ),
    ] {
        let text = edit_text(&value, &FixedOffset::from_seconds(9 * 3600));
        assert_eq!(text, shown);
        assert_eq!(
            edit_value(&text, kind, SqlDialect::SqlServer),
            Ok(value),
            "{text}"
        );
    }
    for (text, kind, error) in [
        ("12:00:00.12345678", ColumnKind::Time, EditValueError::Time),
        (
            "2026-12-19 12:00:00+00:19:32",
            ColumnKind::TimestampTz,
            EditValueError::TimestampTz,
        ),
    ] {
        assert_eq!(edit_value(text, kind, SqlDialect::SqlServer), Err(error));
    }
}

/// `ClickHouse`의 시각은 나노초까지 담는다(#185).
#[test]
fn clickhouse_times_read_nanoseconds() {
    let read = |text| edit_value(text, ColumnKind::Time, SqlDialect::ClickHouse);
    assert_eq!(
        read("12:34:56.123456789"),
        Ok(Value::Time(Time::from_nanos(45_296_123_456_789).unwrap()))
    );
    assert_eq!(read("12:34:56.1234567890"), Err(EditValueError::Time));
}

#[test]
fn edit_value_error_text_says_what_to_write() {
    assert_eq!(
        EditValueError::Empty.to_string(),
        "이 열에는 빈 값을 쓸 수 없습니다. NULL로 바꾸려면 메뉴의 `NULL로 바꾸기`를 쓰세요"
    );
    assert_eq!(
        EditValueError::TimestampTz.to_string(),
        "시간대가 있는 날짜와 시각은 끝에 오프셋을 붙이세요(YYYY-MM-DD HH:MM:SS+09)"
    );
}

#[test]
fn edit_value_accepts_loose_forms() {
    let utc = |date, time| TimestampTz::from_utc(date, time).unwrap();
    let cases = [
        ("T", ColumnKind::Bool, Value::Bool(true)),
        ("False", ColumnKind::Bool, Value::Bool(false)),
        ("  -7 ", ColumnKind::Int, Value::Int(-7)),
        ("+.5", ColumnKind::Decimal, Value::Decimal("+.5".into())),
        ("\\XAB", ColumnKind::Bytes, Value::Bytes(Box::new([0xab]))),
        (
            "123E4567E89B12D3A456426614174000",
            ColumnKind::Uuid,
            Value::Uuid([
                0x12, 0x3e, 0x45, 0x67, 0xe8, 0x9b, 0x12, 0xd3, 0xa4, 0x56, 0x42, 0x66, 0x14, 0x17,
                0x40, 0x00,
            ]),
        ),
        (
            "0044-03-15 bc",
            ColumnKind::Date,
            Value::Date(date(-43, 3, 15)),
        ),
        (
            "13:45:30.5",
            ColumnKind::Time,
            Value::Time(time(13, 45, 30, 500_000)),
        ),
        (
            "2026-11-21 11:02:53.000001+09",
            ColumnKind::TimestampTz,
            Value::TimestampTz(utc(date(2026, 11, 21), time(2, 2, 53, 1))),
        ),
        (
            "2026-01-01 00:00:00-00:30",
            ColumnKind::TimestampTz,
            Value::TimestampTz(utc(date(2026, 1, 1), time(0, 30, 0, 0))),
        ),
    ];
    for (text, kind, value) in cases {
        assert_eq!(
            edit_value(text, kind, SqlDialect::Postgres),
            Ok(value),
            "{text:?} {kind:?}"
        );
    }
}

#[test]
fn edit_value_keeps_other_kinds_as_text() {
    let cases = [
        (" 1 day 02:00:00 ", ColumnKind::Interval, "1 day 02:00:00"),
        ("10.0.0.1/8", ColumnKind::Inet, "10.0.0.1/8"),
        ("{1,2}", ColumnKind::Array, "{1,2}"),
        ("[1,5)", ColumnKind::Range, "[1,5)"),
        ("{[1,2)}", ColumnKind::Multirange, "{[1,2)}"),
        ("(1,x)", ColumnKind::Composite, "(1,x)"),
        ("", ColumnKind::Other, ""),
        (" happy ", ColumnKind::Other, " happy "),
    ];
    for (text, kind, kept) in cases {
        assert_eq!(
            edit_value(text, kind, SqlDialect::Postgres),
            Ok(Value::Other(kept.into())),
            "{kind:?}"
        );
    }
}

#[test]
fn text_kinds_keep_spaces() {
    assert_eq!(
        edit_value(" a ", ColumnKind::Text, SqlDialect::Postgres),
        Ok(Value::Text(" a ".into()))
    );
    assert_eq!(
        edit_value(" [1] ", ColumnKind::Json, SqlDialect::Postgres),
        Ok(Value::Json(" [1] ".into()))
    );
}

#[test]
fn edit_kind_follows_cell_value() {
    assert_eq!(
        edit_kind(&Value::Float(2.5), ColumnKind::Int),
        ColumnKind::Float
    );
    assert_eq!(
        edit_kind(&Value::Text("x".into()), ColumnKind::Int),
        ColumnKind::Text
    );
    assert_eq!(
        edit_kind(&Value::Other("infinity".into()), ColumnKind::Date),
        ColumnKind::Other
    );
    assert_eq!(edit_kind(&Value::Null, ColumnKind::Date), ColumnKind::Date);
}

#[test]
fn sqlite_keeps_unreadable_text_as_text() {
    assert_eq!(
        edit_value("2.5", ColumnKind::Int, SqlDialect::Sqlite),
        Ok(Value::Text("2.5".into()))
    );
    assert_eq!(
        edit_value("7", ColumnKind::Int, SqlDialect::Sqlite),
        Ok(Value::Int(7))
    );
    assert_eq!(
        edit_value(" ", ColumnKind::Int, SqlDialect::Sqlite),
        Err(EditValueError::Empty)
    );
    for dialect in [SqlDialect::Postgres, SqlDialect::MySql] {
        assert_eq!(
            edit_value("2.5", ColumnKind::Int, dialect),
            Err(EditValueError::Int)
        );
    }
}
