//! `COPY … TO STDOUT` 읽기 테스트(#82). 기대값은 모두 손으로 적은 값이다.

use super::{
    ClientCopy, SqlDialect, client_copy, copy_layout, copy_source_query, is_read_only_sql,
};
use crate::copy_out::{CopyFormat, CopyLayout, CopyOptions};

const PG: SqlDialect = SqlDialect::Postgres;
const MY: SqlDialect = SqlDialect::MySql;
const LITE: SqlDialect = SqlDialect::Sqlite;

fn text_options() -> CopyOptions {
    CopyOptions::defaults(CopyFormat::Text)
}

fn csv_options() -> CopyOptions {
    CopyOptions::defaults(CopyFormat::Csv)
}

#[test]
fn copy_layout_reads_defaults_and_old_syntax() {
    let cases = [
        ("COPY t TO STDOUT", text_options()),
        ("copy t to stdout;", text_options()),
        (
            "COPY t TO STDOUT WITH CSV HEADER",
            CopyOptions {
                header: true,
                ..csv_options()
            },
        ),
        (
            "COPY t TO STDOUT DELIMITER AS '|' NULL AS 'nil'",
            CopyOptions {
                delimiter: b'|',
                null: "nil".to_owned(),
                ..text_options()
            },
        ),
        (
            "COPY t TO STDOUT CSV QUOTE AS '*'",
            CopyOptions {
                quote: b'*',
                escape: b'*',
                ..csv_options()
            },
        ),
        (
            "COPY t TO STDOUT WITH CSV FORCE QUOTE a, b HEADER ESCAPE '\\'",
            CopyOptions {
                header: true,
                escape: b'\\',
                ..csv_options()
            },
        ),
        ("COPY t TO STDOUT CSV FORCE QUOTE *", csv_options()),
    ];
    for (sql, options) in cases {
        assert_eq!(
            copy_layout(sql),
            Some(CopyLayout::Columns(options)),
            "{sql}"
        );
    }
}

#[test]
fn copy_layout_reads_option_list() {
    let cases = [
        (
            "COPY t TO STDOUT (FORMAT csv, HEADER true, DELIMITER ';', NULL 'x', QUOTE '''', ESCAPE E'\\\\')",
            CopyOptions {
                delimiter: b';',
                null: "x".to_owned(),
                header: true,
                quote: b'\'',
                escape: b'\\',
                ..csv_options()
            },
        ),
        (
            "copy (select 1) to stdout with (format 'text', null '')",
            CopyOptions {
                null: String::new(),
                ..text_options()
            },
        ),
        (
            "COPY t TO STDOUT (DELIMITER E'\\t', HEADER)",
            CopyOptions {
                header: true,
                ..text_options()
            },
        ),
        ("COPY t TO STDOUT (HEADER off)", text_options()),
        (
            "COPY t TO STDOUT (FORMAT CSV, HEADER 1, NULL $$-$$)",
            CopyOptions {
                header: true,
                null: "-".to_owned(),
                ..csv_options()
            },
        ),
        (
            "COPY t TO STDOUT (FORMAT csv, FORCE_QUOTE (a, b), ENCODING 'UTF8')",
            csv_options(),
        ),
        (
            "COPY t TO STDOUT (FORMAT csv, QUOTE '|')",
            CopyOptions {
                quote: b'|',
                escape: b'|',
                ..csv_options()
            },
        ),
    ];
    for (sql, options) in cases {
        assert_eq!(
            copy_layout(sql),
            Some(CopyLayout::Columns(options)),
            "{sql}"
        );
    }
}

#[test]
fn copy_layout_finds_binary() {
    for sql in [
        "COPY t TO STDOUT (FORMAT binary)",
        "COPY t TO STDOUT WITH (FORMAT 'BINARY')",
        "COPY BINARY t TO STDOUT",
        "COPY t TO STDOUT WITH BINARY",
    ] {
        assert_eq!(copy_layout(sql), Some(CopyLayout::Binary), "{sql}");
        assert_eq!(
            client_copy(sql, PG),
            Some(ClientCopy::BinaryToStdout),
            "{sql}"
        );
    }
}

#[test]
fn copy_layout_refuses_other_encodings() {
    // 서버는 `ENCODING`으로 바꿔 보낸다. UTF8이면(이름 쓰는 방법이 여럿) 그대로 나눈다.
    for sql in [
        "COPY t TO STDOUT (ENCODING 'utf-8')",
        "COPY t TO STDOUT (ENCODING UTF8)",
        "COPY t TO STDOUT (FORMAT csv, ENCODING 'Unicode')",
    ] {
        assert!(
            matches!(copy_layout(sql), Some(CopyLayout::Columns(_))),
            "{sql}"
        );
        assert_eq!(client_copy(sql, PG), Some(ClientCopy::ToStdout), "{sql}");
    }
    for sql in [
        "COPY t TO STDOUT (ENCODING 'EUC_KR')",
        "COPY t TO STDOUT WITH (FORMAT csv, HEADER, ENCODING 'SJIS')",
        "COPY (SELECT 1) TO STDOUT (ENCODING latin1)",
    ] {
        assert_eq!(copy_layout(sql), Some(CopyLayout::OtherEncoding), "{sql}");
        assert_eq!(
            client_copy(sql, PG),
            Some(ClientCopy::OtherEncodingToStdout),
            "{sql}"
        );
    }
    // binary가 먼저다. 값이 없는 `ENCODING`은 읽지 못한 선택지다.
    assert_eq!(
        copy_layout("COPY t TO STDOUT (FORMAT binary, ENCODING 'SJIS')"),
        Some(CopyLayout::Binary)
    );
    assert_eq!(
        copy_layout("COPY t TO STDOUT (ENCODING)"),
        Some(CopyLayout::Lines)
    );
}

#[test]
fn unknown_copy_options_keep_whole_lines() {
    for sql in [
        "COPY t TO STDOUT (FORMAT xml)",
        "COPY t TO STDOUT (DELIMITER '||')",
        "COPY t TO STDOUT (DELIMITER '한')",
        "COPY t TO STDOUT (NULL)",
        "COPY t TO STDOUT (SOMETHING_NEW 1)",
        "COPY t TO STDOUT WITH WHATEVER",
        "COPY t TO STDOUT (FORMAT csv) extra",
        "COPY t TO STDOUT DELIMITER",
        "COPY t TO STDOUT (NULL U&'x')",
    ] {
        assert_eq!(copy_layout(sql), Some(CopyLayout::Lines), "{sql}");
        assert_eq!(client_copy(sql, PG), Some(ClientCopy::ToStdout), "{sql}");
    }
}

#[test]
fn copy_layout_is_none_without_stdout() {
    for sql in [
        "COPY t FROM STDIN",
        "COPY t TO '/tmp/x'",
        "SELECT 'COPY t TO STDOUT'",
        "",
    ] {
        assert_eq!(copy_layout(sql), None, "{sql}");
    }
}

#[test]
fn copy_source_query_matches_copy_columns() {
    let cases = [
        ("COPY (SELECT 1 a) TO STDOUT", "SELECT 1 a"),
        (
            "COPY ( select * from t where x = ')' ) TO STDOUT WITH CSV",
            "select * from t where x = ')'",
        ),
        ("COPY t (a, b) TO STDOUT", "SELECT a, b FROM t"),
        ("COPY s.t TO STDOUT WITH CSV", "SELECT * FROM s.t"),
        ("COPY \"S\".\"T\" TO STDOUT", "SELECT * FROM \"S\".\"T\""),
        ("COPY BINARY t TO STDOUT", "SELECT * FROM t"),
    ];
    for (sql, query) in cases {
        assert_eq!(copy_source_query(sql).as_deref(), Some(query), "{sql}");
    }
    for sql in [
        "COPY t FROM STDIN",
        "COPY () TO STDOUT",
        "SELECT 1",
        "COPY generate_series(1, 3) TO STDOUT",
        "COPY t () TO STDOUT",
        "COPY t (a,) TO STDOUT",
        "COPY 'x' TO STDOUT",
    ] {
        assert_eq!(copy_source_query(sql), None, "{sql}");
    }
}

#[test]
fn copy_to_stdout_of_reads_is_read() {
    for sql in [
        "COPY t TO STDOUT",
        "COPY (SELECT 1) TO STDOUT",
        "COPY (WITH x AS (SELECT 1) SELECT * FROM x) TO STDOUT WITH CSV",
        "COPY BINARY t TO STDOUT",
    ] {
        assert!(is_read_only_sql(sql, PG), "{sql}");
    }
    for sql in [
        "COPY (DELETE FROM t RETURNING *) TO STDOUT",
        "COPY (WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d) TO STDOUT",
        "COPY (SELECT 1 INTO x) TO STDOUT",
        "COPY t FROM STDIN",
        "COPY t TO '/tmp/x'",
        "COPY t TO PROGRAM 'cat'",
        "COPY t TO STDOUT; DELETE FROM t",
    ] {
        assert!(!is_read_only_sql(sql, PG), "{sql}");
    }
    // 다른 DB에는 `COPY`가 없다.
    assert!(!is_read_only_sql("COPY t TO STDOUT", MY));
    assert!(!is_read_only_sql("COPY t TO STDOUT", LITE));
}
