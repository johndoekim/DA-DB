//! 서버의 세션과 락(#175).

#[path = "../../../core/tests/common/activity.rs"]
mod activity;
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use activity::{Blocking, activity, own, running_session_is_ended, waits_are_seen_and_stopped};
use common::{MAIN, command, connect, start};
use dadb_core::{HiddenSessions, LockView, Password, Target};

#[tokio::test]
async fn sessions_and_locks() {
    let server = start(MAIN).await;
    let config = server.config().await;
    let mut viewer = connect(&config).await;
    for sql in [
        "CREATE SCHEMA [재고]",
        "CREATE TABLE [재고].items (id int PRIMARY KEY, n int)",
        "INSERT INTO [재고].items VALUES (1, 0)",
        "CREATE LOGIN limited WITH PASSWORD = 'Dadb-Test-pw2'",
        "CREATE USER limited FOR LOGIN limited",
    ] {
        command(viewer.as_mut(), sql).await;
    }
    running_session_is_ended(
        viewer.as_mut(),
        connect(&config).await,
        "WAITFOR DELAY '00:10:00'",
    )
    .await;
    // `WHERE id = 1`이면 서버가 상수를 매개변수로 바꿔, 보이는 글이 보낸 글과 다르다.
    let row = Blocking {
        begin: "BEGIN TRANSACTION",
        hold: "UPDATE [재고].items SET n = 1 WHERE id = 1",
        wait: "UPDATE [재고].items SET n = 2 WHERE id IN (1, 2)",
        object: "재고.items",
    };
    let table = Blocking {
        begin: "BEGIN TRANSACTION",
        hold: "UPDATE [재고].items SET n = 1 WHERE id = 1",
        wait: "TRUNCATE TABLE [재고].items",
        object: "재고.items",
    };
    for sql in [row, table] {
        let connections = [
            connect(&config).await,
            connect(&config).await,
            connect(&config).await,
        ];
        waits_are_seen_and_stopped(connections, &sql, false).await;
    }

    // `VIEW SERVER STATE`가 없는 로그인은 자기 세션만 본다.
    let mut limited = config.clone();
    let Target::Network(target) = &mut limited.target else {
        panic!("네트워크 연결이다");
    };
    target.user = "limited".into();
    target.password = Password::new("Dadb-Test-pw2");
    let mut limited = connect(&limited).await;
    let seen = activity(limited.as_mut()).await;
    assert_eq!(
        (seen.hidden, seen.locks),
        (HiddenSessions::Unknown, LockView::Denied)
    );
    let id = own(limited.as_mut()).await.key.id;
    let ids: Vec<i64> = seen.sessions.iter().map(|session| session.key.id).collect();
    assert_eq!(ids, [id]);
}
