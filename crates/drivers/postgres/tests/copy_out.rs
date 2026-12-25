//! `COPY … TO STDOUT`을 결과로 받는다(#82).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{
    CHUNK, all_rows, backend_pid, cancel_during, command, connect, first_chunk, observer,
    start_postgres,
};
use dadb_core::{
    AccessMode, ChunkLimit, ClientCopy, ColumnKind, CommitMode, Connection, Execution, QueryError,
    TransactionStatus, Value,
};

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

/// 결과의 열 이름. 결과는 받지 않고 버린다.
async fn column_names(conn: &mut dyn Connection, sql: &str) -> Vec<String> {
    let Execution::Rows(stream) = conn.execute(sql).await.expect("실행되어야 한다") else {
        panic!("열이 있는 결과여야 한다: {sql}");
    };
    for column in stream.columns().iter() {
        assert_eq!(&*column.db_type, "text", "{sql}");
        assert_eq!(column.kind, ColumnKind::Text, "{sql}");
    }
    stream
        .columns()
        .iter()
        .map(|column| column.name.to_string())
        .collect()
}

async fn create_people(conn: &mut dyn Connection) {
    command(conn, "CREATE TABLE people (id int, name text, note text)").await;
    command(
        conn,
        "INSERT INTO people VALUES (1, 'kim', NULL), (2, E'a\\tb\\\\c', 'x,y'), (3, '한글', '')",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn text_copy_shows_rows_named_by_the_table() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    create_people(&mut *conn).await;

    let sql = "COPY people TO STDOUT";
    assert_eq!(column_names(&mut *conn, sql).await, ["id", "name", "note"]);
    assert_eq!(
        all_rows(&mut *conn, sql).await,
        [
            vec![text("1"), text("kim"), Value::Null],
            vec![text("2"), text("a\tb\\c"), text("x,y")],
            vec![text("3"), text("한글"), text("")],
        ]
    );
    // 열 목록은 그 순서대로다.
    let sql = "COPY people (note, id) TO STDOUT";
    assert_eq!(column_names(&mut *conn, sql).await, ["note", "id"]);
    assert_eq!(all_rows(&mut *conn, sql).await[0], [Value::Null, text("1")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn csv_copy_reads_quotes_and_header() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let sql =
        "COPY (SELECT 'a,b' AS x, E'two\\nlines' AS y, NULL AS z, '' AS w) TO STDOUT WITH CSV";
    assert_eq!(column_names(&mut *conn, sql).await, ["x", "y", "z", "w"]);
    assert_eq!(
        all_rows(&mut *conn, sql).await,
        [vec![text("a,b"), text("two\nlines"), Value::Null, text("")]]
    );

    // 머리글 줄이 열 이름이다. 이름은 쓴 그대로다.
    let sql = "COPY (SELECT 1 AS \"Id\", 'q\"x' AS \"이름, 둘\") TO STDOUT (FORMAT csv, HEADER, \
        DELIMITER ';')";
    assert_eq!(column_names(&mut *conn, sql).await, ["Id", "이름, 둘"]);
    assert_eq!(
        all_rows(&mut *conn, sql).await,
        [vec![text("1"), text("q\"x")]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_copy_has_columns_and_no_rows() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    create_people(&mut *conn).await;

    let sql = "COPY (SELECT * FROM people WHERE false) TO STDOUT";
    let Execution::Rows(mut stream) = conn.execute(sql).await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };
    assert_eq!(stream.columns().len(), 3);
    assert!(stream.finished(), "줄이 없으면 바로 끝난다");
    assert!(stream.next_chunk(CHUNK).await.unwrap().is_none());
    drop(stream);

    // 머리글만 있는 결과도 열이 있다.
    let sql = "COPY (SELECT 1 AS a WHERE false) TO STDOUT WITH CSV HEADER";
    assert_eq!(column_names(&mut *conn, sql).await, ["a"]);
    assert_eq!(all_rows(&mut *conn, sql).await, Vec::<Vec<Value>>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_options_show_whole_lines() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    // 유니코드 이스케이프 문자열은 읽지 않는다. 줄을 통째로 보인다.
    let sql = "COPY (SELECT 1, 2) TO STDOUT (NULL U&'\\0041')";
    assert_eq!(column_names(&mut *conn, sql).await, ["COPY"]);
    assert_eq!(all_rows(&mut *conn, sql).await, [vec![text("1\t2")]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn large_copy_arrives_in_chunks() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let Execution::Rows(mut stream) = conn
        .execute("COPY (SELECT generate_series(1, 2500)) TO STDOUT")
        .await
        .unwrap()
    else {
        panic!("열이 있는 결과여야 한다");
    };
    let mut sizes = Vec::new();
    while let Some(chunk) = stream.next_chunk(CHUNK).await.unwrap() {
        sizes.push(chunk.row_count());
    }
    assert_eq!(sizes, [1_000, 1_000, 500]);
    assert!(stream.finished());
    drop(stream);

    // 바이트 한도에서도 끊는다. 행 하나는 한도보다 커도 넣는다.
    let Execution::Rows(mut stream) = conn
        .execute("COPY (SELECT repeat('x', 100) FROM generate_series(1, 5)) TO STDOUT")
        .await
        .unwrap()
    else {
        panic!("열이 있는 결과여야 한다");
    };
    let small = ChunkLimit {
        rows: 1_000,
        bytes: 150,
    };
    let chunk = stream.next_chunk(small).await.unwrap().unwrap();
    assert_eq!(chunk.row_count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn copy_errors_keep_the_connection() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let result = conn.execute("COPY nosuch TO STDOUT").await.err();
    let Some(QueryError::Server(err)) = result else {
        panic!("없는 표는 서버 에러여야 한다: {result:?}");
    };
    assert_eq!(&*err.sqlstate, "42P01");

    // 줄을 보내는 중에 나는 에러.
    let result = first_chunk(
        &mut *conn,
        "COPY (SELECT 1 / (3 - x) FROM generate_series(1, 5) AS x) TO STDOUT",
    )
    .await;
    let Err(QueryError::Server(err)) = &result else {
        panic!("0으로 나누기는 서버 에러여야 한다: {result:?}");
    };
    assert_eq!(&*err.sqlstate, "22012");

    for sql in [
        "COPY (SELECT 1) TO STDOUT (FORMAT binary)",
        "COPY BINARY pg_class TO STDOUT",
    ] {
        let result = conn.execute(sql).await.err();
        assert!(
            matches!(
                result,
                Some(QueryError::ClientCopy(ClientCopy::BinaryToStdout))
            ),
            "{sql}: {result:?}"
        );
    }
    // UTF8이 아닌 인코딩은 서버가 그 인코딩으로 보내 글자로 풀 수 없다.
    let sql = "COPY (SELECT '한글') TO STDOUT (ENCODING 'EUC_KR')";
    let result = conn.execute(sql).await.err();
    assert!(
        matches!(
            result,
            Some(QueryError::ClientCopy(ClientCopy::OtherEncodingToStdout))
        ),
        "{sql}: {result:?}"
    );
    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn table_copy_without_generated_columns_is_numbered() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(
        &mut *conn,
        "CREATE TABLE sizes (a int, b int GENERATED ALWAYS AS (a * 2) STORED, c text)",
    )
    .await;
    command(
        &mut *conn,
        "INSERT INTO sizes (a, c) VALUES (1, 'x'), (2, 'y')",
    )
    .await;

    // `COPY 표`는 생성 열을 빼고 보낸다. `SELECT *`로 얻은 이름(a, b, c)은 칸 수와 달라 번호를 붙인다.
    let sql = "COPY sizes TO STDOUT";
    assert_eq!(column_names(&mut *conn, sql).await, ["1", "2"]);
    assert_eq!(
        all_rows(&mut *conn, sql).await,
        [vec![text("1"), text("x")], vec![text("2"), text("y")]]
    );
    // 생성 열을 고르면 조회와 같은 열이라 이름이 있다.
    let sql = "COPY (SELECT a, b FROM sizes) TO STDOUT";
    assert_eq!(column_names(&mut *conn, sql).await, ["a", "b"]);
    assert_eq!(all_rows(&mut *conn, sql).await[1], [text("2"), text("4")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn copy_can_be_cancelled() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();

    let (result, _) = cancel_during(
        first_chunk(&mut *conn, "COPY (SELECT pg_sleep(60)) TO STDOUT"),
        &*cancel,
        &observer,
        pid,
    )
    .await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    cancel.reset();
    assert_eq!(backend_pid(&mut *conn).await, pid, "연결은 그대로다");
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_commit_copy_opens_transaction() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    conn.set_commit_mode(CommitMode::Manual).await.unwrap();

    assert_eq!(
        all_rows(&mut *conn, "COPY (SELECT 1) TO STDOUT").await,
        [vec![text("1")]]
    );
    assert_eq!(
        conn.transaction_watch().get(),
        TransactionStatus::InTransaction,
        "수동 커밋은 COPY 앞에 BEGIN을 보낸다"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_connection_can_copy_out() {
    let (_pg, mut config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute("CREATE TABLE t (id int); INSERT INTO t VALUES (7);")
        .await
        .expect("표를 만들 수 있어야 한다");
    config.access = AccessMode::ReadOnly;
    let mut conn = connect(&config).await;

    assert_eq!(
        all_rows(&mut *conn, "COPY t TO STDOUT").await,
        [vec![text("7")]]
    );
}
