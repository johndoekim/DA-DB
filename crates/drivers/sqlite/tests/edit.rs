//! 셀 편집 1(#70): 결과 열의 출처.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{ColumnInfo, Connection, Execution, OriginName};

use common::{Db, connect, run};

const SETUP: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, \"Mixed Case\" INT);
     CREATE TABLE u (id INT, t_id INT);
     CREATE VIEW v AS SELECT t.id, u.id AS uid FROM t JOIN u ON u.t_id = t.id;
     INSERT INTO t VALUES (1, 'a', 2);
     INSERT INTO u VALUES (10, 1);";

/// 문장을 실행해 결과 열 정보를 받는다. 결과는 바로 닫는다.
async fn columns(conn: &mut dyn Connection, sql: &str) -> Vec<ColumnInfo> {
    let Execution::Rows(stream) = conn.execute(sql).await.expect("실행해야 한다") else {
        panic!("열이 있는 결과여야 한다: {sql}");
    };
    stream.columns().to_vec()
}

async fn origins(conn: &mut dyn Connection, sql: &str) -> Vec<Option<OriginName>> {
    let columns = columns(conn, sql).await;
    conn.column_origins(&columns)
        .await
        .expect("출처를 찾아야 한다")
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "기대값 배열에서 출처 없음(`None`)과 나란히 쓴다"
)]
fn origin(schema: &str, relation: &str, column: &str) -> Option<OriginName> {
    Some(OriginName::new(schema, relation, column))
}

#[tokio::test]
async fn table_columns_have_origins_and_expressions_do_not() {
    let db = Db::new(SETUP);
    let mut conn = connect(&db.config()).await;

    let found = origins(
        conn.as_mut(),
        "SELECT x.id, x.name AS n, x.\"Mixed Case\", x.id + 1, count(*) OVER (), 'k', \
         (SELECT max(id) FROM u), x.rowid FROM t x",
    )
    .await;

    assert_eq!(
        found,
        [
            origin("main", "t", "id"),
            origin("main", "t", "name"),
            origin("main", "t", "Mixed Case"),
            None,
            None,
            None,
            None,
            // `INTEGER PRIMARY KEY` 열은 rowid다.
            origin("main", "t", "id"),
        ]
    );
}

/// 조인은 열마다 그 테이블이고, 뷰는 엔진이 그 아래 테이블까지 따라간다. 임시 테이블은 `temp` 스키마다.
#[tokio::test]
async fn joins_views_and_temp_tables() {
    let db = Db::new(SETUP);
    let mut conn = connect(&db.config()).await;
    run(conn.as_mut(), "CREATE TEMP TABLE tmp (k INT)")
        .await
        .unwrap();

    assert_eq!(
        origins(
            conn.as_mut(),
            "SELECT t.id, u.id FROM t JOIN u ON u.t_id = t.id"
        )
        .await,
        [origin("main", "t", "id"), origin("main", "u", "id")]
    );
    assert_eq!(
        origins(conn.as_mut(), "SELECT * FROM v").await,
        [origin("main", "t", "id"), origin("main", "u", "id")]
    );
    assert_eq!(
        origins(conn.as_mut(), "SELECT k FROM tmp").await,
        [origin("temp", "tmp", "k")]
    );
    assert_eq!(
        origins(conn.as_mut(), "SELECT rowid FROM u").await,
        [origin("main", "u", "rowid")]
    );
}
