//! 유지보수 작업(#177).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/maintenance.rs"]
mod maintenance;

use common::{Db, connect};
use dadb_core::{MaintenanceTarget, RelationKind, Value};
use maintenance::{count, every_choice_runs, labels, relation, run, sql};

#[tokio::test]
async fn tools_run_on_odd_names() {
    let db = Db::new(
        r#"CREATE TABLE "Order's ""1""" (id integer PRIMARY KEY, n text UNIQUE);
           CREATE INDEX "By N" ON "Order's ""1""" (n);
           CREATE VIEW seen AS SELECT 1 AS x;
           WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 5000)
           INSERT INTO "Order's ""1""" (n) SELECT printf('%0100d', i) FROM s;"#,
    );
    let mut conn = connect(&db.config()).await;
    let orders = relation("main", "Order's \"1\"", RelationKind::Table);
    let table = MaintenanceTarget::Relation(orders.clone());
    let file = MaintenanceTarget::Schema("main".into());
    assert_eq!(
        labels(conn.as_ref(), &file),
        ["파일 크기 줄이기(VACUUM)", "깨진 곳 검사(integrity_check)"]
    );
    assert_eq!(
        labels(conn.as_ref(), &table),
        [
            "통계 모으기(ANALYZE)",
            "인덱스 다시 만들기(REINDEX)",
            "모든 행 삭제(DELETE)"
        ]
    );
    let view = MaintenanceTarget::Relation(relation("main", "seen", RelationKind::View));
    let nothing: [&str; 0] = [];
    assert_eq!(labels(conn.as_ref(), &view), nothing);

    let check = sql(conn.as_ref(), "깨진 곳 검사(integrity_check)", &file, &[]);
    assert_eq!(
        run(conn.as_mut(), &check).await,
        [[Value::Text("ok".into())]]
    );
    // `UNIQUE`가 만든 인덱스에는 SQLite가 지은 이름이 있다.
    for name in ["By N", "sqlite_autoindex_Order's \"1\"_1"] {
        let index = MaintenanceTarget::Index {
            relation: orders.clone(),
            name: name.into(),
        };
        assert_eq!(every_choice_runs(conn.as_mut(), &index).await.len(), 1);
    }
    let rows = r#"SELECT count(*) FROM "Order's ""1""""#;
    assert_eq!(count(conn.as_mut(), rows).await, 5_000);
    assert_eq!(every_choice_runs(conn.as_mut(), &table).await.len(), 3);
    assert_eq!(count(conn.as_mut(), rows).await, 0);

    // 지운 행의 자리는 `VACUUM`이 돌려준다.
    let size = || db.path.metadata().expect("파일이 있다").len();
    let before = size();
    assert_eq!(every_choice_runs(conn.as_mut(), &file).await.len(), 2);
    assert!(size() * 4 < before, "{before} -> {}", size());
}
