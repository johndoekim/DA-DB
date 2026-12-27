//! 유지보수 작업(#177).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/maintenance.rs"]
mod maintenance;

use common::{MAIN, connect, start};
use dadb_core::{MaintenanceTarget, RelationKind};
use maintenance::{count, every_choice_runs, labels, relation, run, sql};

#[tokio::test]
async fn tools_run_on_odd_names() {
    let server = start(MAIN).await;
    let mut conn = connect(&server.config().await).await;
    for statement in [
        "CREATE SCHEMA [App ]]'1]",
        "CREATE TABLE [App ]]'1].[Order's %] (id int IDENTITY PRIMARY KEY, n int)",
        "CREATE INDEX [By N] ON [App ]]'1].[Order's %] (n)",
        "INSERT INTO [App ]]'1].[Order's %] (n) VALUES (1), (2), (3)",
        "CREATE TABLE [App ]]'1].heap (n int)",
        "CREATE VIEW [App ]]'1].seen AS SELECT 1 AS x",
        "CREATE TRIGGER [App ]]'1].[On Order] ON [App ]]'1].[Order's %] AFTER INSERT AS \
         UPDATE [App ]]'1].[Order's %] SET n = 0 WHERE id IN (SELECT id FROM inserted)",
        "CREATE TRIGGER [App ]]'1].[On Seen] ON [App ]]'1].seen INSTEAD OF INSERT AS SET NOCOUNT ON",
    ] {
        run(conn.as_mut(), statement).await;
    }
    let schema = "App ]'1";
    let orders = relation(schema, "Order's %", RelationKind::Table);
    let seen = relation(schema, "seen", RelationKind::View);
    let table = MaintenanceTarget::Relation(orders.clone());
    let index = MaintenanceTarget::Index {
        relation: orders.clone(),
        name: "By N".into(),
    };
    assert_eq!(
        labels(conn.as_ref(), &table),
        [
            "통계 새로 고치기(UPDATE STATISTICS)",
            "인덱스 다시 만들기(REBUILD)",
            "인덱스 정리(REORGANIZE)",
            "모든 행 삭제(TRUNCATE)"
        ]
    );
    assert_eq!(
        labels(conn.as_ref(), &index),
        ["인덱스 다시 만들기(REBUILD)", "인덱스 정리(REORGANIZE)"]
    );
    let view = MaintenanceTarget::Relation(seen.clone());
    let nothing: [&str; 0] = [];
    assert_eq!(labels(conn.as_ref(), &view), nothing);

    let trigger = MaintenanceTarget::Trigger {
        relation: orders,
        name: "On Order".into(),
    };
    for (label, stored) in [("트리거 끄기", 5), ("트리거 켜기", 0)] {
        let switch = sql(conn.as_ref(), label, &trigger, &[]);
        run(conn.as_mut(), &switch).await;
        run(
            conn.as_mut(),
            "INSERT INTO [App ]]'1].[Order's %] (n) VALUES (5)",
        )
        .await;
        let last = "SELECT TOP 1 n FROM [App ]]'1].[Order's %] ORDER BY id DESC";
        assert_eq!(count(conn.as_mut(), last).await, stored);
    }

    let rows = "SELECT count(*) FROM [App ]]'1].[Order's %]";
    assert_eq!(count(conn.as_mut(), rows).await, 5);
    for target in [
        index,
        MaintenanceTarget::Trigger {
            relation: seen,
            name: "On Seen".into(),
        },
        // 인덱스가 하나도 없는 테이블.
        MaintenanceTarget::Relation(relation(schema, "heap", RelationKind::Table)),
        table,
    ] {
        assert_ne!(every_choice_runs(conn.as_mut(), &target).await.len(), 0);
    }
    assert_eq!(count(conn.as_mut(), rows).await, 0);
}
