//! 서버의 세션과 락(#175).

#[path = "../../../core/tests/common/activity.rs"]
mod activity;
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use activity::{Blocking, own, running_session_is_ended, until, waits_are_seen_and_stopped};
use common::{command, connect, start_postgres};
use dadb_core::{HiddenSessions, Password, SessionState, Target};

#[tokio::test]
async fn sessions_and_locks() {
    let (_server, config) = start_postgres().await;
    let mut viewer = connect(&config).await;
    for sql in [
        "CREATE SCHEMA \"재고\"",
        "CREATE TABLE \"재고\".items (id int PRIMARY KEY, n int)",
        "INSERT INTO \"재고\".items VALUES (1, 0)",
    ] {
        command(viewer.as_mut(), sql).await;
    }
    running_session_is_ended(
        viewer.as_mut(),
        connect(&config).await,
        "SELECT pg_sleep(600)",
    )
    .await;
    let row = Blocking {
        begin: "BEGIN",
        hold: "UPDATE \"재고\".items SET n = 1 WHERE id = 1",
        wait: "UPDATE \"재고\".items SET n = 2 WHERE id = 1",
        object: "재고.items",
    };
    let table = Blocking {
        begin: "BEGIN",
        hold: "SELECT * FROM \"재고\".items",
        wait: "ALTER TABLE \"재고\".items ALTER COLUMN n SET DEFAULT 1",
        object: "재고.items",
    };
    for sql in [row, table] {
        let connections = [
            connect(&config).await,
            connect(&config).await,
            connect(&config).await,
        ];
        waits_are_seen_and_stopped(connections, &sql, true).await;
    }
}

/// 준비된 트랜잭션은 세션이 아니다. 다른 사람의 세션은 `pg_read_all_stats`가 있어야 하는 일이 보인다.
#[tokio::test]
async fn other_users_are_hidden() {
    let (_server, config) = start_postgres().await;
    let mut owner = connect(&config).await;
    for sql in [
        "CREATE ROLE limited LOGIN PASSWORD 'dadb-test-pw'",
        "CREATE TABLE t (id int)",
        "GRANT ALL ON t TO limited",
    ] {
        command(owner.as_mut(), sql).await;
    }
    let owner_id = own(owner.as_mut()).await.key.id;
    let mut limited = config.clone();
    let Target::Network(target) = &mut limited.target else {
        panic!("네트워크 연결이다");
    };
    target.user = "limited".into();
    target.password = Password::new("dadb-test-pw");
    let mut viewer = connect(&limited).await;
    let seen = until(viewer.as_mut(), "세션이 보여야 한다", |_| true).await;
    let hidden = seen
        .sessions
        .iter()
        .find(|session| session.key.id == owner_id)
        .expect("있다는 것은 보인다");
    assert_eq!(hidden.state, SessionState::Hidden);
    assert_eq!((hidden.sql.as_ref(), hidden.elapsed), (None, None));
    assert!(hidden.user.is_some());
    let HiddenSessions::Some(count) = seen.hidden else {
        panic!("가려진 세션이 있다: {:?}", seen.hidden);
    };
    assert!(count >= 1);
    let own = seen.sessions.iter().find(|session| session.is_self);
    assert_eq!(
        own.map(|session| session.state),
        Some(SessionState::Running)
    );
}
