//! 테이블을 만들고 고치기(#172), 유지보수(#177), 스키마 전체 읽기(#173).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "문장의 글은 core의 시험이 본다")]
#[path = "../../../core/tests/common/maintenance.rs"]
mod maintenance;
#[path = "../../../core/tests/common/schema_map.rs"]
mod schema_map;
#[allow(
    dead_code,
    reason = "처음 테이블에 자동 번호 열이 있는 시험은 쓰지 않는다"
)]
#[path = "../../../core/tests/common/table_design.rs"]
mod table_design;

use dadb_core::{
    ColumnKey, Connection, DropTarget, ForeignDraft, ForeignPair, IndexKind, KeyDraft, KeySpec,
    MaintenanceTarget, Nullability, ObjectGroup, ObjectScope, ReferentialAction, RelationKind,
    SchemaMap, SqlDialect, TableDraft, Value, create_table_sql, drop_sql, rename_relation_sql,
};

use common::{Db, all_rows, command, connect, run, run_all};
use maintenance::{count, every_choice_runs, labels, relation};
use table_design::Place;

const DIALECT: SqlDialect = SqlDialect::DuckDb;

fn place(conn: &mut dyn Connection) -> Place<'_> {
    Place {
        conn,
        dialect: DIALECT,
        schema: "main",
    }
}

/// 타입, 기본값, 주석.
const COLUMNS: [(&str, &str, &str, &str); 5] = [
    ("id", "INTEGER", "nextval('ids')", ""),
    ("group", "INTEGER", "", ""),
    ("이름 \"a\"", "INTEGER", "3", "그대로"),
    ("state", "VARCHAR", "'new'", "상태 '값'"),
    ("Amount", "DECIMAL(12, 2)", "0", ""),
];

const ODD: &str = "Order \"한`글]'s";

#[tokio::test]
async fn tables_are_made_and_changed() {
    let db = Db::new("CREATE SEQUENCE ids; CREATE TABLE \"Parent\"(\"Id\" INTEGER PRIMARY KEY); INSERT INTO \"Parent\" VALUES (7)").await;
    let mut conn = connect(&db.config()).await;
    let mut draft = TableDraft::new(ODD);
    draft.comment = "주문 '목록'\\\n둘째 줄".into();
    let ids = COLUMNS.map(|(name, type_text, default, comment)| {
        let id = draft.add_column();
        let column = draft.column_mut(id).unwrap();
        column.name = name.into();
        column.type_text = type_text.into();
        column.default = default.into();
        column.comment = comment.into();
        id
    });
    let [id, group, odd, state, amount] = ids;
    draft.column_mut(id).unwrap().key = ColumnKey::Primary;
    draft.column_mut(amount).unwrap().nullability = Nullability::NotNull;
    draft.keys = [
        ("", KeySpec::Unique(vec![group, odd])),
        (
            "to_parent",
            KeySpec::Foreign(ForeignDraft {
                schema: "main".into(),
                relation: "Parent".into(),
                pairs: vec![ForeignPair {
                    from: Some(group),
                    to: "Id".into(),
                }],
                on_delete: ReferentialAction::Restrict,
                on_update: ReferentialAction::NoAction,
            }),
        ),
        ("state check", KeySpec::Check("state <> ''".into())),
        (
            "by amount",
            KeySpec::Index {
                columns: vec![amount, state],
                kind: IndexKind::Plain,
            },
        ),
    ]
    .map(|(name, spec)| KeyDraft {
        name: name.into(),
        spec,
    })
    .into();
    let made = create_table_sql("main", &draft, DIALECT).unwrap();
    run_all(conn.as_mut(), "BEGIN").await;
    for sql in &made.statements {
        run(conn.as_mut(), sql)
            .await
            .unwrap_or_else(|err| panic!("{err}: {sql}"));
    }
    run_all(conn.as_mut(), "COMMIT").await;
    let text = place(conn.as_mut()).definition(ODD).await;
    for part in [
        "nextval('ids')",
        "\"group\" INTEGER",
        "\"이름 \"\"a\"\"\" INTEGER DEFAULT",
        "PRIMARY KEY",
        "UNIQUE",
        "CHECK",
        "REFERENCES",
        "CREATE INDEX \"by amount\"",
        "주문 ''목록''",
        "상태 ''값''",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let insert = |values: &str| {
        format!(
            "INSERT INTO {}(\"group\", \"이름 \"\"a\"\"\") VALUES ({values})",
            dadb_core::quote_identifier(ODD, DIALECT)
        )
    };
    run(conn.as_mut(), &insert("7, 1")).await.unwrap();
    for wrong in ["7, 1", "8, 1"] {
        assert!(run(conn.as_mut(), &insert(wrong)).await.is_err(), "{wrong}");
    }
}

/// 이미 있는 테이블에서 되는 일: 열을 더하고 지우고 바꾸기, 인덱스, 이름, 주석. 열마다 한 문장이고 모두 한 트랜잭션이다.
#[tokio::test]
async fn existing_tables_are_changed() {
    let db = Db::new(
        "CREATE TABLE t(id INTEGER, a INTEGER DEFAULT 1, b VARCHAR, c INTEGER NOT NULL, d INTEGER);
         CREATE INDEX old ON t(c);
         COMMENT ON COLUMN t.a IS '옛 것';
         INSERT INTO t VALUES (1, 2, '30', 4, 5)",
    )
    .await;
    let mut conn = connect(&db.config()).await;
    let mut place = place(conn.as_mut());
    place
        .alter("t", |design, draft| {
            draft.name = "새 이름".into();
            draft.comment = "표 '설명'".into();
            let ids: Vec<_> = draft.columns.iter().map(|column| column.id).collect();
            draft.remove_column(ids[4]);
            let a = draft.column_mut(ids[1]).unwrap();
            (a.name, a.comment) = ("b".into(), String::new());
            a.default = "10".into();
            a.nullability = Nullability::NotNull;
            let b = draft.column_mut(ids[2]).unwrap();
            (b.name, b.type_text) = ("a".into(), "INTEGER".into());
            b.conversion = "a::INTEGER + 1".into();
            draft.column_mut(ids[3]).unwrap().nullability = Nullability::Nullable;
            let added = draft.add_column();
            let column = draft.column_mut(added).unwrap();
            (column.name, column.type_text) = ("e 1".into(), "VARCHAR".into());
            (column.default, column.comment) = ("'x'".into(), "더한 열".into());
            draft.dropped_indexes.extend(0..design.indexes.len());
            draft.keys.push(KeyDraft {
                name: "new one".into(),
                spec: KeySpec::Index {
                    columns: vec![ids[0], added],
                    kind: IndexKind::Unique,
                },
            });
        })
        .await;
    let text = place.definition("새 이름").await;
    assert_eq!(
        text,
        "CREATE TABLE \"새 이름\"(\n    id INTEGER,\n    b INTEGER DEFAULT(10) NOT NULL,\n    a INTEGER,\n    \
         c INTEGER,\n    \"e 1\" VARCHAR DEFAULT('x')\n);\n\n\
         COMMENT ON TABLE main.\"새 이름\" IS '표 ''설명''';\n\n\
         COMMENT ON COLUMN main.\"새 이름\".\"e 1\" IS '더한 열';\n\n\
         CREATE UNIQUE INDEX \"new one\" ON \"새 이름\"(id, \"e 1\");"
    );
    assert_eq!(
        all_rows(conn.as_mut(), "SELECT * FROM \"새 이름\"").await,
        [[
            Value::Int(1),
            Value::Int(2),
            Value::Int(31),
            Value::Int(4),
            Value::Text("x".into())
        ]]
    );
}

#[tokio::test]
async fn columns_keep_other_attributes() {
    let db = Db::new(
        "CREATE TYPE mood AS ENUM ('a', 'b');
         CREATE TABLE every(a VARCHAR COLLATE nocase DEFAULT 'x', m mood NOT NULL, s STRUCT(a INTEGER, \"b c\" VARCHAR[]),
             n DECIMAL(9, 3) DEFAULT 1.5, big HUGEINT)",
    )
    .await;
    let mut conn = connect(&db.config()).await;
    table_design::changes_keep_other_attributes(&mut place(conn.as_mut()), "every").await;
}

#[tokio::test]
async fn objects_are_renamed_and_dropped() {
    let db = Db::new(
        "CREATE TABLE gone(id INTEGER PRIMARY KEY, a VARCHAR UNIQUE, b VARCHAR CHECK (b <> ''));
         CREATE SEQUENCE \"번호 1\";
         CREATE MACRO \"더 하기\"(a, b) AS a + b;
         CREATE MACRO rows_of(n) AS TABLE SELECT * FROM range(n);
         CREATE VIEW seen AS SELECT 1 AS x",
    )
    .await;
    let mut conn = connect(&db.config()).await;
    let dropped =
        table_design::objects_are_renamed_and_dropped(&mut place(conn.as_mut()), "gone", "seen")
            .await;
    assert_eq!(
        dropped,
        ["Functions rows_of", "Functions 더 하기", "Sequences 번호 1"]
    );
}

/// 엔진은 인덱스나 트리거가 있는 테이블의 이름을 바꾸지 못한다. 지우면 바꿀 수 있다.
#[tokio::test]
async fn indexes_and_triggers_are_dropped() {
    let db = Db::new(
        "CREATE TABLE \"새 표\"(id INTEGER, b VARCHAR);
         CREATE TABLE log(a INTEGER);
         CREATE INDEX \"by B\" ON \"새 표\"(b);
         CREATE TRIGGER \"on 표\" AFTER INSERT ON \"새 표\" FOR EACH ROW INSERT INTO log VALUES (new.id)",
    )
    .await;
    let mut conn = connect(&db.config()).await;
    let table = ("main", "새 표");
    let rename = rename_relation_sql(table, RelationKind::Table, "t", DIALECT).unwrap();
    let scope = ObjectScope::Relation {
        schema: table.0,
        relation: table.1,
    };
    for (group, name) in [
        (ObjectGroup::Indexes, "by B"),
        (ObjectGroup::Triggers, "on 표"),
    ] {
        let refused = run(conn.as_mut(), &rename).await.unwrap_err().to_string();
        assert!(refused.contains("depend on it"), "{group:?}: {refused}");
        let objects = conn.objects(scope, group).await.unwrap();
        let [object] = &objects[..] else {
            panic!("{objects:?}");
        };
        assert_eq!(object.name.as_deref(), Some(name));
        let target = DropTarget::Object { scope, object };
        let sql = drop_sql(target, DIALECT, false).unwrap();
        command(conn.as_mut(), &sql).await;
        assert_eq!(conn.objects(scope, group).await.unwrap(), []);
    }
    command(conn.as_mut(), &rename).await;
    assert_eq!(count(conn.as_mut(), "SELECT count(*) FROM t").await, 0);
}

#[tokio::test]
async fn maintenance_runs_on_odd_names() {
    let db = Db::new(
        r#"CREATE TABLE "Order's ""1"""(id INTEGER, n VARCHAR);
           INSERT INTO "Order's ""1""" SELECT i, repeat('x', 100) || i FROM range(5000) t(i);
           CREATE VIEW seen AS SELECT 1 AS x"#,
    )
    .await;
    let mut conn = connect(&db.config()).await;
    let table = MaintenanceTarget::Relation(relation("main", "Order's \"1\"", RelationKind::Table));
    let file = MaintenanceTarget::Schema("main".into());
    let view = MaintenanceTarget::Relation(relation("main", "seen", RelationKind::View));
    assert_eq!(
        labels(conn.as_ref(), &file),
        ["변경을 파일에 합치기(CHECKPOINT)"]
    );
    assert_eq!(
        labels(conn.as_ref(), &table),
        ["통계 모으기(ANALYZE)", "모든 행 삭제(TRUNCATE)"]
    );
    assert_eq!(labels(conn.as_ref(), &view), [""; 0]);
    let rows = r#"SELECT count(*) FROM "Order's ""1""""#;
    assert_eq!(count(conn.as_mut(), rows).await, 5_000);
    assert_eq!(every_choice_runs(conn.as_mut(), &table).await.len(), 2);
    assert_eq!(count(conn.as_mut(), rows).await, 0);
    assert_eq!(
        every_choice_runs(conn.as_mut(), &file).await,
        ["CHECKPOINT"]
    );
}

/// 외래 키가 서로를 가리키지는 못하지만 자신은 가리킨다.
#[tokio::test]
async fn whole_schema_is_read() {
    let db = Db::new(
        "CREATE SCHEMA s;
         CREATE TABLE s.\"Orders\"(\"Id\" INTEGER PRIMARY KEY, \"이름 a\" VARCHAR NOT NULL, twice INTEGER AS (\"Id\" * 2));
         CREATE TABLE s.lines(order_id INTEGER REFERENCES s.ORDERS, no INTEGER, parent_order INTEGER, parent_no INTEGER,
             PRIMARY KEY (order_id, no),
             FOREIGN KEY (parent_order, parent_no) REFERENCES s.lines(order_id, no));
         CREATE VIEW s.seen AS SELECT 1 AS x;
         CREATE SCHEMA empty",
    )
    .await;
    let mut conn = connect(&db.config()).await;
    let map = schema_map::read_whole(conn.as_mut(), "s").await;
    let names: Vec<&str> = map.tables.iter().map(|table| &*table.name).collect();
    assert_eq!(names, ["lines", "Orders"]);
    let links = schema_map::shown(&map.links);
    assert_eq!(links.len(), 2, "{links:?}");
    assert!(links[0].ends_with("s.Orders(Id)"), "{links:?}");
    schema_map::own_links_match(conn.as_mut(), "s", &map).await;
    for nothing in ["empty", "없는 스키마"] {
        assert_eq!(
            conn.schema_map(nothing).await.unwrap(),
            SchemaMap::default(),
            "{nothing}"
        );
    }
}
