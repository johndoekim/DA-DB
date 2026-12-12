//! core의 SQLite 키워드와 따옴표 규칙이 내장한 SQLite 엔진과 맞는지 본다. SQLite 엔진을 올려 키워드가 늘면 여기서 걸린다.
//! 자동완성 내장 함수가 엔진에 있는지도 본다(#84).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    FunctionKind, SqlDialect, builtin_functions, completion_keywords, quote_identifier,
};
use rusqlite::Connection;

/// 내장한 SQLite 엔진이 키워드로 아는 단어. 키워드가 아니면 이름으로 쓸 때 따옴표가 필요 없다.
fn is_sqlite_keyword(word: &str) -> bool {
    let len = i32::try_from(word.len()).expect("단어는 짧다");
    // SAFETY: 포인터와 길이가 같은 문자열을 가리키고, 함수는 읽기만 한다.
    unsafe { rusqlite::ffi::sqlite3_keyword_check(word.as_ptr().cast(), len) != 0 }
}

#[test]
fn completion_keywords_match_the_bundled_library() {
    let keywords = completion_keywords(SqlDialect::Sqlite);
    // SAFETY: 인자가 없고 상수를 돌려준다.
    let count = unsafe { rusqlite::ffi::sqlite3_keyword_count() };

    assert_eq!(keywords.len(), usize::try_from(count).unwrap());
    for word in keywords {
        assert!(is_sqlite_keyword(word), "{word}");
    }
}

#[test]
fn quoted_keywords_work_as_names() {
    let conn = Connection::open_in_memory().unwrap();
    for word in completion_keywords(SqlDialect::Sqlite) {
        let word = word.to_ascii_lowercase();
        let name = quote_identifier(&word, SqlDialect::Sqlite);
        for sql in [
            format!("CREATE TABLE {name}({name})"),
            format!("INSERT INTO main.{name} VALUES ('값')"),
            format!("SELECT {name}.{name} FROM {name} WHERE {name} = 1 ORDER BY {name}"),
            format!("UPDATE {name} SET {name} = 2 WHERE {name} = 1"),
            format!("SELECT 1 AS {name} FROM main.{name} AS {name} LEFT JOIN main.{name} AS b"),
        ] {
            conn.execute_batch(&sql)
                .unwrap_or_else(|err| panic!("{sql}: {err}"));
        }
        // 다른 뜻(`current_date` 등)이 아니라 그 열의 값으로 읽힌다.
        let value: String = conn
            .query_row(&format!("SELECT {name} FROM {name}"), [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "값", "{name}");
        conn.execute_batch(&format!("DROP TABLE {name}")).unwrap();
    }
}

/// 자동완성 내장 함수는 엔진의 `pragma function_list`에 그 종류로 있다. 집계 함수는 창 함수로도 쓸 수 있으면
/// `w`로 나온다.
#[test]
fn builtin_functions_are_in_the_bundled_library() {
    let conn = Connection::open_in_memory().unwrap();
    let mut statement = conn
        .prepare(
            "SELECT upper(name), group_concat(DISTINCT type) FROM pragma_function_list GROUP BY 1",
        )
        .unwrap();
    let kinds: std::collections::HashMap<String, String> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut broken = Vec::new();
    for function in builtin_functions(SqlDialect::Sqlite) {
        let letters = match function.kind {
            FunctionKind::Scalar => "s",
            FunctionKind::Aggregate => "aw",
            FunctionKind::Window => "w",
        };
        let found = kinds.get(function.name);
        if !found.is_some_and(|found| found.chars().any(|c| letters.contains(c))) {
            broken.push(format!("{}: {found:?}", function.name));
        }
    }
    assert!(broken.is_empty(), "엔진에 없는 내장 함수: {broken:?}");
}
