//! 서버 상태의 표본(#176).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/server_status.rs"]
mod server_status;

use std::time::Duration;

use common::{connect, start_postgres};
use dadb_core::{Password, Target};
use server_status::{Growth, every_line_has_a_value, grown, place, run, sample, until};

fn growth(line: (&'static str, &'static str), at_least: u64, below: u64) -> Growth {
    Growth {
        line,
        at_least,
        below,
    }
}

#[tokio::test]
async fn sample_counts_what_the_server_did() {
    let (_server, config) = start_postgres().await;
    let mut viewer = connect(&config).await;
    let mut worker = connect(&config).await;
    every_line_has_a_value(viewer.as_mut()).await;
    run(worker.as_mut(), "CREATE TABLE t (id int, n text)").await;
    let before = sample(viewer.as_mut()).await;

    run(
        worker.as_mut(),
        "INSERT INTO t SELECT i, repeat('x', 100) FROM generate_series(1, 50000) i",
    )
    .await;
    run(worker.as_mut(), "UPDATE t SET n = 'y' WHERE id <= 20000").await;
    run(worker.as_mut(), "DELETE FROM t WHERE id <= 10000").await;
    for _ in 0..30 {
        run(worker.as_mut(), "SELECT 1").await;
    }
    for _ in 0..20 {
        run(worker.as_mut(), "BEGIN").await;
        run(worker.as_mut(), "ROLLBACK").await;
    }
    // 14까지의 서버는 쉬는 세션의 통계를 모으지 않는다. 앞에서 보낸 지 0.5초가 지난 뒤 문장이 끝날 때 밀린 것을 보낸다.
    // 테이블을 건드리지 않은 문장만 밀려 있으면 트랜잭션 수도 보내지 않으므로 테이블을 읽는다.
    tokio::time::sleep(Duration::from_secs(1)).await;
    run(worker.as_mut(), "SELECT count(*) FROM t").await;
    grown(
        viewer.as_mut(),
        &before,
        &[
            growth(("쓴 행", "추가"), 50_000, 60_000),
            growth(("쓴 행", "수정"), 20_000, 30_000),
            growth(("쓴 행", "삭제"), 10_000, 20_000),
            growth(("읽은 행", "스캔"), 100_000, 1_000_000),
            growth(("트랜잭션", "커밋"), 33, 2_000),
            growth(("트랜잭션", "롤백"), 20, 100),
            // 한 행이 100바이트를 넘는다.
            growth(("디스크", "WAL 쓰기"), 5_000_000, 100_000_000),
            growth(("캐시에서 읽음", "공유 버퍼"), 5_000_000, u64::MAX),
        ],
    )
    .await;
}

#[tokio::test]
async fn sample_counts_sessions() {
    let (_server, config) = start_postgres().await;
    let mut viewer = connect(&config).await;
    // 읽는 세션 하나뿐이다. 실행 중인 것도 이 조회다.
    until(viewer.as_mut(), ("세션", "전체"), |count| count == 1).await;
    until(viewer.as_mut(), ("세션", "실행 중"), |count| {
        count == 1
    })
    .await;
    let mut open = connect(&config).await;
    run(open.as_mut(), "BEGIN").await;
    run(open.as_mut(), "SELECT 1").await;
    let _idle = connect(&config).await;
    until(viewer.as_mut(), ("세션", "전체"), |count| count == 3).await;
    until(viewer.as_mut(), ("세션", "트랜잭션 열림"), |count| {
        count == 1
    })
    .await;

    // 하는 일을 볼 권한이 없으면 전체만 안다.
    run(
        open.as_mut(),
        "CREATE ROLE limited LOGIN PASSWORD 'dadb-test-pw'",
    )
    .await;
    run(open.as_mut(), "COMMIT").await;
    let mut limited = config.clone();
    let Target::Network(target) = &mut limited.target else {
        panic!("네트워크 연결이다");
    };
    target.user = "limited".into();
    target.password = Password::new("dadb-test-pw");
    let mut limited = connect(&limited).await;
    until(limited.as_mut(), ("세션", "전체"), |count| count == 4).await;
    let seen = sample(limited.as_mut()).await;
    for line in ["실행 중", "트랜잭션 열림"] {
        assert_eq!(seen.values[place(limited.as_ref(), "세션", line)], None);
    }
    assert!(seen.values[place(limited.as_ref(), "트랜잭션", "커밋")].is_some());
}
