//! 셀 편집 1(#70): 결과 열의 출처와 바꾸는 SQL. 네 서버에서 확인한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    ColumnInfo, Connection, ConstraintKind, EditTarget, Execution, FixedOffset, NotEditable,
    ObjectDetail, ObjectGroup, ObjectScope, OriginName, SqlDialect, Value, edit_relation,
    edit_target, row_keys,
};

use common::{
    CHUNK, DATABASE, MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server,
    all_rows, command, connect, start,
};

const ZONE: FixedOffset = FixedOffset::UTC;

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
    // 결과 열 자리의 서브쿼리 열.
    assert_eq!(
        origins(
            conn.as_mut(),
            "SELECT (SELECT name FROM t x WHERE x.id = t.id) FROM t"
        )
        .await,
        [None],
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

    edits(server, conn.as_mut()).await;
}

const EDIT_SETUP: &[&str] = &[
    "CREATE TABLE e (id INT PRIMARY KEY, name VARCHAR(100), data VARBINARY(10), at DATETIME(6)) \
     DEFAULT CHARSET = utf8mb4",
    "INSERT INTO e VALUES (1, 'a', X'00', '2026-12-13 01:02:03.456789'), (2, 'b', NULL, NULL)",
    "CREATE TABLE k (code VARCHAR(20) NOT NULL UNIQUE, v INT) DEFAULT CHARSET = utf8mb4",
    "INSERT INTO k VALUES ('x\\\\y''z', 1)",
    "CREATE TABLE z (d DATE PRIMARY KEY, v INT)",
    "INSERT INTO z VALUES ('0000-01-01', 1), ('0001-01-01', 2)",
];

/// 문장의 결과를 고칠 대상과 첫 행. 화면(#71)이 밟을 차례 그대로다: 출처 이름, 판별, 테이블의 열과 제약, 키.
async fn edit_target_of(
    conn: &mut dyn Connection,
    sql: &str,
) -> (Result<EditTarget, NotEditable>, Vec<Value>) {
    let Execution::Rows(mut stream) = conn.execute(sql).await.expect("실행해야 한다") else {
        panic!("열이 있는 결과여야 한다: {sql}");
    };
    let columns = stream.columns().to_vec();
    let first = stream
        .next_chunk(CHUNK)
        .await
        .expect("행을 받아야 한다")
        .and_then(|chunk| chunk.row(0).map(<[Value]>::to_vec))
        .unwrap_or_default();
    drop(stream);
    let origins = conn
        .column_origins(&columns)
        .await
        .expect("출처를 찾아야 한다");
    let target = match edit_relation(sql, SqlDialect::MySql, &origins) {
        Err(reason) => Err(reason),
        Ok(relation) => {
            let scope = ObjectScope::Relation {
                schema: &relation.schema,
                relation: &relation.relation,
            };
            let constraints = conn
                .objects(scope, ObjectGroup::Constraints)
                .await
                .expect("제약을 읽어야 한다");
            let columns = conn
                .columns(&relation.schema, &relation.relation)
                .await
                .expect("열을 읽어야 한다");
            edit_target(
                relation,
                &origins,
                &row_keys(&columns, &constraints),
                SqlDialect::MySql,
            )
        }
    };
    (target, first)
}

/// 만든 `UPDATE`·`DELETE`·`INSERT`가 그 행만 바꾸고, 다시 읽은 값이 준 값과 같다. 기본 모드와, 백슬래시를 글자로
/// 읽는 `NO_BACKSLASH_ESCAPES`에서 다 그렇다.
async fn edits(server: Server, conn: &mut dyn Connection) {
    for sql in EDIT_SETUP {
        command(conn, sql).await;
    }

    // 텍스트 키에 백슬래시와 따옴표가 든 행(고유 제약 키). 모드마다 그 행을 고치고 지운 뒤 새 행을 넣는다. 다음 모드는
    // 앞에서 넣은 행을 키로 가리킨다. 같은 값으로 고친 행은 영향받은 행으로 세지 않아 모드마다 값을 바꾼다.
    let mut last = Vec::new();
    for (added_mode, inserted, v) in [
        (None, "a\\b", 9),
        (Some("NO_BACKSLASH_ESCAPES"), "c\\'d", 8),
    ] {
        if let Some(mode) = added_mode {
            let set = format!("SET SESSION sql_mode = CONCAT(@@SESSION.sql_mode, ',{mode}')");
            command(conn, &set).await;
        }
        let (target, row) = edit_target_of(conn, "SELECT code, v FROM k").await;
        let target = target.expect("고유 제약으로 고칠 수 있어야 한다");
        let v = Value::Int(v);
        let update = target
            .update_sql(&row, &[(1, &v)], SqlDialect::MySql, &ZONE)
            .expect("UPDATE를 만들어야 한다");
        assert_eq!(command(conn, &update).await, Some(1), "{server:?} {update}");
        let delete = target
            .delete_sql(&row, SqlDialect::MySql, &ZONE)
            .expect("DELETE를 만들어야 한다");
        assert_eq!(command(conn, &delete).await, Some(1), "{server:?} {delete}");
        let code = Value::Text(inserted.into());
        let insert = target
            .insert_sql(&[(0, &code), (1, &v)], SqlDialect::MySql, &ZONE)
            .expect("INSERT를 만들어야 한다");
        assert_eq!(command(conn, &insert).await, Some(1), "{server:?} {insert}");
        last = vec![code, v];
    }

    // 0000년 날짜 키. 드라이버는 천문 연도 0년으로 읽고, 문장은 0000년으로 쓴다(0001년 행이 아니다).
    let (target, row) = edit_target_of(conn, "SELECT d, v FROM z ORDER BY d").await;
    let target = target.expect("기본 키로 고칠 수 있어야 한다");
    let v = Value::Int(9);
    let update = target
        .update_sql(&row, &[(1, &v)], SqlDialect::MySql, &ZONE)
        .expect("UPDATE를 만들어야 한다");
    assert_eq!(command(conn, &update).await, Some(1), "{server:?} {update}");
    assert_eq!(
        all_rows(conn, "SELECT v FROM z ORDER BY d").await,
        [vec![Value::Int(9)], vec![Value::Int(2)]],
        "{server:?}"
    );

    // 여기부터 `NO_BACKSLASH_ESCAPES`다.

    let (target, row) = edit_target_of(
        conn,
        "SELECT id, name, data, at, id * 2 FROM e WHERE id = 1",
    )
    .await;
    let target = target.expect("고칠 수 있어야 한다");
    assert_eq!(target.key(), [0], "{server:?}");
    let name = Value::Text("O'Brien \\ 한글 😀\t\n\0끝".into());
    let data = Value::Bytes([0x00, 0x5c, 0x27, 0xff].into());
    let at = row[3].clone();
    let new_id = Value::Int(5);
    let sql = target
        .update_sql(
            &row,
            &[(1, &name), (2, &data), (3, &at), (0, &new_id)],
            SqlDialect::MySql,
            &ZONE,
        )
        .expect("UPDATE를 만들어야 한다");
    assert_eq!(command(conn, &sql).await, Some(1), "{server:?} {sql}");

    assert_eq!(
        all_rows(conn, "SELECT id, name, data, at FROM e ORDER BY id").await,
        [
            vec![
                Value::Int(2),
                Value::Text("b".into()),
                Value::Null,
                Value::Null
            ],
            vec![new_id, name, data, at],
        ],
        "{server:?}"
    );
    assert_eq!(
        all_rows(conn, "SELECT code, v FROM k").await,
        [last],
        "{server:?}"
    );

    cannot_be_edited(server, conn).await;
}

/// 판별이 막는 결과들. 실제 서버의 출처와 카탈로그로 본다.
async fn cannot_be_edited(server: Server, conn: &mut dyn Connection) {
    let mut cases = vec![
        (
            "SELECT a.id, b.name FROM e a JOIN e b ON b.id = a.id",
            NotEditable::NotOneRelation,
        ),
        ("SELECT COUNT(*) FROM e", NotEditable::NoTableColumns),
        (
            "SELECT id, (SELECT name FROM e x WHERE x.id = e.id + 1) FROM e",
            NotEditable::NotOneRelation,
        ),
        // 서버는 뷰 열의 출처를 뷰로 주고, 뷰에는 키가 없다.
        ("SELECT * FROM v", NotEditable::NoKey),
        (
            "SELECT name FROM e",
            NotEditable::KeyNotInResult {
                key: ["id".into()].into(),
            },
        ),
    ];
    if !server.is_mariadb() {
        // 함수 키 부분이 든 유일 제약은 키가 아니다(`a`만으로는 행이 하나가 아니다).
        cases.push(("SELECT a, b FROM f", NotEditable::NoKey));
    }
    for (sql, reason) in cases {
        assert_eq!(
            edit_target_of(conn, sql).await.0,
            Err(reason),
            "{server:?} {sql}"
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
