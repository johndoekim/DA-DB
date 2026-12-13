//! 셀 편집 1(#70): 결과 열의 출처와 바꾸는 SQL.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    ColumnInfo, Connection, EditSqlError, EditTarget, Execution, FixedOffset, NotEditable,
    ObjectGroup, ObjectScope, OriginName, SqlDialect, Value, edit_relation, edit_target, row_keys,
};

use common::{CHUNK, Db, all_rows, command, connect, run};

const ZONE: FixedOffset = FixedOffset::UTC;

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
    // 결과 열 자리의 서브쿼리도 그 안의 테이블 열을 출처로 준다. 판별이 이런 문장을 막는다.
    assert_eq!(
        origins(
            conn.as_mut(),
            "SELECT (SELECT name FROM t x WHERE x.id = t.id) FROM t"
        )
        .await,
        [origin("main", "t", "name")]
    );
}

const EDIT_SETUP: &str = "CREATE TABLE e (id INTEGER PRIMARY KEY, name TEXT, data BLOB, r REAL);
     INSERT INTO e VALUES (1, 'a', x'00', 1.5), (2, 'b', NULL, NULL);
     CREATE TABLE n (k TEXT PRIMARY KEY, v INT);
     INSERT INTO n VALUES (NULL, 1), ('x', 2);
     CREATE TABLE plain (x INT);
     INSERT INTO plain VALUES (1);
     CREATE VIEW ev AS SELECT id, name FROM e;
     CREATE TABLE c (code TEXT COLLATE NOCASE NOT NULL, v INT, UNIQUE (code COLLATE BINARY));
     INSERT INTO c VALUES ('abc', 1), ('ABC', 2);";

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
    let target = match edit_relation(sql, SqlDialect::Sqlite, &origins) {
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
                SqlDialect::Sqlite,
            )
        }
    };
    (target, first)
}

/// 만든 `UPDATE`·`DELETE`·`INSERT`가 그 행만 바꾸고, 다시 읽은 값이 준 값과 같다. NUL이 든 글자도 그렇다.
#[tokio::test]
async fn built_statements_change_exactly_the_row() {
    let db = Db::new(EDIT_SETUP);
    let mut conn = connect(&db.config()).await;

    let (target, row) = edit_target_of(
        conn.as_mut(),
        "SELECT id, name, data, r, id * 2 FROM e WHERE id = 1",
    )
    .await;
    let target = target.unwrap();
    assert_eq!(target.key(), [0]);
    let name = Value::Text("O'Brien \\ 한글 😀\t\n\0끝".into());
    let data = Value::Bytes([0x00, 0x5c, 0x27, 0xff].into());
    let (new_id, r) = (Value::Int(5), Value::Float(0.1));
    let sql = target
        .update_sql(
            &row,
            &[(1, &name), (2, &data), (3, &r), (0, &new_id)],
            SqlDialect::Sqlite,
            &ZONE,
        )
        .unwrap();
    assert_eq!(command(conn.as_mut(), &sql).await, Some(1), "{sql}");

    let (target, row) = edit_target_of(conn.as_mut(), "SELECT id, name FROM e WHERE id = 2").await;
    let target = target.unwrap();
    let delete = target.delete_sql(&row, SqlDialect::Sqlite, &ZONE).unwrap();
    assert_eq!(command(conn.as_mut(), &delete).await, Some(1), "{delete}");
    let (id, other) = (Value::Int(7), Value::Text("c".into()));
    let insert = target
        .insert_sql(&[(0, &id), (1, &other)], SqlDialect::Sqlite, &ZONE)
        .unwrap();
    assert_eq!(command(conn.as_mut(), &insert).await, Some(1), "{insert}");

    assert_eq!(
        all_rows(conn.as_mut(), "SELECT id, name, data, r FROM e ORDER BY id").await,
        [
            vec![new_id, name, data, r],
            vec![id, other, Value::Null, Value::Null],
        ]
    );
}

/// SQLite 엔진은 `INTEGER PRIMARY KEY`가 아닌 기본 키 열에 NULL을 받는다. 그 행은 가리킬 수 없다.
#[tokio::test]
async fn null_primary_key_rows_cannot_be_addressed() {
    let db = Db::new(EDIT_SETUP);
    let mut conn = connect(&db.config()).await;

    let (target, row) = edit_target_of(conn.as_mut(), "SELECT k, v FROM n ORDER BY v").await;
    let v = Value::Int(9);
    assert_eq!(
        target
            .unwrap()
            .update_sql(&row, &[(1, &v)], SqlDialect::Sqlite, &ZONE),
        Err(EditSqlError::NullKey { column: "k".into() })
    );
}

/// 판별이 막는 결과들. 실제 엔진의 출처와 카탈로그로 본다.
#[tokio::test]
async fn results_that_cannot_be_edited() {
    let db = Db::new(EDIT_SETUP);
    let mut conn = connect(&db.config()).await;

    let cases = [
        (
            "SELECT a.id, b.name FROM e a JOIN e b ON b.id = a.id",
            NotEditable::NotOneRelation,
        ),
        ("SELECT count(*) FROM e", NotEditable::NoTableColumns),
        // 엔진은 서브쿼리 열에도 `e.name`을 출처로 준다. 그 값은 다른 행의 것이다.
        (
            "SELECT id, (SELECT name FROM e AS x WHERE x.id = e.id + 1) AS next_name FROM e",
            NotEditable::NotOneRelation,
        ),
        // 엔진은 뷰를 지나 아래 테이블을 출처로 준다. 문장의 이름(뷰)과 다르다.
        ("SELECT * FROM ev", NotEditable::OtherRelation),
        ("SELECT x FROM plain", NotEditable::NoKey),
        (
            "SELECT name FROM e",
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

/// 고유 제약의 정렬이 열의 정렬과 달라도(열은 대소문자 무시, 제약은 바이트) 키는 그 행 하나만 가리킨다.
#[tokio::test]
async fn text_keys_compare_bytes() {
    let db = Db::new(EDIT_SETUP);
    let mut conn = connect(&db.config()).await;

    let (target, row) = edit_target_of(conn.as_mut(), "SELECT code, v FROM c WHERE v = 1").await;
    let target = target.unwrap();
    let delete = target.delete_sql(&row, SqlDialect::Sqlite, &ZONE).unwrap();
    assert_eq!(command(conn.as_mut(), &delete).await, Some(1), "{delete}");
    assert_eq!(
        all_rows(conn.as_mut(), "SELECT code, v FROM c").await,
        [vec![Value::Text("ABC".into()), Value::Int(2)]]
    );
}
