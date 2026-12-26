#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

#[path = "../../../core/tests/common/format_samples.rs"]
mod format_samples;

#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/server_filter.rs"]
mod server_filter;

use std::time::{Duration, Instant};

use common::{
    CHUNK, all_rows, backend_pid, command, connect, first_chunk, observer, start_postgres,
    wait_until,
};
use dadb_core::{
    ChunkLimit, ClientCopy, ColumnKind, Connection, Execution, FilterOp, FixedOffset, QueryError,
    RowFilter, ServerView, SortDirection, SqlDialect, Value, insert_prefix, server_view_sql,
    write_sql_literal,
};

#[tokio::test(flavor = "multi_thread")]
async fn syntax_error_reports_sqlstate_and_position() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let result = conn.execute("SELEC 1").await;

    let Err(QueryError::Server(err)) = result else {
        panic!("문법 오류는 서버 에러여야 한다: {result:?}");
    };
    assert_eq!(&*err.sqlstate, "42601");
    assert_eq!(err.position, Some(1));
}

#[tokio::test(flavor = "multi_thread")]
async fn multiple_statements_are_a_server_error() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let result = conn.execute("SELECT 1; SELECT 2").await;

    let Err(QueryError::Server(err)) = result else {
        panic!("여러 문장은 서버 에러여야 한다: {result:?}");
    };
    assert_eq!(&*err.sqlstate, "42601");
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_report_rows_affected() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    // 행 수가 없는 명령은 행 수 없이 알린다(#63, 53-1).
    assert_eq!(
        command(&mut *conn, "CREATE TEMP TABLE t (x int4)").await,
        None
    );
    assert_eq!(
        command(&mut *conn, "INSERT INTO t SELECT generate_series(1, 3)").await,
        Some(3)
    );
    assert_eq!(
        command(&mut *conn, "UPDATE t SET x = x + 1 WHERE x > 1").await,
        Some(2)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn zero_column_select_is_a_command() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    assert_eq!(
        command(&mut *conn, "SELECT FROM generate_series(1, 3)").await,
        Some(3)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_result_has_columns_and_no_chunks() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let Execution::Rows(mut stream) = conn
        .execute("SELECT 1::int4 AS a WHERE false")
        .await
        .unwrap()
    else {
        panic!("열이 있는 결과여야 한다");
    };

    let columns = stream.columns().clone();
    assert_eq!(columns.len(), 1);
    assert_eq!(
        (&*columns[0].name, &*columns[0].db_type, columns[0].kind),
        ("a", "int4", ColumnKind::Int)
    );
    assert!(stream.next_chunk(CHUNK).await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn next_chunk_edge_cases() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    {
        let Execution::Rows(mut stream) = conn
            .execute("SELECT generate_series(1, 3)::int4")
            .await
            .unwrap()
        else {
            panic!("열이 있는 결과여야 한다");
        };
        let first = stream
            .next_chunk(ChunkLimit {
                rows: 0,
                bytes: usize::MAX,
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first.row_count(), 1);
        let rest = stream.next_chunk(CHUNK).await.unwrap().unwrap();
        assert_eq!(rest.row_count(), 2);
        assert!(stream.next_chunk(CHUNK).await.unwrap().is_none());
        assert!(stream.next_chunk(CHUNK).await.unwrap().is_none());
    }

    let Execution::Rows(mut stream) = conn
        .execute("SELECT 1 / (g - 2) FROM generate_series(1, 3) g")
        .await
        .unwrap()
    else {
        panic!("열이 있는 결과여야 한다");
    };
    let failed = stream.next_chunk(CHUNK).await;
    let Err(QueryError::Server(err)) = failed else {
        panic!("0으로 나누기는 서버 에러여야 한다: {failed:?}");
    };
    assert_eq!(&*err.sqlstate, "22012");
    assert!(stream.next_chunk(CHUNK).await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn columns_report_name_type_and_kind() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    // 해석하지 않는 타입의 예로 tsquery를 쓴다(interval은 #21부터, macaddr는 #75부터 해석한다).
    let sql = "SELECT 1::int8 AS a, 'x'::text AS b, 'a & b'::tsquery AS c";

    {
        let Execution::Rows(stream) = conn.execute(sql).await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        let columns: Vec<_> = stream
            .columns()
            .iter()
            .map(|c| (c.name.to_string(), c.db_type.to_string(), c.kind))
            .collect();
        assert_eq!(
            columns,
            vec![
                ("a".into(), "int8".into(), ColumnKind::Int),
                ("b".into(), "text".into(), ColumnKind::Text),
                ("c".into(), "tsquery".into(), ColumnKind::Other),
            ]
        );
    }

    assert_eq!(
        all_rows(&mut *conn, sql).await,
        vec![vec![
            Value::Int(1),
            Value::Text("x".into()),
            Value::Other("(tsquery)".into()),
        ]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_loss_is_reported() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;

    observer
        .execute(
            "SELECT pg_terminate_backend($1)",
            &[&i32::try_from(pid).unwrap()],
        )
        .await
        .unwrap();
    wait_until(&observer, pid, |a| a.is_none(), Duration::from_secs(5))
        .await
        .expect("끊긴 백엔드가 사라져야 한다");

    let result = conn.execute("SELECT 1").await;

    let Err(err) = result else {
        panic!("끊겨야 한다");
    };
    assert!(matches!(err, QueryError::ConnectionLost(_)), "{err:?}");
    // 쉬는 동안 끊겼어도 서버가 보낸 까닭을 함께 안다(#75, 21-10).
    assert_eq!(
        err.lost_reason(),
        Some("terminating connection due to administrator command")
    );

    // 실행 중에 끊겨도 같다.
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let killer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        observer
            .execute(
                "SELECT pg_terminate_backend($1)",
                &[&i32::try_from(pid).unwrap()],
            )
            .await
            .unwrap();
    });
    // 열 정의는 바로 오므로 끊김은 첫 묶음을 받을 때 온다.
    let result = first_chunk(&mut *conn, "SELECT pg_sleep(10)").await;
    killer.await.unwrap();

    let Err(err) = result else {
        panic!("끊겨야 한다");
    };
    assert!(matches!(err, QueryError::ConnectionLost(_)), "{err:?}");
    assert_eq!(
        err.lost_reason(),
        Some("terminating connection due to administrator command")
    );
}

/// 서버는 출력 버퍼(약 8KB)가 차거나 문장이 끝날 때 응답을 보낸다. 작은 행을 천천히 내는 쿼리는
/// 첫 행이 일찍 만들어져도 문장이 끝날 때 한꺼번에 온다.
#[tokio::test(flavor = "multi_thread")]
async fn small_slow_rows_arrive_when_the_statement_ends() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let start = Instant::now();
    let chunk = first_chunk(
        &mut *conn,
        "SELECT g, pg_sleep(0.3) FROM generate_series(1, 5) g",
    )
    .await
    .unwrap()
    .unwrap();

    // 첫 행은 0.3초에 만들어지지만, 다섯 행이 모두 끝난 1.5초 뒤에 한꺼번에 온다.
    assert!(
        start.elapsed() >= Duration::from_millis(1_400),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(chunk.row_count(), 5);
}

/// 매개변수가 든 SQL은 서버에서 실행하기 전에 막는다. 막은 뒤에도 연결은 그대로 쓴다.
#[tokio::test(flavor = "multi_thread")]
async fn parameters_are_refused_before_running() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, "CREATE TABLE p(a int4)").await;

    let insert = conn.execute("INSERT INTO p VALUES ($1::int4)").await.err();
    let select = conn.execute("SELECT $1::int4, $2::text").await.err();

    assert!(
        matches!(insert, Some(QueryError::ParametersUnsupported { count: 1 })),
        "{insert:?}"
    );
    assert!(
        matches!(select, Some(QueryError::ParametersUnsupported { count: 2 })),
        "{select:?}"
    );
    assert_eq!(
        all_rows(&mut *conn, "SELECT count(*)::int8 FROM p").await,
        vec![vec![Value::Int(0)]]
    );
}

/// 결과를 받는 도중 값을 해석하지 못하면 어느 열인지 알린다. 익명 `record`를 33겹 겹친 값은 깊이 한도(32)를
/// 넘는다(#75). 전에는 `timestamp` 상한(294276년)을 썼지만 이제 글로 보인다.
///
/// UTF-8이 아닌 문자열로는 재현할 수 없다. `client_encoding`이 UTF8이면 서버가 보내기 전에 검사해
/// 22021 에러를 낸다(`SQL_ASCII` DB도 같다).
#[tokio::test(flavor = "multi_thread")]
async fn undecodable_value_names_the_column() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let deep = format!("{}1{}", "ROW(".repeat(33), ")".repeat(33));
    let result = first_chunk(
        &mut *conn,
        &format!("SELECT 'ok'::text AS fine, {deep} AS bad"),
    )
    .await;

    let Err(QueryError::Decode { column, source }) = result else {
        panic!("값 해석 실패여야 한다: {result:?}");
    };
    assert_eq!(&*column, "bad");
    assert_eq!(source.to_string(), "값이 너무 깊이 겹쳐 있습니다");
    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]],
        "해석 실패 뒤에도 같은 연결을 쓴다"
    );
}

/// ERROR 수준의 08xxx는 다른 서버에 붙지 못한 것이다. 이 연결은 멀쩡하다.
#[tokio::test(flavor = "multi_thread")]
async fn error_level_connection_sqlstate_keeps_connection() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, "CREATE EXTENSION dblink").await;

    // 실행 에러는 첫 묶음을 받을 때 온다.
    let result = first_chunk(
        &mut *conn,
        "SELECT dblink_connect('host=127.0.0.1 port=1 dbname=x connect_timeout=2')",
    )
    .await;

    let Err(QueryError::Server(err)) = result else {
        panic!("서버 에러여야 한다: {result:?}");
    };
    assert_eq!(&*err.sqlstate, "08001");
    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn finished_is_known_without_extra_call() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let exact = ChunkLimit {
        rows: 10,
        bytes: usize::MAX,
    };

    {
        let Execution::Rows(mut stream) =
            conn.execute("SELECT generate_series(1, 10)").await.unwrap()
        else {
            panic!("열이 있는 결과여야 한다");
        };
        let chunk = stream.next_chunk(CHUNK).await.unwrap().unwrap();
        assert_eq!(chunk.row_count(), 10);
        assert!(stream.finished(), "한도보다 적게 받으며 끝을 읽었다");
        assert!(stream.next_chunk(CHUNK).await.unwrap().is_none());
    }

    let Execution::Rows(mut stream) = conn.execute("SELECT generate_series(1, 10)").await.unwrap()
    else {
        panic!("열이 있는 결과여야 한다");
    };
    let chunk = stream.next_chunk(exact).await.unwrap().unwrap();
    assert_eq!(chunk.row_count(), 10);
    assert!(!stream.finished(), "한도에서 멈춰 끝은 아직 읽지 않았다");
    assert!(stream.next_chunk(exact).await.unwrap().is_none());
    assert!(stream.finished());
}

#[tokio::test(flavor = "multi_thread")]
async fn client_copy_is_refused_and_connection_survives() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, "CREATE TABLE c(a int)").await;

    let from = conn.execute("COPY c FROM STDIN").await.err();
    assert!(
        matches!(from, Some(QueryError::ClientCopy(ClientCopy::FromStdin))),
        "{from:?}"
    );
    // `TO STDOUT`은 결과로 받는다(tests/copy_out.rs).

    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn server_file_copy_runs_as_command() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let rows = command(
        &mut *conn,
        "COPY (SELECT 1 UNION ALL SELECT 2) TO '/tmp/dadb_copy.csv'",
    )
    .await;

    assert_eq!(rows, Some(2));
}

/// `base`의 결과 열로 서버 정렬 글(#82)을 만들어 실행한 행.
async fn server_sorted(
    conn: &mut dyn Connection,
    base: &str,
    col: usize,
    direction: SortDirection,
) -> Vec<Vec<Value>> {
    let rows = server_filter::read(conn, base).await;
    let columns = rows.columns();
    let view = ServerView {
        sort: Some((col, direction)),
        ..ServerView::default()
    };
    let server = server_view_sql(
        base,
        SqlDialect::Postgres,
        columns,
        &view,
        &FixedOffset::UTC,
    )
    .unwrap_or_else(|gap| panic!("감쌀 수 있어야 한다: {gap:?} {base}"));
    all_rows(conn, &server.sql).await
}

/// 서버 정렬이 감싸는 문장 종류(`SELECT`, `VALUES`, `TABLE`, `WITH`)를 서버가 받아 정렬한다(#82).
#[tokio::test(flavor = "multi_thread")]
async fn server_sort_sql_runs_on_postgres() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    command(&mut *conn, "CREATE TABLE sort_t (id int, name text)").await;
    command(
        &mut *conn,
        "INSERT INTO sort_t VALUES (1, 'b'), (3, 'a'), (2, NULL)",
    )
    .await;

    let first = |rows: &[Vec<Value>]| rows.first().and_then(|row| row.first()).cloned();
    // 가운데 줄 주석이 감싼 `)`를 삼키지 않는다.
    let rows = server_sorted(
        &mut *conn,
        "SELECT g::int4 AS id -- 가운데 주석\nFROM generate_series(1, 5) AS g",
        0,
        SortDirection::Descending,
    )
    .await;
    assert_eq!(first(&rows), Some(Value::Int(5)));
    assert_eq!(rows.len(), 5);

    let rows = server_sorted(
        &mut *conn,
        "VALUES (1::int4, 'b'), (3, 'a'), (2, 'c')",
        1,
        SortDirection::Ascending,
    )
    .await;
    assert_eq!(rows[0], [Value::Int(3), Value::Text("a".into())]);

    // NULL 순서는 DB 기본값이다(PostgreSQL 오름차순은 맨 뒤).
    let rows = server_sorted(&mut *conn, "TABLE sort_t", 1, SortDirection::Ascending).await;
    assert_eq!(rows[2], [Value::Int(2), Value::Null]);

    let rows = server_sorted(
        &mut *conn,
        "WITH x AS (SELECT id FROM sort_t) SELECT id FROM x",
        0,
        SortDirection::Descending,
    )
    .await;
    assert_eq!(first(&rows), Some(Value::Int(3)));
}

/// 정리한 SQL(#162)은 처음 글과 같은 결과를 낸다.
#[tokio::test(flavor = "multi_thread")]
async fn formatted_sql_gives_the_same_rows() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    for sql in format_samples::SETUP {
        command(conn, sql).await;
    }
    let extra = [
        r#"select 1.5e-3,'{"a":{"b":"c d"}}'::jsonb->'a'->>'b',array[1,2]@>array[2],(array[5,6,7])[2:3],'x'::text|| -1,2- -1"#,
        "select 'a'\n 'b' as joined,$q$ select  1 ,2 $q$,E'it\\'s  x',B'101'::int,date'2026-01-01'",
        "select distinct on(day) day,id from fmt_t where day is distinct from 'x' order by day nulls last,id desc limit 3 offset 0",
        "select string_agg(name,', 'order by id) filter(where amount>-5 and name<>''),extract(year from timestamp'2026-01-01') from fmt_t",
    ];
    for (before, after) in format_samples::pairs(SqlDialect::Postgres, &extra) {
        assert_eq!(
            all_rows(conn, &after).await,
            all_rows(conn, &before).await,
            "{after}"
        );
    }
}

/// 서버에 건 필터(#159)가 앱 안의 필터와 같은 행을 고른다. 열마다 받은 값의 보이는 글자로 모든 조건을 만들어 본다.
#[tokio::test(flavor = "multi_thread")]
async fn server_filter_matches_app_filter() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let conn = conn.as_mut();
    command(
        conn,
        "CREATE TABLE f (id int, \"이름\" text, \"Code\" char(4), r real, d double precision,
            n numeric, big bigint, flag bool, day date, at timestamp, tz timestamptz, tm time,
            tmz timetz, u uuid, raw bytea, j jsonb, js json, ia int[], span interval, ip inet,
            zones tstzrange)",
    )
    .await;
    command(
        conn,
        r#"INSERT INTO f VALUES
          (1, 'apple', 'ab', 0.1, 0.1, 1.50, 9007199254740993, true, '2026-12-25',
           '2026-12-25 23:59:59', '2026-12-25 23:30:00+00', '09:00', '09:00+09',
           'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '\x00ff', '{"a": 1}', '{"a":1}', '{1,2}',
           '1 day', '10.0.0.1', '[2026-01-01,)'),
          (2, E'it''s 50%_ \\ "x"', 'cd', 2.5, 1e20, 2, -5, false, '2026-12-26',
           '2026-12-26 00:00:00', '2026-12-26 00:00:00+09', '10:30:00.5', '10:30+09',
           'b0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '\x0aff', '{"b": 2}', '{"b" : 2}', '{3}',
           '2 days', '10.0.0.2', '[2026-01-01,2026-02-01)'),
          (3, '김철수', 'ef', 'NaN', 'Infinity', 'NaN', 0, NULL, '2027-01-01',
           '2027-01-01 12:34:56.789', '2027-01-01 12:34:56.789+09', '23:59:59', '23:59:59+09',
           NULL, '', '[]', 'null', '{}', '3 days', '::1', 'empty'),
          (4, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
           NULL, NULL, NULL, NULL, NULL, NULL, NULL)"#,
    )
    .await;
    let seoul = FixedOffset::from_seconds(9 * 3600);
    // 세션의 시간대는 PC와 다르다.
    command(conn, "SET TIME ZONE 'America/New_York'").await;

    let (differing, refused) =
        server_filter::differences(conn, SqlDialect::Postgres, "SELECT * FROM f", &seoul).await;

    assert_eq!(differing, Vec::<String>::new());
    assert_eq!(
        refused,
        ["tz", "zones"],
        "세션의 시간대로 쓴 글자는 옮기지 않는다"
    );

    // 앱이 글자로 보는 타입들. enum은 `LOWER`를 쓸 수 없고 라벨에 없는 글과 견줄 수도 없다.
    for sql in [
        "CREATE EXTENSION citext",
        "CREATE TYPE mood AS ENUM ('sad', 'happy', 'Ok')",
        "CREATE DOMAIN email AS text",
        "CREATE TABLE g (id int, m mood, e email, n name, c \"char\", ci citext, p money, o oid)",
        "INSERT INTO g VALUES (1, 'sad', 'a@b', 'x', 'x', 'Kim', 7, 7), (2, 'happy', 'B@c', 'Y', 'Y', 'kim', -1234.5, 4294967295), \
         (3, 'Ok', '', '', 'z', 'lee', 0, 0), (4, NULL, NULL, NULL, NULL, NULL, NULL, NULL)",
    ] {
        command(conn, sql).await;
    }
    let (differing, _) =
        server_filter::differences(conn, SqlDialect::Postgres, "SELECT * FROM g", &seoul).await;
    assert_eq!(differing, Vec::<String>::new());
    let columns = server_filter::read(conn, "SELECT * FROM g").await;
    let missing = RowFilter::new(1, FilterOp::Equal, "없는 라벨", columns.columns()[1].kind)
        .expect("만들 수 있다");
    let view = ServerView {
        filters: vec![missing],
        sort: None,
    };
    let rows = server_filter::on_server(
        conn,
        SqlDialect::Postgres,
        "SELECT * FROM g",
        columns.columns(),
        &view,
        &seoul,
    )
    .await;
    assert_eq!(rows.row_count(), 0);

    // 덜 쓴 날짜는 PC의 시간대로 읽는다. 1행은 한국 시간으로 26일 08:30이다.
    let columns = server_filter::read(conn, "SELECT * FROM f").await;
    let columns = columns.columns();
    for (operand, expected) in [
        ("2026-12-26", vec![1, 2, 3]),
        ("2026-12-26 08:00", vec![1, 3]),
    ] {
        let filter = RowFilter::new(10, FilterOp::GreaterOrEqual, operand, columns[10].kind)
            .expect("만들 수 있다");
        let view = ServerView {
            filters: vec![filter],
            sort: Some((0, SortDirection::Ascending)),
        };
        let rows = server_filter::on_server(
            conn,
            SqlDialect::Postgres,
            "SELECT * FROM f",
            columns,
            &view,
            &seoul,
        )
        .await;
        assert_eq!(
            server_filter::column(&rows, 0).cloned().collect::<Vec<_>>(),
            expected.into_iter().map(Value::Int).collect::<Vec<_>>(),
            "{operand}"
        );
    }
}

/// `select`의 결과를 SQL INSERT 내보내기(#83)와 같은 글로 바꾼다: 행마다 `INSERT INTO table (열…) VALUES (…)`.
/// 시간대 있는 시각은 한국 시간(+09)으로 쓴다.
async fn insert_statements(conn: &mut dyn Connection, select: &str, table: &str) -> Vec<String> {
    let Execution::Rows(mut stream) = conn.execute(select).await.expect("실행되어야 한다")
    else {
        panic!("열이 있는 결과여야 한다: {select}");
    };
    let prefix = insert_prefix(
        table,
        stream.columns().iter().map(|column| &*column.name),
        SqlDialect::Postgres,
    );
    let zone = FixedOffset::from_seconds(9 * 3600);
    let mut statements = Vec::new();
    while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("받아야 한다") {
        for row in (0..chunk.row_count()).filter_map(|row| chunk.row(row)) {
            let mut sql = prefix.clone();
            for (index, value) in row.iter().enumerate() {
                if index > 0 {
                    sql.push_str(", ");
                }
                write_sql_literal(&mut sql, value, SqlDialect::Postgres, &zone);
            }
            sql.push(')');
            statements.push(sql);
        }
    }
    statements
}

/// SQL INSERT로 내보낸 글을 다시 실행하면 같은 값이 들어간다(#83). 배열, 범위, JSON 같은 값은 글자 리터럴을
/// 서버가 열 타입으로 바꾼다.
#[tokio::test(flavor = "multi_thread")]
async fn insert_export_round_trips() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let table = "(id int PRIMARY KEY, t text, b bytea, f float8, r float4, n numeric, flag bool,
        d date, ts timestamp, tz timestamptz, tm time, tmz timetz, iv interval, u uuid, j jsonb,
        js json, ia int[], ta text[], rg int4range, ip inet, \"select\" text, c char(3),
        big bigint, small smallint)";
    command(&mut *conn, &format!("CREATE TABLE src {table}")).await;
    command(&mut *conn, &format!("CREATE TABLE dst {table}")).await;
    command(
        &mut *conn,
        r#"INSERT INTO src VALUES
          (1, E'it''s \\ back\nslash 한글', '\x00ff', 1.5, 0.1, 12345678901234567890.0123456789,
           true, '2026-12-03', '2026-12-03 10:20:30.123456', '2026-12-03 10:20:30.5+09',
           '23:59:59.999999', '10:20:30+05:30', '1 year 2 mons 3 days 04:05:06.5',
           'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '{"a": [1, "x\"y"]}', '{"b":  2}',
           '{1,NULL,3}', '{"a\"b","c,d",NULL,"NULL",""}', '[1,5)', '192.168.0.1/24',
           'x', 'ab', 9223372036854775807, -32768),
          (2, '', '', 'Infinity', 'NaN', 'NaN', false, '0044-03-15 BC', 'infinity',
           '-infinity', '00:00', '00:00+00', '-1 days +02:00', NULL, '[]', 'null', '{}', '{}',
           'empty', '::1', '', '', -9223372036854775808, 0),
          (3, NULL, NULL, '-Infinity', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
           NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)"#,
    )
    .await;

    let statements = insert_statements(&mut *conn, "SELECT * FROM src", "dst").await;
    assert_eq!(statements.len(), 3);
    for sql in &statements {
        assert_eq!(command(&mut *conn, sql).await, Some(1), "{sql}");
    }

    // NaN은 자신과 같지 않아 디버그 글로 견준다.
    let src = all_rows(&mut *conn, "SELECT * FROM src ORDER BY id").await;
    let dst = all_rows(&mut *conn, "SELECT * FROM dst ORDER BY id").await;
    for (src, dst) in src.iter().zip(&dst) {
        assert_eq!(format!("{dst:?}"), format!("{src:?}"));
    }
    assert_eq!(dst.len(), src.len());
}
