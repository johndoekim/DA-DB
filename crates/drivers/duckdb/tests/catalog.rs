//! 스키마 트리와 DDL. DDL은 새 파일에서 다시 실행해 같은 것이 되는지 본다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    ColumnFill, ColumnKey, ColumnSource, Connection, ConstraintKind, Ddl, DdlGap, DdlTarget,
    GroupParent, IndexKey, Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope,
    RelationKind, TriggerEvent, TriggerTiming, Value,
};

use common::{Db, connect, run, run_all, single};

const SETUP: &str = r#"
CREATE SCHEMA sales;
CREATE SCHEMA "we'ird ""s";
CREATE TYPE sales.state AS ENUM ('ok', 'bad');
CREATE SEQUENCE sales.ids START WITH 5 INCREMENT BY 2;
CREATE TABLE sales.customers(
    id INTEGER PRIMARY KEY DEFAULT nextval('sales.ids'),
    "이름 a" VARCHAR NOT NULL COLLATE nocase,
    state sales.state DEFAULT 'ok',
    tags VARCHAR[],
    twice INTEGER GENERATED ALWAYS AS (id * 2),
    price DECIMAL(12, 2) DEFAULT 0 CHECK (price >= 0),
    UNIQUE ("이름 a", state)
);
CREATE TABLE sales.orders(
    customer INTEGER REFERENCES sales.customers(id),
    no INTEGER,
    parent_customer INTEGER,
    parent_no INTEGER,
    PRIMARY KEY (customer, no),
    FOREIGN KEY (parent_customer, parent_no) REFERENCES sales.orders(customer, no)
);
CREATE INDEX "by name" ON sales.customers(lower("이름 a"), price);
CREATE UNIQUE INDEX one_state ON sales.orders(parent_no);
CREATE TABLE sales.log(customer INTEGER, what VARCHAR);
CREATE TRIGGER noted AFTER INSERT ON sales.orders FOR EACH ROW
    INSERT INTO sales.log VALUES (new.no, 'new');
CREATE VIEW sales.cheap(id, "비싼 값") AS SELECT id, price FROM sales.customers WHERE price < 10;
CREATE MACRO sales.add(x, y) AS x + y, (x) AS x;
CREATE MACRO sales.typed(x INTEGER, "a b") AS x;
CREATE MACRO sales.numbers(n) AS TABLE SELECT * FROM range(n);
COMMENT ON TABLE sales.customers IS '고객''s';
COMMENT ON COLUMN sales.customers.price IS '값';
COMMENT ON VIEW sales.cheap IS '싼 것';
COMMENT ON INDEX sales."by name" IS '찾기';
COMMENT ON SEQUENCE sales.ids IS '번호';
COMMENT ON MACRO sales.add IS '더하기';
CREATE TABLE home(a INTEGER);
CREATE TEMP TABLE hidden(a INTEGER);
CREATE TABLE "we'ird ""s"."T (1)"("a,b" INTEGER, "c]" INTEGER, PRIMARY KEY ("a,b", "c]"));
"#;

async fn names(conn: &mut dyn Connection, schema: &str) -> Vec<(String, RelationKind)> {
    conn.relations(schema)
        .await
        .expect("읽는다")
        .into_iter()
        .map(|relation| (relation.name.into(), relation.kind))
        .collect()
}

async fn objects(
    conn: &mut dyn Connection,
    scope: ObjectScope<'_>,
    group: ObjectGroup,
) -> Vec<ObjectInfo> {
    conn.objects(scope, group).await.expect("읽는다")
}

#[tokio::test]
async fn the_tree_shows_the_open_file_only() {
    let db = Db::new(SETUP).await;
    let other = Db::new("CREATE SCHEMA far; CREATE TABLE far.t(a INTEGER)").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    run(conn, "CREATE TEMP TABLE mine(a INTEGER)")
        .await
        .unwrap();
    let path = other.path.display().to_string();
    run(conn, &format!("ATTACH '{path}' AS other"))
        .await
        .unwrap();

    let schemas = conn.schemas().await.unwrap();
    let schemas: Vec<&str> = schemas.iter().map(|schema| &*schema.name).collect();
    assert_eq!(schemas, ["main", "sales", "we'ird \"s"]);
    let path = conn.search_path().await.unwrap();
    assert_eq!(path.len(), 1);
    assert_eq!(&*path[0].name, "main");

    assert_eq!(
        names(conn, "sales").await,
        [
            ("cheap".to_owned(), RelationKind::View),
            ("customers".to_owned(), RelationKind::Table),
            ("log".to_owned(), RelationKind::Table),
            ("orders".to_owned(), RelationKind::Table),
        ]
    );
    assert_eq!(
        names(conn, "main").await,
        [("home".to_owned(), RelationKind::Table)]
    );
    for nothing in ["없는 스키마", "far", "' OR 1=1 --"] {
        assert_eq!(names(conn, nothing).await, [], "{nothing}");
        assert_eq!(conn.columns(nothing, "t").await.unwrap(), []);
    }
}

#[tokio::test]
async fn columns_tell_type_key_and_source() {
    let db = Db::new(SETUP).await;
    let mut conn = connect(&db.config()).await;
    let columns = conn.columns("sales", "customers").await.unwrap();
    let shown: Vec<_> = columns
        .iter()
        .map(|column| {
            (
                &*column.name,
                &*column.type_name,
                column.nullability == Nullability::NotNull,
                column.key == ColumnKey::Primary,
                column.fill == ColumnFill::Server,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("id", "INTEGER", true, true, false),
            ("이름 a", "VARCHAR", true, false, false),
            ("state", "ENUM('ok', 'bad')", false, false, false),
            ("tags", "VARCHAR[]", false, false, false),
            ("twice", "INTEGER", false, false, true),
            ("price", "DECIMAL(12,2)", false, false, false),
        ]
    );
    let odd = conn.columns("we'ird \"s", "T (1)").await.unwrap();
    assert!(odd.iter().all(|column| column.key == ColumnKey::Primary));
    assert_eq!(odd.len(), 2);

    let details = conn
        .relation_details("sales", "customers")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(details.comment.as_deref(), Some("고객's"));
    assert_eq!(details.estimated_rows, Some(0));
    let sources: Vec<_> = details
        .columns
        .iter()
        .map(|column| column.source.clone())
        .collect();
    assert_eq!(
        sources[0],
        Some(ColumnSource::Default("nextval('sales.ids')".into()))
    );
    assert_eq!(sources[1], None);
    assert!(
        matches!(&sources[4], Some(ColumnSource::Generated { expression, stored: false }) if expression.contains("id * 2")),
        "{sources:?}"
    );
    assert_eq!(details.columns[5].comment.as_deref(), Some("값"));
    let view = conn
        .relation_details("sales", "cheap")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.columns.len(), 2);
    assert_eq!(view.estimated_rows, None);
    assert_eq!(view.comment.as_deref(), Some("싼 것"));
    assert_eq!(conn.relation_details("sales", "x").await.unwrap(), None);

    // 고칠 때는 정렬 규칙까지 적은 타입을 쓴다.
    let shape = conn
        .table_shape("sales", "customers")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&*shape.columns[1].type_text, "VARCHAR COLLATE nocase");
    assert_eq!(&*shape.columns[5].type_text, "DECIMAL(12,2)");
    assert_eq!(conn.table_shape("sales", "cheap").await.unwrap(), None);
}

#[tokio::test]
async fn objects_of_schemas_and_tables() {
    let db = Db::new(SETUP).await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    assert_eq!(
        conn.object_groups(GroupParent::Schema),
        [ObjectGroup::Functions, ObjectGroup::Sequences]
    );
    let schema = ObjectScope::Schema("sales");
    let functions = objects(conn, schema, ObjectGroup::Functions).await;
    let functions: Vec<String> = functions
        .iter()
        .map(|object| match &object.detail {
            ObjectDetail::Routine { arguments, .. } => {
                format!("{}({arguments})", object.name.as_deref().unwrap())
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        functions,
        ["add(x)", "add(x, y)", "numbers(n)", "typed(x INTEGER, a b)"]
    );
    let sequences = objects(conn, schema, ObjectGroup::Sequences).await;
    assert_eq!(sequences.len(), 1);
    assert_eq!(sequences[0].name.as_deref(), Some("ids"));

    let customers = ObjectScope::Relation {
        schema: "sales",
        relation: "customers",
    };
    let orders = ObjectScope::Relation {
        schema: "sales",
        relation: "orders",
    };
    let shown = |objects: &[ObjectInfo]| -> Vec<String> {
        objects
            .iter()
            .map(|object| match &object.detail {
                ObjectDetail::Constraint { kind, columns } => match kind {
                    ConstraintKind::ForeignKey(target) => format!(
                        "{columns:?} -> {}.{}{:?}",
                        target.schema, target.relation, target.columns
                    ),
                    kind => format!("{kind:?} {columns:?}"),
                },
                ObjectDetail::Index { key, columns } => {
                    format!("{} {key:?} {columns:?}", object.name.as_deref().unwrap())
                }
                other => format!("{other:?}"),
            })
            .collect()
    };
    let mut constraints = shown(&objects(conn, customers, ObjectGroup::Constraints).await);
    constraints.sort();
    assert_eq!(
        constraints,
        [
            "Check [\"price\"]",
            "PrimaryKey [\"id\"]",
            "Unique [\"이름 a\", \"state\"]"
        ]
    );
    let mut constraints = shown(&objects(conn, orders, ObjectGroup::Constraints).await);
    constraints.sort();
    assert_eq!(
        constraints,
        [
            "PrimaryKey [\"customer\", \"no\"]",
            "[\"customer\"] -> sales.customers[\"id\"]",
            "[\"parent_customer\", \"parent_no\"] -> sales.orders[\"customer\", \"no\"]",
        ]
    );
    assert_eq!(
        shown(&objects(conn, customers, ObjectGroup::Indexes).await),
        [format!(
            "by name {:?} [\"(lower(\\\"이름 a\\\"))\", \"price\"]",
            IndexKey::Plain
        )]
    );
    assert_eq!(
        shown(&objects(conn, orders, ObjectGroup::Indexes).await),
        [format!("one_state {:?} [\"parent_no\"]", IndexKey::Unique)]
    );
    let triggers = objects(conn, orders, ObjectGroup::Triggers).await;
    assert_eq!(
        triggers[0].detail,
        ObjectDetail::Trigger {
            timing: TriggerTiming::After,
            events: [TriggerEvent::Insert].into(),
        }
    );

    let referencing = conn.referencing_keys("sales", "customers").await.unwrap();
    assert_eq!(referencing.len(), 1);
    assert_eq!(&*referencing[0].relation, "orders");
    assert_eq!(&*referencing[0].targets, ["id".into()]);
}

async fn text(conn: &mut dyn Connection, target: DdlTarget<'_>) -> String {
    match conn.ddl(target).await.expect("읽는다") {
        Ddl::Text(text) => text,
        other => panic!("글이어야 한다: {other:?}"),
    }
}

fn table(name: &str) -> DdlTarget<'_> {
    DdlTarget::Relation {
        schema: "sales",
        name,
        kind: RelationKind::Table,
    }
}

fn object<'a>(relation: Option<&'a str>, group: ObjectGroup, name: &'a str) -> DdlTarget<'a> {
    DdlTarget::Object {
        scope: match relation {
            Some(relation) => ObjectScope::Relation {
                schema: "sales",
                relation,
            },
            None => ObjectScope::Schema("sales"),
        },
        group,
        name,
        arguments: None,
    }
}

#[tokio::test]
async fn ddl_makes_the_same_objects_again() {
    let db = Db::new(SETUP).await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let targets = [
        object(None, ObjectGroup::Sequences, "ids"),
        object(None, ObjectGroup::Functions, "add"),
        object(None, ObjectGroup::Functions, "typed"),
        object(None, ObjectGroup::Functions, "numbers"),
        table("customers"),
        table("orders"),
        table("cheap"),
    ];
    let mut written = Vec::new();
    for target in targets {
        written.push(text(conn, target).await);
    }
    assert!(
        written[4].starts_with("CREATE TABLE sales.customers(\n    id INTEGER"),
        "{}",
        written[4]
    );

    let again =
        Db::new("CREATE SCHEMA sales; CREATE TABLE sales.log(customer INTEGER, what VARCHAR)")
            .await;
    let mut other = connect(&again.config()).await;
    let other = other.as_mut();
    for script in &written {
        run_all(other, script).await;
    }
    for (target, script) in targets.into_iter().zip(&written) {
        assert_eq!(&text(other, target).await, script);
    }
    // 만들어진 것이 돈다.
    run(
        other,
        "INSERT INTO sales.customers(\"이름 a\") VALUES ('x')",
    )
    .await
    .unwrap();
    assert_eq!(
        single(other, "SELECT id FROM sales.customers").await,
        Value::Int(5)
    );
    assert_eq!(
        single(other, "SELECT sales.add(1, 2) + sales.add(4)").await,
        Value::Int(7)
    );
}

#[tokio::test]
async fn ddl_of_parts_and_missing_things() {
    let db = Db::new(SETUP).await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let index = object(Some("customers"), ObjectGroup::Indexes, "by name");
    let index = text(conn, index).await;
    assert!(index.starts_with("CREATE INDEX \"by name\""), "{index}");
    assert!(index.ends_with("IS '찾기';"), "{index}");
    let trigger = object(Some("orders"), ObjectGroup::Triggers, "noted");
    assert!(
        text(conn, trigger)
            .await
            .starts_with("CREATE TRIGGER noted")
    );
    // 매개변수의 기본값은 엔진이 알려 주지 않는다. 글이 온전하지 않을 수 있다고 적는다.
    let add = object(None, ObjectGroup::Functions, "add");
    assert!(text(conn, add).await.starts_with("-- "));

    let constraint = object(Some("orders"), ObjectGroup::Constraints, "x");
    assert_eq!(
        conn.ddl(constraint).await.unwrap(),
        Ddl::Unavailable(DdlGap::PartOfTable)
    );
    for missing in [
        table("없는 표"),
        object(None, ObjectGroup::Functions, "nope"),
        object(None, ObjectGroup::Sequences, "nope"),
        object(Some("customers"), ObjectGroup::Indexes, "nope"),
        DdlTarget::Object {
            scope: ObjectScope::Schema("sales"),
            group: ObjectGroup::Functions,
            name: "add",
            arguments: Some("x, y, z"),
        },
    ] {
        assert_eq!(
            conn.ddl(missing).await.unwrap(),
            Ddl::Missing,
            "{missing:?}"
        );
    }
}
