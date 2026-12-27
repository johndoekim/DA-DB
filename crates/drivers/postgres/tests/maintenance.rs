//! 유지보수 작업(#177).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/maintenance.rs"]
mod maintenance;

use common::{connect, start_postgres};
use dadb_core::{MaintenanceTarget, RelationKind};
use maintenance::{count, every_choice_runs, labels, relation, run, sql};

#[tokio::test]
async fn tools_run_on_odd_names() {
    let (_server, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    for statement in [
        r#"CREATE SCHEMA "My ""App""""#,
        r#"CREATE TABLE "My ""App"""."Order's" (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, n int)"#,
        r#"CREATE INDEX "By N" ON "My ""App"""."Order's" (n)"#,
        r#"CREATE TABLE "My ""App""".lines (id int REFERENCES "My ""App"""."Order's")"#,
        r#"CREATE MATERIALIZED VIEW "My ""App"""."Seen %" AS SELECT id, n FROM "My ""App"""."Order's""#,
        r#"CREATE UNIQUE INDEX ON "My ""App"""."Seen %" (id)"#,
        r#"INSERT INTO "My ""App"""."Order's" (n) SELECT i FROM generate_series(1, 100) i"#,
        r#"CREATE TABLE "My ""App""".parts (id int) PARTITION BY RANGE (id)"#,
        r#"CREATE TABLE "My ""App""".part_1 PARTITION OF "My ""App""".parts FOR VALUES FROM (0) TO (10)"#,
        r#"CREATE VIEW "My ""App""".plain AS SELECT 1 AS x"#,
        "CREATE FUNCTION nothing() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NEW; END $$",
        r#"CREATE TRIGGER "On Order" BEFORE INSERT ON "My ""App"""."Order's" FOR EACH ROW EXECUTE FUNCTION nothing()"#,
        r#"CREATE TRIGGER instead INSTEAD OF INSERT ON "My ""App""".plain FOR EACH ROW EXECUTE FUNCTION nothing()"#,
    ] {
        run(conn.as_mut(), statement).await;
    }
    let schema = "My \"App\"";
    let orders = relation(schema, "Order's", RelationKind::Table);
    let plain = relation(schema, "plain", RelationKind::View);
    let table = MaintenanceTarget::Relation(orders.clone());
    assert_eq!(
        labels(conn.as_ref(), &table),
        [
            "빈 공간 정리(VACUUM)",
            "통계 모으기(ANALYZE)",
            "인덱스 다시 만들기(REINDEX)",
            "모든 행 삭제(TRUNCATE)"
        ]
    );
    let view =
        MaintenanceTarget::Relation(relation(schema, "Seen %", RelationKind::MaterializedView));
    assert_eq!(
        labels(conn.as_ref(), &view),
        [
            "빈 공간 정리(VACUUM)",
            "통계 모으기(ANALYZE)",
            "인덱스 다시 만들기(REINDEX)",
            "구체화 뷰 새로고침(REFRESH)"
        ]
    );
    let nothing: [&str; 0] = [];
    for target in [
        MaintenanceTarget::Relation(plain.clone()),
        MaintenanceTarget::Schema(schema.into()),
        // `INSTEAD OF` 트리거는 켜고 끌 수 없다.
        MaintenanceTarget::Trigger {
            relation: plain,
            name: "instead".into(),
        },
    ] {
        assert_eq!(labels(conn.as_ref(), &target), nothing);
    }

    // 새로고침해야 새 행이 보인다.
    let seen = r#"SELECT count(*) FROM "My ""App"""."Seen %""#;
    assert_eq!(count(conn.as_mut(), seen).await, 0);
    let refresh = sql(conn.as_ref(), "구체화 뷰 새로고침(REFRESH)", &view, &[]);
    run(conn.as_mut(), &refresh).await;
    assert_eq!(count(conn.as_mut(), seen).await, 100);

    for target in [
        view,
        MaintenanceTarget::Relation(relation(schema, "parts", RelationKind::PartitionedTable)),
        MaintenanceTarget::Index {
            relation: orders.clone(),
            name: "By N".into(),
        },
        MaintenanceTarget::Trigger {
            relation: orders,
            name: "On Order".into(),
        },
    ] {
        assert_ne!(every_choice_runs(conn.as_mut(), &target).await.len(), 0);
    }
    // 외래 키가 가리키는 테이블은 함께 비워야 한다. 가리키는 테이블을 먼저 지우면 혼자서도 비운다.
    let truncate = sql(
        conn.as_ref(),
        "모든 행 삭제(TRUNCATE)",
        &table,
        &["RESTART IDENTITY", "CASCADE"],
    );
    let rows = r#"SELECT count(*) FROM "My ""App"""."Order's""#;
    assert_eq!(count(conn.as_mut(), rows).await, 100);
    run(conn.as_mut(), &truncate).await;
    assert_eq!(count(conn.as_mut(), rows).await, 0);
    run(
        conn.as_mut(),
        r#"INSERT INTO "My ""App"""."Order's" (n) VALUES (1)"#,
    )
    .await;
    let first = r#"SELECT id FROM "My ""App"""."Order's""#;
    assert_eq!(count(conn.as_mut(), first).await, 1);
    run(conn.as_mut(), r#"DROP TABLE "My ""App""".lines"#).await;
    let ran = every_choice_runs(conn.as_mut(), &table).await;
    // VACUUM 여덟, ANALYZE 둘, REINDEX 둘, TRUNCATE 넷.
    assert_eq!(ran.len(), 16, "{ran:#?}");
}

#[tokio::test]
async fn triggers_are_switched() {
    let (_server, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    for statement in [
        "CREATE TABLE t (n int)",
        "CREATE FUNCTION mark() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.n = 0; RETURN NEW; END $$",
        "CREATE TRIGGER marks BEFORE INSERT ON t FOR EACH ROW EXECUTE FUNCTION mark()",
    ] {
        run(conn.as_mut(), statement).await;
    }
    let trigger = MaintenanceTarget::Trigger {
        relation: relation("public", "t", RelationKind::Table),
        name: "marks".into(),
    };
    for (label, stored) in [("트리거 끄기", 5), ("트리거 켜기", 0)] {
        let switch = sql(conn.as_ref(), label, &trigger, &[]);
        run(conn.as_mut(), &switch).await;
        run(conn.as_mut(), "DELETE FROM t").await;
        run(conn.as_mut(), "INSERT INTO t VALUES (5)").await;
        assert_eq!(count(conn.as_mut(), "SELECT n FROM t").await, stored);
    }
}
