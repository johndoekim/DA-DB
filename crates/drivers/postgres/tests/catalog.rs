#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/links.rs"]
mod links;

use std::time::{Duration, Instant};

use common::{backend_pid, connect, observer, start_postgres, wait_until};
use dadb_core::{
    AccessMode, ColumnFill, ColumnKey, ColumnMeta, ConstraintKind, ForeignTarget, IndexKey,
    Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope, QueryError, ReferencingKey,
    RelationKind, RoutineKind, SqlDialect, TriggerEvent, TriggerTiming, TypeSlot,
    builtin_functions, builtin_types, completion_keywords, quote_identifier,
};

/// 취소한 조회가 멈추기를 기다리는 시간. 로드맵 합격 기준(1초)과 같다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);

fn names<T>(items: &[T], name: impl Fn(&T) -> &str) -> Vec<String> {
    items.iter().map(|item| name(item).to_owned()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn schemas_hide_system_schemas() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    observer
        .batch_execute(
            "CREATE SCHEMA app; CREATE SCHEMA \"Mixed Case\"; CREATE TEMP TABLE tmp (x int);",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let schemas = conn.schemas().await.unwrap();

    assert_eq!(
        names(&schemas, |s| &s.name),
        ["Mixed Case", "app", "public"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn relations_list_kinds_and_hide_partitions() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA app;
             CREATE TABLE app.t (id int);
             CREATE INDEX t_id ON app.t (id);
             CREATE SEQUENCE app.seq;
             CREATE TABLE app.p (d date) PARTITION BY RANGE (d);
             CREATE TABLE app.p_2026 PARTITION OF app.p FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
             CREATE VIEW app.v AS SELECT 1 AS x;
             CREATE MATERIALIZED VIEW app.m AS SELECT 1 AS x;
             CREATE FOREIGN DATA WRAPPER w;
             CREATE SERVER s FOREIGN DATA WRAPPER w;
             CREATE FOREIGN TABLE app.f (x int) SERVER s;",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let relations = conn.relations("app").await.unwrap();

    let listed: Vec<(&str, RelationKind)> = relations
        .iter()
        .map(|relation| (&*relation.name, relation.kind))
        .collect();
    assert_eq!(
        listed,
        [
            ("f", RelationKind::ForeignTable),
            ("m", RelationKind::MaterializedView),
            ("p", RelationKind::PartitionedTable),
            ("t", RelationKind::Table),
            ("v", RelationKind::View),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn columns_follow_definition_order() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA app;
             CREATE TABLE app.c (b text NOT NULL, a int, x varchar(255), d timestamptz, PRIMARY KEY (a, b));
             ALTER TABLE app.c DROP COLUMN x;",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let columns = conn.columns("app", "c").await.unwrap();

    let column = |name: &str, type_name: &str, nullability, key| ColumnMeta {
        name: name.into(),
        type_name: type_name.into(),
        nullability,
        key,
        fill: ColumnFill::Client,
    };
    assert_eq!(
        columns,
        [
            column("b", "text", Nullability::NotNull, ColumnKey::Primary),
            column("a", "integer", Nullability::NotNull, ColumnKey::Primary),
            column(
                "d",
                "timestamp with time zone",
                Nullability::Nullable,
                ColumnKey::Plain
            ),
        ]
    );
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

/// 참조하는 외래 키(#158): 다른 스키마, 차례가 다른 여러 열, 자기 참조. 파티션의 외래 키는 부모 하나로 보인다.
#[tokio::test(flavor = "multi_thread")]
async fn referencing_keys_are_found() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA app;
             CREATE TABLE parent (b int, a int, boss int REFERENCES parent (a), PRIMARY KEY (a, b), UNIQUE (a));
             CREATE TABLE app.child (y int, x int, FOREIGN KEY (x, y) REFERENCES parent (a, b));
             CREATE TABLE app.events (at int, p int REFERENCES parent (a)) PARTITION BY RANGE (at);
             CREATE TABLE app.events_1 PARTITION OF app.events FOR VALUES FROM (0) TO (10);
             CREATE TABLE app.events_2 PARTITION OF app.events FOR VALUES FROM (10) TO (20);
             CREATE TABLE lone (id int PRIMARY KEY);",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    assert_eq!(
        conn.referencing_keys("public", "parent").await.unwrap(),
        [
            referencing("app", "child", &["x", "y"], &["a", "b"]),
            referencing("app", "events", &["p"], &["a"]),
            referencing("public", "parent", &["boss"], &["a"]),
        ]
    );
    assert_eq!(conn.referencing_keys("public", "lone").await.unwrap(), []);
    assert_eq!(conn.referencing_keys("public", "nope").await.unwrap(), []);
}

/// 외래 키로 이어진 행을 여는 문장(#158)이 행을 찾는다. 따옴표와 백슬래시, 소수, 시간대가 있는 시각, UUID, `char(n)`,
/// 실수, 바이트가 든 키다.
#[tokio::test(flavor = "multi_thread")]
async fn linked_rows_open() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;
    let key = "code text, num numeric(10, 2), at timestamptz, id uuid, kind char(4), rate real, raw bytea";
    let columns = "code, num, at, id, kind, rate, raw";
    let row = r"'O''Neil \ 한글', 1.50, '2026-12-26 10:00:00.123456+09',
        '0f8fad5b-d9cb-469f-a165-70867728950e', 'a', 0.1, '\x00ff'";
    observer(&config)
        .await
        .batch_execute(&format!(
            "CREATE SCHEMA app;
             CREATE TABLE app.\"주문\" (no int, {key}, PRIMARY KEY ({columns}));
             CREATE TABLE item (no int, {key}, FOREIGN KEY ({columns}) REFERENCES app.\"주문\");
             INSERT INTO app.\"주문\" VALUES (1, {row}), (2, 'x', 1, now(), gen_random_uuid(), 'b', 1, '');
             INSERT INTO item VALUES (11, {row}), (12, {row}), (13, NULL, NULL, NULL, NULL, NULL, NULL, NULL);"
        ))
        .await
        .unwrap();

    let conn = conn.as_mut();
    let pg = SqlDialect::Postgres;
    assert_eq!(
        links::linked_rows(conn, pg, "SELECT * FROM item ORDER BY no", 1).await,
        ["→ 주문: 1"]
    );
    assert_eq!(
        links::linked_rows(conn, pg, "SELECT * FROM app.\"주문\" ORDER BY no", 0).await,
        ["← item: 11, 12"]
    );
}

/// 서버가 값을 정하는 열(#157)은 자동 번호와 생성 열이다. 기본값 식이 있는 열(`serial`도)은 값을 줄 수 있다.
#[tokio::test(flavor = "multi_thread")]
async fn server_filled_columns_are_told_apart() {
    use ColumnFill::{Client, Server};
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE TABLE filled (
                 always int GENERATED ALWAYS AS IDENTITY,
                 by_default int GENERATED BY DEFAULT AS IDENTITY,
                 twice int GENERATED ALWAYS AS (plain * 2) STORED,
                 numbered serial,
                 made timestamptz DEFAULT now(),
                 plain int);",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let columns = conn.columns("public", "filled").await.unwrap();

    let fills: Vec<_> = columns.iter().map(|c| (&*c.name, c.fill)).collect();
    assert_eq!(
        fills,
        [
            ("always", Server),
            ("by_default", Server),
            ("twice", Server),
            ("numbered", Client),
            ("made", Client),
            ("plain", Client),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn names_arrive_unquoted() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA \"Mixed Case\";
             CREATE TABLE \"Mixed Case\".\"a\"\"b\" (x int);
             CREATE TABLE \"Mixed Case\".\"한글\" (x int);",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let relations = conn.relations("Mixed Case").await.unwrap();

    assert_eq!(names(&relations, |r| &r.name), ["a\"b", "한글"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_objects_are_empty() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    assert_eq!(conn.relations("nope").await.unwrap(), []);
    assert_eq!(conn.columns("public", "nope").await.unwrap(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn catalog_works_on_read_only_connection() {
    let (_pg, mut config) = start_postgres().await;
    config.access = AccessMode::ReadOnly;
    let mut conn = connect(&config).await;

    let schemas = conn.schemas().await.unwrap();

    assert_eq!(names(&schemas, |s| &s.name), ["public"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn schemas_query_can_be_cancelled() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();
    // 조회가 pg_namespace를 읽으려다 잠금을 기다리게 한다. 관찰용 연결이 트랜잭션을 연 채로 둔다.
    observer
        .batch_execute("BEGIN; LOCK TABLE pg_catalog.pg_namespace IN ACCESS EXCLUSIVE MODE;")
        .await
        .expect("pg_namespace를 잠글 수 있어야 한다");

    let canceller = async {
        wait_until(
            &observer,
            pid,
            |a| a.and_then(|a| a.wait_event.as_deref()) == Some("relation"),
            Duration::from_secs(5),
        )
        .await
        .expect("조회가 잠금을 기다려야 한다");
        let start = Instant::now();
        cancel.cancel().await.expect("취소 요청을 보내야 한다");
        start
    };
    let (result, start) = tokio::join!(conn.schemas(), canceller);

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    assert!(start.elapsed() < CANCEL_LIMIT, "{:?}", start.elapsed());
    observer.batch_execute("ROLLBACK").await.unwrap();
    cancel.reset();
    let schemas = conn.schemas().await.unwrap();
    assert_eq!(names(&schemas, |s| &s.name), ["public"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn quote_identifier_agrees_with_server() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let extra = [
        "users", "Users", "my table", "a\"b", "한글", "_x", "x1", "1x", "a$b", "",
    ];
    let mut names: Vec<(String, String, Option<String>)> = observer
        .query(
            "SELECT word, quote_ident(word), catcode::text FROM pg_get_keywords()",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), Some(row.get(2))))
        .collect();
    let extra: Vec<String> = extra.iter().map(|name| (*name).to_owned()).collect();
    for row in observer
        .query(
            "SELECT n, quote_ident(n) FROM unnest($1::text[]) AS n",
            &[&extra],
        )
        .await
        .unwrap()
    {
        names.push((row.get(0), row.get(1), None));
    }

    // 키워드 목록은 다른 버전에서 예약어가 된 단어를 더해 넉넉하게 둘 수 있다. 그런 단어는 이 서버에서
    // 비예약어(`U`)라 서버는 감싸지 않는다. 그 밖에는 서버 결과와 글자까지 같아야 한다.
    for (name, server, catcode) in &names {
        let ours = quote_identifier(name, SqlDialect::Postgres);
        if server != name {
            assert_eq!(
                &*ours, server,
                "서버가 감싸는 이름은 우리도 같게 감싼다: {name:?}"
            );
        } else if ours != name.as_str() {
            assert_eq!(
                catcode.as_deref(),
                Some("U"),
                "우리만 감싸는 이름은 비예약어 키워드뿐이다: {name:?}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn completion_keywords_cover_server() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let ours = completion_keywords(SqlDialect::Postgres);
    let missing: Vec<String> = observer
        .query("SELECT upper(word) FROM pg_get_keywords() ORDER BY 1", &[])
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<_, String>(0))
        .filter(|word| ours.binary_search(&word.as_str()).is_err())
        .collect();
    assert!(
        missing.is_empty(),
        "자동완성 키워드 목록에 서버 키워드가 빠졌다: {missing:?}"
    );
}

/// 자동완성 내장 함수는 `pg_catalog`에 그 이름과 종류로 있고, 내장 타입은 그 자리(열 타입, `::`)에서 쓸 수
/// 있다(#84). 열 정의에만 내는 타입(`SERIAL`)은 `::`가 받지 않는다. `pg_proc`에 없는 문법 함수(13의 `EXTRACT` 등)는
/// 불러 본다.
#[tokio::test(flavor = "multi_thread")]
async fn builtin_functions_and_types_exist() {
    use dadb_core::FunctionKind;

    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let kinds: std::collections::HashMap<String, String> = observer
        .query(
            "SELECT upper(proname), string_agg(DISTINCT prokind::text, '') FROM pg_proc \
             WHERE pronamespace = 'pg_catalog'::regnamespace GROUP BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let syntax = [
        ("COALESCE", "coalesce(1, 2)"),
        ("EXTRACT", "extract(year FROM now())"),
        ("GREATEST", "greatest(1, 2)"),
        ("LEAST", "least(1, 2)"),
        ("NULLIF", "nullif(1, 2)"),
        ("TRIM", "trim(' a ')"),
    ];
    let mut broken = Vec::new();
    for function in builtin_functions(SqlDialect::Postgres) {
        let letter = match function.kind {
            FunctionKind::Scalar => 'f',
            FunctionKind::Aggregate => 'a',
            FunctionKind::Window => 'w',
        };
        match kinds.get(function.name) {
            Some(found) if found.contains(letter) => {}
            Some(found) => broken.push(format!("{}: 종류 {found}", function.name)),
            None => match syntax.iter().find(|(name, _)| *name == function.name) {
                Some((_, call)) => {
                    if let Err(err) = observer.query(&format!("SELECT {call}"), &[]).await {
                        broken.push(format!("{}: {err}", function.name));
                    }
                }
                None => broken.push(format!("{}: pg_proc에 없다", function.name)),
            },
        }
    }
    for name in builtin_types(SqlDialect::Postgres, TypeSlot::Column) {
        let sql = format!("CREATE TEMP TABLE type_t (c {name}); DROP TABLE type_t");
        if let Err(err) = observer.batch_execute(&sql).await {
            broken.push(format!("{name}: {err}"));
        }
    }
    let conversion: Vec<&str> = builtin_types(SqlDialect::Postgres, TypeSlot::Conversion).collect();
    for name in &conversion {
        if let Err(err) = observer
            .batch_execute(&format!("SELECT NULL::{name}"))
            .await
        {
            broken.push(format!("::{name}: {err}"));
        }
    }
    for name in builtin_types(SqlDialect::Postgres, TypeSlot::Column) {
        if !conversion.contains(&name)
            && observer
                .batch_execute(&format!("SELECT NULL::{name}"))
                .await
                .is_ok()
        {
            broken.push(format!("::{name}: 받는데 열 정의에만 낸다"));
        }
    }
    assert!(broken.is_empty(), "서버에 없는 내장 이름: {broken:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn search_path_defaults_to_public() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let path = names(&conn.search_path().await.unwrap(), |schema| &schema.name);

    assert_eq!(path, ["public"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn search_path_follows_set_and_skips_missing() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute("CREATE SCHEMA app")
        .await
        .unwrap();
    let mut conn = connect(&config).await;
    drop(
        conn.execute("SET search_path = app, nope, public")
            .await
            .unwrap(),
    );

    let path = names(&conn.search_path().await.unwrap(), |schema| &schema.name);

    assert_eq!(path, ["app", "public"]);
}

fn routine(name: &str, kind: RoutineKind, arguments: &str) -> ObjectInfo {
    ObjectInfo {
        name: Some(name.into()),
        detail: ObjectDetail::Routine {
            kind,
            arguments: arguments.into(),
        },
    }
}

fn sequence(name: &str) -> ObjectInfo {
    ObjectInfo {
        name: Some(name.into()),
        detail: ObjectDetail::Sequence,
    }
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

fn constraint(name: &str, kind: ConstraintKind, columns: &[&str]) -> ObjectInfo {
    ObjectInfo {
        name: Some(name.into()),
        detail: ObjectDetail::Constraint {
            kind,
            columns: texts(columns),
        },
    }
}

fn trigger(name: &str, timing: TriggerTiming, events: &[TriggerEvent]) -> ObjectInfo {
    ObjectInfo {
        name: Some(name.into()),
        detail: ObjectDetail::Trigger {
            timing,
            events: events.into(),
        },
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn schema_objects_list_routines_and_sequences() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA app;
             CREATE FUNCTION app.touch(a integer) RETURNS integer LANGUAGE sql AS 'SELECT a';
             CREATE FUNCTION app.touch(a text, b integer) RETURNS text LANGUAGE sql AS 'SELECT a';
             CREATE FUNCTION app.\"한글\"() RETURNS integer LANGUAGE sql AS 'SELECT 1';
             CREATE AGGREGATE app.total(integer) (SFUNC = int4pl, STYPE = integer);
             CREATE PROCEDURE app.reset(n integer) LANGUAGE sql AS 'SELECT 1';
             CREATE SEQUENCE app.seq;
             CREATE SEQUENCE app.\"a\"\"b\";
             CREATE TABLE app.t (id serial PRIMARY KEY);",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;
    let app = ObjectScope::Schema("app");

    let functions = conn.objects(app, ObjectGroup::Functions).await.unwrap();
    let procedures = conn.objects(app, ObjectGroup::Procedures).await.unwrap();
    let sequences = conn.objects(app, ObjectGroup::Sequences).await.unwrap();

    assert_eq!(
        functions,
        [
            routine("total", RoutineKind::Aggregate, "integer"),
            routine("touch", RoutineKind::Function, "a integer"),
            routine("touch", RoutineKind::Function, "a text, b integer"),
            routine("한글", RoutineKind::Function, ""),
        ]
    );
    assert_eq!(
        procedures,
        [routine("reset", RoutineKind::Procedure, "IN n integer")]
    );
    assert_eq!(
        sequences,
        [sequence("a\"b"), sequence("seq"), sequence("t_id_seq")]
    );
}

/// 관계 묶음 테스트의 준비: 테이블 둘(외래 키로 잇는다), 뷰, 구체화 뷰.
const RELATION_SEED: &str = "CREATE SCHEMA app;
     CREATE TABLE app.parent (a int, b int, PRIMARY KEY (a, b));
     CREATE TABLE app.child (
         id int PRIMARY KEY,
         code text UNIQUE,
         pa int,
         pb int,
         qty int CHECK (qty > 0),
         CONSTRAINT child_parent_fk FOREIGN KEY (pb, pa) REFERENCES app.parent (b, a),
         CONSTRAINT child_pa_excl EXCLUDE USING btree (pa WITH =)
     );
     CREATE INDEX child_lower_code ON app.child (lower(code));
     CREATE INDEX child_partial ON app.child (qty) WHERE qty > 10;
     CREATE INDEX child_multi ON app.child (pa, pb) INCLUDE (qty);
     CREATE FUNCTION app.noop() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NEW; END';
     CREATE TRIGGER child_before BEFORE INSERT OR UPDATE ON app.child
         FOR EACH ROW EXECUTE FUNCTION app.noop();
     CREATE TRIGGER child_after AFTER DELETE OR TRUNCATE ON app.child
         FOR EACH STATEMENT EXECUTE FUNCTION app.noop();
     CREATE VIEW app.v AS SELECT id FROM app.child;
     CREATE TRIGGER v_instead INSTEAD OF INSERT ON app.v
         FOR EACH ROW EXECUTE FUNCTION app.noop();
     CREATE MATERIALIZED VIEW app.m AS SELECT id FROM app.child;
     CREATE UNIQUE INDEX m_id ON app.m (id);";

fn app_relation(relation: &str) -> ObjectScope<'_> {
    ObjectScope::Relation {
        schema: "app",
        relation,
    }
}

/// 제약은 적은 열 순서(여러 열 외래 키의 대상 열 포함), 인덱스는 키 열만(식 인덱스는 식, `INCLUDE` 열은 뺀다)이다.
#[tokio::test(flavor = "multi_thread")]
async fn table_objects_list_constraints_indexes_and_triggers() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(RELATION_SEED)
        .await
        .unwrap();
    let mut conn = connect(&config).await;
    let child = app_relation("child");

    let constraints = conn.objects(child, ObjectGroup::Constraints).await.unwrap();
    let indexes = conn.objects(child, ObjectGroup::Indexes).await.unwrap();
    let triggers = conn.objects(child, ObjectGroup::Triggers).await.unwrap();

    assert_eq!(
        constraints,
        [
            constraint("child_code_key", ConstraintKind::Unique, &["code"]),
            constraint("child_pa_excl", ConstraintKind::Exclusion, &["pa"]),
            constraint(
                "child_parent_fk",
                ConstraintKind::ForeignKey(ForeignTarget {
                    schema: "app".into(),
                    relation: "parent".into(),
                    columns: texts(&["b", "a"]),
                }),
                &["pb", "pa"],
            ),
            constraint("child_pkey", ConstraintKind::PrimaryKey, &["id"]),
            constraint("child_qty_check", ConstraintKind::Check, &["qty"]),
        ]
    );
    assert_eq!(
        indexes,
        [
            index("child_code_key", IndexKey::Unique, &["code"]),
            index("child_lower_code", IndexKey::Plain, &["lower(code)"]),
            index("child_multi", IndexKey::Plain, &["pa", "pb"]),
            index("child_pa_excl", IndexKey::Plain, &["pa"]),
            index("child_partial", IndexKey::Plain, &["qty"]),
            index("child_pkey", IndexKey::Primary, &["id"]),
        ]
    );
    assert_eq!(
        triggers,
        [
            trigger(
                "child_after",
                TriggerTiming::After,
                &[TriggerEvent::Delete, TriggerEvent::Truncate]
            ),
            trigger(
                "child_before",
                TriggerTiming::Before,
                &[TriggerEvent::Insert, TriggerEvent::Update]
            ),
        ]
    );
}

/// 외래 키가 대상 관계에 만든 내부 트리거는 보이지 않는다. 뷰의 `INSTEAD OF` 트리거와 구체화 뷰의 인덱스가 보인다.
#[tokio::test(flavor = "multi_thread")]
async fn internal_triggers_hide_and_views_show_their_objects() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(RELATION_SEED)
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    assert_eq!(
        conn.objects(app_relation("parent"), ObjectGroup::Triggers)
            .await
            .unwrap(),
        []
    );
    assert_eq!(
        conn.objects(app_relation("v"), ObjectGroup::Triggers)
            .await
            .unwrap(),
        [trigger(
            "v_instead",
            TriggerTiming::InsteadOf,
            &[TriggerEvent::Insert]
        )]
    );
    assert_eq!(
        conn.objects(app_relation("m"), ObjectGroup::Indexes)
            .await
            .unwrap(),
        [index("m_id", IndexKey::Unique, &["id"])]
    );
}

/// 파티션 테이블을 가리키는 외래 키는 하나다. 서버가 대상 파티션마다 더 만드는 자식 제약(`conparentid`)은
/// 보이지 않는다. 파티션 테이블 자신의 제약도 하나씩이다.
#[tokio::test(flavor = "multi_thread")]
async fn foreign_key_to_partitioned_table_is_listed_once() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA app;
             CREATE TABLE app.events (id int, at date, PRIMARY KEY (id, at)) PARTITION BY RANGE (at);
             CREATE TABLE app.events_2025 PARTITION OF app.events
                 FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');
             CREATE TABLE app.events_2026 PARTITION OF app.events
                 FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
             CREATE TABLE app.orders (
                 id int PRIMARY KEY,
                 ev int,
                 ev_at date,
                 CONSTRAINT orders_ev FOREIGN KEY (ev, ev_at) REFERENCES app.events (id, at)
             );",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    assert_eq!(
        conn.objects(app_relation("orders"), ObjectGroup::Constraints)
            .await
            .unwrap(),
        [
            constraint(
                "orders_ev",
                ConstraintKind::ForeignKey(ForeignTarget {
                    schema: "app".into(),
                    relation: "events".into(),
                    columns: texts(&["id", "at"]),
                }),
                &["ev", "ev_at"],
            ),
            constraint("orders_pkey", ConstraintKind::PrimaryKey, &["id"]),
        ]
    );
    assert_eq!(
        conn.objects(app_relation("events"), ObjectGroup::Constraints)
            .await
            .unwrap(),
        [constraint(
            "events_pkey",
            ConstraintKind::PrimaryKey,
            &["id", "at"]
        )]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn object_names_arrive_unquoted_and_missing_places_are_empty() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA \"Mixed Case\";
             CREATE TABLE \"Mixed Case\".\"한 글\" (\"Id\" int CONSTRAINT \"pk\"\"x\" PRIMARY KEY);",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;
    let table = ObjectScope::Relation {
        schema: "Mixed Case",
        relation: "한 글",
    };

    assert_eq!(
        conn.objects(table, ObjectGroup::Constraints).await.unwrap(),
        [constraint("pk\"x", ConstraintKind::PrimaryKey, &["Id"])]
    );
    // 인덱스 열도 제약 열처럼 따옴표 없는 원래 이름이다(`pg_get_indexdef`는 열 이름에 따옴표를 붙인다).
    assert_eq!(
        conn.objects(table, ObjectGroup::Indexes).await.unwrap(),
        [index("pk\"x", IndexKey::Primary, &["Id"])]
    );
    let missing_schema = ObjectScope::Schema("nope");
    let missing_relation = ObjectScope::Relation {
        schema: "public",
        relation: "nope",
    };
    for group in [
        ObjectGroup::Functions,
        ObjectGroup::Procedures,
        ObjectGroup::Sequences,
    ] {
        assert_eq!(conn.objects(missing_schema, group).await.unwrap(), []);
    }
    for group in [
        ObjectGroup::Constraints,
        ObjectGroup::Indexes,
        ObjectGroup::Triggers,
    ] {
        assert_eq!(conn.objects(missing_relation, group).await.unwrap(), []);
    }
}
