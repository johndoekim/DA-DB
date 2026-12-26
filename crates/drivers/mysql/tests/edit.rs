//! 셀 편집 1(#70): 결과 열의 출처와 바꾸는 SQL. 네 서버에서 확인한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/make_sql.rs"]
mod make_sql;
#[path = "../../../core/tests/common/parameters.rs"]
mod parameters;

use dadb_core::{
    ColumnInfo, CommitMode, Connection, ConstraintKind, EditTarget, Execution, FixedOffset,
    NotEditable, ObjectDetail, ObjectGroup, ObjectScope, OriginName, Reread, RowChange, Sameness,
    SqlDialect, TransactionStatus, Value, edit_relation, edit_target, row_keys, sameness,
};

use common::{
    CHUNK, DATABASE, MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server,
    all_rows, command, connect, native_code, start,
};

const ZONE: FixedOffset = FixedOffset::UTC;

const SETUP: &[&str] = &[
    "CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(20), `Mixed Case` INT)",
    "CREATE TABLE u (id INT, t_id INT)",
    "CREATE VIEW v AS SELECT id, name FROM t",
    "INSERT INTO t VALUES (1, 'a', 2)",
    "INSERT INTO u VALUES (10, 1)",
];

/// 만든 SQL(#164)이 듣는 테이블.
const MADE: &[&str] = &[
    "CREATE TABLE made (id INT AUTO_INCREMENT PRIMARY KEY, `이름` VARCHAR(20),
        `unit price` DECIMAL(10, 1), twice DECIMAL(11, 1) AS (`unit price` * 2) STORED)",
    "CREATE TABLE made_line (order_id INT, line INT, note VARCHAR(20),
        PRIMARY KEY (order_id, line))",
    "CREATE TABLE made_code (code VARCHAR(20) PRIMARY KEY)",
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
    same_value_update_counts_matched_row(server, conn.as_mut()).await;
    save_wrappers_run_in_each_mode(conn.as_mut()).await;
    inserted_rows_are_read_back(server, conn.as_mut()).await;
    for sql in MADE {
        command(conn.as_mut(), sql).await;
    }
    make_sql::made_sql_hits_its_rows(conn.as_mut(), SqlDialect::MySql, DATABASE).await;
    parameters::bound_values_come_back(conn.as_mut(), SqlDialect::MySql).await;
    let mut other = connect(&running.config().await).await;
    current_values_are_compared(server, conn.as_mut(), other.as_mut()).await;
}

/// 같은 값으로 고쳐도 영향받은 행은 맞은 행 수라 1이다(`CLIENT_FOUND_ROWS`, #71). 셀 편집 저장은 1이 아니면 되돌린다.
async fn same_value_update_counts_matched_row(server: Server, conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE w (id INT PRIMARY KEY, v INT) ENGINE = InnoDB",
    )
    .await;
    command(conn, "INSERT INTO w VALUES (1, 0), (2, 0)").await;
    assert_eq!(
        command(conn, "UPDATE w SET v = 0 WHERE id = 1").await,
        Some(1),
        "{server:?}"
    );
    assert_eq!(
        command(conn, "UPDATE w SET v = 0 WHERE id = 3").await,
        Some(0),
        "{server:?}"
    );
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
    // 앞에서 넣은 행을 키로 가리킨다. 모드마다 값을 바꾸는 것은 앞 행과 섞이지 않게 하려는 것이다(같은 값도 1로 센다,
    // `same_value_update_counts_matched_row`).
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

/// 셀 편집 저장(#71)이 보내는 감싸기 문장이 모드마다 돈다. 자동 커밋은 `BEGIN`…`COMMIT`·`ROLLBACK`, 열린 트랜잭션은
/// 저장점(실패하면 `ROLLBACK TO SAVEPOINT` 뒤 앞서 한 일이 남는다), 수동 커밋은 `BEGIN` 뒤 열어 둔다(드라이버가 `BEGIN`을
/// 한 번 더 붙이지 않는다). 테이블 `w`는 [`same_value_update_counts_matched_row`]가 만든다.
async fn save_wrappers_run_in_each_mode(conn: &mut dyn Connection) {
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

/// 고칠 대상(화면이 밟는 차례)에 테이블 열 정보로 자동 번호 키를 적는다(#104).
async fn insert_target_of(conn: &mut dyn Connection, sql: &str) -> EditTarget {
    let target = edit_target_of(conn, sql).await.0.expect("고칠 수 있다");
    let details = conn
        .relation_details(target.schema(), target.relation())
        .await
        .expect("열 정보를 읽어야 한다")
        .expect("테이블이 있다");
    target.with_column_sources(&details.columns, SqlDialect::MySql)
}

/// 새 행(#104): `INSERT` 바로 뒤의 `SELECT`가 넣은 행을 읽는다. 주지 않은 자동 번호 키는 `LAST_INSERT_ID()`로, 준 키는 그
/// 키로 읽는다(앞 `INSERT`가 남긴 번호를 쓰지 않는다). 트랜잭션 안에서도 같다. 키가 자동 번호가 아니면 다시 읽지 못한다.
async fn inserted_rows_are_read_back(server: Server, conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE ai (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(20), \
         made VARCHAR(10) NOT NULL DEFAULT 'auto')",
    )
    .await;
    command(
        conn,
        "CREATE TABLE dk (code VARCHAR(10) NOT NULL DEFAULT 'k' PRIMARY KEY, \
         n INT NOT NULL AUTO_INCREMENT, UNIQUE KEY (n))",
    )
    .await;
    let target = insert_target_of(conn, "SELECT id, name, made, id * 2 FROM ai").await;
    let text = |value: &str| Value::Text(value.into());
    let auto = text("auto");

    let mut inserted = Vec::new();
    let (name, id, made) = (text("a"), Value::Int(10), text("m"));
    for values in [
        vec![(1, &name)],
        vec![],
        vec![(0, &id), (2, &made)],
        vec![(0, &Value::Null)],
    ] {
        let sql = target
            .insert_row_sql(&values, SqlDialect::MySql, &ZONE)
            .expect("넣는 문장을 만든다");
        assert_eq!(
            command(conn, &sql.insert).await,
            Some(1),
            "{server:?} {}",
            sql.insert
        );
        let Reread::Select(select) = sql.reread else {
            panic!("{server:?} 다시 읽어야 한다: {}", sql.insert);
        };
        let rows = all_rows(conn, &select).await;
        assert_eq!(rows.len(), 1, "{server:?} {select}");
        inserted.extend(rows);
    }
    assert_eq!(
        inserted,
        [
            vec![Value::Int(1), name, auto.clone()],
            vec![Value::Int(2), Value::Null, auto.clone()],
            vec![id, Value::Null, made],
            vec![Value::Int(11), Value::Null, auto.clone()],
        ],
        "{server:?}"
    );
    assert_eq!(
        all_rows(conn, "SELECT id, name, made FROM ai ORDER BY id").await,
        inserted,
        "{server:?}"
    );

    // 트랜잭션 안에서 넣은 행도 읽는다.
    command(conn, "BEGIN").await;
    let sql = target
        .insert_row_sql(&[], SqlDialect::MySql, &ZONE)
        .expect("넣는 문장을 만든다");
    command(conn, &sql.insert).await;
    let Reread::Select(select) = sql.reread else {
        panic!("{server:?} 다시 읽어야 한다");
    };
    assert_eq!(
        all_rows(conn, &select).await,
        [vec![Value::Int(12), Value::Null, auto]],
        "{server:?}"
    );
    command(conn, "ROLLBACK").await;

    // 키(code)는 기본값이고 자동 번호 열(n)은 키가 아니다. LAST_INSERT_ID()는 n의 번호라 키를 가리키지 못한다.
    let target = insert_target_of(conn, "SELECT code, n FROM dk").await;
    assert_eq!(
        target
            .insert_row_sql(&[], SqlDialect::MySql, &ZONE)
            .expect("넣는 문장을 만든다")
            .reread,
        Reread::Unavailable,
        "{server:?}"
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
        .current_sql(row, columns, RowChange::Update, SqlDialect::MySql, &ZONE)
        .expect("읽는 문장을 만들어야 한다");
    let rows = all_rows(conn, &sql).await;
    assert_eq!(rows.len(), 1, "{sql}");
    columns
        .iter()
        .zip(&rows[0])
        .map(|(&col, current)| sameness(&row[col], current))
        .collect()
}

/// 지금 값 견주기(#121): 바뀌지 않은 칸은 어떤 타입이든 같고, 다른 세션이 바꾼 칸만 다르다. 트랜잭션이 이미 시작했어도 지금
/// 값을 읽고(`MariaDB`는 거절한다), 읽은 행은 트랜잭션이 끝날 때까지 다른 세션이 바꾸지 못한다.
async fn current_values_are_compared(
    server: Server,
    conn: &mut dyn Connection,
    other: &mut dyn Connection,
) {
    for sql in [
        "CREATE TABLE every (
             id INT PRIMARY KEY, name VARCHAR(20) COLLATE utf8mb4_general_ci, padded CHAR(5),
             f4 FLOAT, f8 DOUBLE, amount DECIMAL(10, 2), at DATETIME(6), stamp TIMESTAMP(3) NULL,
             clock TIME(6), day DATE, yr YEAR, doc JSON, raw VARBINARY(10), bits BIT(9),
             feeling ENUM('sad', 'happy'), tags SET('a', 'b'), big BIGINT UNSIGNED, note TEXT
         ) DEFAULT CHARSET = utf8mb4 ENGINE = InnoDB",
        "INSERT INTO every VALUES (
             1, 'a', 'ab', 0.1, 1e300, 1.5, '2026-11-21 11:02:53.123456', '2026-11-21 11:02:53.123',
             '-12:00:00.5', '2026-11-21', 2026, '{\"b\": 1, \"a\": 1.0}', X'00FF', b'101',
             'happy', 'a,b', 18446744073709551615, NULL)",
    ] {
        command(conn, sql).await;
    }
    let (target, row) = edit_target_of(conn, "SELECT * FROM every").await;
    let target = target.expect("고칠 수 있어야 한다");
    let columns = target.reread_columns(SqlDialect::MySql);
    assert_eq!(columns.len(), row.len(), "{server:?}");
    let unchanged = vec![Sameness::Same; columns.len()];
    assert_eq!(
        compare_again(conn, &target, &row, &columns).await,
        unchanged,
        "{server:?}"
    );

    command(conn, "BEGIN").await;
    // 트랜잭션이 볼 시점을 정한다. 잠그지 않는 읽기는 이 뒤의 변경을 보지 못한다.
    all_rows(conn, "SELECT name FROM every").await;
    // 정렬로는 같은 글자다.
    command(other, "UPDATE every SET name = 'A', note = ''").await;
    if server.is_mariadb() {
        // 이미 본 행이 그사이 바뀌었으면 잠그는 읽기를 거절하고 트랜잭션 전체를 되돌린다(innodb_snapshot_isolation,
        // 11.6부터 기본). 견주지 않고 보낸 `UPDATE`도 똑같이 거절하므로 남의 값을 덮어쓰지 않는다.
        let sql = target
            .current_sql(&row, &[1], RowChange::Update, SqlDialect::MySql, &ZONE)
            .expect("읽는 문장을 만들어야 한다");
        let refused = match conn.execute(&sql).await {
            Err(error) => native_code(&error),
            Ok(_) => panic!("{server:?}: 읽기를 거절해야 한다"),
        };
        assert_eq!(refused, Some(1020), "{server:?}");
        command(conn, "BEGIN").await;
    }
    let mut changed = unchanged;
    changed[1] = Sameness::Different;
    changed[17] = Sameness::Different;
    assert_eq!(
        compare_again(conn, &target, &row, &columns).await,
        changed,
        "{server:?}"
    );
    command(other, "SET SESSION innodb_lock_wait_timeout = 1").await;
    let refused = match other.execute("UPDATE every SET name = 'b'").await {
        Err(error) => native_code(&error),
        Ok(_) => panic!("{server:?}: 행이 잠겨 있어야 한다"),
    };
    assert_eq!(refused, Some(1205), "{server:?}");
    command(conn, "ROLLBACK").await;
}
