//! 서버에서 실행 중인 쿼리를 보고 멈춘다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use common::{CHUNK, LATEST, NetConfig as _, PREVIOUS, USER, connect, native_code, start};
use dadb_core::{
    Connection, ConnectionConfig, ConnectionPurpose, Execution, HiddenSessions, Password,
    QueryError, SessionState, SessionStop, SessionTools, StopOutcome,
};

#[tokio::test(flavor = "multi_thread")]
async fn running_queries_latest() {
    running_queries(LATEST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn running_queries_previous() {
    running_queries(PREVIOUS).await;
}

async fn running_queries(tag: &str) {
    let server = start(tag).await;
    let config = server.config().await;
    let mut tree_config = config.clone();
    tree_config.purpose = ConnectionPurpose::Catalog;
    let mut tree = connect(&tree_config).await;
    assert_eq!(tree.session_tools(), SessionTools::Cancel);

    let mut busy = connect(&config).await;
    let work = tokio::spawn(async move {
        let sql = "SELECT count() FROM numbers(100000000000000) WHERE sipHash64(number) = 1 -- 가";
        busy.execute(sql).await.map(|_| ())
    });
    tokio::time::sleep(Duration::from_millis(1_100)).await;

    let seen = tree.activity().await.expect("볼 수 있다");
    assert_eq!(seen.hidden, HiddenSessions::None);
    assert_eq!(seen.waits, []);
    let is_work = |sql: &Option<Box<str>>| sql.as_deref().is_some_and(|sql| sql.ends_with("-- 가"));
    let found = seen
        .sessions
        .iter()
        .find(|session| is_work(&session.sql))
        .expect("실행 중인 쿼리가 있다");
    assert_eq!(found.state, SessionState::Running);
    assert_eq!(found.user.as_deref(), Some(USER));
    assert_eq!(found.database.as_deref(), Some("default"));
    assert!(
        found
            .program
            .as_deref()
            .is_some_and(|name| name.contains("DA-DB"))
    );
    assert!(
        found
            .client
            .as_deref()
            .is_some_and(|from| !from.starts_with("::"))
    );
    let elapsed = found.elapsed.expect("시간을 안다");
    assert!(elapsed >= Duration::from_secs(1), "{elapsed:?}");
    assert!(!found.is_self);
    assert_eq!(
        seen.sessions
            .iter()
            .filter(|session| session.is_self)
            .count(),
        1
    );

    let key = found.key.clone();
    let stopped = tree.stop_session(&key, SessionStop::Cancel).await;
    assert_eq!(stopped.expect("멈출 수 있다"), StopOutcome::Sent);
    // 이 연결의 취소가 아니므로 서버의 오류로 보인다.
    match work.await.expect("끝나야 한다") {
        Err(QueryError::Server(err)) => assert_eq!(err.native_code, Some(394)),
        other => panic!("서버의 오류여야 한다: {other:?}"),
    }
    let again = tree.stop_session(&key, SessionStop::Cancel).await;
    assert_eq!(again.expect("이미 끝났다"), StopOutcome::Gone);

    paused_result_stops(tree.as_mut(), &config).await;

    // 볼 권한이 없으면 빈 목록이 아니라 서버의 오류다.
    server
        .client("CREATE USER lowly IDENTIFIED BY 'lowly-pw'")
        .await;
    tree_config.net().user = "lowly".into();
    tree_config.net().password = Password::new("lowly-pw");
    let mut plain = connect(&tree_config).await;
    let err = plain.activity().await.expect_err("볼 수 없다");
    assert_eq!(native_code(&err), Some(497));
}

/// 다른 연결이 다 받지 않고 둔 결과. 서버는 보내다 막혀 있어 멈추라는 요청에도 바로 답하지 않는다.
async fn paused_result_stops(tree: &mut dyn Connection, config: &ConnectionConfig) {
    let mut reader = connect(config).await;
    let sql = "SELECT number, repeat('x', 100) FROM system.numbers -- 나";
    let Execution::Rows(mut stream) = reader.execute(sql).await.expect("실행해야 한다")
    else {
        panic!("열 있는 결과여야 한다");
    };
    let first = stream.next_chunk(CHUNK).await.expect("행을 받아야 한다");
    assert!(first.is_some());
    tokio::time::sleep(Duration::from_millis(500)).await;

    let seen = tree.activity().await.expect("볼 수 있다");
    let found = seen
        .sessions
        .iter()
        .find(|session| {
            session
                .sql
                .as_deref()
                .is_some_and(|sql| sql.ends_with("-- 나"))
        })
        .expect("보내던 쿼리가 있다");
    let asked = Instant::now();
    let stopped = tree.stop_session(&found.key, SessionStop::Cancel).await;
    assert_eq!(stopped.expect("멈출 수 있다"), StopOutcome::Sent);
    assert!(asked.elapsed() < Duration::from_secs(5));
    let err = loop {
        match stream.next_chunk(CHUNK).await {
            Ok(Some(_)) => {}
            Ok(None) => panic!("멈춰야 한다"),
            Err(err) => break err,
        }
    };
    assert_eq!(native_code(&err), Some(394), "{err:?}");
}
