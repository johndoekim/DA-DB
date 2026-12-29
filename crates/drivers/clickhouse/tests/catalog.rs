//! 카탈로그: 데이터베이스, 관계, 열, 인덱스와 제약, 함수, 이름 찾기, 구조 비교. 오래 지원하는 판(25.8)과 새 판에서 같은지 본다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{LATEST, NetConfig as _, PREVIOUS, Running, command, connect, start};
use dadb_core::{
    ColumnFill, ColumnKey, ColumnSource, Connection, ConstraintKind, Ddl, DdlGap, DdlTarget,
    FoundKind, GroupParent, IndexKey, NameQuery, NameScope, Nullability, ObjectDetail, ObjectGroup,
    ObjectInfo, ObjectScope, PartKind, Password, RelationKind, RoutineKind, SqlDialect,
    scoped_name,
};

const SETUP: &str = r"
CREATE DATABASE shop COMMENT 'db note';
CREATE DATABASE `한글 db`;
CREATE TABLE shop.orders (
    id UInt32,
    `이름 a` LowCardinality(Nullable(String)) DEFAULT 'x,(' COMMENT 'co''mment',
    price Decimal(10, 2) CODEC(ZSTD(3)),
    doubled UInt64 MATERIALIZED id * 2,
    shout String ALIAS concat(`이름 a`, '!'),
    seed UInt8 EPHEMERAL 3,
    d Date DEFAULT toDate(seed),
    short UInt8 TTL d + INTERVAL 1 DAY,
    INDEX ix (id, lower(`이름 a`)) TYPE bloom_filter(0.01) GRANULARITY 2,
    INDEX `m m` price TYPE minmax,
    CONSTRAINT positive CHECK price >= 0 AND id != 5,
    CONSTRAINT small ASSUME id < 100000,
    PROJECTION totals (SELECT id, sum(price) GROUP BY id)
) ENGINE = MergeTree PARTITION BY toYYYYMM(d) PRIMARY KEY id ORDER BY (id, d) COMMENT 'table note';
INSERT INTO shop.orders (id, price, d) SELECT number + 10, 1, '2026-01-01' FROM numbers(1000);
CREATE TABLE shop.Memo (a UInt8) ENGINE = Memory;
CREATE VIEW shop.recent AS SELECT id, doubled FROM shop.orders WHERE id > 1;
CREATE MATERIALIZED VIEW shop.counts (id UInt32, c UInt64) ENGINE = SummingMergeTree ORDER BY id
    AS SELECT id, count() AS c FROM shop.orders GROUP BY id;
CREATE DICTIONARY shop.names (id UInt64, name String DEFAULT '') PRIMARY KEY id
    SOURCE(CLICKHOUSE(TABLE 'src' DB 'shop' USER 'u' PASSWORD 'dict-secret'))
    LAYOUT(FLAT()) LIFETIME(300) COMMENT 'dict note';
CREATE DICTIONARY shop.codes (id UInt64, code String) PRIMARY KEY id SOURCE(NULL()) LAYOUT(FLAT()) LIFETIME(0);
CREATE TABLE shop.names_table (id UInt64, code String) ENGINE = Dictionary('shop.codes');
CREATE FUNCTION add_all AS (a, b) -> a + b;
CREATE FUNCTION `odd name` AS x -> x;
";

async fn prepared(tag: &str) -> (Running, Box<dyn Connection>) {
    let server = start(tag).await;
    server.client(SETUP).await;
    let conn = connect(&server.config().await).await;
    (server, conn)
}

fn in_orders() -> ObjectScope<'static> {
    ObjectScope::Relation {
        schema: "shop",
        relation: "orders",
    }
}

fn names(objects: &[ObjectInfo]) -> Vec<Option<&str>> {
    objects
        .iter()
        .map(|object| object.name.as_deref())
        .collect()
}

fn strings(items: &[Box<str>]) -> Vec<&str> {
    items.iter().map(|item| &**item).collect()
}

#[tokio::test]
async fn catalog_is_read_on_both_versions() {
    for tag in [LATEST, PREVIOUS] {
        let (_server, mut conn) = prepared(tag).await;
        let conn = conn.as_mut();
        databases_and_relations(conn).await;
        columns_show_type_key_and_source(conn).await;
        parts_come_from_the_definition(conn).await;
        details_describe_the_storage(conn).await;
        ddl_runs_again(conn).await;
        names_are_found(conn).await;
        structure_is_comparable(conn).await;
        map_has_tables_and_columns(conn).await;
        missing_things_are_empty(conn).await;
    }
}

async fn databases_and_relations(conn: &mut dyn Connection) {
    let schemas = conn.schemas().await.expect("데이터베이스를 읽어야 한다");
    let schemas: Vec<&str> = schemas.iter().map(|schema| &*schema.name).collect();
    assert_eq!(schemas, ["default", "shop", "한글 db"]);

    let path = |found: Vec<dadb_core::SchemaInfo>| -> Vec<String> {
        found.iter().map(|schema| schema.name.to_string()).collect()
    };
    assert_eq!(
        path(conn.search_path().await.expect("읽어야 한다")),
        ["default"]
    );
    command(conn, "USE shop").await;
    assert_eq!(
        path(conn.search_path().await.expect("읽어야 한다")),
        ["shop"]
    );

    // 구체화 뷰가 만든 속 테이블과 임시 테이블은 보이지 않는다.
    command(conn, "CREATE TEMPORARY TABLE scratch (a UInt8)").await;
    let relations = conn.relations("shop").await.expect("관계를 읽어야 한다");
    let relations: Vec<_> = relations
        .iter()
        .map(|relation| (&*relation.name, relation.kind))
        .collect();
    assert_eq!(
        relations,
        [
            ("Memo", RelationKind::Table),
            ("codes", RelationKind::ForeignTable),
            ("counts", RelationKind::MaterializedView),
            ("names", RelationKind::ForeignTable),
            ("names_table", RelationKind::Table),
            ("orders", RelationKind::Table),
            ("recent", RelationKind::View),
        ]
    );
}

async fn columns_show_type_key_and_source(conn: &mut dyn Connection) {
    let columns = conn
        .columns("shop", "orders")
        .await
        .expect("열을 읽어야 한다");
    let seen: Vec<_> = columns
        .iter()
        .map(|column| {
            (
                &*column.name,
                &*column.type_name,
                column.nullability,
                column.key,
                column.fill,
            )
        })
        .collect();
    let plain = |name, type_name| {
        (
            name,
            type_name,
            Nullability::NotNull,
            ColumnKey::Plain,
            ColumnFill::Client,
        )
    };
    let server = |name, type_name| {
        let (name, type_name, null, key, _) = plain(name, type_name);
        (name, type_name, null, key, ColumnFill::Server)
    };
    assert_eq!(
        seen,
        [
            (
                "id",
                "UInt32",
                Nullability::NotNull,
                ColumnKey::Primary,
                ColumnFill::Client
            ),
            (
                "이름 a",
                "LowCardinality(Nullable(String))",
                Nullability::Nullable,
                ColumnKey::Plain,
                ColumnFill::Client
            ),
            plain("price", "Decimal(10, 2)"),
            server("doubled", "UInt64"),
            server("shout", "String"),
            plain("seed", "UInt8"),
            plain("d", "Date"),
            plain("short", "UInt8"),
        ]
    );
}

async fn parts_come_from_the_definition(conn: &mut dyn Connection) {
    assert_eq!(
        conn.object_groups(GroupParent::Schema),
        [ObjectGroup::Functions]
    );
    assert_eq!(
        conn.object_groups(GroupParent::Relation(RelationKind::Table)),
        [ObjectGroup::Constraints, ObjectGroup::Indexes]
    );
    assert_eq!(
        conn.object_groups(GroupParent::Relation(RelationKind::View)),
        []
    );

    let indexes = conn
        .objects(in_orders(), ObjectGroup::Indexes)
        .await
        .expect("인덱스를 읽어야 한다");
    let seen: Vec<_> = indexes
        .iter()
        .map(|index| match &index.detail {
            ObjectDetail::Index { key, columns } => (index.name.as_deref(), *key, strings(columns)),
            other => panic!("인덱스여야 한다: {other:?}"),
        })
        .collect();
    assert_eq!(
        seen,
        [
            (Some("ix"), IndexKey::Plain, vec!["id", "lower(`이름 a`)"]),
            (Some("m m"), IndexKey::Plain, vec!["price"]),
            (None, IndexKey::Primary, vec!["id"]),
        ]
    );

    let constraints = conn
        .objects(in_orders(), ObjectGroup::Constraints)
        .await
        .expect("제약을 읽어야 한다");
    assert_eq!(names(&constraints), [Some("positive"), Some("small")]);
    assert!(constraints.iter().all(|constraint| matches!(
        &constraint.detail,
        ObjectDetail::Constraint {
            kind: ConstraintKind::Check,
            ..
        }
    )));

    let functions = conn
        .objects(ObjectScope::Schema("shop"), ObjectGroup::Functions)
        .await
        .expect("함수를 읽어야 한다");
    let seen: Vec<_> = functions
        .iter()
        .map(|function| match &function.detail {
            ObjectDetail::Routine { kind, arguments } => {
                (function.name.as_deref(), *kind, &**arguments)
            }
            other => panic!("함수여야 한다: {other:?}"),
        })
        .collect();
    assert_eq!(
        seen,
        [
            (Some("add_all"), RoutineKind::Function, "a, b"),
            (Some("odd name"), RoutineKind::Function, "x"),
        ]
    );
    // 함수는 데이터베이스에 들지 않는다. 데이터베이스를 붙이면 서버가 받지 않는다.
    assert_eq!(conn.name_scope(ObjectGroup::Functions), NameScope::Server);
    let name = scoped_name(
        conn.name_scope(ObjectGroup::Functions),
        "shop",
        "add_all",
        SqlDialect::ClickHouse,
    );
    let rows = common::all_rows(conn, &format!("SELECT toInt64({name}(1, 2))")).await;
    assert_eq!(rows, [[dadb_core::Value::Int(3)]]);
}

async fn details_describe_the_storage(conn: &mut dyn Connection) {
    let details = conn
        .relation_details("shop", "orders")
        .await
        .expect("정보를 읽어야 한다")
        .expect("테이블이 있다");
    assert_eq!(details.estimated_rows, Some(1000));
    assert_eq!(details.comment.as_deref(), Some("table note"));
    assert_eq!(
        details.storage.as_deref(),
        Some(
            "MergeTree PARTITION BY toYYYYMM(d) PRIMARY KEY id ORDER BY (id, d) \
             SETTINGS index_granularity = 8192"
        )
    );
    let sizes = details.sizes.expect("크기를 안다");
    assert!(sizes.indexes > 0 && sizes.table > 0, "{sizes:?}");
    assert_eq!(sizes.table + sizes.indexes, sizes.total);

    let sources: Vec<_> = details
        .columns
        .iter()
        .filter_map(|column| Some((&*column.meta.name, column.source.clone()?)))
        .collect();
    assert_eq!(
        sources,
        [
            ("이름 a", ColumnSource::Default("'x,('".into())),
            (
                "doubled",
                ColumnSource::Generated {
                    expression: "id * 2".into(),
                    stored: true
                }
            ),
            (
                "shout",
                ColumnSource::Generated {
                    expression: "concat(`이름 a`, '!')".into(),
                    stored: false
                }
            ),
            ("seed", ColumnSource::Default("EPHEMERAL 3".into())),
            ("d", ColumnSource::Default("toDate(seed)".into())),
        ]
    );
    assert_eq!(details.columns[1].comment.as_deref(), Some("co'mment"));

    let storage = async |conn: &mut dyn Connection, name: &str| {
        let details = conn
            .relation_details("shop", name)
            .await
            .expect("읽어야 한다");
        details.expect("있다").storage.map(String::from)
    };
    assert_eq!(storage(conn, "Memo").await.as_deref(), Some("Memory"));
    assert_eq!(storage(conn, "recent").await, None);
    assert_eq!(
        storage(conn, "counts").await.as_deref(),
        Some("SummingMergeTree ORDER BY id SETTINGS index_granularity = 8192")
    );
    // 딕셔너리가 값을 읽어 오는 곳의 비밀번호는 서버가 가린다.
    let dictionary = storage(conn, "names").await.expect("설정이 있다");
    assert!(
        dictionary.starts_with("PRIMARY KEY id SOURCE("),
        "{dictionary}"
    );
    assert!(!dictionary.contains("dict-secret"), "{dictionary}");
}

async fn ddl_of(conn: &mut dyn Connection, target: DdlTarget<'_>) -> String {
    match conn.ddl(target).await.expect("DDL을 읽어야 한다") {
        Ddl::Text(text) => text,
        other => panic!("글이어야 한다: {target:?} {other:?}"),
    }
}

/// 보인 문장을 다시 실행하면 같은 것이 만들어진다.
async fn ddl_runs_again(conn: &mut dyn Connection) {
    let relation = |name, kind| DdlTarget::Relation {
        schema: "shop",
        name,
        kind,
    };
    let part = |group, name| DdlTarget::Object {
        scope: in_orders(),
        group,
        name,
        arguments: None,
    };
    for (name, kind, drop) in [
        ("orders", RelationKind::Table, "TABLE"),
        ("recent", RelationKind::View, "VIEW"),
        ("Memo", RelationKind::Table, "TABLE"),
        ("names_table", RelationKind::Table, "TABLE"),
    ] {
        let sql = ddl_of(conn, relation(name, kind)).await;
        assert!(
            sql.starts_with(&format!("CREATE {drop} shop.{name}")),
            "{sql}"
        );
        command(conn, &format!("DROP {drop} shop.{name} SYNC")).await;
        command(conn, &sql).await;
        assert_eq!(ddl_of(conn, relation(name, kind)).await, sql);
    }
    let dictionary = ddl_of(conn, relation("names", RelationKind::ForeignTable)).await;
    assert!(
        dictionary.starts_with("CREATE DICTIONARY shop.names"),
        "{dictionary}"
    );
    assert!(!dictionary.contains("dict-secret"), "{dictionary}");

    for (group, name, drop) in [
        (ObjectGroup::Indexes, "m m", "INDEX `m m`"),
        (ObjectGroup::Constraints, "positive", "CONSTRAINT positive"),
    ] {
        let sql = ddl_of(conn, part(group, name)).await;
        assert!(sql.starts_with("ALTER TABLE shop.orders ADD "), "{sql}");
        command(conn, &format!("ALTER TABLE shop.orders DROP {drop}")).await;
        command(conn, &sql).await;
        assert_eq!(ddl_of(conn, part(group, name)).await, sql);
    }

    let function = DdlTarget::Object {
        scope: ObjectScope::Schema("shop"),
        group: ObjectGroup::Functions,
        name: "odd name",
        arguments: Some("x"),
    };
    let sql = ddl_of(conn, function).await;
    command(conn, "DROP FUNCTION `odd name`").await;
    command(conn, &sql).await;
    assert_eq!(ddl_of(conn, function).await, sql);
}

async fn names_are_found(conn: &mut dyn Connection) {
    let find = async |conn: &mut dyn Connection, text: &str, limit| -> Vec<String> {
        conn.find_names(NameQuery { text, limit })
            .await
            .expect("찾아야 한다")
            .iter()
            .map(|found| match &found.kind {
                FoundKind::Relation(kind) => format!("{kind:?} {}.{}", found.schema, found.name),
                FoundKind::Routine { .. } => format!("함수 {}.{}", found.schema, found.name),
                FoundKind::Column {
                    relation,
                    relation_kind,
                    type_name,
                } => format!(
                    "열 {}.{relation}.{} {type_name} {relation_kind:?}",
                    found.schema, found.name
                ),
            })
            .collect()
    };
    // 정확히 같은 이름, 그 글로 시작하는 이름, 나머지의 순서다. 속 테이블(`.inner_id.…`)은 찾지 않는다.
    assert_eq!(
        find(conn, "NAME", 100).await,
        [
            "열 shop.names.name String ForeignTable",
            "ForeignTable shop.names",
            "Table shop.names_table",
            "함수 shop.odd name",
        ]
    );
    assert_eq!(
        find(conn, "이름", 100).await,
        ["열 shop.orders.이름 a LowCardinality(Nullable(String)) Table"]
    );
    assert_eq!(find(conn, "doubled", 100).await.len(), 2);
    assert_eq!(
        find(conn, "id", 2).await.len(),
        2,
        "받겠다고 한 개수만 온다"
    );
    // 와일드카드가 아니라 글자다. 시스템 데이터베이스는 찾지 않는다.
    assert_eq!(find(conn, "%", 100).await, [""; 0]);
    assert_eq!(find(conn, "query_log", 100).await, [""; 0]);
    assert_eq!(find(conn, "s_t", 100).await, ["Table shop.names_table"]);
}

async fn structure_is_comparable(conn: &mut dyn Connection) {
    // 같은 것을 다른 데이터베이스에 만들면 구조가 같다. 자기 데이터베이스의 이름은 글에서 빠진다.
    command(conn, "CREATE DATABASE copy").await;
    for name in ["orders", "recent", "counts"] {
        let ddl = ddl_of(
            conn,
            DdlTarget::Relation {
                schema: "shop",
                name,
                kind: RelationKind::Table,
            },
        )
        .await;
        command(conn, &ddl.replace("shop.", "copy.")).await;
    }
    let copy = conn
        .schema_outline("copy", None)
        .await
        .expect("읽어야 한다");
    let mut source = conn
        .schema_outline("shop", None)
        .await
        .expect("읽어야 한다");
    source
        .relations
        .retain(|relation| ["orders", "recent", "counts"].contains(&&*relation.name));
    assert_eq!(copy, source);

    let orders = conn
        .schema_outline("shop", Some("orders"))
        .await
        .expect("읽어야 한다");
    assert_eq!(orders.relations.len(), 1);
    let orders = &orders.relations[0];
    let parts: Vec<_> = orders
        .parts
        .iter()
        .map(|part| (part.kind, part.name.as_deref(), &*part.text))
        .collect();
    assert_eq!(
        parts,
        [
            (
                PartKind::Check,
                Some("positive"),
                "CHECK (price >= 0) AND (id != 5)"
            ),
            (PartKind::Check, Some("small"), "ASSUME id < 100000"),
            (
                PartKind::Index,
                Some("ix"),
                "INDEX (id, lower(`이름 a`)) TYPE bloom_filter(0.01) GRANULARITY 2"
            ),
            (
                PartKind::Index,
                Some("m m"),
                "INDEX price TYPE minmax GRANULARITY 1"
            ),
            (
                PartKind::Index,
                Some("totals"),
                "PROJECTION (SELECT id, sum(price) GROUP BY id)"
            ),
        ]
    );
    let extras: Vec<_> = orders
        .columns
        .iter()
        .filter_map(|column| Some((&*column.detail.meta.name, column.extra.as_deref()?)))
        .collect();
    assert_eq!(
        extras,
        [
            ("price", "CODEC(ZSTD(3))"),
            ("short", "TTL d + toIntervalDay(1)")
        ]
    );
    assert!(
        orders
            .options
            .as_deref()
            .is_some_and(|options| options.starts_with("ENGINE = MergeTree PARTITION BY")),
        "{:?}",
        orders.options
    );
    let view = conn
        .schema_outline("shop", Some("recent"))
        .await
        .expect("읽어야 한다");
    assert_eq!(
        view.relations[0].definition.as_deref(),
        Some("SELECT id, doubled FROM orders WHERE id > 1")
    );
}

async fn map_has_tables_and_columns(conn: &mut dyn Connection) {
    let map = conn.schema_map("shop").await.expect("읽어야 한다");
    assert_eq!(map.links, []);
    let tables: Vec<&str> = map.tables.iter().map(|table| &*table.name).collect();
    assert_eq!(tables, ["Memo", "codes", "names", "names_table", "orders"]);
    let orders = conn.columns("shop", "orders").await.expect("읽어야 한다");
    assert_eq!(map.tables[4].columns, orders);
}

async fn missing_things_are_empty(conn: &mut dyn Connection) {
    let gone = ObjectScope::Relation {
        schema: "shop",
        relation: "gone",
    };
    assert_eq!(conn.relations("gone").await.expect("읽어야 한다"), []);
    assert_eq!(conn.columns("shop", "gone").await.expect("읽어야 한다"), []);
    for group in [ObjectGroup::Indexes, ObjectGroup::Constraints] {
        assert_eq!(conn.objects(gone, group).await.expect("읽어야 한다"), []);
    }
    assert_eq!(
        conn.relation_details("shop", "gone")
            .await
            .expect("읽어야 한다"),
        None
    );
    assert_eq!(
        conn.table_shape("shop", "orders")
            .await
            .expect("읽어야 한다"),
        None
    );
    assert_eq!(
        conn.referencing_keys("shop", "orders")
            .await
            .expect("읽어야 한다"),
        []
    );
    let outline = conn
        .schema_outline("gone", None)
        .await
        .expect("읽어야 한다");
    assert_eq!(outline.relations, []);
    for (schema, name) in [("shop", "gone"), ("gone", "gone")] {
        let target = DdlTarget::Relation {
            schema,
            name,
            kind: RelationKind::Table,
        };
        assert_eq!(conn.ddl(target).await.expect("읽어야 한다"), Ddl::Missing);
    }
    for (scope, group) in [
        (in_orders(), ObjectGroup::Indexes),
        (gone, ObjectGroup::Constraints),
        (ObjectScope::Schema("shop"), ObjectGroup::Functions),
    ] {
        let target = DdlTarget::Object {
            scope,
            group,
            name: "gone",
            arguments: None,
        };
        assert_eq!(conn.ddl(target).await.expect("읽어야 한다"), Ddl::Missing);
    }
}

/// 테이블 하나만 읽을 수 있는 사용자. 볼 수 있는 것은 보이고, 볼 수 없는 것 때문에 나머지까지 실패하지 않는다.
#[tokio::test]
async fn limited_users_see_what_they_may() {
    for tag in [LATEST, PREVIOUS] {
        let (server, _conn) = prepared(tag).await;
        server
            .client(
                "CREATE USER limited IDENTIFIED BY 'limited-pw';
                 GRANT SELECT ON shop.orders TO limited;
                 GRANT SELECT(id) ON shop.recent TO limited;",
            )
            .await;
        let mut config = server.config().await;
        config.net().user = "limited".into();
        config.net().password = Password::new("limited-pw");
        let mut conn = connect(&config).await;
        let conn = conn.as_mut();

        let schemas = conn.schemas().await.expect("읽어야 한다");
        assert_eq!(schemas.len(), 1, "{schemas:?}");
        let relations = conn.relations("shop").await.expect("읽어야 한다");
        let relations: Vec<&str> = relations.iter().map(|relation| &*relation.name).collect();
        assert_eq!(relations, ["orders", "recent"]);
        assert_eq!(
            conn.columns("shop", "orders")
                .await
                .expect("읽어야 한다")
                .len(),
            8
        );
        assert_eq!(
            conn.columns("shop", "recent")
                .await
                .expect("읽어야 한다")
                .len(),
            1
        );

        let indexes = conn.objects(in_orders(), ObjectGroup::Indexes).await;
        assert_eq!(indexes.expect("읽어야 한다").len(), 3);
        let details = conn.relation_details("shop", "orders").await;
        let details = details.expect("읽어야 한다").expect("있다");
        assert_eq!(details.estimated_rows, Some(1000));
        // 인덱스의 크기를 볼 권한이 없어 크기를 나눌 수 없다.
        assert_eq!(details.sizes, None);

        let target = |name| DdlTarget::Relation {
            schema: "shop",
            name,
            kind: RelationKind::Table,
        };
        assert!(matches!(conn.ddl(target("orders")).await, Ok(Ddl::Text(_))));
        assert_eq!(
            conn.ddl(target("recent")).await.expect("읽어야 한다"),
            Ddl::Unavailable(DdlGap::NoPrivilege)
        );
        let found = conn
            .find_names(NameQuery {
                text: "id",
                limit: 100,
            })
            .await
            .expect("찾아야 한다");
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(
            conn.schema_outline("shop", None)
                .await
                .expect("읽어야 한다")
                .relations
                .len(),
            2
        );
    }
}
