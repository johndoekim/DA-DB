//! core의 `DuckDB` 단어 목록이 엔진과 맞는지 본다: 자동완성의 키워드, 함수, 타입과 이름의 따옴표 규칙.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::collections::HashSet;

use dadb_core::{
    Connection, FunctionKind, SqlDialect, TypeSlot, Value, builtin_functions, builtin_types,
    completion_keywords, quote_identifier,
};

use common::{Db, all_rows, connect, run, single};

const DIALECT: SqlDialect = SqlDialect::DuckDb;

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

#[tokio::test]
async fn keywords_and_functions_exist() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let keywords = texts(conn, "SELECT upper(keyword_name) FROM duckdb_keywords()").await;
    let missing: Vec<_> = completion_keywords(DIALECT)
        .iter()
        .filter(|word| !keywords.contains(**word))
        .collect();
    assert_eq!(missing, [&""; 0]);

    let named = |kinds: &str| {
        format!(
            "SELECT DISTINCT lower(function_name) FROM duckdb_functions() \
             WHERE internal AND function_type IN ({kinds})"
        )
    };
    let scalars = texts(conn, &named("'scalar', 'macro'")).await;
    let aggregates = texts(conn, &named("'aggregate', 'macro'")).await;
    let tables = texts(conn, &named("'table', 'table_macro', 'scalar'")).await;
    let wrong: Vec<_> = builtin_functions(DIALECT)
        .iter()
        .filter(|function| {
            let name = function.name.to_lowercase();
            match function.kind {
                FunctionKind::Scalar => !scalars.contains(&name) && !tables.contains(&name),
                FunctionKind::Aggregate => !aggregates.contains(&name),
                // 창 함수는 목록에 없고 문법이 안다. 아래에서 실행해 본다.
                FunctionKind::Window => false,
            }
        })
        .map(|function| function.name)
        .collect();
    // 함수 목록에 없고 문법이 아는 것. 아래에서 실행해 본다.
    assert_eq!(wrong, ["COALESCE", "EXTRACT", "IFNULL"]);
    for sql in [
        "SELECT COALESCE(NULL, 1)",
        "SELECT EXTRACT(year FROM DATE '2026-12-29')",
        "SELECT IFNULL(NULL, 1)",
    ] {
        run(conn, sql).await.unwrap();
    }
    for function in builtin_functions(DIALECT) {
        if function.kind != FunctionKind::Window {
            continue;
        }
        let name = function.name;
        let mut ran = false;
        for arguments in ["", "x", "4", "x, 1"] {
            let sql = format!("SELECT {name}({arguments}) OVER (ORDER BY x) FROM range(3) t(x)");
            ran |= run(conn, &sql).await.is_ok();
        }
        assert!(ran, "{name}");
    }
}

#[tokio::test]
async fn types_exist() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    for name in builtin_types(DIALECT, TypeSlot::Column) {
        // 인자를 받아야 하는 타입은 인자를 붙이면 된다.
        let forms = [
            (*name).to_owned(),
            format!("{name}(INTEGER, INTEGER)"),
            format!("{name}(a INTEGER)"),
            format!("{name}('a')"),
        ];
        let mut made = false;
        for form in forms {
            if run(conn, &format!("CREATE OR REPLACE TABLE type_t(a {form})"))
                .await
                .is_ok()
            {
                made = true;
                break;
            }
        }
        assert!(made, "{name}");
    }
}

/// 엔진의 모든 키워드를 이름으로 쓴다. 따옴표가 필요한 것에 붙이지 않으면 여기서 걸린다.
#[tokio::test]
async fn keywords_work_as_quoted_names() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let words = texts(conn, "SELECT keyword_name FROM duckdb_keywords()").await;
    assert!(words.len() > 300, "{}", words.len());
    run(conn, "BEGIN").await.unwrap();
    for word in &words {
        let name = quote_identifier(word, DIALECT);
        for sql in [
            format!("CREATE TABLE {name}({name} VARCHAR)"),
            format!("INSERT INTO main.{name} VALUES ('값')"),
            format!("SELECT {name}.{name} FROM {name} WHERE {name} = '1' ORDER BY {name}"),
            format!("UPDATE {name} SET {name} = '값' WHERE {name} = '값'"),
            format!("SELECT a.{name} AS {name} FROM main.{name} AS a"),
        ] {
            run(conn, &sql)
                .await
                .unwrap_or_else(|err| panic!("{sql}: {err}"));
        }
        assert_eq!(
            single(conn, &format!("SELECT {name} FROM {name}")).await,
            Value::Text("값".into()),
            "{name}"
        );
        run(conn, &format!("DROP TABLE {name}")).await.unwrap();
    }
    run(conn, "ROLLBACK").await.unwrap();
}
