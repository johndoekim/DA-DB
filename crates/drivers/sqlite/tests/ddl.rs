//! DDL과 관계 정보(#69). 객체를 만들고 DDL을 읽은 뒤, 지우고 그 DDL을 다시 실행해 DDL과 트리가 그대로인지 본다
//! (되돌려 확인).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    ColumnSource, Connection, Ddl, DdlGap, DdlTarget, GroupParent, IdentityKind, ObjectGroup,
    ObjectScope, RelationKind, SqlDialect, statements_to_run,
};

use common::{Db, command, connect, run};

const SEED: &str = "
    CREATE TABLE parent(id INTEGER PRIMARY KEY, code TEXT UNIQUE);
    CREATE TABLE \"주문\"(
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        parent_id INTEGER REFERENCES parent(id) ON DELETE CASCADE,
        price REAL NOT NULL DEFAULT 0 CHECK (price >= 0),
        qty INT DEFAULT (1 + 1),
        total REAL GENERATED ALWAYS AS (price * qty) STORED,
        half REAL AS (price / 2),
        note TEXT DEFAULT 'it''s',
        CONSTRAINT pair UNIQUE (price, qty)
    );
    CREATE INDEX \"주문_qty\" ON \"주문\"(qty);
    CREATE INDEX by_half ON \"주문\"(half) WHERE half > 0;
    CREATE TRIGGER touch AFTER UPDATE ON \"주문\"
    BEGIN
        UPDATE \"주문\" SET qty = 0 WHERE qty < 0;
    END;
    CREATE TRIGGER audit AFTER DELETE ON \"주문\" BEGIN SELECT 1; END;
    CREATE VIEW big AS SELECT id, price FROM \"주문\" WHERE price > 100;
    CREATE TRIGGER big_insert INSTEAD OF INSERT ON big
    BEGIN
        INSERT INTO \"주문\"(price) VALUES (NEW.price);
    END;
    CREATE TABLE \"a\"\"b\"(x);
";

fn text(ddl: Ddl) -> String {
    match ddl {
        Ddl::Text(text) => text,
        other => panic!("DDL 글이 와야 한다: {other:?}"),
    }
}

fn relation(name: &str, kind: RelationKind) -> DdlTarget<'_> {
    DdlTarget::Relation {
        schema: "main",
        name,
        kind,
    }
}

fn in_relation<'a>(
    schema: &'a str,
    relation: &'a str,
    group: ObjectGroup,
    name: &'a str,
) -> DdlTarget<'a> {
    DdlTarget::Object {
        scope: ObjectScope::Relation { schema, relation },
        group,
        name,
        arguments: None,
    }
}

/// `main`의 관계마다 열, DDL, 묶음의 객체.
async fn snapshot(conn: &mut dyn Connection) -> Vec<String> {
    let mut seen = Vec::new();
    for relation in conn.relations("main").await.expect("관계 목록") {
        let columns = conn
            .columns("main", &relation.name)
            .await
            .expect("관계의 열");
        let ddl = conn
            .ddl(DdlTarget::Relation {
                schema: "main",
                name: &relation.name,
                kind: relation.kind,
            })
            .await
            .expect("관계의 DDL");
        seen.push(format!("{relation:?} {columns:?}\n{ddl:?}"));
        for group in conn.object_groups(GroupParent::Relation(relation.kind)) {
            let scope = ObjectScope::Relation {
                schema: "main",
                relation: &relation.name,
            };
            let objects = conn.objects(scope, *group).await.expect("관계의 묶음");
            seen.push(format!("{} {group:?} {objects:?}", relation.name));
        }
    }
    seen
}

/// DDL을 읽고, `drop`으로 지운 뒤 그 DDL을 에디터의 문장 나누기대로 실행한다. 다시 읽은 DDL과 트리가 처음과 같아야
/// 한다. 읽은 DDL을 돌려준다.
async fn round_trip(conn: &mut dyn Connection, target: DdlTarget<'_>, drop: &str) -> String {
    let ddl = text(conn.ddl(target).await.expect("DDL을 읽는다"));
    let before = snapshot(conn).await;
    command(conn, drop).await;
    for range in statements_to_run(&ddl, 0..ddl.len(), SqlDialect::Sqlite) {
        let sql = &ddl[range];
        run(conn, sql)
            .await
            .unwrap_or_else(|err| panic!("{sql}\n{err:?}"));
    }
    let again = conn.ddl(target).await.expect("DDL을 다시 읽는다");
    assert_eq!(text(again), ddl, "다시 읽은 DDL");
    assert_eq!(snapshot(conn).await, before, "트리:\n{ddl}");
    ddl
}

#[tokio::test]
async fn relations_and_objects_round_trip() {
    let db = Db::new(SEED);
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();

    // 테이블 뒤에 인덱스(이름순)와 트리거(만든 순서)가 온다. 테이블 정의가 만든 인덱스는 없다.
    let table = round_trip(
        conn,
        relation("주문", RelationKind::Table),
        "DROP TABLE \"주문\"",
    )
    .await;
    let statements: Vec<_> = table.split(";\n\n").collect();
    assert_eq!(statements.len(), 5, "{table}");
    assert!(
        statements[0].starts_with("CREATE TABLE \"주문\"("),
        "{table}"
    );
    assert_eq!(
        statements[1],
        "CREATE INDEX by_half ON \"주문\"(half) WHERE half > 0"
    );
    assert_eq!(statements[2], "CREATE INDEX \"주문_qty\" ON \"주문\"(qty)");
    assert!(statements[3].starts_with("CREATE TRIGGER touch"), "{table}");
    assert_eq!(
        statements[4],
        "CREATE TRIGGER audit AFTER DELETE ON \"주문\" BEGIN SELECT 1; END;"
    );

    let view = round_trip(conn, relation("big", RelationKind::View), "DROP VIEW big").await;
    assert!(
        view.starts_with("CREATE VIEW big AS SELECT")
            && view.contains(";\n\nCREATE TRIGGER big_insert"),
        "{view}"
    );

    let index = round_trip(
        conn,
        in_relation("main", "주문", ObjectGroup::Indexes, "주문_qty"),
        "DROP INDEX \"주문_qty\"",
    )
    .await;
    assert_eq!(index, "CREATE INDEX \"주문_qty\" ON \"주문\"(qty);");
    let trigger = round_trip(
        conn,
        in_relation("main", "big", ObjectGroup::Triggers, "big_insert"),
        "DROP TRIGGER big_insert",
    )
    .await;
    assert!(
        trigger.starts_with("CREATE TRIGGER big_insert INSTEAD OF INSERT ON big")
            && trigger.ends_with("END;"),
        "{trigger}"
    );
    let quoted = round_trip(
        conn,
        relation("a\"b", RelationKind::Table),
        "DROP TABLE \"a\"\"b\"",
    )
    .await;
    assert_eq!(quoted, "CREATE TABLE \"a\"\"b\"(x);");
}

#[tokio::test]
async fn table_parts_and_missing_objects() {
    let db = Db::new(SEED);
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();

    // 테이블 정의가 만든 인덱스와 제약은 따로 된 문장이 없다.
    let part = Ddl::Unavailable(DdlGap::PartOfTable);
    for target in [
        in_relation(
            "main",
            "주문",
            ObjectGroup::Indexes,
            "sqlite_autoindex_주문_1",
        ),
        in_relation(
            "main",
            "parent",
            ObjectGroup::Indexes,
            "sqlite_autoindex_parent_1",
        ),
        in_relation("main", "주문", ObjectGroup::Constraints, ""),
        in_relation("main", "parent", ObjectGroup::Constraints, ""),
    ] {
        assert_eq!(conn.ddl(target).await.expect("읽는다"), part, "{target:?}");
    }
    // 이름은 ASCII 대소문자를 가리지 않는다(SQLite 엔진과 같다).
    let parent = text(
        conn.ddl(relation("PARENT", RelationKind::Table))
            .await
            .expect("읽는다"),
    );
    assert_eq!(
        parent,
        "CREATE TABLE parent(id INTEGER PRIMARY KEY, code TEXT UNIQUE);"
    );

    for target in [
        relation("nope", RelationKind::Table),
        in_relation("main", "주문", ObjectGroup::Indexes, "nope"),
        // 다른 테이블의 인덱스와 트리거는 찾지 않는다.
        in_relation("main", "parent", ObjectGroup::Indexes, "주문_qty"),
        in_relation("main", "parent", ObjectGroup::Triggers, "touch"),
        in_relation("main", "주문", ObjectGroup::Triggers, "nope"),
        // 뷰에는 제약이 없다.
        in_relation("main", "big", ObjectGroup::Constraints, ""),
        in_relation("main", "nope", ObjectGroup::Constraints, ""),
        in_relation("main", "주문", ObjectGroup::Functions, "f"),
        DdlTarget::Object {
            scope: ObjectScope::Schema("main"),
            group: ObjectGroup::Functions,
            name: "f",
            arguments: None,
        },
        in_relation("nowhere", "주문", ObjectGroup::Indexes, "주문_qty"),
        DdlTarget::Relation {
            schema: "nowhere",
            name: "주문",
            kind: RelationKind::Table,
        },
    ] {
        assert_eq!(
            conn.ddl(target).await.expect("읽는다"),
            Ddl::Missing,
            "{target:?}"
        );
    }
}

/// 붙인 DB의 객체도 그 DB의 `sqlite_schema` 글이다(스키마가 없다).
#[tokio::test]
async fn attached_schema_objects() {
    let db = Db::new("CREATE TABLE t(a);");
    let other = Db::new(
        "CREATE TABLE t(b INTEGER PRIMARY KEY AUTOINCREMENT, c DEFAULT 5);
         CREATE INDEX t_c ON t(c);
         CREATE TRIGGER t_del AFTER DELETE ON t BEGIN SELECT 1; END;",
    );
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    command(
        conn,
        &format!(
            "ATTACH '{}' AS \"o\"\"x\"",
            other.path.display().to_string().replace('\'', "''")
        ),
    )
    .await;
    let schema = "o\"x";

    let table = text(
        conn.ddl(DdlTarget::Relation {
            schema,
            name: "t",
            kind: RelationKind::Table,
        })
        .await
        .expect("읽는다"),
    );
    assert_eq!(
        table,
        "CREATE TABLE t(b INTEGER PRIMARY KEY AUTOINCREMENT, c DEFAULT 5);\n\n\
         CREATE INDEX t_c ON t(c);\n\n\
         CREATE TRIGGER t_del AFTER DELETE ON t BEGIN SELECT 1; END;"
    );
    assert_eq!(
        text(
            conn.ddl(in_relation(schema, "t", ObjectGroup::Indexes, "t_c"))
                .await
                .expect("읽는다")
        ),
        "CREATE INDEX t_c ON t(c);"
    );
    let details = conn
        .relation_details(schema, "t")
        .await
        .expect("읽는다")
        .expect("테이블이 있다");
    let sources: Vec<_> = details.columns.iter().map(|c| c.source.clone()).collect();
    assert_eq!(
        sources,
        [
            Some(ColumnSource::Identity(IdentityKind::AutoIncrement)),
            Some(ColumnSource::Default("5".into())),
        ]
    );
    assert_eq!(
        conn.relation_details("main", "t")
            .await
            .expect("읽는다")
            .expect("테이블이 있다")
            .columns[0]
            .meta
            .name
            .as_ref(),
        "a"
    );
}

#[tokio::test]
async fn relation_details_read_sources_and_statistics() {
    let db = Db::new(SEED);
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();

    let details = conn
        .relation_details("main", "주문")
        .await
        .expect("읽는다")
        .expect("테이블이 있다");
    let metas: Vec<_> = details.columns.iter().map(|c| c.meta.clone()).collect();
    assert_eq!(metas, conn.columns("main", "주문").await.expect("읽는다"));
    let sources: Vec<_> = details.columns.iter().map(|c| c.source.clone()).collect();
    assert_eq!(
        sources,
        [
            Some(ColumnSource::Identity(IdentityKind::AutoIncrement)),
            None,
            Some(ColumnSource::Default("0".into())),
            Some(ColumnSource::Default("1 + 1".into())),
            Some(ColumnSource::Generated {
                expression: "price * qty".into(),
                stored: true
            }),
            Some(ColumnSource::Generated {
                expression: "price / 2".into(),
                stored: false
            }),
            Some(ColumnSource::Default("'it''s'".into())),
        ]
    );
    assert!(details.columns.iter().all(|c| c.comment.is_none()));
    // 통계를 모은 적이 없다.
    assert_eq!(
        (
            details.estimated_rows,
            details.sizes,
            details.storage,
            details.comment
        ),
        (None, None, None, None)
    );

    command(
        conn,
        "INSERT INTO \"주문\"(price, qty) VALUES (1, 1), (2, 2), (3, 3)",
    )
    .await;
    command(conn, "INSERT INTO \"a\"\"b\" VALUES (1), (2)").await;
    command(conn, "ANALYZE").await;
    for (name, expected) in [("주문", Some(3)), ("a\"b", Some(2)), ("parent", None)] {
        let found = conn
            .relation_details("main", name)
            .await
            .expect("읽는다")
            .expect("테이블이 있다");
        // 빈 테이블(`parent`)은 `ANALYZE`가 줄을 남기지 않는다.
        assert_eq!(found.estimated_rows, expected, "{name}");
    }

    let view = conn
        .relation_details("main", "big")
        .await
        .expect("읽는다")
        .expect("뷰가 있다");
    assert_eq!(view.columns.len(), 2);
    assert!(view.columns.iter().all(|c| c.source.is_none()));
    assert_eq!(view.estimated_rows, None);
    assert_eq!(
        conn.relation_details("main", "nope").await.expect("읽는다"),
        None
    );
    assert_eq!(
        conn.relation_details("nowhere", "주문")
            .await
            .expect("읽는다"),
        None
    );
}
