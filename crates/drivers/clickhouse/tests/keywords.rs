//! core의 `ClickHouse` 단어 목록이 서버와 맞는지 두 판에서 확인한다: 자동완성의 키워드, 함수, 타입과 이름의 따옴표 규칙.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::borrow::Cow;
use std::collections::HashSet;

use common::{LATEST, PREVIOUS, all_rows, connect, start};
use dadb_core::{
    Connection, FunctionKind, SqlDialect, TypeSlot, Value, builtin_functions, builtin_types,
    completion_keywords, quote_identifier,
};

const DIALECT: SqlDialect = SqlDialect::ClickHouse;

#[tokio::test]
async fn words_match_the_server_latest() {
    checks(LATEST).await;
}

#[tokio::test]
async fn words_match_the_server_previous() {
    checks(PREVIOUS).await;
}

async fn checks(tag: &str) {
    let server = start(tag).await;
    let mut conn = connect(&server.config().await).await;
    let conn = conn.as_mut();
    let words = texts(
        conn,
        "SELECT DISTINCT arrayJoin(splitByChar(' ', keyword)) FROM system.keywords",
    )
    .await;
    keywords_exist(tag, &words);
    functions_exist(conn, tag).await;
    types_exist(conn, tag).await;
    names_are_read_back(conn, tag, &words).await;
}

/// 첫 열의 글.
async fn texts(conn: &mut dyn Connection, sql: &str) -> HashSet<String> {
    all_rows(conn, sql)
        .await
        .into_iter()
        .filter_map(|row| match row.into_iter().next() {
            Some(Value::Text(text)) => Some(text.into()),
            _ => None,
        })
        .collect()
}

/// 옛 판에 없는 키워드는 그 뒤에 생긴 문법이다. 새 판에는 모두 있어야 한다.
fn keywords_exist(tag: &str, words: &HashSet<String>) {
    let missing: Vec<_> = completion_keywords(DIALECT)
        .iter()
        .filter(|word| !words.contains(**word))
        .collect();
    if tag == LATEST {
        assert_eq!(missing, [&""; 0], "{tag}");
    } else {
        assert!(missing.len() < 60, "{tag}: {} {missing:?}", missing.len());
    }
}

async fn functions_exist(conn: &mut dyn Connection, tag: &str) {
    let aggregates = texts(
        conn,
        "SELECT name FROM system.functions WHERE is_aggregate = 1",
    )
    .await;
    let scalars = texts(
        conn,
        "SELECT name FROM system.functions WHERE is_aggregate = 0",
    )
    .await;
    let combinators = ["If", "State", "Merge"];
    let wrong: Vec<_> = builtin_functions(DIALECT)
        .iter()
        .filter(|function| match function.kind {
            FunctionKind::Scalar => !scalars.contains(function.name),
            // 창 함수의 갈래는 판마다 다르다.
            FunctionKind::Window => {
                !aggregates.contains(function.name) && !scalars.contains(function.name)
            }
            FunctionKind::Aggregate => {
                !aggregates.contains(function.name)
                    && !combinators.iter().any(|combinator| {
                        function
                            .name
                            .strip_suffix(combinator)
                            .is_some_and(|name| aggregates.contains(name))
                    })
            }
        })
        .map(|function| function.name)
        .collect();
    // 26에 생긴 함수다.
    let newer: &[&str] = if tag == PREVIOUS {
        &["cume_dist", "readWKT"]
    } else {
        &[]
    };
    assert_eq!(wrong, newer, "{tag}");
}

async fn types_exist(conn: &mut dyn Connection, tag: &str) {
    let known = texts(conn, "SELECT name FROM system.data_type_families").await;
    let wrong: Vec<_> = builtin_types(DIALECT, TypeSlot::Column)
        .filter(|name| !known.contains(*name))
        .collect();
    assert_eq!(wrong, [""; 0], "{tag}");
}

/// 앱이 쓴 이름을 서버가 그 이름의 열로 읽는다. 따옴표를 붙이지 않은 것도 그렇다.
async fn names_are_read_back(conn: &mut dyn Connection, tag: &str, words: &HashSet<String>) {
    let mut names: Vec<String> = words
        .iter()
        .flat_map(|word| [word.to_ascii_lowercase(), word.clone()])
        .chain(
            [
                "nan", "NaN", "inf", "Infinity", "null", "true", "한글", "a b", "a`b", r"a\b",
                "1a", "a.b", "x\ny",
            ]
            .map(String::from),
        )
        .filter(|name| !name.is_empty())
        .collect();
    names.sort();
    names.dedup();
    let mut wrong = Vec::new();
    for name in &names {
        let quoted = quote_identifier(name, DIALECT);
        let bare = matches!(quoted, Cow::Borrowed(_));
        // 값이 이름과 다르게 읽히면(수, 함수) 7이 아니다.
        let sql = format!(
            "SELECT t.{quoted}, {quoted} FROM (SELECT toInt64(7) AS {quoted}) AS t WHERE {quoted} = 7"
        );
        let read = match conn.execute(&sql).await {
            Ok(dadb_core::Execution::Rows(mut stream)) => {
                let heading = stream
                    .columns()
                    .first()
                    .map(|column| column.name.to_string());
                let rows = common::remaining_rows(stream.as_mut()).await;
                heading.as_deref() == Some(&**name) && rows == [[Value::Int(7), Value::Int(7)]]
            }
            _ => false,
        };
        if !read {
            wrong.push(format!("{quoted} (따옴표 없음: {bare})"));
        }
    }
    assert_eq!(wrong, [""; 0], "{tag}");
}
