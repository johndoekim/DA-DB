//! 셀 편집 1(#70): 결과 열의 출처와 바꾸는 SQL.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/make_sql.rs"]
mod make_sql;
#[path = "../../../core/tests/common/parameters.rs"]
mod parameters;

use dadb_core::{
    ColumnInfo, CommitMode, Connection, EditSqlError, EditTarget, Execution, FixedOffset,
    NotEditable, ObjectGroup, ObjectScope, OriginName, Reread, RowChange, Sameness, SqlDialect,
    TransactionStatus, Value, edit_relation, edit_target, row_keys, sameness,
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

/// 셀 편집 저장(#71)이 보내는 감싸기 문장이 모드마다 돈다. 자동 커밋은 `BEGIN`…`COMMIT`·`ROLLBACK`, 열린 트랜잭션은
/// 저장점(실패하면 `ROLLBACK TO SAVEPOINT` 뒤 앞서 한 일이 남는다), 수동 커밋은 `BEGIN` 뒤 열어 둔다(드라이버가 `BEGIN`을
/// 한 번 더 붙이지 않는다).
#[tokio::test]
async fn save_wrappers_run_in_each_mode() {
    let db = Db::new(
        "CREATE TABLE w (id INTEGER PRIMARY KEY, v INT); INSERT INTO w VALUES (1, 0), (2, 0);",
    );
    let mut conn = connect(&db.config()).await;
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
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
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

/// 새 행(#104): `INSERT … RETURNING`이 넣은 행의 테이블 열을 돌려주고, 그 값이 엔진의 행과 같다. 엔진이 정한 키
/// (`INTEGER PRIMARY KEY`)와 기본값이 보인다. 저장점 안에서도 같다.
#[tokio::test]
async fn inserted_rows_are_read_back() {
    let db = Db::new(
        "CREATE TABLE s (id INTEGER PRIMARY KEY, name TEXT, made TEXT NOT NULL DEFAULT 'auto');",
    );
    let mut conn = connect(&db.config()).await;
    let (target, _) = edit_target_of(conn.as_mut(), "SELECT id, name, made, id * 2 FROM s").await;
    let target = target.unwrap();
    let text = |value: &str| Value::Text(value.into());
    let auto = text("auto");

    let mut inserted = Vec::new();
    let (name, id, made) = (text("a"), Value::Int(10), text("m"));
    for values in [vec![(1, &name)], vec![], vec![(0, &id), (2, &made)]] {
        let sql = target
            .insert_row_sql(&values, SqlDialect::Sqlite, &ZONE)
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
        all_rows(conn.as_mut(), "SELECT id, name, made FROM s ORDER BY id").await,
        inserted
    );

    command(conn.as_mut(), "BEGIN").await;
    command(conn.as_mut(), "SAVEPOINT dadb_edit").await;
    let sql = target
        .insert_row_sql(&[], SqlDialect::Sqlite, &ZONE)
        .unwrap();
    assert_eq!(
        all_rows(conn.as_mut(), &sql.insert).await,
        [vec![Value::Int(11), Value::Null, auto]]
    );
    command(conn.as_mut(), "ROLLBACK TO SAVEPOINT dadb_edit").await;
    command(conn.as_mut(), "ROLLBACK").await;
    assert_eq!(
        all_rows(conn.as_mut(), "SELECT count(*) FROM s").await,
        [vec![Value::Int(3)]]
    );
}

/// 받은 행의 `columns`를 다시 읽어 견준다(#121). 행이 하나여야 한다.
async fn compare_again(
    conn: &mut dyn Connection,
    target: &EditTarget,
    row: &[Value],
    columns: &[usize],
) -> Vec<Sameness> {
    let sql = target
        .current_sql(row, columns, RowChange::Update, SqlDialect::Sqlite, &ZONE)
        .expect("읽는 문장을 만들어야 한다");
    let rows = all_rows(conn, &sql).await;
    assert_eq!(rows.len(), 1, "{sql}");
    columns
        .iter()
        .zip(&rows[0])
        .map(|(&col, current)| sameness(&row[col], current))
        .collect()
}

/// 지금 값 견주기(#121): 바뀌지 않은 칸은 같고, 다른 프로그램이 바꾼 칸만 다르다. 값의 종류만 바뀌어도(1과 '1') 다르다.
#[tokio::test]
async fn current_values_are_compared() {
    let db = Db::new(
        "CREATE TABLE every (id INTEGER PRIMARY KEY, name TEXT COLLATE NOCASE, r REAL, inf REAL,
             data BLOB, free, empty TEXT);
         INSERT INTO every VALUES (1, 'a', 0.1, 9e999, X'00FF', 1, NULL);",
    );
    let mut conn = connect(&db.config()).await;
    let (target, row) = edit_target_of(conn.as_mut(), "SELECT * FROM every").await;
    let target = target.unwrap();
    let columns = target.reread_columns(SqlDialect::Sqlite);
    let mut expected = vec![Sameness::Same; 7];
    assert_eq!(
        compare_again(conn.as_mut(), &target, &row, &columns).await,
        expected
    );

    db.other_program()
        .execute_batch("UPDATE every SET name = 'A', free = '1', empty = ''")
        .unwrap();
    for changed in [1, 5, 6] {
        expected[changed] = Sameness::Different;
    }
    assert_eq!(
        compare_again(conn.as_mut(), &target, &row, &columns).await,
        expected
    );
}

/// 지금 값을 읽은 뒤(#121) 다른 프로그램이 그 행을 바꾸면 둘 가운데 하나만 된다. 남의 변경을 덮어쓰는 일은 없다.
#[tokio::test]
async fn change_after_the_comparison_is_not_overwritten() {
    for journal in ["DELETE", "WAL"] {
        let db = Db::new(&format!(
            "PRAGMA journal_mode = {journal};
             CREATE TABLE t (id INTEGER PRIMARY KEY, v INT);
             INSERT INTO t VALUES (1, 1);"
        ));
        let mut conn = connect(&db.config()).await;
        let (target, row) = edit_target_of(conn.as_mut(), "SELECT id, v FROM t").await;
        let target = target.unwrap();
        command(conn.as_mut(), "BEGIN").await;
        assert_eq!(
            compare_again(conn.as_mut(), &target, &row, &[1]).await,
            [Sameness::Same],
            "{journal}"
        );

        let theirs = db.other_program().execute_batch("UPDATE t SET v = 2");
        let mine = target
            .update_sql(&row, &[(1, &Value::Int(3))], SqlDialect::Sqlite, &ZONE)
            .unwrap();
        let mine = run(conn.as_mut(), &mine).await;
        assert_ne!(theirs.is_ok(), mine.is_ok(), "{journal}");
        let end = if mine.is_ok() { "COMMIT" } else { "ROLLBACK" };
        command(conn.as_mut(), end).await;
        let left = if mine.is_ok() { 3 } else { 2 };
        assert_eq!(
            all_rows(conn.as_mut(), "SELECT v FROM t").await,
            [vec![Value::Int(left)]],
            "{journal}"
        );
    }
}

/// 틀(#164)은 채운 행만 넣고 바꾸고 지운다. 키로 찾는 문장은 고른 행만 읽는다.
#[tokio::test]
async fn made_sql_hits_its_rows() {
    let db = Db::new(
        "CREATE TABLE made (id INTEGER PRIMARY KEY AUTOINCREMENT, \"이름\" TEXT,
             \"unit price\" REAL, twice REAL AS (\"unit price\" * 2));
         CREATE TABLE made_line (order_id INT, line INT, note TEXT, PRIMARY KEY (order_id, line));
         CREATE TABLE made_code (code TEXT PRIMARY KEY);",
    );
    let mut conn = connect(&db.config()).await;

    make_sql::made_sql_hits_its_rows(conn.as_mut(), SqlDialect::Sqlite, "main").await;
    parameters::bound_values_come_back(conn.as_mut(), SqlDialect::Sqlite).await;
}
