//! 스키마 트리 조회.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/links.rs"]
mod links;

use dadb_core::{
    ColumnFill, ColumnKey, ColumnMeta, ConstraintKind, ForeignTarget, GroupParent, IndexKey,
    NameScope, Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope, OtherDatabases,
    QueryError, ReferencingKey, RelationInfo, RelationKind, SchemaInfo, SqlDialect, TriggerEvent,
    TriggerTiming,
};

use common::{Db, command, connect};

fn relation(name: &str, kind: RelationKind) -> RelationInfo {
    RelationInfo {
        name: name.into(),
        kind,
    }
}

fn column(name: &str, type_name: &str, nullability: Nullability, key: ColumnKey) -> ColumnMeta {
    ColumnMeta {
        name: name.into(),
        type_name: type_name.into(),
        nullability,
        key,
        fill: ColumnFill::Client,
    }
}

fn referencing(schema: &str, relation: &str, columns: &[&str], targets: &[&str]) -> ReferencingKey {
    let names = |names: &[&str]| names.iter().map(|&name| name.into()).collect();
    ReferencingKey {
        schema: schema.into(),
        relation: relation.into(),
        columns: names(columns),
        targets: names(targets),
    }
}

/// 참조하는 외래 키(#158): 여러 열, 자기 참조, 대상 열을 적지 않은 것(기본 키), 대소문자가 다른 이름.
#[tokio::test]
async fn referencing_keys_are_found() {
    let db = Db::new(
        "CREATE TABLE parent(b INT, a INT, boss INT REFERENCES parent(a), PRIMARY KEY (a, b), UNIQUE (a));
         CREATE TABLE child(x INT, y INT, FOREIGN KEY (x, y) REFERENCES Parent);
         CREATE TABLE \"두 번\"(p INT REFERENCES parent(a), q INT REFERENCES parent(a));
         CREATE TABLE other(z INT REFERENCES child);",
    );
    let mut conn = connect(&db.config()).await;

    assert_eq!(
        conn.referencing_keys("main", "parent").await.unwrap(),
        [
            referencing("main", "child", &["x", "y"], &["a", "b"]),
            referencing("main", "parent", &["boss"], &["a"]),
            referencing("main", "두 번", &["p"], &["a"]),
            referencing("main", "두 번", &["q"], &["a"]),
        ]
    );
    assert_eq!(conn.referencing_keys("main", "other").await.unwrap(), []);
    assert_eq!(conn.referencing_keys("main", "nope").await.unwrap(), []);
}

/// 외래 키로 이어진 행을 여는 문장(#158)이 행을 찾는다. 외래 키는 부모 열의 정렬로 견주므로 `NOCASE` 열은 대소문자가
/// 달라도 이어진다.
#[tokio::test]
async fn linked_rows_open() {
    let db = Db::new(
        "CREATE TABLE \"주문\"(no INT, code TEXT COLLATE NOCASE, num REAL, raw BLOB, UNIQUE (code, num, raw));
         CREATE TABLE item(no INT, code TEXT COLLATE NOCASE, num REAL, raw BLOB,
             FOREIGN KEY (code, num, raw) REFERENCES \"주문\"(code, num, raw));
         INSERT INTO \"주문\" VALUES (1, 'O''Neil \\ 한글', 0.1, x'00ff'), (2, 'x', 0.1, x'00ff');
         INSERT INTO item VALUES (11, 'o''neil \\ 한글', 0.1, x'00ff'), (12, 'O''NEIL \\ 한글', 0.1, x'00ff'),
             (13, NULL, NULL, NULL);",
    );
    let mut conn = connect(&db.config()).await;

    let conn = conn.as_mut();
    let lite = SqlDialect::Sqlite;
    assert_eq!(
        links::linked_rows(conn, lite, "SELECT * FROM item ORDER BY no", 1).await,
        ["→ 주문: 1"]
    );
    assert_eq!(
        links::linked_rows(conn, lite, "SELECT * FROM \"주문\" ORDER BY no", 0).await,
        ["← item: 11, 12"]
    );
}

#[tokio::test]
async fn main_is_the_only_schema() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    command(conn.as_mut(), "CREATE TEMP TABLE x(a)").await;
    let main = [SchemaInfo {
        name: "main".into(),
    }];

    assert_eq!(conn.schemas().await.unwrap(), main);
    assert_eq!(conn.search_path().await.unwrap(), main);
    assert_eq!(conn.other_databases(), OtherDatabases::None);
}

#[tokio::test]
async fn relations_are_tables_views_and_virtual_tables() {
    let db = Db::new(
        "CREATE TABLE zebra(id INTEGER PRIMARY KEY AUTOINCREMENT); CREATE TABLE Apple(a);
         CREATE TABLE \"주문 내역\"(a); CREATE VIEW mango AS SELECT 1;
         CREATE VIEW broken AS SELECT * FROM nowhere;
         CREATE VIRTUAL TABLE docs USING fts5(body); ANALYZE;",
    );
    let mut conn = connect(&db.config()).await;

    assert_eq!(
        conn.relations("main").await.unwrap(),
        [
            relation("Apple", RelationKind::Table),
            relation("broken", RelationKind::View),
            relation("docs", RelationKind::Table),
            relation("mango", RelationKind::View),
            relation("zebra", RelationKind::Table),
            relation("주문 내역", RelationKind::Table),
        ]
    );
    assert_eq!(conn.relations("nowhere").await.unwrap(), []);
}

#[tokio::test]
async fn columns_have_type_nullability_and_key() {
    use ColumnKey::{Plain, Primary};
    use Nullability::{NotNull, Nullable};
    let db = Db::new(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, \"고객명\" VARCHAR(20) NOT NULL, x,
                        twice INT AS (id * 2) STORED);
         CREATE TABLE loose(code TEXT PRIMARY KEY, v INT);
         CREATE TABLE pair(a TEXT, b INT, PRIMARY KEY (b, a)) WITHOUT ROWID;
         CREATE VIEW v AS SELECT id, x FROM t;
         CREATE VIRTUAL TABLE docs USING fts5(body);",
    );
    let mut conn = connect(&db.config()).await;

    assert_eq!(
        conn.columns("main", "t").await.unwrap(),
        [
            column("id", "INTEGER", NotNull, Primary),
            column("고객명", "VARCHAR(20)", NotNull, Plain),
            column("x", "", Nullable, Plain),
            ColumnMeta {
                fill: ColumnFill::Server,
                ..column("twice", "INT", Nullable, Plain)
            },
        ]
    );
    // rowid가 아닌 기본 키는 SQLite가 NULL을 받는다.
    assert_eq!(
        conn.columns("main", "loose").await.unwrap()[0],
        column("code", "TEXT", Nullable, Primary)
    );
    assert_eq!(
        conn.columns("main", "pair").await.unwrap(),
        [
            column("a", "TEXT", NotNull, Primary),
            column("b", "INT", NotNull, Primary),
        ]
    );
    assert_eq!(conn.columns("main", "v").await.unwrap().len(), 2);
    assert_eq!(
        conn.columns("main", "docs").await.unwrap(),
        [column("body", "", Nullable, Plain)]
    );
    assert_eq!(conn.columns("main", "nowhere").await.unwrap(), []);
    assert_eq!(conn.columns("nowhere", "t").await.unwrap(), []);
}

#[tokio::test]
async fn cancelled_lookup_is_cancelled() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    let handle = conn.cancel_handle();
    handle.reset();
    handle.cancel().await.unwrap();

    let result = conn.schemas().await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    handle.reset();
    assert_eq!(conn.schemas().await.unwrap().len(), 1);
}

fn texts(items: &[&str]) -> Box<[Box<str>]> {
    items.iter().map(|item| (*item).into()).collect()
}

fn index(name: &str, key: IndexKey, columns: &[&str]) -> ObjectInfo {
    ObjectInfo {
        name: Some(name.into()),
        detail: ObjectDetail::Index {
            key,
            columns: texts(columns),
        },
    }
}

fn unnamed(kind: ConstraintKind, columns: &[&str]) -> ObjectInfo {
    ObjectInfo {
        name: None,
        detail: ObjectDetail::Constraint {
            kind,
            columns: texts(columns),
        },
    }
}

fn foreign(relation: &str, to: &[&str]) -> ConstraintKind {
    ConstraintKind::ForeignKey(ForeignTarget {
        schema: "main".into(),
        relation: relation.into(),
        columns: texts(to),
    })
}

fn trigger(name: &str, timing: TriggerTiming, event: TriggerEvent) -> ObjectInfo {
    ObjectInfo {
        name: Some(name.into()),
        detail: ObjectDetail::Trigger {
            timing,
            events: Box::new([event]),
        },
    }
}

const OBJECT_SEED: &str = "CREATE TABLE p(a, b, PRIMARY KEY (a, b));
     CREATE TABLE q(x INTEGER PRIMARY KEY);
     CREATE TABLE child(
         id INTEGER PRIMARY KEY,
         code TEXT UNIQUE,
         other TEXT,
         pa, pb, qx,
         qty INT CHECK (qty > 0),
         UNIQUE (other, code),
         FOREIGN KEY (pb, pa) REFERENCES p (b, a),
         CONSTRAINT named_fk FOREIGN KEY (qx) REFERENCES q
     );
     CREATE INDEX \"child(expr)\" ON child (lower(code) COLLATE NOCASE DESC, pa);
     CREATE INDEX child_pa ON child (pa) WHERE pa > 0;
     CREATE TRIGGER child_before BEFORE INSERT ON child BEGIN SELECT 1; END;
     CREATE TRIGGER \"after update\" AFTER UPDATE OF code ON child BEGIN SELECT 1; END;
     CREATE TRIGGER child_default DELETE ON child BEGIN SELECT 1; END;
     CREATE VIEW v AS SELECT id FROM child;
     CREATE TRIGGER v_instead INSTEAD OF INSERT ON v BEGIN SELECT 1; END;
     CREATE TABLE pair(a TEXT, b INT, PRIMARY KEY (b, a)) WITHOUT ROWID;";

/// 제약은 이름이 없고(검사 제약은 빠진다) 기본 키, 고유, 외래 키 순이다. 인덱스는 자동 인덱스(고유·기본 키)를 포함하고
/// 식 항목은 저장된 글의 식이다.
#[tokio::test]
async fn table_objects_list_constraints_indexes_and_triggers() {
    use TriggerEvent::{Delete, Insert, Update};
    use TriggerTiming::{After, Before};
    let db = Db::new(OBJECT_SEED);
    let mut conn = connect(&db.config()).await;
    let child = ObjectScope::Relation {
        schema: "main",
        relation: "child",
    };

    assert_eq!(
        conn.objects(child, ObjectGroup::Constraints).await.unwrap(),
        [
            unnamed(ConstraintKind::PrimaryKey, &["id"]),
            unnamed(ConstraintKind::Unique, &["code"]),
            unnamed(ConstraintKind::Unique, &["other", "code"]),
            unnamed(foreign("p", &["b", "a"]), &["pb", "pa"]),
            unnamed(foreign("q", &[]), &["qx"]),
        ]
    );
    assert_eq!(
        conn.objects(child, ObjectGroup::Indexes).await.unwrap(),
        [
            index("child(expr)", IndexKey::Plain, &["lower(code)", "pa"]),
            index("child_pa", IndexKey::Plain, &["pa"]),
            index("sqlite_autoindex_child_1", IndexKey::Unique, &["code"]),
            index(
                "sqlite_autoindex_child_2",
                IndexKey::Unique,
                &["other", "code"]
            ),
        ]
    );
    assert_eq!(
        conn.objects(child, ObjectGroup::Triggers).await.unwrap(),
        [
            trigger("after update", After, Update),
            trigger("child_before", Before, Insert),
            trigger("child_default", Before, Delete),
        ]
    );
}

#[tokio::test]
async fn views_and_without_rowid_tables_show_their_objects() {
    let db = Db::new(OBJECT_SEED);
    let mut conn = connect(&db.config()).await;
    let pair = ObjectScope::Relation {
        schema: "main",
        relation: "pair",
    };

    assert_eq!(
        conn.objects(
            ObjectScope::Relation {
                schema: "main",
                relation: "V"
            },
            ObjectGroup::Triggers
        )
        .await
        .unwrap(),
        [trigger(
            "v_instead",
            TriggerTiming::InsteadOf,
            TriggerEvent::Insert
        )]
    );
    assert_eq!(
        conn.objects(pair, ObjectGroup::Constraints).await.unwrap(),
        [unnamed(ConstraintKind::PrimaryKey, &["b", "a"])]
    );
    assert_eq!(
        conn.objects(pair, ObjectGroup::Indexes).await.unwrap(),
        [index(
            "sqlite_autoindex_pair_1",
            IndexKey::Primary,
            &["b", "a"]
        )]
    );
}

/// 붙인 DB의 객체도 그 스키마로 찾는다. 이름에 따옴표가 든 스키마도 된다. 없는 스키마·관계와 스키마 묶음은 빈 목록이다.
#[tokio::test]
async fn attached_schemas_and_missing_places() {
    let db = Db::new("");
    let other = Db::new(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, v);
         CREATE INDEX t_v ON t (v);
         CREATE TRIGGER t_ins AFTER INSERT ON t BEGIN SELECT 1; END;",
    );
    let mut conn = connect(&db.config()).await;
    command(
        conn.as_mut(),
        &format!(
            "ATTACH '{}' AS \"o\"\"x\"",
            other.path.display().to_string().replace('\'', "''")
        ),
    )
    .await;
    let t = ObjectScope::Relation {
        schema: "o\"x",
        relation: "t",
    };

    assert_eq!(
        conn.objects(t, ObjectGroup::Indexes).await.unwrap(),
        [index("t_v", IndexKey::Plain, &["v"])]
    );
    assert_eq!(
        conn.objects(t, ObjectGroup::Triggers).await.unwrap(),
        [trigger("t_ins", TriggerTiming::After, TriggerEvent::Insert)]
    );
    let missing = [
        ObjectScope::Relation {
            schema: "nowhere",
            relation: "t",
        },
        ObjectScope::Relation {
            schema: "main",
            relation: "t",
        },
        ObjectScope::Schema("main"),
    ];
    for scope in missing {
        for group in [
            ObjectGroup::Functions,
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers,
        ] {
            assert_eq!(
                conn.objects(scope, group).await.unwrap(),
                [],
                "{scope:?} {group:?}"
            );
        }
    }
}

/// #68 수행계획서 3.2절의 SQLite 줄.
#[tokio::test]
async fn object_groups_follow_relation_kind() {
    let db = Db::new("");
    let conn = connect(&db.config()).await;

    assert_eq!(conn.object_groups(GroupParent::Schema), []);
    assert_eq!(
        conn.object_groups(GroupParent::Relation(RelationKind::Table)),
        [
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers
        ]
    );
    assert_eq!(
        conn.object_groups(GroupParent::Relation(RelationKind::View)),
        [ObjectGroup::Triggers]
    );
}

/// #69 수행계획서 3.5절의 SQLite 줄: 인덱스와 트리거는 스키마 안의 이름, 제약은 테이블 안의 것이다.
#[tokio::test]
async fn name_scopes_follow_sqlite_schema() {
    let db = Db::new("");
    let conn = connect(&db.config()).await;

    assert_eq!(conn.name_scope(ObjectGroup::Indexes), NameScope::Schema);
    assert_eq!(conn.name_scope(ObjectGroup::Triggers), NameScope::Schema);
    assert_eq!(
        conn.name_scope(ObjectGroup::Constraints),
        NameScope::Relation
    );
}
