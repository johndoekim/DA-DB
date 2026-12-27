//! 서버 상태의 표본(#176).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/server_status.rs"]
mod server_status;

use common::{MARIADB_LATEST, MYSQL_LATEST, Server, connect, start};
use server_status::{Growth, every_line_has_a_value, grown, run, sample, until};

fn growth(line: (&'static str, &'static str), at_least: u64, below: u64) -> Growth {
    Growth {
        line,
        at_least,
        below,
    }
}

async fn sample_counts_what_the_server_did(
    server: Server,
    rows_read: &'static str,
    written: &'static str,
) {
    let running = start(server).await;
    // 권한이 없는 보통 사용자로 읽는다.
    let config = running.config().await;
    let mut viewer = connect(&config).await;
    let mut worker = connect(&config).await;
    every_line_has_a_value(viewer.as_mut()).await;
    run(
        worker.as_mut(),
        "CREATE TABLE t (id int PRIMARY KEY AUTO_INCREMENT, n varchar(200))",
    )
    .await;
    let row = format!("('{}')", "x".repeat(100));
    let rows = vec![row; 1_000].join(", ");
    let before = sample(viewer.as_mut()).await;
    for _ in 0..10 {
        let insert = format!("INSERT INTO t (n) VALUES {rows}");
        run(worker.as_mut(), &insert).await;
    }
    run(
        worker.as_mut(),
        "UPDATE t SET n = 'y' ORDER BY id LIMIT 5000",
    )
    .await;
    run(worker.as_mut(), "DELETE FROM t ORDER BY id LIMIT 3000").await;
    for _ in 0..30 {
        run(worker.as_mut(), "SELECT 1").await;
    }
    grown(
        viewer.as_mut(),
        &before,
        &[
            growth(("쓴 행", "추가"), 10_000, 11_000),
            growth(("쓴 행", "수정"), 5_000, 6_000),
            growth(("쓴 행", "삭제"), 3_000, 4_000),
            growth(("읽은 행", rows_read), 8_000, 100_000),
            growth(("쿼리", "전체"), 42, 1_000),
            growth(("쿼리", "SELECT"), 30, 200),
            // `INSERT` 하나가 100 KB를 넘는다.
            growth(("네트워크", "서버가 받음"), 1_000_000, 5_000_000),
            growth(("디스크", written), 1_000_000, u64::MAX),
        ],
    )
    .await;

    let count = until(viewer.as_mut(), ("세션", "전체"), |_| true).await;
    let _more = [connect(&config).await, connect(&config).await];
    until(viewer.as_mut(), ("세션", "전체"), |now| {
        now == count + 2
    })
    .await;
}

#[tokio::test]
async fn sample_counts_what_mysql_did() {
    sample_counts_what_the_server_did(Server::MySql(MYSQL_LATEST), "InnoDB", "쓰기").await;
}

#[tokio::test]
async fn sample_counts_what_mariadb_did() {
    sample_counts_what_the_server_did(Server::MariaDb(MARIADB_LATEST), "전체", "로그 쓰기").await;
}
