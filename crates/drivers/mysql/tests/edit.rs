//! 셀 편집 1(#70): 결과 열의 출처. 네 서버에서 확인한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    ColumnInfo, Connection, ConstraintKind, Execution, ObjectDetail, ObjectGroup, ObjectScope,
    OriginName,
};

use common::{
    DATABASE, MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server, command,
    connect, start,
};

const SETUP: &[&str] = &[
    "CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(20), `Mixed Case` INT)",
    "CREATE TABLE u (id INT, t_id INT)",
    "CREATE VIEW v AS SELECT id, name FROM t",
    "INSERT INTO t VALUES (1, 'a', 2)",
    "INSERT INTO u VALUES (10, 1)",
];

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
fn origin(relation: &str, column: &str) -> Option<OriginName> {
    Some(OriginName::new(DATABASE, relation, column))
}

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    for sql in SETUP {
        command(conn.as_mut(), sql).await;
    }

    assert_eq!(
        origins(
            conn.as_mut(),
            "SELECT x.id, x.name AS n, x.`Mixed Case`, x.id + 1, COUNT(*) OVER (), 'k', \
             (SELECT MAX(id) FROM u) FROM t x",
        )
        .await,
        [
            origin("t", "id"),
            origin("t", "name"),
            origin("t", "Mixed Case"),
            None,
            None,
            None,
            None,
        ],
        "{server:?}"
    );
    assert_eq!(
        origins(
            conn.as_mut(),
            "SELECT t.id, u.id FROM t JOIN u ON u.t_id = t.id"
        )
        .await,
        [origin("t", "id"), origin("u", "id")],
        "{server:?}"
    );
    // 서버는 뷰 열의 출처를 뷰로 준다.
    assert_eq!(
        origins(conn.as_mut(), "SELECT * FROM v").await,
        [origin("v", "id"), origin("v", "name")],
        "{server:?}"
    );

    if !server.is_mariadb() {
        command(
            conn.as_mut(),
            "CREATE TABLE f (a INT NOT NULL, b VARCHAR(10) NOT NULL, UNIQUE KEY uq (a, (LOWER(b))))",
        )
        .await;
        let constraints = conn
            .objects(
                ObjectScope::Relation {
                    schema: DATABASE,
                    relation: "f",
                },
                ObjectGroup::Constraints,
            )
            .await
            .expect("제약을 읽어야 한다");
        let shown: Vec<_> = constraints
            .iter()
            .map(|object| match &object.detail {
                ObjectDetail::Constraint { kind, columns } => (kind.clone(), columns.clone()),
                other => panic!("제약이어야 한다: {other:?}"),
            })
            .collect();
        // 함수 키 부분도 식 글자로 열 목록에 든다. 빠지면 `a`만으로 행을 가리키게 된다.
        assert_eq!(
            shown,
            [(
                ConstraintKind::Unique,
                ["a".into(), "lower(`b`)".into()].into()
            )],
            "{server:?}"
        );
    }
}

#[tokio::test]
async fn mysql_latest_origins() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mysql_previous_origins() {
    checks(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_latest_origins() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn mariadb_previous_origins() {
    checks(Server::MariaDb(MARIADB_PREVIOUS)).await;
}
