//! 유지보수 작업(#177).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/maintenance.rs"]
mod maintenance;

use common::{MARIADB_LATEST, MYSQL_LATEST, Server, connect, start};
use dadb_core::{MaintenanceTarget, RelationKind, Value};
use maintenance::{count, every_choice_runs, labels, relation, run, sql};

async fn tools_run_on_odd_names(server: Server) {
    let running = start(server).await;
    let config = running.config().await;
    let mut conn = connect(&config).await;
    for statement in [
        "CREATE TABLE `Order``s %` (id int PRIMARY KEY AUTO_INCREMENT, n int, KEY `By N` (n))",
        "INSERT INTO `Order``s %` (n) VALUES (1), (2), (3)",
        "CREATE VIEW seen AS SELECT 1 AS x",
    ] {
        run(conn.as_mut(), statement).await;
    }
    let Value::Text(schema) = run(conn.as_mut(), "SELECT DATABASE()").await[0][0].clone() else {
        panic!("DB 이름은 글이다");
    };
    let table = relation(&schema, "Order`s %", RelationKind::Table);
    let target = MaintenanceTarget::Relation(table.clone());
    assert_eq!(
        labels(conn.as_ref(), &target),
        [
            "통계 모으기(ANALYZE)",
            "빈 공간 정리(OPTIMIZE)",
            "깨진 곳 검사(CHECK)",
            "모든 행 삭제(TRUNCATE)"
        ]
    );
    let nothing: [&str; 0] = [];
    for target in [
        MaintenanceTarget::Relation(relation(&schema, "seen", RelationKind::View)),
        MaintenanceTarget::Index {
            relation: table.clone(),
            name: "By N".into(),
        },
        MaintenanceTarget::Trigger {
            relation: table,
            name: "any".into(),
        },
    ] {
        assert_eq!(labels(conn.as_ref(), &target), nothing);
    }

    // 검사의 결과는 행으로 온다: 테이블, 작업, 종류, 글.
    let check = sql(conn.as_ref(), "깨진 곳 검사(CHECK)", &target, &[]);
    let checked = run(conn.as_mut(), &check).await;
    let last = checked.last().expect("결과가 있다");
    assert_eq!(
        last[2..],
        [Value::Text("status".into()), Value::Text("OK".into())]
    );
    let rows = "SELECT count(*) FROM `Order``s %`";
    assert_eq!(count(conn.as_mut(), rows).await, 3);
    assert_eq!(every_choice_runs(conn.as_mut(), &target).await.len(), 4);
    assert_eq!(count(conn.as_mut(), rows).await, 0);
}

#[tokio::test]
async fn mysql_tools_run() {
    tools_run_on_odd_names(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_tools_run() {
    tools_run_on_odd_names(Server::MariaDb(MARIADB_LATEST)).await;
}
