//! 셀 편집 1(#70): 결과 열의 출처.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{connect, observer, start_postgres};
use dadb_core::{ColumnInfo, ColumnOrigin, Connection, Execution, OriginName};

const SETUP: &str = "CREATE SCHEMA app;
     CREATE TABLE app.t (id int PRIMARY KEY, name text, \"Mixed Case\" int);
     CREATE TABLE u (id int, t_id int);
     CREATE VIEW app.v AS SELECT id, name FROM app.t;
     INSERT INTO app.t VALUES (1, 'a', 2);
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

/// 실행할 때는 번호만 받고, 이름은 물을 때 찾는다. 시스템 열(`ctid`)은 출처가 없다.
#[tokio::test(flavor = "multi_thread")]
async fn table_columns_have_origins_and_expressions_do_not() {
    let (_pg, config) = start_postgres().await;
    observer(&config).await.batch_execute(SETUP).await.unwrap();
    let mut conn = connect(&config).await;

    let raw = columns(
        conn.as_mut(),
        "SELECT x.id, x.name AS n, x.\"Mixed Case\", x.id + 1, count(*) OVER (), 'k', \
         (SELECT max(id) FROM u), x.ctid FROM app.t x",
    )
    .await;

    assert!(
        matches!(
            raw[0].origin,
            Some(ColumnOrigin::Numbered { column: 1, .. })
        ),
        "{:?}",
        raw[0].origin
    );
    assert!(raw[3..7].iter().all(|column| column.origin.is_none()));
    assert_eq!(
        conn.column_origins(&raw).await.unwrap(),
        [
            origin("app", "t", "id"),
            origin("app", "t", "name"),
            origin("app", "t", "Mixed Case"),
            None,
            None,
            None,
            None,
            None,
        ]
    );
}

/// 조인은 열마다 그 테이블이고, 서버는 뷰 열의 출처를 뷰로 준다.
#[tokio::test(flavor = "multi_thread")]
async fn joins_and_views() {
    let (_pg, config) = start_postgres().await;
    observer(&config).await.batch_execute(SETUP).await.unwrap();
    let mut conn = connect(&config).await;

    assert_eq!(
        origins(
            conn.as_mut(),
            "SELECT t.id, u.id FROM app.t t JOIN u ON u.t_id = t.id"
        )
        .await,
        [origin("app", "t", "id"), origin("public", "u", "id")]
    );
    assert_eq!(
        origins(conn.as_mut(), "SELECT * FROM app.v").await,
        [origin("app", "v", "id"), origin("app", "v", "name")]
    );
    // 번호 출처가 없으면 카탈로그를 조회하지 않고 그대로 돌려준다.
    assert_eq!(origins(conn.as_mut(), "SELECT 1").await, [None]);
}

/// 이름은 물을 때의 이름이다. 그사이 이름을 바꾼 테이블은 새 이름, 지운 테이블은 출처가 없다.
#[tokio::test(flavor = "multi_thread")]
async fn names_are_read_when_asked() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    observer.batch_execute(SETUP).await.unwrap();
    let mut conn = connect(&config).await;
    let raw = columns(conn.as_mut(), "SELECT t.name, u.id FROM app.t t, u").await;

    observer
        .batch_execute("ALTER TABLE app.t RENAME TO renamed; DROP TABLE u")
        .await
        .unwrap();

    assert_eq!(
        conn.column_origins(&raw).await.unwrap(),
        [origin("app", "renamed", "name"), None]
    );
}
