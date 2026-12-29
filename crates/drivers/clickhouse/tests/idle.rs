//! 다 받지 않고 멈춰 둔 결과. 서버는 보낼 것이 막힌 채 30초가 지나면 연결을 끊는다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Duration;

use common::{CHUNK, LATEST, PREVIOUS, connect, remaining_rows, start};
use dadb_core::{Execution, Value};

/// 서버의 제한을 두 번 넘기는 시간.
const PAUSE: Duration = Duration::from_secs(75);

#[tokio::test(flavor = "multi_thread")]
async fn paused_results_continue_latest() {
    paused_results_continue(LATEST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn paused_results_continue_previous() {
    paused_results_continue(PREVIOUS).await;
}

/// 스크롤을 멈췄다가 다시 내리면 끊긴 데 없이 이어진다. 폭이 좁은 행과 넓은 행을 함께 멈춰 둔다.
async fn paused_results_continue(tag: &str) {
    let server = start(tag).await;
    let config = server.config().await;
    let paused = ["", ", repeat('x', 1000)"].map(|extra| {
        let config = config.clone();
        async move {
            let mut conn = connect(&config).await;
            let count = if extra.is_empty() {
                20_000_000
            } else {
                200_000
            };
            let sql = format!("SELECT number{extra} FROM numbers({count})");
            let Execution::Rows(mut stream) = conn.execute(&sql).await.expect("실행해야 한다")
            else {
                panic!("열 있는 결과여야 한다");
            };
            let first = stream.next_chunk(CHUNK).await.expect("행을 받아야 한다");
            let mut next = first.expect("행이 있다").row_count();
            tokio::time::sleep(PAUSE).await;
            // 서버가 아직 보내는 중이어야 이 시험에 뜻이 있다.
            assert!(!stream.fully_read(), "{sql}");
            if extra.is_empty() {
                while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("이어져야 한다")
                {
                    let expected = i64::try_from(next).expect("셀 수 있다");
                    assert_eq!(chunk.row(0).expect("행이 있다")[0], Value::Int(expected));
                    next += chunk.row_count();
                }
            } else {
                next += remaining_rows(stream.as_mut()).await.len();
            }
            assert_eq!(next, count, "{sql}");
        }
    });
    let [narrow, wide] = paused;
    tokio::join!(narrow, wide);
}
