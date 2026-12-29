//! 셀 편집(#70, #71): 결과 열의 출처와 바꾸는 SQL. 엔진이 출처를 알려 주지 않아 드라이버가 문장을 읽어 정한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/make_sql.rs"]
mod make_sql;
#[path = "../../../core/tests/common/parameters.rs"]
mod parameters;

use dadb_core::{
    ColumnInfo, CommitMode, Connection, EditTarget, EditTransaction, Execution, FixedOffset,
    NotEditable, ObjectGroup, ObjectScope, OriginName, Reread, RowChange, Sameness, SqlDialect,
    Value, edit_relation, edit_target, row_keys, sameness,
};

use common::{CHUNK, Db, all_rows, command, connect, run, run_all};

const DIALECT: SqlDialect = SqlDialect::DuckDb;
const ZONE: FixedOffset = FixedOffset::UTC;

const SETUP: &str = r#"
CREATE TABLE t(id INTEGER PRIMARY KEY, name VARCHAR, "Mixed Case" INTEGER, pos STRUCT(id INTEGER, x INTEGER));
CREATE TABLE u(id INTEGER, t_id INTEGER);
CREATE VIEW v AS SELECT id, name FROM t;
CREATE SCHEMA s;
CREATE TABLE s.t(id INTEGER PRIMARY KEY, other VARCHAR);
INSERT INTO t VALUES (1, 'a', 2, {'id': 7, 'x': 8});
INSERT INTO s.t VALUES (1, 'z');
"#;

async fn origins(conn: &mut dyn Connection, sql: &str) -> Vec<Option<OriginName>> {
    let columns: Vec<ColumnInfo> = match conn.execute(sql).await {
        Ok(Execution::Rows(stream)) => stream.columns().to_vec(),
        Ok(Execution::Command { .. }) => panic!("열이 있는 결과여야 한다: {sql}"),
        Err(err) => panic!("실행해야 한다: {err}: {sql}"),
    };
    conn.column_origins(&columns)
        .await
        .expect("출처를 찾아야 한다")
}

/// 출처를 `스키마.테이블.열`로. 없으면 `-`다.
async fn shown(conn: &mut dyn Connection, sql: &str) -> Vec<String> {
    origins(conn, sql)
        .await
        .into_iter()
        .map(|origin| {
            origin.map_or_else(
                || "-".into(),
                |origin| {
                    assert_eq!(origin.database, None, "{sql}");
                    format!("{}.{}.{}", origin.schema, origin.relation, origin.column)
                },
            )
        })
        .collect()
}

#[tokio::test]
async fn table_columns_have_origins_and_expressions_do_not() {
    let db = Db::new(SETUP).await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let all = [
        "main.t.id",
        "main.t.name",
        "main.t.Mixed Case",
        "main.t.pos",
    ];
    for whole in [
        "SELECT * FROM t",
        "FROM t",
        "FROM t x SELECT x.* WHERE id > 0",
        "select * from MAIN.T where id > 0 order by name limit 5 -- 끝",
        "SELECT * FROM \"main\".\"t\" AS x",
        "/* 앞 */ SELECT x.* FROM t x",
    ] {
        assert_eq!(shown(conn, whole).await, all, "{whole}");
    }
    assert_eq!(
        shown(
            conn,
            "SELECT x.ID, x.name AS n, x.\"Mixed Case\", x.id + 1, count(*) OVER (), 'k', name || '', \
             x.rowid, x.pos.id, id::VARCHAR FROM t x"
        )
        .await,
        [
            "main.t.id",
            "main.t.name",
            "main.t.Mixed Case",
            "-", "-", "-", "-", "-", "-", "-",
        ]
    );
    // `pos.id`는 테이블의 `id`가 아니라 구조체의 칸이다.
    assert_eq!(
        shown(conn, "SELECT pos.id, t.id FROM t").await,
        ["-", "main.t.id"]
    );
    assert_eq!(
        shown(conn, "SELECT id, t.*  FROM s.t").await,
        ["s.t.id", "s.t.id", "s.t.other"]
    );
}

/// 자리나 테이블이 확실하지 않으면 출처를 주지 않는다. 다른 테이블을 고치게 되는 것보다 고치지 못하는 쪽이 낫다.
#[tokio::test]
async fn unclear_columns_have_no_origin() {
    let db = Db::new(SETUP).await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    for sql in [
        "SELECT t.id, u.id FROM t JOIN u ON u.t_id = t.id",
        "SELECT * EXCLUDE (name) FROM t",
        "SELECT * REPLACE (1 AS id) FROM t",
        "SELECT COLUMNS('i.*') FROM t",
        "SELECT * FROM t AS x(name, id)",
        "WITH t AS (SELECT 1 AS id) SELECT id FROM t",
        "SELECT id FROM (SELECT id FROM t)",
        "SELECT * FROM range(3)",
        "SELECT * FROM (VALUES (1)) x(id)",
        "SELECT id FROM t UNION ALL SELECT id FROM u",
        "DESCRIBE t",
        "PRAGMA table_info('t')",
        "SELECT (SELECT max(id) FROM u) FROM t",
        "EXPLAIN SELECT * FROM t",
    ] {
        let found = shown(conn, sql).await;
        assert!(
            !found.is_empty() && found.iter().all(|origin| origin == "-"),
            "{sql}: {found:?}"
        );
    }
}

/// 같은 글이라도 `USE`, 임시 테이블, 붙인 DB에 따라 다른 테이블을 읽는다.
#[tokio::test]
async fn names_follow_the_connection() {
    let db = Db::new(SETUP).await;
    let other = Db::new("CREATE TABLE t(id INTEGER PRIMARY KEY, far INTEGER); CREATE SCHEMA s; CREATE TABLE s.t(id INTEGER)").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();

    run(conn, "USE s").await.unwrap();
    assert_eq!(shown(conn, "SELECT id FROM t").await, ["s.t.id"]);
    assert_eq!(shown(conn, "SELECT id FROM main.t").await, ["main.t.id"]);
    // 정한 스키마에 없으면 `main`에서 찾는다.
    assert_eq!(shown(conn, "SELECT id FROM u").await, ["main.u.id"]);
    run(conn, "USE main").await.unwrap();

    run(conn, "CREATE TEMP TABLE u(id INTEGER)").await.unwrap();
    assert_eq!(shown(conn, "SELECT id FROM u").await, ["-"]);
    run(conn, "DROP TABLE u").await.unwrap();
    assert_eq!(shown(conn, "SELECT id FROM u").await, ["main.u.id"]);

    let path = other.path.display().to_string();
    run(conn, &format!("ATTACH '{path}' AS s")).await.unwrap();
    for sql in ["SELECT id FROM s.main.t", "SELECT id FROM s.s.t"] {
        assert_eq!(shown(conn, sql).await, ["-"], "{sql}");
    }
    assert_eq!(shown(conn, "SELECT id FROM t").await, ["main.t.id"]);
    run(conn, "USE s.main").await.unwrap();
    assert_eq!(shown(conn, "SELECT id FROM t").await, ["-"]);
}

/// 출처를 묻는 일이 트랜잭션을 망치지 않는다. 못 쓰게 된 트랜잭션에서는 묻지 않는다.
#[tokio::test]
async fn asking_for_origins_leaves_the_transaction_alone() {
    let db = Db::new(SETUP).await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    command(conn, "BEGIN").await;
    command(conn, "CREATE TABLE fresh(id INTEGER PRIMARY KEY)").await;
    assert_eq!(shown(conn, "SELECT * FROM fresh").await, ["main.fresh.id"]);
    assert!(run(conn, "SELECT nope FROM fresh").await.is_err());
    assert!(run(conn, "SELECT * FROM fresh").await.is_err());
    command(conn, "ROLLBACK").await;
    assert_eq!(shown(conn, "SELECT id FROM t").await, ["main.t.id"]);
}

const EDIT_SETUP: &str = r#"
CREATE TABLE e(id INTEGER PRIMARY KEY, name VARCHAR, data BLOB, r DOUBLE, big HUGEINT, day DATE,
    "at" TIMESTAMP, tz TIMESTAMPTZ, ok BOOLEAN, price DECIMAL(12,2), uid UUID, twice INTEGER AS (id * 2));
INSERT INTO e VALUES (1, 'a', '\x00'::BLOB, 1.5, 1, '2026-01-01', '2026-01-01 00:00:00',
    '2026-01-01 00:00:00+00', true, 1.5, '00000000-0000-0000-0000-000000000001'), (2, 'b', NULL, NULL,
    NULL, NULL, NULL, NULL, NULL, NULL, NULL);
CREATE TABLE plain(x INTEGER);
INSERT INTO plain VALUES (1);
CREATE VIEW ev AS SELECT id, name FROM e;
CREATE TABLE c(code VARCHAR COLLATE nocase NOT NULL UNIQUE, v INTEGER);
INSERT INTO c VALUES ('abc', 1);
"#;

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
    let target = match edit_relation(sql, DIALECT, &origins) {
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
                DIALECT,
            )
        }
    };
    (target, first)
}

/// 만든 `UPDATE`·`DELETE`·`INSERT`가 그 행만 바꾸고, 다시 읽은 값이 준 값과 같다.
#[tokio::test]
async fn built_statements_change_exactly_the_row() {
    let db = Db::new(EDIT_SETUP).await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let select = "SELECT * FROM e WHERE id = 1";
    let (target, row) = edit_target_of(conn, select).await;
    let target = target.unwrap();
    assert_eq!(target.key(), [0]);
    // 둘째 행의 값을 엔진에서 만들어 첫 행에 적는다.
    let wanted = all_rows(
        conn,
        "SELECT 5, 'O''Brien \\ 한글 😀' || chr(9) || chr(10) || '끝', '\\x00\\x5c\\x27\\xff'::BLOB, 0.1::DOUBLE, \
           -170141183460469231731687303715884105727::HUGEINT, DATE '0044-03-15 (BC)', \
           TIMESTAMP '2026-12-29 21:00:00.123456', TIMESTAMPTZ '2026-12-29 21:00:00.5+09', false, \
           -99.05::DECIMAL(12,2), 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::UUID",
    )
    .await
    .remove(0);
    let changes: Vec<(usize, &Value)> = wanted.iter().enumerate().collect();
    let sql = target.update_sql(&row, &changes, DIALECT, &ZONE).unwrap();
    assert_eq!(command(conn, &sql).await, Some(1), "{sql}");
    let now = all_rows(conn, "SELECT * FROM e WHERE id = 5")
        .await
        .remove(0);
    assert_eq!(now[..11], wanted[..], "{sql}");
    assert_eq!(now[11], Value::Int(10), "계산하는 열");

    let (target, row) = edit_target_of(conn, "SELECT id, name FROM e WHERE id = 2").await;
    let target = target.unwrap();
    let delete = target.delete_sql(&row, DIALECT, &ZONE).unwrap();
    assert_eq!(command(conn, &delete).await, Some(1), "{delete}");
    let (id, other) = (Value::Int(7), Value::Text("c".into()));
    let insert = target
        .insert_sql(&[(0, &id), (1, &other)], DIALECT, &ZONE)
        .unwrap();
    assert_eq!(command(conn, &insert).await, Some(1), "{insert}");
    assert_eq!(
        all_rows(conn, "SELECT id, name FROM e ORDER BY id").await,
        [vec![Value::Int(5), wanted[1].clone()], vec![id, other]]
    );
}

#[tokio::test]
async fn results_that_cannot_be_edited() {
    let db = Db::new(EDIT_SETUP).await;
    let mut conn = connect(&db.config()).await;
    for (sql, reason) in [
        (
            "SELECT a.id, b.name FROM e a JOIN e b ON b.id = a.id",
            NotEditable::NotOneRelation,
        ),
        ("SELECT count(*) FROM e", NotEditable::NoTableColumns),
        ("SELECT * FROM ev", NotEditable::NoKey),
        ("SELECT x FROM plain", NotEditable::NoKey),
        (
            "SELECT name FROM e",
            NotEditable::KeyNotInResult {
                key: ["id".into()].into(),
            },
        ),
    ] {
        assert_eq!(
            edit_target_of(conn.as_mut(), sql).await.0,
            Err(reason),
            "{sql}"
        );
    }
}

/// 새 행(#104): `INSERT … RETURNING`이 넣은 행을 돌려준다. 엔진이 정한 기본값이 보인다.
#[tokio::test]
async fn inserted_rows_are_read_back() {
    let db = Db::new(
        "CREATE SEQUENCE ids; CREATE TABLE s(id INTEGER PRIMARY KEY DEFAULT nextval('ids'), \
         name VARCHAR, made VARCHAR NOT NULL DEFAULT 'auto')",
    )
    .await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let (target, _) = edit_target_of(conn, "SELECT id, name, made, id * 2 FROM s").await;
    let target = target.unwrap();
    let text = |value: &str| Value::Text(value.into());
    let (name, id, made) = (text("a"), Value::Int(10), text("m"));
    let mut inserted = Vec::new();
    for values in [vec![(1, &name)], vec![], vec![(0, &id), (2, &made)]] {
        let sql = target.insert_row_sql(&values, DIALECT, &ZONE).unwrap();
        assert_eq!(sql.reread, Reread::Returning);
        inserted.extend(all_rows(conn, &sql.insert).await);
    }
    assert_eq!(
        inserted,
        [
            vec![Value::Int(1), name, text("auto")],
            vec![Value::Int(2), Value::Null, text("auto")],
            vec![id, Value::Null, made],
        ]
    );
    assert_eq!(
        all_rows(conn, "SELECT id, name, made FROM s ORDER BY id").await,
        inserted
    );
}

/// 지금 값 견주기(#121): 바뀌지 않은 칸은 같고, 다른 연결이 바꾼 칸만 다르다.
#[tokio::test]
async fn current_values_are_compared() {
    let db = Db::new(EDIT_SETUP).await;
    let mut conn = connect(&db.config()).await;
    let mut other = connect(&db.config()).await;
    let conn = conn.as_mut();
    let (target, row) = edit_target_of(conn, "SELECT * FROM e WHERE id = 1").await;
    let target = target.unwrap();
    let columns = target.reread_columns(DIALECT);
    let compare = async |conn: &mut dyn Connection| -> Vec<usize> {
        let sql = target
            .current_sql(&row, &columns, RowChange::Update, DIALECT, &ZONE)
            .expect("읽는 문장을 만들어야 한다");
        let rows = all_rows(conn, &sql).await;
        assert_eq!(rows.len(), 1, "{sql}");
        columns
            .iter()
            .zip(&rows[0])
            .filter(|(col, current)| sameness(&row[**col], current) != Sameness::Same)
            .map(|(col, _)| *col)
            .collect()
    };
    assert_eq!(compare(conn).await, [0; 0]);
    command(
        other.as_mut(),
        "UPDATE e SET name = 'A', r = 1.25, tz = '2026-01-01 00:00:00.000001+00' WHERE id = 1",
    )
    .await;
    assert_eq!(compare(conn).await, [1, 3, 7]);
}

/// 저장(#71)이 보내는 감싸기 문장이 돈다. 저장점이 없어, 사용자가 연 트랜잭션 안에서는 저장하지 않는다.
#[tokio::test]
async fn saves_are_wrapped_in_their_own_transaction() {
    let db = Db::new(EDIT_SETUP).await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let wrapper = EditTransaction::new(DIALECT, CommitMode::Auto).expect("트랜잭션이 있다");
    assert!(wrapper.savepoint.is_none());
    command(conn, wrapper.begin).await;
    command(conn, "UPDATE e SET name = 'x' WHERE id = 1").await;
    assert!(run(conn, "UPDATE e SET id = 2 WHERE id = 1").await.is_err());
    command(conn, "ROLLBACK").await;
    assert_eq!(
        all_rows(conn, "SELECT name FROM e ORDER BY id").await,
        [[Value::Text("a".into())], [Value::Text("b".into())]]
    );
}

/// 틀(#164)은 채운 행만 넣고 바꾸고 지운다. 키로 찾는 문장은 고른 행만 읽는다.
#[tokio::test]
async fn made_sql_hits_its_rows() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    run_all(
        conn,
        "CREATE SEQUENCE made_ids;
         CREATE TABLE made(id INTEGER PRIMARY KEY DEFAULT nextval('made_ids'), \"이름\" VARCHAR,
             \"unit price\" DOUBLE, twice DOUBLE AS (\"unit price\" * 2));
         CREATE TABLE made_line(order_id INT, line INT, note VARCHAR, PRIMARY KEY (order_id, line));
         CREATE TABLE made_code(code VARCHAR PRIMARY KEY);",
    )
    .await;
    make_sql::made_sql_hits_its_rows(conn, DIALECT, "main").await;
    parameters::bound_values_come_back(conn, DIALECT).await;
}
