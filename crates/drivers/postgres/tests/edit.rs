//! 셀 편집 1(#70): 결과 열의 출처와 바꾸는 SQL.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{CHUNK, all_rows, command, connect, observer, start_postgres};
use dadb_core::{
    ColumnInfo, ColumnOrigin, CommitMode, Connection, EditTarget, Execution, FixedOffset,
    NotEditable, ObjectGroup, ObjectScope, OriginName, Reread, SqlDialect, TransactionStatus,
    Value, edit_relation, edit_target, row_keys,
};

const ZONE: FixedOffset = FixedOffset::UTC;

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
    // 결과 열 자리의 서브쿼리 열은 출처가 없다.
    assert_eq!(
        origins(
            conn.as_mut(),
            "SELECT (SELECT name FROM app.t x WHERE x.id = t.id) FROM app.t t"
        )
        .await,
        [None]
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

const EDIT_SETUP: &str = "CREATE SCHEMA app;
     CREATE TABLE app.t (id int PRIMARY KEY, name text, data bytea, at timestamptz, \"Mixed Case\" int);
     INSERT INTO app.t VALUES (1, 'a', '\\x00', '2026-12-13 01:02:03.456789+00', 2), (2, 'b', NULL, NULL, 3);
     CREATE TABLE app.k (code text NOT NULL UNIQUE, v int);
     INSERT INTO app.k VALUES (E'x\\\\y''z', 1);
     CREATE VIEW app.v AS SELECT id, name FROM app.t;
     CREATE TABLE app.parent (id int PRIMARY KEY, v int);
     CREATE TABLE app.child () INHERITS (app.parent);
     INSERT INTO app.parent VALUES (1, 1);
     INSERT INTO app.child VALUES (1, 2);
     CREATE TABLE app.parted (id int PRIMARY KEY, v int) PARTITION BY RANGE (id);
     CREATE TABLE app.parted_low PARTITION OF app.parted FOR VALUES FROM (0) TO (100);
     INSERT INTO app.parted VALUES (1, 1);
     CREATE TABLE app.inc (id int, v int, PRIMARY KEY (id) INCLUDE (v));
     INSERT INTO app.inc VALUES (1, 1);";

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
    let target = match edit_relation(sql, SqlDialect::Postgres, &origins) {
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
                SqlDialect::Postgres,
            )
        }
    };
    (target, first)
}

/// 만든 `UPDATE`·`DELETE`·`INSERT`가 그 행만 바꾸고, 다시 읽은 값이 준 값과 같다. 기본 설정과, 서버가 백슬래시를
/// 이스케이프로 읽는 설정(`standard_conforming_strings = off`)에서 다 그렇다.
#[tokio::test(flavor = "multi_thread")]
async fn built_statements_change_exactly_the_row() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(EDIT_SETUP)
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    // 텍스트 키에 백슬래시와 따옴표가 든 행(고유 제약 키). 설정마다 그 행을 고치고 지운 뒤 새 행을 넣는다. 다음 설정은
    // 앞에서 넣은 행을 키로 가리킨다.
    let v = Value::Int(9);
    let mut code = Value::Null;
    for (setting, inserted) in [("on", "a\\b"), ("off", "c\\'d")] {
        let set = format!("SET standard_conforming_strings = {setting}");
        command(conn.as_mut(), &set).await;
        let (target, row) = edit_target_of(conn.as_mut(), "SELECT code, v FROM app.k").await;
        let target = target.unwrap();
        let update = target
            .update_sql(&row, &[(1, &v)], SqlDialect::Postgres, &ZONE)
            .unwrap();
        assert_eq!(command(conn.as_mut(), &update).await, Some(1), "{update}");
        let delete = target
            .delete_sql(&row, SqlDialect::Postgres, &ZONE)
            .unwrap();
        assert_eq!(command(conn.as_mut(), &delete).await, Some(1), "{delete}");
        code = Value::Text(inserted.into());
        let insert = target
            .insert_sql(&[(0, &code), (1, &v)], SqlDialect::Postgres, &ZONE)
            .unwrap();
        assert_eq!(command(conn.as_mut(), &insert).await, Some(1), "{insert}");
    }

    // 여기부터 `off`다.
    let (target, row) = edit_target_of(
        conn.as_mut(),
        "SELECT id, name, data, at, \"Mixed Case\", id * 2 FROM app.t WHERE id = 1",
    )
    .await;
    let target = target.unwrap();
    assert_eq!(target.key(), [0]);
    let name = Value::Text("O'Brien \\ 한글 😀\t\n".into());
    let data = Value::Bytes([0x00, 0x5c, 0x27, 0xff].into());
    let at = row[3].clone();
    let (new_id, mixed) = (Value::Int(5), Value::Int(7));
    let sql = target
        .update_sql(
            &row,
            &[(1, &name), (2, &data), (3, &at), (4, &mixed), (0, &new_id)],
            SqlDialect::Postgres,
            &ZONE,
        )
        .unwrap();
    assert_eq!(command(conn.as_mut(), &sql).await, Some(1), "{sql}");

    command(conn.as_mut(), "SET standard_conforming_strings = on").await;
    assert_eq!(
        all_rows(
            conn.as_mut(),
            "SELECT id, name, data, at, \"Mixed Case\" FROM app.t ORDER BY id"
        )
        .await,
        [
            vec![
                Value::Int(2),
                Value::Text("b".into()),
                Value::Null,
                Value::Null,
                Value::Int(3)
            ],
            vec![new_id, name, data, at, mixed],
        ]
    );
    assert_eq!(
        all_rows(conn.as_mut(), "SELECT code, v FROM app.k").await,
        [vec![code, v]]
    );
}

/// 판별이 막는 결과들. 실제 서버의 출처와 카탈로그로 본다.
#[tokio::test(flavor = "multi_thread")]
async fn results_that_cannot_be_edited() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(EDIT_SETUP)
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let cases = [
        (
            "SELECT a.id, b.name FROM app.t a JOIN app.t b ON b.id = a.id",
            NotEditable::NotOneRelation,
        ),
        ("SELECT count(*) FROM app.t", NotEditable::NoTableColumns),
        // 상속 부모를 읽으면 자식 행도 나오고, 부모의 키는 자식 행을 가리지 못한다. 출처를 주지 않는다.
        ("SELECT id, v FROM app.parent", NotEditable::NoTableColumns),
        // 기본 키는 상속되지 않는다.
        ("SELECT id, v FROM app.child", NotEditable::NoKey),
        // 서버는 뷰 열의 출처를 뷰로 주고, 뷰에는 키가 없다.
        ("SELECT * FROM app.v", NotEditable::NoKey),
        (
            "SELECT name FROM app.t",
            NotEditable::KeyNotInResult {
                key: ["id".into()].into(),
            },
        ),
    ];
    for (sql, reason) in cases {
        assert_eq!(
            edit_target_of(conn.as_mut(), sql).await.0,
            Err(reason),
            "{sql}"
        );
    }
}

/// 선언적 파티션의 부모는 키가 파티션 전체에 걸려 고칠 수 있다. 기본 키의 `INCLUDE` 열은 키가 아니다.
#[tokio::test(flavor = "multi_thread")]
async fn partitions_and_included_columns() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(EDIT_SETUP)
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let (target, row) = edit_target_of(conn.as_mut(), "SELECT id, v FROM app.parted").await;
    let v = Value::Int(5);
    let update = target
        .unwrap()
        .update_sql(&row, &[(1, &v)], SqlDialect::Postgres, &ZONE)
        .unwrap();
    assert_eq!(command(conn.as_mut(), &update).await, Some(1), "{update}");

    let (target, _) = edit_target_of(conn.as_mut(), "SELECT id FROM app.inc").await;
    assert_eq!(target.unwrap().key(), [0]);
}

/// 셀 편집 저장(#71)이 보내는 감싸기 문장이 모드마다 돈다. 자동 커밋은 `BEGIN`…`COMMIT`·`ROLLBACK`, 열린 트랜잭션은
/// 저장점(실패하면 `ROLLBACK TO SAVEPOINT` 뒤 앞서 한 일이 남는다), 수동 커밋은 `BEGIN` 뒤 열어 둔다(드라이버가 `BEGIN`을
/// 한 번 더 붙이지 않는다).
#[tokio::test(flavor = "multi_thread")]
async fn save_wrappers_run_in_each_mode() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE TABLE w (id int PRIMARY KEY, v int); INSERT INTO w VALUES (1, 0), (2, 0);",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();

    let watch = conn.transaction_watch();
    let values = async |conn: &mut dyn Connection| -> Vec<Value> {
        all_rows(conn, "SELECT v FROM w ORDER BY id")
            .await
            .into_iter()
            .flatten()
            .collect()
    };
    let run_all = async |conn: &mut dyn Connection, sqls: &[&str]| {
        for sql in sqls {
            command(conn, sql).await;
        }
    };

    // 자동 커밋: 새 트랜잭션으로 감싸고 커밋하거나 롤백한다.
    run_all(
        conn,
        &["BEGIN", "UPDATE w SET v = 1 WHERE id = 1", "COMMIT"],
    )
    .await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    run_all(
        conn,
        &["BEGIN", "UPDATE w SET v = 9 WHERE id = 1", "ROLLBACK"],
    )
    .await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(values(conn).await, [Value::Int(1), Value::Int(0)]);

    // 열린 트랜잭션: 저장점 안에서 하고, 실패하면 저장점까지 되돌린다. 앞서 한 일은 남는다.
    run_all(conn, &["BEGIN", "UPDATE w SET v = 5 WHERE id = 2"]).await;
    run_all(
        conn,
        &[
            "SAVEPOINT dadb_edit",
            "UPDATE w SET v = 2 WHERE id = 1",
            "RELEASE SAVEPOINT dadb_edit",
        ],
    )
    .await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn, "SAVEPOINT dadb_edit").await;
    assert!(
        conn.execute("UPDATE w SET id = 2 WHERE id = 1")
            .await
            .is_err()
    );
    assert_eq!(watch.get(), TransactionStatus::Failed);
    run_all(
        conn,
        &[
            "ROLLBACK TO SAVEPOINT dadb_edit",
            "RELEASE SAVEPOINT dadb_edit",
        ],
    )
    .await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    assert_eq!(values(conn).await, [Value::Int(2), Value::Int(5)]);
    command(conn, "COMMIT").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);

    // 수동 커밋: 새 트랜잭션을 열어 둔다. 사용자가 롤백하면 값이 돌아온다.
    conn.set_commit_mode(CommitMode::Manual)
        .await
        .expect("수동 커밋으로 바꿔야 한다");
    run_all(conn, &["BEGIN", "UPDATE w SET v = 3 WHERE id = 1"]).await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    command(conn, "ROLLBACK").await;
    assert_eq!(watch.get(), TransactionStatus::Idle);
    assert_eq!(values(conn).await, [Value::Int(2), Value::Int(5)]);
    conn.set_commit_mode(CommitMode::Auto)
        .await
        .expect("자동 커밋으로 바꿔야 한다");
}

/// 새 행(#104): `INSERT … RETURNING`이 넣은 행의 테이블 열을 돌려주고, 그 값이 서버의 행과 같다. 서버가 정한 키(시퀀스)와
/// 기본값이 보인다. 트랜잭션·저장점 안에서도 같다.
#[tokio::test(flavor = "multi_thread")]
async fn inserted_rows_are_read_back() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA app;
             CREATE TABLE app.s (id serial PRIMARY KEY, name text, made text NOT NULL DEFAULT 'auto');",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;
    let (target, _) =
        edit_target_of(conn.as_mut(), "SELECT id, name, made, id * 2 FROM app.s").await;
    let target = target.unwrap();
    assert_eq!(target.reread_columns(SqlDialect::Postgres), [0, 1, 2]);
    let text = |value: &str| Value::Text(value.into());
    let auto = text("auto");

    let mut inserted = Vec::new();
    let (name, id, made) = (text("a"), Value::Int(10), text("m"));
    for values in [vec![(1, &name)], vec![], vec![(0, &id), (2, &made)]] {
        let sql = target
            .insert_row_sql(&values, SqlDialect::Postgres, &ZONE)
            .unwrap();
        assert_eq!(sql.reread, Reread::Returning);
        let rows = all_rows(conn.as_mut(), &sql.insert).await;
        assert_eq!(rows.len(), 1, "{}", sql.insert);
        inserted.extend(rows);
    }
    assert_eq!(
        inserted,
        [
            vec![Value::Int(1), name, auto.clone()],
            vec![Value::Int(2), Value::Null, auto.clone()],
            vec![id, Value::Null, made],
        ]
    );
    assert_eq!(
        all_rows(
            conn.as_mut(),
            "SELECT id, name, made FROM app.s ORDER BY id"
        )
        .await,
        inserted
    );

    // 저장(#71)이 감싸는 저장점 안에서도 돌려준다. 시퀀스는 되돌리지 않는다.
    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "SAVEPOINT dadb_edit").await;
    let sql = target
        .insert_row_sql(&[], SqlDialect::Postgres, &ZONE)
        .unwrap();
    assert_eq!(
        all_rows(conn.as_mut(), &sql.insert).await,
        [vec![Value::Int(3), Value::Null, auto]]
    );
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(
        all_rows(conn.as_mut(), "SELECT count(*) FROM app.s").await,
        [vec![Value::Int(3)]]
    );
}
