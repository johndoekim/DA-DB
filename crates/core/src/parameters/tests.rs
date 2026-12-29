use std::ops::Range;

use super::{
    BindError, BoundSql, ParameterError, ParameterKind, ParameterValue, Parameters, find_parameters,
};
use crate::sql_check::{SqlDialect, split_statements, statements_to_run};

const ALL: [SqlDialect; 5] = [
    SqlDialect::Postgres,
    SqlDialect::MySql,
    SqlDialect::SqlServer,
    SqlDialect::Sqlite,
    SqlDialect::ClickHouse,
];

fn find(sql: &str, dialect: SqlDialect) -> Parameters {
    find_parameters(sql, &split_statements(sql, dialect), dialect)
}

fn names(sql: &str, dialect: SqlDialect) -> Vec<String> {
    find(sql, dialect)
        .list()
        .iter()
        .map(|parameter| parameter.name.clone())
        .collect()
}

fn value(kind: ParameterKind, text: &str) -> ParameterValue {
    ParameterValue {
        kind,
        text: text.to_owned(),
    }
}

fn auto(text: &str, dialect: SqlDialect) -> String {
    value(ParameterKind::Auto, text).to_sql(dialect).unwrap()
}

fn bind(sql: &str, values: &[&str], dialect: SqlDialect) -> Result<BoundSql, BindError> {
    let values: Vec<String> = values.iter().map(|&value| value.to_owned()).collect();
    find(sql, dialect).bind(sql, &split_statements(sql, dialect), &values, dialect)
}

fn bound(sql: &str, values: &[&str], dialect: SqlDialect) -> String {
    bind(sql, values, dialect).unwrap().text().to_owned()
}

#[test]
fn named_parameters_are_found_once_in_every_dialect() {
    for dialect in ALL {
        assert_eq!(
            names(
                "SELECT * FROM t WHERE a = :id AND b > :min_Price AND c=:id AND d IN (:x,:y)",
                dialect
            ),
            [":id", ":min_Price", ":x", ":y"],
            "{dialect:?}"
        );
        assert_eq!(names("SELECT * FROM t WHERE a = :이름", dialect), [":이름"]);
        // 예약어도 이름이다.
        assert_eq!(
            names("SELECT * FROM t WHERE a = :order AND b = :from", dialect),
            [":order", ":from"]
        );
    }
}

#[test]
fn text_and_comments_have_no_parameters() {
    for dialect in ALL {
        assert_eq!(
            names(
                "SELECT ':a', '12:30:45', \":b\" -- :c ? $1\n/* :d ? */ FROM t WHERE x = 'it''s :e?'",
                dialect
            ),
            [""; 0],
            "{dialect:?}"
        );
    }
    assert_eq!(
        names(
            "SELECT $$ :a $1 $$, $x$ :b $x$, E'\\':c'",
            SqlDialect::Postgres
        ),
        [""; 0]
    );
    assert_eq!(
        names("SELECT `:a?`, '\\':b' # :c", SqlDialect::MySql),
        [""; 0]
    );
    assert_eq!(names("SELECT [:a?]", SqlDialect::SqlServer), [""; 0]);
}

#[test]
fn colons_with_another_meaning_are_not_parameters() {
    let postgres = |sql| names(sql, SqlDialect::Postgres);
    assert_eq!(
        postgres("SELECT a::text, 'x'::int, f(a)::date, a ::text"),
        [""; 0]
    );
    assert_eq!(
        postgres("SELECT a[1:n], a[:n], a[lo:hi], (f(a))[:n], a[1:2][:n]"),
        [""; 0]
    );
    assert_eq!(postgres("SELECT f(a := 1, b := c)"), [""; 0]);
    assert_eq!(
        postgres("SELECT ARRAY[:a, :b], ARRAY[:c]"),
        [":a", ":b", ":c"]
    );
    assert_eq!(postgres("SELECT :a::int, (:b)::text"), [":a", ":b"]);
    assert_eq!(names("retry:SELECT 1", SqlDialect::SqlServer), [""; 0]);
    assert_eq!(
        names("SELECT geography::Point(1, 2, 4326)", SqlDialect::SqlServer),
        [""; 0]
    );
    assert_eq!(
        names("SELECT @a, @@version", SqlDialect::SqlServer),
        [""; 0]
    );
    assert_eq!(
        names("SELECT @a := 1, @@version", SqlDialect::MySql),
        [""; 0]
    );
}

#[test]
fn numbered_parameters_follow_the_dialect() {
    assert_eq!(
        names("SELECT $1, $2, $1", SqlDialect::Postgres),
        ["$1", "$2"]
    );
    // PostgreSQL의 `?`는 `jsonb` 연산자다.
    assert_eq!(
        names("SELECT a ? 'k', a ?| b", SqlDialect::Postgres),
        [""; 0]
    );
    for dialect in [SqlDialect::MySql, SqlDialect::SqlServer, SqlDialect::Sqlite] {
        assert_eq!(
            names("SELECT * FROM t WHERE a = ? AND b IN (?,?)", dialect),
            ["?1", "?2", "?3"],
            "{dialect:?}"
        );
    }
    assert_eq!(names("SELECT $1.5", SqlDialect::SqlServer), [""; 0]);
    // SQLite는 이름 앞 글자가 셋이고 번호를 직접 쓸 수 있다. `?`는 가장 큰 번호의 다음이다.
    assert_eq!(
        names("SELECT @a, $b, :c, ?2, ?, ?2", SqlDialect::Sqlite),
        ["@a", "$b", ":c", "?2", "?3"]
    );
}

#[test]
fn numbers_belong_to_their_statement_and_names_are_shared() {
    let sql = "SELECT ?, :a; SELECT ?, :a";
    assert_eq!(names(sql, SqlDialect::MySql), ["?1", ":a", "?1"]);
    assert_eq!(
        bound(sql, &["1", "'x'", "2"], SqlDialect::MySql),
        "SELECT 1, 'x'; SELECT 2, 'x'"
    );
}

#[test]
fn only_given_statements_are_searched() {
    let sql = "SELECT :a; SELECT :b; SELECT :c";
    let statements = split_statements(sql, SqlDialect::Postgres);
    let found = find_parameters(sql, &statements[1..2], SqlDialect::Postgres);
    assert_eq!(found.list().len(), 1);
    let bound = found
        .bind(
            sql,
            &statements[1..2],
            &["2".to_owned()],
            SqlDialect::Postgres,
        )
        .unwrap();
    assert_eq!(bound.text(), "SELECT :a; SELECT 2; SELECT :c");
    assert_eq!(&bound.text()[bound.range(&statements[1])], "SELECT 2");
}

#[test]
fn repeated_batches_are_bound_once() {
    let sql = "INSERT INTO t VALUES (:a);\nDELETE FROM t WHERE b = ?;\nGO 3\nSELECT ?";
    let statements = statements_to_run(sql, 0..sql.len(), SqlDialect::SqlServer);
    assert_eq!(statements.len(), 7, "{statements:?}");
    let found = find_parameters(sql, &statements, SqlDialect::SqlServer);
    assert_eq!(found.list().len(), 3);
    let values = ["'long value'", "5", "7"].map(str::to_owned);
    let bound = found
        .bind(sql, &statements, &values, SqlDialect::SqlServer)
        .unwrap();
    let texts: Vec<&str> = statements
        .iter()
        .map(|range| &bound.text()[bound.range(range)])
        .collect();
    let batch = [
        "INSERT INTO t VALUES ('long value')",
        "DELETE FROM t WHERE b = 5",
    ];
    assert_eq!(texts[..6], [batch, batch, batch].concat());
    assert_eq!(texts[6], "SELECT 7");
}

#[test]
fn automatic_values_become_numbers_or_text() {
    for dialect in ALL {
        assert_eq!(auto("42", dialect), "42");
        assert_eq!(auto(" 1.50 ", dialect), "1.50");
        assert_eq!(auto("-5", dialect), "(-5)");
        // 번호나 코드일 수 있다.
        assert_eq!(auto("007", dialect), "'007'");
        assert_eq!(auto("+82", dialect), "'+82'");
        assert_eq!(auto("1e5", dialect), "'1e5'");
        assert_eq!(auto("2026-12-26", dialect), "'2026-12-26'");
        assert_eq!(auto("it's", dialect), "'it''s'");
        // 친 따옴표는 그대로다.
        assert_eq!(auto("'42'", dialect), "'42'");
        assert_eq!(auto(" 'it''s' ", dialect), "'it''s'");
        // 따옴표 하나로 끝나지 않으면 글자다.
        assert_eq!(auto("'a' OR 'b'", dialect), "'''a'' OR ''b'''");
        assert_eq!(auto("'a", dialect), "'''a'");
        assert_eq!(auto("null", dialect), "'null'");
    }
}

#[test]
fn sql_server_text_uses_unicode_only_when_needed() {
    let dialect = SqlDialect::SqlServer;
    assert_eq!(auto("abc", dialect), "'abc'");
    assert_eq!(auto("한글", dialect), "N'한글'");
    assert_eq!(auto("'한글'", dialect), "N'한글'");
    assert_eq!(auto("한글", SqlDialect::Postgres), "'한글'");
}

#[test]
fn other_kinds_ignore_what_the_text_looks_like() {
    for dialect in ALL {
        let sql = |kind, text| value(kind, text).to_sql(dialect);
        assert_eq!(sql(ParameterKind::Text, "42"), Ok("'42'".to_owned()));
        assert_eq!(sql(ParameterKind::Text, " a "), Ok("' a '".to_owned()));
        assert_eq!(sql(ParameterKind::Text, ""), Ok("''".to_owned()));
        assert_eq!(sql(ParameterKind::Null, "무시"), Ok("NULL".to_owned()));
        assert_eq!(sql(ParameterKind::Sql, " now() "), Ok("now()".to_owned()));
        assert_eq!(
            sql(ParameterKind::Sql, "1, 2, 'a;b'"),
            Ok("1, 2, 'a;b'".to_owned())
        );
    }
}

#[test]
fn empty_and_open_ended_values_are_refused() {
    for dialect in ALL {
        let sql = |kind, text| value(kind, text).to_sql(dialect);
        assert_eq!(sql(ParameterKind::Auto, "  "), Err(ParameterError::Empty));
        assert_eq!(sql(ParameterKind::Sql, ""), Err(ParameterError::Empty));
        for text in [
            "1; DROP TABLE t",
            "1 -- x",
            "1 /* x */",
            "1 /* x",
            "'a",
            "\"a",
            "(1",
            "1)",
            ") OR (1=1",
        ] {
            assert_eq!(
                sql(ParameterKind::Sql, text),
                Err(ParameterError::Unbalanced),
                "{dialect:?} {text}"
            );
        }
    }
}

#[test]
fn values_do_not_join_with_what_is_around_them() {
    for dialect in ALL {
        assert_eq!(
            bound("SELECT 5-:a", &["-5"], dialect),
            "SELECT 5- -5",
            "{dialect:?}"
        );
        assert_eq!(
            bound("SELECT 5 WHERE a=:a", &["1"], dialect),
            "SELECT 5 WHERE a=1"
        );
        assert_eq!(
            bound("SELECT f(:a,:b)", &["1", "2"], dialect),
            "SELECT f(1,2)"
        );
    }
    assert_eq!(
        bound(
            "SELECT * FROM t LIMIT ?OFFSET ?",
            &["1", "2"],
            SqlDialect::MySql
        ),
        "SELECT * FROM t LIMIT 1 OFFSET 2"
    );
    assert_eq!(
        bound("SELECT :a::int", &["(-5)"], SqlDialect::Postgres),
        "SELECT (-5)::int"
    );
}

/// 값 앞뒤의 글자와 한 낱말이나 한 연산자가 되지 않는다.
#[test]
fn raw_sql_does_not_join_with_what_is_around_it() {
    let postgres = |sql, value| bound(sql, &[value], SqlDialect::Postgres);
    assert_eq!(
        postgres("SELECT 1 WHERE a=:a", "@ -5"),
        "SELECT 1 WHERE a= @ -5"
    );
    assert_eq!(postgres("SELECT :a-1", "2 -"), "SELECT 2 - -1");
    assert_eq!(postgres("SELECT a||:a||b", "'x'"), "SELECT a||'x'||b");
    let mysql = |sql, value| bound(sql, &[value], SqlDialect::MySql);
    assert_eq!(mysql("SELECT 'a'?'c'", "'b'"), "SELECT 'a' 'b' 'c'");
}

/// [`ParameterValue::to_sql`]이 막는 글이 와도 문장의 다른 부분을 바꾸지 않는다.
#[test]
fn values_that_change_the_statement_are_refused() {
    for dialect in ALL {
        for value in ["1 --", "1 /*", "'a"] {
            let bound = bind("DELETE FROM t WHERE a = :a AND b = 1", &[value], dialect);
            assert_eq!(bound, Err(BindError), "{dialect:?} {value}");
        }
    }
}

#[test]
fn offsets_map_back_to_the_source() {
    let sql = "SELECT :long_name, x FROM t WHERE y = :b AND z";
    let bound = bind(sql, &["1", "'a long text'"], SqlDialect::Postgres).unwrap();
    assert_eq!(
        bound.text(),
        "SELECT 1, x FROM t WHERE y = 'a long text' AND z"
    );
    for word in ["SELECT", ", x", "FROM", "y =", "AND", "z"] {
        assert_eq!(
            bound.source_offset(bound.text().find(word).unwrap()),
            sql.find(word).unwrap(),
            "{word}"
        );
    }
    // 끼운 값 안은 매개변수의 처음이다.
    let inside = bound.text().find("long text").unwrap();
    assert_eq!(bound.source_offset(inside), sql.find(":b").unwrap());
    assert_eq!(bound.source_offset(bound.text().len()), sql.len());
    let whole: Range<usize> = 0..sql.len();
    assert_eq!(bound.range(&whole), 0..bound.text().len());
}

#[test]
fn secret_names_are_recognized() {
    let secret =
        |name: &str| find(&format!("SELECT {name}"), SqlDialect::Postgres).list()[0].is_secret();
    for name in [
        ":password",
        ":newPassword",
        ":user_pwd",
        ":api_key",
        ":ACCESS_TOKEN",
        ":pw",
        ":비밀번호",
    ] {
        assert!(secret(name), "{name}");
    }
    for name in [":id", ":power", ":passenger", ":pinned", ":name"] {
        assert!(!secret(name), "{name}");
    }
}

#[test]
fn recorded_statement_keeps_the_name_of_a_secret() {
    let sql = "SELECT :id; ALTER ROLE a PASSWORD :password VALID UNTIL :until; SELECT 1";
    let statements = split_statements(sql, SqlDialect::Postgres);
    let bound = bind(
        sql,
        &["1", "'s3cret'", "'2027-01-01'"],
        SqlDialect::Postgres,
    )
    .unwrap();
    assert_eq!(bound.without_secrets(&statements[0]), None);
    assert_eq!(
        bound.without_secrets(&statements[1]),
        Some("ALTER ROLE a PASSWORD :password VALID UNTIL '2027-01-01'")
    );
    assert_eq!(bound.without_secrets(&statements[2]), None);
    assert!(bound.text().contains("'s3cret'"));
}

/// 매개변수가 아닌데 물었을 때 빠져나갈 길이다.
#[test]
fn a_placeholder_can_be_kept_as_it_is() {
    for dialect in ALL {
        let kept = value(ParameterKind::Sql, ":hi").to_sql(dialect).unwrap();
        assert_eq!(
            bound("SELECT a FROM t WHERE b = :hi", &[&kept], dialect),
            "SELECT a FROM t WHERE b = :hi"
        );
    }
}

#[test]
fn debug_output_hides_values() {
    let typed = value(ParameterKind::Text, "s3cret");
    let bound = bind("SELECT :password", &["'s3cret'"], SqlDialect::Postgres).unwrap();
    assert!(!format!("{typed:?} {bound:?}").contains("s3cret"));
}

/// 큰 스크립트를 실행할 때마다 도는 일이다.
#[test]
#[ignore = "측정용: 매개변수를 찾고 끼우는 시간(release로 돌린다)"]
fn find_and_bind_time() {
    for (what, row) in [
        (
            "매개변수 없는 INSERT",
            "INSERT INTO t VALUES (1, '12:30:45', 'x?');\n",
        ),
        (
            "매개변수 있는 INSERT",
            "INSERT INTO t VALUES (:a, '12:30:45', :b);\n",
        ),
    ] {
        let sql = row.repeat(100_000);
        let statements = split_statements(&sql, SqlDialect::Postgres);
        let started = std::time::Instant::now();
        let found = find_parameters(&sql, &statements, SqlDialect::Postgres);
        let find = started.elapsed();
        let started = std::time::Instant::now();
        let values = vec!["1".to_owned(); found.list().len()];
        let bound = found
            .bind(&sql, &statements, &values, SqlDialect::Postgres)
            .unwrap();
        println!(
            "{what}: {} MB, 찾기 {find:?}, 끼우기 {:?}, {} MB",
            sql.len() / 1_000_000,
            started.elapsed(),
            bound.text().len() / 1_000_000
        );
    }
}
