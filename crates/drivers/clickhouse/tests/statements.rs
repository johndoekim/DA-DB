//! 앱이 만든 문장: 틀(#164), 매개변수(#165), 이름을 바꾸고 지우는 문장.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "행 편집이 없는 DB다")]
#[path = "../../../core/tests/common/make_sql.rs"]
mod make_sql;
#[path = "../../../core/tests/common/parameters.rs"]
mod parameters;

use common::{LATEST, PREVIOUS, all_rows, command, connect, start};
use dadb_core::{
    Connection, DropTarget, FixedOffset, ObjectGroup, ObjectScope, RelationKind, SqlDialect, Value,
    drop_sql, in_list, rename_relation_sql,
};

const DIALECT: SqlDialect = SqlDialect::ClickHouse;
const DATABASE: &str = "default";

#[tokio::test(flavor = "multi_thread")]
async fn made_statements_run_latest() {
    checks(LATEST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn made_statements_run_previous() {
    checks(PREVIOUS).await;
}

async fn checks(tag: &str) {
    let server = start(tag).await;
    let mut conn = connect(&server.config().await).await;
    let conn = &mut *conn;
    parameters::bound_values_come_back(conn, DIALECT).await;
    templates_hit_their_rows(conn).await;
    objects_are_renamed_and_dropped(conn).await;
}

/// 문장 틀(#164)과 `IN` 목록.
async fn templates_hit_their_rows(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE made (id UInt32, `이름` String, `unit price` Decimal(10, 2), \
         twice Decimal(12, 2) MATERIALIZED `unit price` * 2) ENGINE = MergeTree ORDER BY id",
    )
    .await;
    // `ALTER … UPDATE`는 서버가 뒤에서 한다. 시험은 끝나기를 기다린다.
    command(conn, "SET mutations_sync = 1").await;
    make_sql::templates(conn, DIALECT, DATABASE).await;
    command(conn, "SET mutations_sync = 0").await;

    let odd = ["it's", r"a\b", "김", ""].map(|text| Value::Text(text.into()));
    let list = in_list(odd.iter(), DIALECT, &FixedOffset::UTC);
    let sql = format!(
        "SELECT count() FROM (SELECT arrayJoin(['it\\'s', 'a\\\\b', '김', '', 'x']) AS v) \
         WHERE v IN {}",
        list.text
    );
    assert_eq!(all_rows(conn, &sql).await, [[Value::Int(4)]], "{sql}");
    command(conn, "DROP TABLE made").await;
}

/// 이름 바꾸기와 지우기. 종류마다 서버가 받는 문장이 다르다.
async fn objects_are_renamed_and_dropped(conn: &mut dyn Connection) {
    for sql in [
        "CREATE DATABASE `o 1`",
        "CREATE TABLE `o 1`.t (id UInt32, v String, INDEX by_v v TYPE bloom_filter, \
         CONSTRAINT positive CHECK id > 0) ENGINE = MergeTree ORDER BY id",
        "CREATE VIEW `o 1`.v AS SELECT id FROM `o 1`.t",
        "CREATE MATERIALIZED VIEW `o 1`.m ENGINE = MergeTree ORDER BY id AS SELECT id FROM `o 1`.t",
        "CREATE DICTIONARY `o 1`.d (id UInt64, v String) PRIMARY KEY id SOURCE(NULL()) \
         LAYOUT(FLAT()) LIFETIME(0)",
        "CREATE FUNCTION `made fn` AS (x) -> x + 1",
    ] {
        command(conn, sql).await;
    }
    let scope = ObjectScope::Relation {
        schema: "o 1",
        relation: "t",
    };
    for group in [ObjectGroup::Constraints, ObjectGroup::Indexes] {
        let objects = conn.objects(scope, group).await.expect("읽을 수 있다");
        let droppable: Vec<String> = objects
            .iter()
            .filter_map(|object| drop_sql(DropTarget::Object { scope, object }, DIALECT, false))
            .collect();
        assert_eq!(droppable.len(), 1, "{group:?}: {objects:?}");
        command(conn, &droppable[0]).await;
        let left = conn.objects(scope, group).await.expect("읽을 수 있다");
        assert_eq!(left.len(), objects.len() - 1, "{group:?}");
    }
    for (name, kind) in [
        ("d", RelationKind::ForeignTable),
        ("m", RelationKind::MaterializedView),
        ("v", RelationKind::View),
        ("t", RelationKind::Table),
    ] {
        let new = format!("{name} `새");
        let rename = rename_relation_sql(("o 1", name), kind, &new, DIALECT).expect("바꿀 수 있다");
        command(conn, &rename).await;
        let relations = conn.relations("o 1").await.expect("읽을 수 있다");
        assert!(
            relations
                .iter()
                .any(|relation| *relation.name == *new && relation.kind == kind),
            "{rename}: {relations:?}"
        );
        let target = DropTarget::Relation {
            schema: "o 1",
            name: &new,
            kind,
        };
        let drop = drop_sql(target, DIALECT, false).expect("지울 수 있다");
        command(conn, &drop).await;
        let count = conn.relations("o 1").await.expect("읽을 수 있다").len();
        assert_eq!(count, relations.len() - 1, "{drop}");
    }
    let scope = ObjectScope::Schema("o 1");
    let functions = conn.objects(scope, ObjectGroup::Functions).await;
    let functions = functions.expect("읽을 수 있다");
    let object = &functions[0];
    let drop = drop_sql(DropTarget::Object { scope, object }, DIALECT, false);
    command(conn, &drop.expect("지울 수 있다")).await;
}
