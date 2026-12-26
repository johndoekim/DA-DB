//! 스키마 트리 조회를 서버로 확인한다: 시스템 스키마, 관계 종류, 열의 타입 글, 이름(한글, 공백, `]`, `'`, 대소문자만 다른 이름),
//! 객체 묶음, 기본 스키마, 권한이 적은 로그인, 읽기 전용 연결, 다른 연결이 커밋하지 않은 테이블.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "여기서는 시간만 잰다")]
mod find;
#[path = "../../../core/tests/common/links.rs"]
mod links;

use std::time::{Duration, Instant};

use dadb_core::{
    AccessMode, ColumnFill, ColumnKey, ColumnMeta, Connection, ConnectionPurpose, ConstraintKind,
    ForeignTarget, GroupParent, IndexKey, Nullability, ObjectDetail, ObjectGroup, ObjectInfo,
    ObjectScope, Password, ReferencingKey, RelationInfo, RelationKind, RoutineKind, SqlDialect,
    TriggerEvent, TriggerTiming,
};

use common::{MAIN, NetConfig as _, Running, command, connect, start};

const DB: &str = "cat";
/// 시험이 만든 스키마와 `dbo`.
const SCHEMAS: [&str; 5] = ["app", "dbo", "ix", "my ] app's", "obj"];

/// 시험 DB를 만들고 그 DB에 붙은 에디터 연결(`sa`)을 준다. 정렬 규칙은 이름의 대소문자를 가른다.
async fn editor(running: &Running) -> Box<dyn Connection> {
    let mut master = connect(&running.config().await).await;
    command(
        master.as_mut(),
        "CREATE DATABASE cat COLLATE Latin1_General_100_CS_AS",
    )
    .await;
    connect_as(running, ("sa", common::PASSWORD), ConnectionPurpose::Editor).await
}

async fn connect_as(
    running: &Running,
    (user, password): (&str, &str),
    purpose: ConnectionPurpose,
) -> Box<dyn Connection> {
    let mut config = running.config().await;
    config.purpose = purpose;
    config.net().database = DB.into();
    config.net().user = user.into();
    config.net().password = Password::new(password);
    connect(&config).await
}

async fn tree(running: &Running) -> Box<dyn Connection> {
    connect_as(
        running,
        ("sa", common::PASSWORD),
        ConnectionPurpose::Catalog,
    )
    .await
}

async fn setup(conn: &mut dyn Connection, batches: &[&str]) {
    for sql in batches {
        command(conn, sql).await;
    }
}

async fn schema_names(conn: &mut dyn Connection) -> Vec<String> {
    let schemas = conn.schemas().await.expect("스키마를 읽어야 한다");
    schemas.iter().map(|s| s.name.to_string()).collect()
}

async fn search_path(conn: &mut dyn Connection) -> Vec<String> {
    let schemas = conn.search_path().await.expect("기본 스키마를 읽어야 한다");
    schemas.iter().map(|s| s.name.to_string()).collect()
}

async fn relation_names(conn: &mut dyn Connection, schema: &str) -> Vec<String> {
    let relations = conn.relations(schema).await.expect("관계를 읽어야 한다");
    relations.iter().map(|r| r.name.to_string()).collect()
}

async fn columns(conn: &mut dyn Connection, schema: &str, relation: &str) -> Vec<ColumnMeta> {
    conn.columns(schema, relation)
        .await
        .expect("열을 읽어야 한다")
}

async fn column_names(conn: &mut dyn Connection, schema: &str, relation: &str) -> Vec<String> {
    let columns = columns(conn, schema, relation).await;
    columns.iter().map(|c| c.name.to_string()).collect()
}

async fn objects(
    conn: &mut dyn Connection,
    scope: ObjectScope<'_>,
    group: ObjectGroup,
) -> Vec<ObjectInfo> {
    conn.objects(scope, group)
        .await
        .expect("객체를 읽어야 한다")
}

fn texts(items: &[&str]) -> Box<[Box<str>]> {
    items.iter().map(|item| (*item).into()).collect()
}

fn object(name: &str, detail: ObjectDetail) -> ObjectInfo {
    ObjectInfo {
        name: Some(name.into()),
        detail,
    }
}

fn routine(name: &str, kind: RoutineKind, arguments: &str) -> ObjectInfo {
    let arguments = arguments.into();
    object(name, ObjectDetail::Routine { kind, arguments })
}

fn index(name: &str, key: IndexKey, columns: &[&str]) -> ObjectInfo {
    let columns = texts(columns);
    object(name, ObjectDetail::Index { key, columns })
}

fn constraint(name: &str, kind: ConstraintKind, columns: &[&str]) -> ObjectInfo {
    let columns = texts(columns);
    object(name, ObjectDetail::Constraint { kind, columns })
}

fn trigger(name: &str, timing: TriggerTiming, events: &[TriggerEvent]) -> ObjectInfo {
    let events = events.into();
    object(name, ObjectDetail::Trigger { timing, events })
}

#[tokio::test]
async fn catalog_is_listed() {
    checks(MAIN).await;
}

#[tokio::test]
#[ignore = "다른 버전(릴리스 전에 돌린다)"]
async fn catalog_is_listed_on_other_versions() {
    for tag in ["2017-latest", "2019-latest", "2025-latest"] {
        checks(tag).await;
    }
}

async fn checks(tag: &str) {
    let running = start(tag).await;
    let mut editor = editor(&running).await;
    let mut tree = tree(&running).await;
    let (editor, tree) = (editor.as_mut(), tree.as_mut());

    schemas_and_relations(editor, tree).await;
    server_filled_columns(editor, tree).await;
    referencing_keys_are_found(editor, tree).await;
    linked_rows_open(editor).await;
    column_types(editor, tree, tag).await;
    names_are_exact(editor, tree).await;
    create_objects(editor).await;
    object_groups_follow_parent(tree);
    schema_objects_are_listed(tree).await;
    relation_objects_are_listed(tree).await;
    special_indexes(editor, tree).await;
    limited_login_sees_what_it_may(&running, editor).await;
    uncommitted_tables_do_not_block(editor, tree).await;
    read_only_tree_is_the_same(&running, tree).await;
}

/// 시스템 스키마와 시스템 객체는 숨긴다. 없는 스키마와 관계는 빈 목록이다.
async fn schemas_and_relations(editor: &mut dyn Connection, tree: &mut dyn Connection) {
    use ColumnKey::{Plain, Primary};
    use Nullability::{NotNull, Nullable};

    assert_eq!(schema_names(tree).await, ["dbo"]);
    assert_eq!(relation_names(tree, "dbo").await, [""; 0]);
    assert_eq!(search_path(tree).await, ["dbo"]);
    setup(
        editor,
        &[
            "CREATE SCHEMA app",
            "CREATE TABLE app.b_table (id int PRIMARY KEY, name nvarchar(20) NOT NULL UNIQUE, note text)",
            "CREATE VIEW app.a_view AS SELECT id FROM app.b_table",
            "CREATE SYNONYM app.c_synonym FOR app.b_table",
        ],
    )
    .await;

    assert_eq!(schema_names(tree).await, ["app", "dbo"]);
    let relation = |name: &str, kind| RelationInfo {
        name: name.into(),
        kind,
    };
    assert_eq!(
        tree.relations("app").await.expect("관계를 읽어야 한다"),
        [
            relation("a_view", RelationKind::View),
            relation("b_table", RelationKind::Table),
        ]
    );
    let column = |name: &str, type_name: &str, nullability, key| ColumnMeta {
        name: name.into(),
        type_name: type_name.into(),
        nullability,
        key,
        fill: ColumnFill::Client,
    };
    assert_eq!(
        columns(tree, "app", "b_table").await,
        [
            column("id", "int", NotNull, Primary),
            column("name", "nvarchar(20)", NotNull, Plain),
            column("note", "text", Nullable, Plain),
        ]
    );
    // 뷰의 열은 아래 테이블의 키를 물려받지 않는다.
    assert_eq!(
        columns(tree, "app", "a_view").await,
        [column("id", "int", NotNull, Plain)]
    );
    assert_eq!(relation_names(tree, "nope").await, [""; 0]);
    assert_eq!(column_names(tree, "app", "nope").await, [""; 0]);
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

/// 참조하는 외래 키(#158): 다른 스키마, 여러 열, 자기 참조, 같은 테이블의 두 외래 키. 테이블은 다시 지운다.
async fn referencing_keys_are_found(editor: &mut dyn Connection, tree: &mut dyn Connection) {
    setup(
        editor,
        &[
            "CREATE TABLE app.parent (b int, a int UNIQUE, boss int REFERENCES app.parent (a), PRIMARY KEY (a, b))",
            "CREATE TABLE dbo.child (y int, x int, FOREIGN KEY (x, y) REFERENCES app.parent (a, b))",
            "CREATE TABLE app.twice (p int CONSTRAINT fk_1 REFERENCES app.parent (a), \
               q int CONSTRAINT fk_2 REFERENCES app.parent (a))",
        ],
    )
    .await;

    assert_eq!(
        tree.referencing_keys("app", "parent")
            .await
            .expect("외래 키를 읽어야 한다"),
        [
            referencing("app", "parent", &["boss"], &["a"]),
            referencing("app", "twice", &["p"], &["a"]),
            referencing("app", "twice", &["q"], &["a"]),
            referencing("dbo", "child", &["x", "y"], &["a", "b"]),
        ]
    );
    assert_eq!(
        tree.referencing_keys("app", "nope")
            .await
            .expect("외래 키를 읽어야 한다"),
        []
    );
    command(editor, "DROP TABLE dbo.child, app.twice, app.parent").await;
}

/// 외래 키로 이어진 행을 여는 문장(#158)이 행을 찾는다. 따옴표, 소수, 시각, GUID, 바이트가 든 키다. 테이블은 다시
/// 지운다.
async fn linked_rows_open(editor: &mut dyn Connection) {
    let key = "code nvarchar(40), num decimal(10, 2), at datetime2, id uniqueidentifier, raw varbinary(16)";
    let columns = "code, num, at, id, raw";
    let row = "N'O''Neil 한글', 1.50, '2026-12-26 10:00:00.1234567', \
               '0f8fad5b-d9cb-469f-a165-70867728950e', 0x00FF";
    setup(
        editor,
        &[
            &format!("CREATE TABLE app.[주문] (no int, {key}, UNIQUE ({columns}))"),
            &format!(
                "CREATE TABLE dbo.item (no int, {key}, \
                   FOREIGN KEY ({columns}) REFERENCES app.[주문] ({columns}))"
            ),
            &format!(
                "INSERT INTO app.[주문] VALUES (1, {row}), (2, N'x', 1, SYSDATETIME(), NEWID(), 0x01)"
            ),
            &format!(
                "INSERT INTO dbo.item VALUES (11, {row}), (12, {row}), \
                   (13, NULL, NULL, NULL, NULL, NULL)"
            ),
        ],
    )
    .await;

    let ms = SqlDialect::SqlServer;
    assert_eq!(
        links::linked_rows(editor, ms, "SELECT * FROM dbo.item ORDER BY no", 1).await,
        ["→ 주문: 1"]
    );
    assert_eq!(
        links::linked_rows(editor, ms, "SELECT * FROM app.[주문] ORDER BY no", 0).await,
        ["← item: 11, 12"]
    );
    command(editor, "DROP TABLE dbo.item, app.[주문]").await;
}

/// 서버가 값을 정하는 열(#157)은 `IDENTITY`, 계산 열, `rowversion`, 기간 열이다. 기본값이 있는 열은 값을 줄 수 있다.
/// 테이블은 다시 지운다.
async fn server_filled_columns(editor: &mut dyn Connection, tree: &mut dyn Connection) {
    use ColumnFill::{Client, Server};
    command(
        editor,
        "CREATE TABLE app.filled (id int IDENTITY PRIMARY KEY, plain int, twice AS (plain * 2), \
         version rowversion, made datetime2 DEFAULT SYSDATETIME(), \
         since datetime2 GENERATED ALWAYS AS ROW START NOT NULL, \
         until datetime2 GENERATED ALWAYS AS ROW END NOT NULL, \
         PERIOD FOR SYSTEM_TIME (since, until))",
    )
    .await;

    let found = columns(tree, "app", "filled").await;
    let fills: Vec<_> = found.iter().map(|c| (&*c.name, c.fill)).collect();
    assert_eq!(
        fills,
        [
            ("id", Server),
            ("plain", Client),
            ("twice", Server),
            ("version", Server),
            ("made", Client),
            ("since", Server),
            ("until", Server),
        ]
    );
    command(editor, "DROP TABLE app.filled").await;
}

/// 열의 타입 글은 `CREATE TABLE`에 쓴 글이다. 별칭 타입은 스키마를 붙인다.
async fn column_types(editor: &mut dyn Connection, tree: &mut dyn Connection, tag: &str) {
    setup(
        editor,
        &[
            "CREATE TYPE app.Code FROM varchar(10)",
            "CREATE TYPE app.[Long Code] FROM nvarchar(40)",
        ],
    )
    .await;
    let mut types = vec![
        "bigint",
        "int",
        "smallint",
        "tinyint",
        "bit",
        "decimal(18,2)",
        "numeric(38,0)",
        "money",
        "smallmoney",
        "float",
        "real",
        "date",
        "time(0)",
        "time(7)",
        "datetime",
        "datetime2(3)",
        "datetimeoffset(7)",
        "smalldatetime",
        "char(10)",
        "varchar(8000)",
        "varchar(max)",
        "text",
        "nchar(5)",
        "nvarchar(4000)",
        "nvarchar(max)",
        "ntext",
        "binary(16)",
        "varbinary(20)",
        "varbinary(max)",
        "image",
        "uniqueidentifier",
        "xml",
        "sql_variant",
        "hierarchyid",
        "geometry",
        "geography",
        "sysname",
        "timestamp",
        "app.Code",
        "app.[Long Code]",
    ];
    if tag.starts_with("2025") {
        types.extend(["json", "vector(3)"]);
    }
    let list: Vec<String> = types
        .iter()
        .enumerate()
        .map(|(ix, name)| format!("c{ix} {name}"))
        .collect();
    command(
        editor,
        &format!("CREATE TABLE app.types ({})", list.join(", ")),
    )
    .await;

    let found = columns(tree, "app", "types").await;
    let found: Vec<&str> = found.iter().map(|c| &*c.type_name).collect();
    assert_eq!(found, types, "{tag}");
}

/// 이름은 바이트로 견준다. 대소문자만 다른 테이블과 특수한 글자가 든 이름이 섞이지 않는다.
async fn names_are_exact(editor: &mut dyn Connection, tree: &mut dyn Connection) {
    setup(
        editor,
        &[
            "CREATE SCHEMA [my ]] app's]",
            "CREATE TABLE [my ]] app's].[주문 ]]'내역] ([금액] int PRIMARY KEY, [a]]b'] int)",
            "CREATE TABLE app.[Case] (upper_col int)",
            "CREATE TABLE app.[case] (lower_col int)",
            "CREATE TABLE app.[a_b] (one int)",
            "CREATE TABLE app.[a%b] (two int)",
        ],
    )
    .await;

    assert_eq!(schema_names(tree).await, ["app", "dbo", "my ] app's"]);
    assert_eq!(relation_names(tree, "my ] app's").await, ["주문 ]'내역"]);
    assert_eq!(
        column_names(tree, "my ] app's", "주문 ]'내역").await,
        ["금액", "a]b'"]
    );
    assert_eq!(column_names(tree, "app", "Case").await, ["upper_col"]);
    assert_eq!(column_names(tree, "app", "case").await, ["lower_col"]);
    assert_eq!(column_names(tree, "app", "a_b").await, ["one"]);
    assert_eq!(relation_names(tree, "APP").await, [""; 0]);
    let scope = ObjectScope::Relation {
        schema: "my ] app's",
        relation: "주문 ]'내역",
    };
    let keys = objects(tree, scope, ObjectGroup::Constraints).await;
    assert_eq!(
        keys.iter().map(|key| &key.detail).collect::<Vec<_>>(),
        [&ObjectDetail::Constraint {
            kind: ConstraintKind::PrimaryKey,
            columns: texts(&["금액"]),
        }]
    );
}

async fn create_objects(editor: &mut dyn Connection) {
    setup(
        editor,
        &[
            "CREATE SCHEMA obj",
            "CREATE SEQUENCE obj.seq AS bigint START WITH 5",
            "CREATE TYPE obj.Ids AS TABLE (id int)",
            "CREATE TABLE obj.parent (a int, b int, CONSTRAINT pk_parent PRIMARY KEY (b, a DESC))",
            "CREATE TABLE obj.child (
                id int CONSTRAINT pk_child PRIMARY KEY NONCLUSTERED,
                name nvarchar(50) NOT NULL CONSTRAINT df_name DEFAULT N'x',
                price int CONSTRAINT ck_price CHECK (price >= 0), pa int, pb int,
                CONSTRAINT uq_name UNIQUE (name, price),
                CONSTRAINT ck_two CHECK (pa < pb),
                CONSTRAINT fk_parent FOREIGN KEY (pb, pa) REFERENCES obj.parent (b, a))",
            "CREATE INDEX ix_price ON obj.child (price DESC, id) INCLUDE (name) WHERE price > 1",
            "CREATE TRIGGER obj.tr_after ON obj.child AFTER UPDATE, INSERT AS SELECT 1",
            "CREATE VIEW obj.v WITH SCHEMABINDING AS SELECT id, name FROM obj.child",
            "CREATE UNIQUE CLUSTERED INDEX ix_v ON obj.v (id)",
            "CREATE TRIGGER obj.tr_v ON obj.v INSTEAD OF DELETE AS SELECT 1",
            "CREATE FUNCTION obj.f_none() RETURNS int AS BEGIN RETURN 1 END",
            "CREATE FUNCTION obj.f_scalar(@a int, @b nvarchar(20) = N'x') RETURNS int AS BEGIN RETURN @a END",
            "CREATE FUNCTION obj.f_inline(@a app.Code) RETURNS TABLE AS RETURN SELECT @a AS a",
            "CREATE FUNCTION obj.f_multi() RETURNS @t TABLE (a int) AS BEGIN RETURN END",
            "CREATE PROCEDURE obj.p_do @a int, @t obj.Ids READONLY, @c decimal(9,3) OUTPUT AS SELECT 1",
        ],
    )
    .await;
}

fn object_groups_follow_parent(tree: &dyn Connection) {
    for (parent, groups) in [
        (
            GroupParent::Schema,
            &[
                ObjectGroup::Functions,
                ObjectGroup::Procedures,
                ObjectGroup::Sequences,
            ][..],
        ),
        (
            GroupParent::Relation(RelationKind::Table),
            &[
                ObjectGroup::Constraints,
                ObjectGroup::Indexes,
                ObjectGroup::Triggers,
            ],
        ),
        (
            GroupParent::Relation(RelationKind::View),
            &[ObjectGroup::Indexes, ObjectGroup::Triggers],
        ),
        (GroupParent::Relation(RelationKind::ForeignTable), &[]),
    ] {
        assert_eq!(tree.object_groups(parent), groups, "{parent:?}");
    }
}

async fn schema_objects_are_listed(tree: &mut dyn Connection) {
    let schema = ObjectScope::Schema("obj");
    assert_eq!(
        objects(tree, schema, ObjectGroup::Functions).await,
        [
            routine("f_inline", RoutineKind::Function, "@a app.Code"),
            routine("f_multi", RoutineKind::Function, ""),
            routine("f_none", RoutineKind::Function, ""),
            routine("f_scalar", RoutineKind::Function, "@a int, @b nvarchar(20)"),
        ]
    );
    assert_eq!(
        objects(tree, schema, ObjectGroup::Procedures).await,
        [routine(
            "p_do",
            RoutineKind::Procedure,
            "@a int, @t obj.Ids READONLY, @c decimal(9,3) OUTPUT"
        )]
    );
    assert_eq!(
        objects(tree, schema, ObjectGroup::Sequences).await,
        [object("seq", ObjectDetail::Sequence)]
    );
    // 자리에 없는 묶음은 빈 목록이다.
    assert_eq!(objects(tree, schema, ObjectGroup::Indexes).await, []);
}

async fn relation_objects_are_listed(tree: &mut dyn Connection) {
    let within = |relation| ObjectScope::Relation {
        schema: "obj",
        relation,
    };
    let to_parent = ConstraintKind::ForeignKey(ForeignTarget {
        schema: "obj".into(),
        relation: "parent".into(),
        columns: texts(&["b", "a"]),
    });
    assert_eq!(
        objects(tree, within("child"), ObjectGroup::Constraints).await,
        [
            constraint("ck_price", ConstraintKind::Check, &["price"]),
            constraint("ck_two", ConstraintKind::Check, &[]),
            constraint("fk_parent", to_parent, &["pb", "pa"]),
            constraint("pk_child", ConstraintKind::PrimaryKey, &["id"]),
            constraint("uq_name", ConstraintKind::Unique, &["name", "price"]),
        ]
    );
    // 키는 정의한 순서다(열 번호 순서가 아니다).
    assert_eq!(
        objects(tree, within("parent"), ObjectGroup::Constraints).await,
        [constraint(
            "pk_parent",
            ConstraintKind::PrimaryKey,
            &["b", "a"]
        )]
    );
    // 포함 열(`INCLUDE`)은 키가 아니다.
    assert_eq!(
        objects(tree, within("child"), ObjectGroup::Indexes).await,
        [
            index("ix_price", IndexKey::Plain, &["price", "id"]),
            index("pk_child", IndexKey::Primary, &["id"]),
            index("uq_name", IndexKey::Unique, &["name", "price"]),
        ]
    );
    assert_eq!(
        objects(tree, within("child"), ObjectGroup::Triggers).await,
        [trigger(
            "tr_after",
            TriggerTiming::After,
            &[TriggerEvent::Insert, TriggerEvent::Update]
        )]
    );
    assert_eq!(
        objects(tree, within("v"), ObjectGroup::Indexes).await,
        [index("ix_v", IndexKey::Unique, &["id"])]
    );
    assert_eq!(
        objects(tree, within("v"), ObjectGroup::Triggers).await,
        [trigger(
            "tr_v",
            TriggerTiming::InsteadOf,
            &[TriggerEvent::Delete]
        )]
    );
    // 없는 관계는 빈 목록이다.
    assert_eq!(
        objects(tree, within("nope"), ObjectGroup::Constraints).await,
        []
    );
}

/// 키 순서가 없는 인덱스(열 저장, XML, 공간)도 열이 보인다. 클러스터 열 저장은 모든 열이라 적지 않는다.
async fn special_indexes(editor: &mut dyn Connection, tree: &mut dyn Connection) {
    setup(
        editor,
        &[
            "CREATE SCHEMA ix",
            "CREATE TABLE ix.heap (a int)",
            "CREATE TABLE ix.whole (a int, b int, INDEX cci CLUSTERED COLUMNSTORE)",
            "CREATE TABLE ix.part (a int PRIMARY KEY CLUSTERED, b int, c int, g geography, x xml)",
            "CREATE NONCLUSTERED COLUMNSTORE INDEX i_cs ON ix.part (c, b)",
            "CREATE SPATIAL INDEX i_sp ON ix.part (g)",
            "CREATE PRIMARY XML INDEX i_xml ON ix.part (x)",
        ],
    )
    .await;
    let mut listed = async |relation| {
        let scope = ObjectScope::Relation {
            schema: "ix",
            relation,
        };
        objects(tree, scope, ObjectGroup::Indexes).await
    };
    assert_eq!(listed("heap").await, []);
    assert_eq!(listed("whole").await, [index("cci", IndexKey::Plain, &[])]);
    let part = listed("part").await;
    let part: Vec<_> = part
        .into_iter()
        .filter(|index| {
            index
                .name
                .as_deref()
                .is_some_and(|name| name.starts_with("i_"))
        })
        .collect();
    assert_eq!(
        part,
        [
            index("i_cs", IndexKey::Plain, &["c", "b"]),
            index("i_sp", IndexKey::Plain, &["g"]),
            index("i_xml", IndexKey::Plain, &["x"]),
        ]
    );
}

/// 권한이 적은 로그인은 볼 수 있는 것만 본다. 조회는 실패하지 않는다. 기본 스키마가 먼저다.
async fn limited_login_sees_what_it_may(running: &Running, editor: &mut dyn Connection) {
    setup(
        editor,
        &[
            "CREATE LOGIN reader WITH PASSWORD = 'dadb-Test-pw2'",
            "CREATE USER reader FOR LOGIN reader WITH DEFAULT_SCHEMA = app",
            "GRANT SELECT ON app.b_table TO reader",
            "GRANT EXECUTE ON obj.p_do TO reader",
            // 만든 타입을 쓰는 열과 인자. 그 타입에는 권한이 없다.
            "CREATE TYPE app.Ids AS TABLE (id int)",
            "CREATE TABLE app.typed (id app.Code NOT NULL PRIMARY KEY, memo app.[Long Code], n int)",
            "CREATE PROCEDURE app.p_typed @code app.Code, @ids app.Ids READONLY AS SELECT 1",
            "GRANT SELECT ON app.typed TO reader",
            "GRANT EXECUTE ON app.p_typed TO reader",
        ],
    )
    .await;
    let mut tree = connect_as(
        running,
        ("reader", "dadb-Test-pw2"),
        ConnectionPurpose::Catalog,
    )
    .await;
    let tree = tree.as_mut();
    // 스키마 이름은 권한이 없어도 보인다(서버의 규칙이다).
    assert_eq!(schema_names(tree).await, SCHEMAS);
    assert_eq!(search_path(tree).await, ["app", "dbo"]);
    assert_eq!(relation_names(tree, "app").await, ["b_table", "typed"]);
    assert_eq!(
        column_names(tree, "app", "b_table").await,
        ["id", "name", "note"]
    );
    let typed: Vec<(String, String, ColumnKey)> = columns(tree, "app", "typed")
        .await
        .into_iter()
        .map(|column| (column.name.into(), column.type_name.into(), column.key))
        .collect();
    assert_eq!(
        typed,
        [
            ("id", "varchar(10)", ColumnKey::Primary),
            ("memo", "nvarchar(40)", ColumnKey::Plain),
            ("n", "int", ColumnKey::Plain),
        ]
        .map(|(name, ty, key)| (name.to_owned(), ty.to_owned(), key))
    );
    assert_eq!(
        objects(tree, ObjectScope::Schema("app"), ObjectGroup::Procedures).await,
        [routine(
            "p_typed",
            RoutineKind::Procedure,
            "@code varchar(10), @ids (볼 권한이 없는 타입) READONLY"
        )]
    );
    assert_eq!(relation_names(tree, "obj").await, [""; 0]);
    let procedures = objects(tree, ObjectScope::Schema("obj"), ObjectGroup::Procedures).await;
    assert_eq!(procedures.len(), 1, "{procedures:?}");
}

/// 에디터가 테이블을 만들고 커밋하지 않아도 트리는 기다리지 않는다. 수동 커밋이면 흔한 일이다.
async fn uncommitted_tables_do_not_block(editor: &mut dyn Connection, tree: &mut dyn Connection) {
    setup(
        editor,
        &[
            "BEGIN TRAN",
            "CREATE TABLE app.fresh (id int CONSTRAINT pk_fresh PRIMARY KEY)",
            "ALTER TABLE app.b_table ADD added int",
            "CREATE INDEX ix_added ON app.b_table (added)",
            "CREATE SEQUENCE obj.fresh_sequence",
        ],
    )
    .await;
    let started = Instant::now();
    assert_eq!(schema_names(tree).await, SCHEMAS);
    assert_eq!(search_path(tree).await, ["dbo"]);
    assert!(
        relation_names(tree, "app")
            .await
            .contains(&"fresh".to_owned())
    );
    assert_eq!(column_names(tree, "app", "fresh").await, ["id"]);
    assert_eq!(
        column_names(tree, "app", "b_table").await,
        ["id", "name", "note", "added"]
    );
    for (relation, group, count) in [
        ("b_table", ObjectGroup::Indexes, 3),
        ("fresh", ObjectGroup::Constraints, 1),
        ("b_table", ObjectGroup::Triggers, 0),
    ] {
        let scope = ObjectScope::Relation {
            schema: "app",
            relation,
        };
        let found = objects(tree, scope, group).await;
        assert_eq!(found.len(), count, "{relation} {group:?}: {found:?}");
    }
    tree.referencing_keys("app", "b_table")
        .await
        .expect("외래 키를 읽어야 한다");
    for group in [
        ObjectGroup::Functions,
        ObjectGroup::Procedures,
        ObjectGroup::Sequences,
    ] {
        objects(tree, ObjectScope::Schema("obj"), group).await;
    }
    let took = started.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");

    command(editor, "ROLLBACK").await;
    assert!(
        !relation_names(tree, "app")
            .await
            .contains(&"fresh".to_owned())
    );
}

/// 읽기 전용 연결의 트리도 같다.
async fn read_only_tree_is_the_same(running: &Running, tree: &mut dyn Connection) {
    let mut config = running.config().await;
    config.net().database = DB.into();
    config.purpose = ConnectionPurpose::Catalog;
    config.access = AccessMode::ReadOnly;
    let mut read_only = connect(&config).await;
    let read_only = read_only.as_mut();
    for schema in schema_names(tree).await {
        let relations = relation_names(tree, &schema).await;
        assert_eq!(relation_names(read_only, &schema).await, relations);
        for relation in relations {
            assert_eq!(
                columns(read_only, &schema, &relation).await,
                columns(tree, &schema, &relation).await
            );
            let scope = ObjectScope::Relation {
                schema: &schema,
                relation: &relation,
            };
            assert_eq!(
                objects(read_only, scope, ObjectGroup::Constraints).await,
                objects(tree, scope, ObjectGroup::Constraints).await
            );
        }
        let scope = ObjectScope::Schema(&schema);
        assert_eq!(
            objects(read_only, scope, ObjectGroup::Functions).await,
            objects(tree, scope, ObjectGroup::Functions).await
        );
    }
}

/// 관계 1만 개에서 목록과 열을 읽는 시간.
#[tokio::test]
#[ignore = "측정용: 테이블 1만 개 관계 목록 시간(몇 분 걸린다)"]
async fn ten_thousand_relations_time() {
    const TABLES: usize = 10_000;
    let running = start(MAIN).await;
    let mut editor = editor(&running).await;
    let mut tree = tree(&running).await;
    command(
        editor.as_mut(),
        &format!(
            "SET NOCOUNT ON; DECLARE @i int = 0, @sql nvarchar(400); BEGIN TRAN;
             WHILE @i < {TABLES} BEGIN
               SET @sql = CONCAT(N'CREATE TABLE dbo.t', @i, N' (id int PRIMARY KEY, v nvarchar(20),
                 w int, x int, y int)'); EXEC (@sql); SET @i += 1;
             END; COMMIT"
        ),
    )
    .await;
    let mut median = async |label: &str, relation: Option<&str>| {
        let mut times = Vec::new();
        for _ in 0..5 {
            let started = Instant::now();
            match relation {
                None => assert_eq!(relation_names(tree.as_mut(), "dbo").await.len(), TABLES),
                Some(name) => {
                    assert_eq!(column_names(tree.as_mut(), "dbo", name).await.len(), 5);
                }
            }
            times.push(started.elapsed());
        }
        times.sort();
        println!("{label}: 중앙값 {:?} (5회 {times:?})", times[2]);
    };
    median("테이블 1만 개 목록", None).await;
    median("열", Some("t5000")).await;
    println!("{}", find::name_times(tree.as_mut(), "t5000").await);
}
