//! 문장이 남긴 경고(#155). 서버는 수만 알려 주므로 문장이 끝난 뒤 글을 묻는다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{
    CHUNK, MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Server, all_rows,
    command, connect, start,
};
use dadb_core::{Connection, Execution, MessageLog, MessageTail, Value};

fn texts(tail: &MessageTail) -> Vec<String> {
    tail.iter()
        .map(|message| {
            let mut text = String::new();
            message.write_to(&mut text);
            text
        })
        .collect()
}

/// 방금 끝난 문장의 경고를 묻고 꺼낸다.
async fn warnings(conn: &mut dyn Connection, log: &MessageLog) -> Vec<String> {
    conn.fetch_warnings(None).await.expect("경고를 물어야 한다");
    texts(&log.take())
}

/// 서버가 이 연결에서 실행한 문장 수.
async fn questions(conn: &mut dyn Connection) -> String {
    match all_rows(conn, "SHOW SESSION STATUS LIKE 'Questions'")
        .await
        .as_slice()
    {
        [row] => match row.as_slice() {
            [_, Value::Text(count)] => count.to_string(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();
    let log = conn.message_log().expect("MySQL은 경고를 알린다");
    log.listen(|| {});

    command(conn, "SET SESSION sql_mode = ''").await;
    command(conn, "CREATE TABLE short (a VARCHAR(2), b INT)").await;

    // 자르고 넣은 값.
    command(conn, "INSERT INTO short VALUES ('abc', 1), ('ok', 2)").await;
    assert_eq!(
        warnings(conn, &log).await,
        ["Warning 1265: Data truncated for column 'a' at row 1"]
    );
    // 한 번 물은 경고는 또 묻지 않는다.
    assert_eq!(warnings(conn, &log).await, Vec::<String>::new());

    // 건너뛴 까닭은 노트로 온다.
    command(conn, "DROP TABLE IF EXISTS no_such_table").await;
    let notes = warnings(conn, &log).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].starts_with("Note 1051: "), "{notes:?}");

    // 결과가 있는 문장의 경고.
    assert_eq!(
        all_rows(conn, "SELECT CAST('12x' AS SIGNED)").await.len(),
        1
    );
    let read = warnings(conn, &log).await;
    assert_eq!(read.len(), 1, "{read:?}");
    assert!(read[0].starts_with("Warning 1292: "), "{read:?}");

    // 사용자가 직접 본 경고를 또 보이지 않는다.
    command(conn, "INSERT INTO short VALUES ('abc', 1)").await;
    assert_eq!(all_rows(conn, "SHOW WARNINGS").await.len(), 1);
    assert_eq!(warnings(conn, &log).await, Vec::<String>::new());

    // 이어지는 문장이 바뀐 행 수를 읽으면 묻지 않는다. 물으면 -1이 된다.
    let count = "SELECT Row_Count()";
    command(conn, "INSERT INTO short VALUES ('abc', 1), ('ok', 2)").await;
    conn.fetch_warnings(Some(count))
        .await
        .expect("묻지 않아도 성공이다");
    assert!(log.take().is_empty());
    assert_eq!(all_rows(conn, count).await, [[Value::Int(2)]]);

    // 경고가 없으면 서버에 아무것도 보내지 않는다.
    command(conn, "INSERT INTO short VALUES ('ok', 3)").await;
    let before = questions(conn).await;
    assert_eq!(warnings(conn, &log).await, Vec::<String>::new());
    let after = questions(conn).await;
    assert_eq!(
        after.parse::<u64>().expect("수여야 한다"),
        before.parse::<u64>().expect("수여야 한다") + 1,
        "수를 묻는 문장 하나만 늘어야 한다"
    );

    // 다 받지 않은 결과의 경고는 묻지 않고, 연결은 어긋나지 않는다.
    {
        let Ok(Execution::Rows(mut rows)) = conn
            .execute("SELECT CAST('1x' AS SIGNED), a.b FROM short a, short c, short d, short e")
            .await
        else {
            panic!("열 있는 결과여야 한다");
        };
        let one = dadb_core::ChunkLimit { rows: 1, ..CHUNK };
        assert!(
            rows.next_chunk(one)
                .await
                .expect("행을 받아야 한다")
                .is_some()
        );
    }
    assert_eq!(warnings(conn, &log).await, Vec::<String>::new());
    assert_eq!(all_rows(conn, "SELECT 7").await, [[Value::Int(7)]]);
}

#[tokio::test]
async fn mysql_latest() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mysql_previous() {
    checks(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_latest() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn mariadb_previous() {
    checks(Server::MariaDb(MARIADB_PREVIOUS)).await;
}

/// 경고를 물은 뒤 세션 값이 어떻게 달라지는지 남긴다.
#[expect(clippy::print_stdout, reason = "기록용 시험의 출력이다")]
async fn session_values(server: Server) {
    const VALUES: &str =
        "SELECT ROW_COUNT(), FOUND_ROWS(), LAST_INSERT_ID(), @@warning_count, @@error_count";
    let running = start(server).await;
    let mut conn = connect(&running.config().await).await;
    let conn = conn.as_mut();
    command(conn, "SET SESSION sql_mode = ''").await;
    command(
        conn,
        "CREATE TABLE v (id INT AUTO_INCREMENT PRIMARY KEY, a VARCHAR(2))",
    )
    .await;
    for sql in [
        "INSERT INTO v (a) VALUES ('abc'), ('abcd'), ('x')",
        "SELECT * FROM v WHERE a = 1 LIMIT 2",
    ] {
        for ask in [false, true] {
            all_rows(conn, "SELECT 1").await;
            match conn.execute(sql).await.expect("실행해야 한다") {
                Execution::Command { .. } => {}
                Execution::Rows(mut rows) => {
                    while rows.next_chunk(CHUNK).await.expect("받아야 한다").is_some() {}
                }
            }
            if ask {
                conn.fetch_warnings(None).await.expect("물어야 한다");
            }
            println!(
                "{server:?} 물음={ask} {sql}: {:?}",
                all_rows(conn, VALUES).await
            );
        }
    }
}

#[tokio::test]
#[ignore = "기록용이다"]
async fn session_values_after_warnings() {
    tokio::join!(
        session_values(Server::MySql(MYSQL_LATEST)),
        session_values(Server::MariaDb(MARIADB_LATEST))
    );
}
