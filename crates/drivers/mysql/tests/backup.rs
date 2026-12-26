//! `mysqldump`·`mariadb-dump`와 `mysql`·`mariadb`로 백업하고 복원하기(#171).

#[path = "../../../core/tests/common/backup.rs"]
mod backup;
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use backup::{Tools, inside, restore};
use common::{
    MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, Running, Server, command,
    connect, start,
};
use dadb_core::{
    BackupContent, BackupFormat, BackupOption, BackupScope, Connection, Driver as _, ToolOutcome,
};
use dadb_driver_mysql::MySqlDriver;
use testcontainers_modules::testcontainers::Image;

const KEEPER: &str = "keeper";
const KEEPER_PASSWORD: &str = "back-up 'pw'";
const SHOP: &str = "가게 `one`";

/// 관리자로 시험용 사용자, 이름이 까다로운 스키마, 서로 기대는 객체를 만든다.
async fn fill(conn: &mut dyn Connection) {
    for sql in [
        "CREATE USER keeper@'%' IDENTIFIED BY 'back-up ''pw'''",
        "GRANT ALL PRIVILEGES ON *.* TO keeper@'%'",
        "CREATE DATABASE `가게 ``one```",
        "USE `가게 ``one```",
        "CREATE TABLE people (id INT AUTO_INCREMENT PRIMARY KEY, name TEXT NOT NULL,
             photo VARBINARY(20), seen TIMESTAMP NULL) COMMENT '사람 ''들'''",
        "CREATE TABLE `-주문 *` (id INT PRIMARY KEY, who INT, note TEXT,
             FOREIGN KEY (who) REFERENCES people (id))",
        "CREATE VIEW names AS SELECT name FROM people",
        "CREATE FUNCTION twice(n INT) RETURNS INT DETERMINISTIC RETURN n * 2",
        "CREATE TRIGGER fill_note BEFORE INSERT ON `-주문 *` FOR EACH ROW
             SET NEW.note = COALESCE(NEW.note, 'none')",
        "CREATE EVENT later ON SCHEDULE AT '2037-01-01 00:00:00' DO DELETE FROM people",
        "INSERT INTO people (name, photo, seen) VALUES
             ('가나 🙂', 0x00ff0a0d1a, '2026-01-05 09:30:00'), ('줄\n바꿈\t\\\\. ''q''', NULL, NULL),
             ('', '', NULL)",
        "INSERT INTO `-주문 *` VALUES (1, 1, 'it''s'), (2, 3, NULL)",
    ] {
        command(conn, sql).await;
    }
}

/// 스키마를 백업해 빈 스키마에 복원하면 구조, 데이터, 저장 프로그램이 같다. 테이블 하나도 된다.
async fn comes_back<I: Image>(tools: &Tools<'_, I>, conn: &mut dyn Connection) {
    let schema = |name: &str| BackupScope::Schema(name.into());
    let kind = (BackupFormat::Sql, BackupContent::All);
    let options = [BackupOption::DropFirst, BackupOption::Programs];
    let job = backup::backup(schema(SHOP), kind, &options);
    let ended = tools.run("", &job, "/tmp/shop").await;
    assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
    assert_eq!(tools.format_in("/tmp/shop").await, Some(BackupFormat::Sql));
    let expected = tools.statements("/tmp/shop").await;
    for piece in ["twice", "fill_note", "later", "0x00FF0A0D1A"] {
        assert!(expected.iter().any(|line| line.contains(piece)), "{piece}");
    }

    command(conn, "CREATE DATABASE copy").await;
    let into = restore(schema("copy"), BackupFormat::Sql, &[]);
    // 지우는 문장이 들어 있어 두 번째도 된다.
    for _ in 0..2 {
        let ended = tools.run("", &into, "/tmp/shop").await;
        assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
    }
    tools
        .run(
            "",
            &backup::backup(schema("copy"), kind, &options),
            "/tmp/again",
        )
        .await;
    assert_eq!(tools.statements("/tmp/again").await, expected);

    let table = BackupScope::Relation {
        schema: SHOP.into(),
        name: "-주문 *".into(),
    };
    let ended = tools
        .run("", &backup::backup(table, kind, &[]), "/tmp/table")
        .await;
    assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
    let lines = tools.statements("/tmp/table").await;
    let created: Vec<_> = lines
        .iter()
        .filter(|line| line.starts_with("CREATE TABLE"))
        .collect();
    assert_eq!(created, ["CREATE TABLE `-주문 *` ("]);

    // 이미 있어 첫 문장에서 멈춘다. 건너뛰면 끝까지 간다.
    let ended = tools.run("", &into, "/tmp/table").await;
    assert_eq!(ended.outcome, ToolOutcome::Failed, "{ended:?}");
    assert!(
        ended
            .messages
            .iter()
            .any(|line| line.contains("already exists")),
        "{ended:?}"
    );
    let skipping = restore(
        schema("copy"),
        BackupFormat::Sql,
        &[BackupOption::SkipErrors],
    );
    let ended = tools.run("", &skipping, "/tmp/table").await;
    assert_eq!(ended.outcome, ToolOutcome::SkippedErrors, "{ended:?}");
}

/// 비밀번호가 틀리면 묻지 않고 실패하고, 도구의 글에 비밀번호가 없다.
async fn wrong_password_fails<I: Image>(tools: &Tools<'_, I>) {
    let wrong = Tools {
        container: tools.container,
        commands: tools.commands,
        target: inside(&tools.target.host, 3306, (KEEPER, "wr0ng-pw")),
    };
    let job = backup::backup(
        BackupScope::Schema(SHOP.into()),
        (BackupFormat::Sql, BackupContent::All),
        &[],
    );
    let ended = wrong.run("", &job, "/tmp/none").await;
    assert_eq!(ended.outcome, ToolOutcome::Failed);
    let said = ended.messages.join("\n");
    assert!(said.contains("Access denied"), "{said}");
    assert!(!said.contains("wr0ng-pw"), "{said}");
}

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.root_config().await).await;
    fill(conn.as_mut()).await;
    let host = running.bridge_ip().await.to_string();
    let target = inside(&host, 3306, (KEEPER, KEEPER_PASSWORD));
    match &running {
        Running::MySql(container) => all(container, target, conn.as_mut()).await,
        Running::MariaDb(container) => all(container, target, conn.as_mut()).await,
    }
}

async fn all<I: Image>(
    container: &testcontainers_modules::testcontainers::ContainerAsync<I>,
    target: dadb_core::NetworkTarget,
    conn: &mut dyn Connection,
) {
    let tools = Tools {
        container,
        commands: MySqlDriver
            .backup_tools()
            .expect("백업 도구가 있는 드라이버다"),
        target,
    };
    comes_back(&tools, conn).await;
    wrong_password_fails(&tools).await;
    let task = backup::backup(
        BackupScope::Database,
        (BackupFormat::Sql, BackupContent::All),
        &[],
    )
    .task;
    let (_, tool) = tools.program(task).await;
    assert_eq!(conn.server_version(), Some(tool));
}

#[tokio::test]
async fn mysql_comes_back() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn previous_mysql_comes_back() {
    checks(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_comes_back() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn previous_mariadb_comes_back() {
    checks(Server::MariaDb(MARIADB_PREVIOUS)).await;
}
