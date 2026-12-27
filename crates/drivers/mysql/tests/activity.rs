//! 서버의 세션과 락(#175).

#[path = "../../../core/tests/common/activity.rs"]
mod activity;
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use activity::{
    Blocking, activity, own, run, running_session_is_ended, spawn, until,
    waits_are_seen_and_stopped,
};
use common::{MARIADB_LATEST, MYSQL_LATEST, Server, command, connect, start};
use dadb_core::{HiddenSessions, LockView};

const ROW: Blocking<'static> = Blocking {
    begin: "START TRANSACTION",
    hold: "UPDATE `재고`.items SET n = 1 WHERE id = 1",
    wait: "UPDATE `재고`.items SET n = 2 WHERE id = 1",
    object: "재고.items",
};
const TABLE: Blocking<'static> = Blocking {
    begin: "START TRANSACTION",
    hold: "SELECT * FROM `재고`.items",
    wait: "ALTER TABLE `재고`.items ALTER COLUMN n SET DEFAULT 1",
    object: "재고.items",
};

async fn sessions_and_locks(server: Server) {
    let running = start(server).await;
    let config = running.root_config().await;
    let mut viewer = connect(&config).await;
    for sql in [
        "CREATE DATABASE `재고` CHARACTER SET utf8mb4",
        "CREATE TABLE `재고`.items (id int PRIMARY KEY, n int)",
        "INSERT INTO `재고`.items VALUES (1, 0)",
    ] {
        command(viewer.as_mut(), sql).await;
    }
    running_session_is_ended(viewer.as_mut(), connect(&config).await, "SELECT SLEEP(600)").await;
    let connections = [
        connect(&config).await,
        connect(&config).await,
        connect(&config).await,
    ];
    waits_are_seen_and_stopped(connections, &ROW, true).await;
    if server.is_mariadb() {
        // MariaDB는 테이블 정의의 락을 누가 막는지 알려 주지 않는다. 기다린다는 것은 보인다.
        let mut holder = connect(&config).await;
        for sql in [TABLE.begin, TABLE.hold] {
            run(holder.as_mut(), sql).await.expect("락을 얻는다");
        }
        let mut waiter = connect(&config).await;
        let id = own(waiter.as_mut()).await.key.id;
        let waiting = spawn(waiter, TABLE.wait);
        let seen = until(viewer.as_mut(), "기다린다고 보여야 한다", |seen| {
            let found = seen.sessions.iter().find(|session| session.key.id == id);
            found.is_some_and(|session| session.waiting.is_some())
        })
        .await;
        assert_eq!(seen.waits, []);
        run(holder.as_mut(), "ROLLBACK").await.expect("락을 놓는다");
        let (_, result) = waiting.await.expect("작업이 끝나야 한다");
        result.expect("막던 트랜잭션이 끝나면 이어서 실행된다");
    } else {
        let connections = [
            connect(&config).await,
            connect(&config).await,
            connect(&config).await,
        ];
        waits_are_seen_and_stopped(connections, &TABLE, true).await;
    }

    // `PROCESS` 권한이 없는 사용자는 자기 것만 본다.
    let mut limited = connect(&running.config().await).await;
    let mut twin = connect(&running.config().await).await;
    let twin_id = own(twin.as_mut()).await.key.id;
    let seen = activity(limited.as_mut()).await;
    assert_eq!(
        (seen.hidden, seen.locks),
        (HiddenSessions::Unknown, LockView::Denied)
    );
    let mut own_ids = [own(limited.as_mut()).await.key.id, twin_id];
    own_ids.sort_unstable();
    let mut ids: Vec<i64> = seen.sessions.iter().map(|session| session.key.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, own_ids);
}

#[tokio::test]
async fn mysql() {
    sessions_and_locks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb() {
    sessions_and_locks(Server::MariaDb(MARIADB_LATEST)).await;
}
