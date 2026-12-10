//! DDL과 관계 정보(#69). 객체를 만들고 DDL을 읽은 뒤, 지우고 그 DDL을 다시 실행해 카탈로그와 DDL이 그대로인지
//! 본다(되돌려 확인).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{connect, observer, start_postgres};
use dadb_core::{
    ColumnSource, Connection, Ddl, DdlGap, DdlTarget, GroupParent, IdentityKind, NameScope,
    ObjectGroup, ObjectScope, RelationKind, SqlDialect, statements_to_run,
};

/// 스키마 `d`의 모든 것을 서버 함수로 적는다. 드라이버가 만든 DDL과 상관없이, 되살린 객체가 처음과 같은지 본다
/// (DDL이 빠뜨린 것은 DDL끼리 견주어서는 드러나지 않는다).
const SERVER_SNAPSHOT_SQL: &str = "SELECT x FROM (
    SELECT 'rel ' || c.oid::regclass || ' ' || c.relkind::text || ' ' || c.relpersistence::text || ' '
           || coalesce(c.reloptions::text, '') || ' ' || coalesce(am.amname::text, '') || ' '
           || coalesce(pg_get_partkeydef(c.oid), '') || ' '
           || coalesce(pg_get_expr(c.relpartbound, c.oid), '') || ' '
           || CASE WHEN c.relkind IN ('v', 'm') THEN pg_get_viewdef(c.oid) ELSE '' END || ' '
           || c.relispopulated AS x
      FROM pg_class c LEFT JOIN pg_am am ON am.oid = c.relam
     WHERE c.relnamespace = 'd'::regnamespace
    UNION ALL
    SELECT 'inh ' || i.inhrelid::regclass || ' ' || i.inhparent::regclass || ' ' || i.inhseqno
      FROM pg_inherits i JOIN pg_class c ON c.oid = i.inhrelid
     WHERE c.relnamespace = 'd'::regnamespace
    UNION ALL
    SELECT 'col ' || a.attrelid::regclass || '.' || a.attname || ' ' || a.attnum || ' '
           || format_type(a.atttypid, a.atttypmod) || ' ' || a.attnotnull || ' ['
           || a.attidentity::text || a.attgenerated::text || '] ' || a.attcollation::regcollation || ' '
           || coalesce(pg_get_expr(ad.adbin, ad.adrelid), '') || ' ' || a.attislocal || ' '
           || coalesce(a.attfdwoptions::text, '')
      FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid
      LEFT JOIN pg_attrdef ad ON ad.adrelid = a.attrelid AND ad.adnum = a.attnum
     WHERE c.relnamespace = 'd'::regnamespace AND a.attnum > 0 AND NOT a.attisdropped
    UNION ALL
    SELECT 'con ' || con.conrelid::regclass || ' ' || con.conname || ' '
           || pg_get_constraintdef(con.oid) || ' ' || con.conislocal
      FROM pg_constraint con WHERE con.connamespace = 'd'::regnamespace
    UNION ALL
    SELECT 'idx ' || pg_get_indexdef(i.indexrelid) || ' ' || i.indisvalid
      FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
     WHERE c.relnamespace = 'd'::regnamespace
    UNION ALL
    SELECT 'tg ' || pg_get_triggerdef(t.oid)
      FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid
     WHERE c.relnamespace = 'd'::regnamespace AND NOT t.tgisinternal
    UNION ALL
    SELECT 'ft ' || ft.ftrelid::regclass || ' ' || ft.ftserver || ' ' || coalesce(ft.ftoptions::text, '')
      FROM pg_foreign_table ft JOIN pg_class c ON c.oid = ft.ftrelid
     WHERE c.relnamespace = 'd'::regnamespace
    UNION ALL
    SELECT 'seq ' || s.seqrelid::regclass || ' ' || s.seqtypid::regtype || ' ' || s.seqstart || ' '
           || s.seqincrement || ' ' || s.seqmin || ' ' || s.seqmax || ' ' || s.seqcache || ' '
           || s.seqcycle
      FROM pg_sequence s JOIN pg_class c ON c.oid = s.seqrelid
     WHERE c.relnamespace = 'd'::regnamespace
    UNION ALL
    SELECT 'dep ' || pg_describe_object(dp.classid, dp.objid, dp.objsubid) || ' -> '
           || pg_describe_object(dp.refclassid, dp.refobjid, dp.refobjsubid) || ' ' || dp.deptype::text
      FROM pg_depend dp JOIN pg_class c ON c.oid = dp.objid
     WHERE dp.classid = 'pg_class'::regclass AND c.relkind = 'S' AND dp.deptype IN ('a', 'i')
       AND c.relnamespace = 'd'::regnamespace
    UNION ALL
    SELECT 'fn ' || p.oid::regprocedure || ' ' || pg_get_functiondef(p.oid)
      FROM pg_proc p WHERE p.pronamespace = 'd'::regnamespace AND p.prokind <> 'a'
    UNION ALL
    SELECT 'cmt ' || pg_describe_object(ds.classoid, ds.objoid, ds.objsubid) || ' = ' || ds.description
      FROM pg_description ds WHERE ds.objoid >= 16384
) s ORDER BY x";

async fn server_snapshot(observer: &tokio_postgres::Client) -> Vec<String> {
    observer
        .query(SERVER_SNAPSHOT_SQL, &[])
        .await
        .expect("서버 카탈로그를 읽는다")
        .iter()
        .map(|row| row.get(0))
        .collect()
}

/// 트리가 보는 스키마 `d`: 관계, 열, 관계의 묶음, 스키마의 묶음.
async fn tree_snapshot(conn: &mut dyn Connection) -> Vec<String> {
    let mut seen = Vec::new();
    for relation in conn.relations("d").await.expect("관계 목록") {
        let columns = conn.columns("d", &relation.name).await.expect("관계의 열");
        seen.push(format!("{relation:?} {columns:?}"));
        for group in conn.object_groups(GroupParent::Relation(relation.kind)) {
            let scope = ObjectScope::Relation {
                schema: "d",
                relation: &relation.name,
            };
            let objects = conn.objects(scope, *group).await.expect("관계의 묶음");
            seen.push(format!("{} {group:?} {objects:?}", relation.name));
        }
    }
    for group in conn.object_groups(GroupParent::Schema) {
        let objects = conn
            .objects(ObjectScope::Schema("d"), *group)
            .await
            .expect("스키마의 묶음");
        seen.push(format!("{group:?} {objects:?}"));
    }
    seen
}

fn text(ddl: Ddl) -> String {
    match ddl {
        Ddl::Text(text) => text,
        other => panic!("DDL 글이 와야 한다: {other:?}"),
    }
}

/// DDL을 읽고, `drop`으로 지운 뒤 그 DDL을 에디터의 문장 나누기(#22)대로 실행한다. 다시 읽은 DDL, 트리, 서버
/// 카탈로그가 처음과 같아야 한다. 읽은 DDL을 돌려준다.
async fn round_trip(
    conn: &mut dyn Connection,
    observer: &tokio_postgres::Client,
    target: DdlTarget<'_>,
    drop: &str,
) -> String {
    let ddl = text(conn.ddl(target).await.expect("DDL을 읽는다"));
    let tree = tree_snapshot(conn).await;
    let server = server_snapshot(observer).await;

    observer.batch_execute(drop).await.expect("객체를 지운다");
    for range in statements_to_run(&ddl, 0..ddl.len(), SqlDialect::Postgres) {
        let sql = &ddl[range];
        observer
            .batch_execute(sql)
            .await
            .unwrap_or_else(|err| panic!("{sql}\n{err:?}"));
    }

    let again = conn.ddl(target).await.expect("DDL을 다시 읽는다");
    assert_eq!(text(again), ddl, "다시 읽은 DDL");
    assert_eq!(tree_snapshot(conn).await, tree, "트리:\n{ddl}");
    assert_eq!(
        server_snapshot(observer).await,
        server,
        "서버 카탈로그:\n{ddl}"
    );
    ddl
}

fn relation(name: &str, kind: RelationKind) -> DdlTarget<'_> {
    DdlTarget::Relation {
        schema: "d",
        name,
        kind,
    }
}

fn in_schema<'a>(group: ObjectGroup, name: &'a str, arguments: Option<&'a str>) -> DdlTarget<'a> {
    DdlTarget::Object {
        scope: ObjectScope::Schema("d"),
        group,
        name,
        arguments,
    }
}

fn in_relation<'a>(relation: &'a str, group: ObjectGroup, name: &'a str) -> DdlTarget<'a> {
    DdlTarget::Object {
        scope: ObjectScope::Relation {
            schema: "d",
            relation,
        },
        group,
        name,
        arguments: None,
    }
}

const TABLE_SEED: &str = r#"CREATE SCHEMA d;
    CREATE FUNCTION d.touch() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RETURN NEW; END$$;
    CREATE TABLE d.customers (id bigint PRIMARY KEY, email text UNIQUE);
    CREATE TABLE d.orders (
        id bigint GENERATED BY DEFAULT AS IDENTITY (START WITH 1000 INCREMENT BY 10 CYCLE),
        customer_id bigint NOT NULL REFERENCES d.customers (id) ON DELETE CASCADE,
        price numeric(10,2) NOT NULL DEFAULT 0 CHECK (price >= 0),
        qty integer NOT NULL DEFAULT 1,
        total numeric GENERATED ALWAYS AS (price * qty) STORED,
        half numeric GENERATED ALWAYS AS (price / 2) VIRTUAL,
        during tsrange,
        note text COLLATE "C",
        CONSTRAINT orders_pkey PRIMARY KEY (id),
        CONSTRAINT orders_customer_note UNIQUE (customer_id, note),
        CONSTRAINT orders_no_overlap EXCLUDE USING gist (during WITH &&)
    ) WITH (fillfactor = 70);
    ALTER TABLE d.orders ADD CONSTRAINT orders_note_short CHECK (length(note) < 100) NOT VALID;
    CREATE INDEX orders_lower_note ON d.orders (lower(note)) WHERE note IS NOT NULL;
    CREATE TRIGGER orders_touch BEFORE UPDATE ON d.orders FOR EACH ROW
        WHEN (OLD.price IS DISTINCT FROM NEW.price) EXECUTE FUNCTION d.touch();
    COMMENT ON TABLE d.orders IS 'it''s orders \ here';
    COMMENT ON COLUMN d.orders.note IS '메모';
    COMMENT ON INDEX d.orders_lower_note IS 'lower';
    COMMENT ON CONSTRAINT orders_no_overlap ON d.orders IS 'no overlap';
    COMMENT ON TRIGGER orders_touch ON d.orders IS 'touch';
    CREATE UNLOGGED TABLE d."Mixed Case" (
        "Id" integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        "select" text
    );
    ALTER SEQUENCE d."Mixed Case_Id_seq" RENAME TO mixed_id;
    CREATE TABLE d.base (id integer NOT NULL, name text, CHECK (id > 0));
    CREATE TABLE d.child (name text DEFAULT 'x', extra text) INHERITS (d.base);
    CREATE TABLE d.events (
        id bigint NOT NULL,
        at date NOT NULL,
        kind text NOT NULL,
        PRIMARY KEY (id, at, kind)
    ) PARTITION BY RANGE (at);
    CREATE TABLE d.events_2024 PARTITION OF d.events
        FOR VALUES FROM ('2024-01-01') TO ('2025-01-01') PARTITION BY LIST (kind);
    CREATE TABLE d.events_2024_a PARTITION OF d.events_2024 FOR VALUES IN ('a');
    CREATE TABLE d.events_2024_rest PARTITION OF d.events_2024 DEFAULT;
    CREATE UNLOGGED TABLE d.events_rest PARTITION OF d.events DEFAULT WITH (fillfactor = 60);
    CREATE INDEX events_kind ON d.events (kind);
    CREATE EXTENSION postgres_fdw;
    CREATE SERVER remote FOREIGN DATA WRAPPER postgres_fdw OPTIONS (host 'localhost', dbname 'postgres');
    CREATE FOREIGN TABLE d.remote_items (
        id integer OPTIONS (column_name 'item_id') NOT NULL,
        label text COLLATE "C",
        CHECK (id > 0)
    ) SERVER remote OPTIONS (schema_name 'public', table_name 'items');"#;

/// 테이블(제약 다섯 종류, 식·부분 인덱스, 트리거, 주석, identity와 그 시퀀스 옵션·이름, 생성 열, 정렬, 저장 옵션)과
/// 따옴표가 필요한 이름을 되돌려 확인한다(수행계획서 4절).
#[tokio::test(flavor = "multi_thread")]
async fn tables_round_trip() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    observer.batch_execute(TABLE_SEED).await.unwrap();
    let mut conn = connect(&config).await;
    let conn = &mut *conn;

    let orders = round_trip(
        conn,
        &observer,
        relation("orders", RelationKind::Table),
        "DROP TABLE d.orders",
    )
    .await;
    // 제약은 기본 키, 고유, 배제, 검사, 외래 키 순이다. 검증하지 않은 제약은 테이블 뒤에 붙인다. 제약이 만든
    // 인덱스는 따로 적지 않는다.
    assert_eq!(
        orders,
        "CREATE TABLE d.orders (\n    \
         id bigint GENERATED BY DEFAULT AS IDENTITY (START WITH 1000 INCREMENT BY 10 CYCLE) NOT NULL,\n    \
         customer_id bigint NOT NULL,\n    \
         price numeric(10,2) DEFAULT 0 NOT NULL,\n    \
         qty integer DEFAULT 1 NOT NULL,\n    \
         total numeric GENERATED ALWAYS AS (price * qty::numeric) STORED,\n    \
         half numeric GENERATED ALWAYS AS (price / 2::numeric) VIRTUAL,\n    \
         during tsrange,\n    \
         note text COLLATE pg_catalog.\"C\",\n    \
         CONSTRAINT orders_pkey PRIMARY KEY (id),\n    \
         CONSTRAINT orders_customer_note UNIQUE (customer_id, note),\n    \
         CONSTRAINT orders_no_overlap EXCLUDE USING gist (during WITH &&),\n    \
         CONSTRAINT orders_price_check CHECK (price >= 0::numeric),\n    \
         CONSTRAINT orders_customer_id_fkey FOREIGN KEY (customer_id) \
         REFERENCES d.customers(id) ON DELETE CASCADE\n\
         )\n\
         WITH (fillfactor='70');\n\n\
         ALTER TABLE d.orders ADD CONSTRAINT orders_note_short \
         CHECK (length(note) < 100) NOT VALID;\n\n\
         COMMENT ON TABLE d.orders IS E'it''s orders \\\\ here';\n\n\
         COMMENT ON COLUMN d.orders.note IS '메모';\n\n\
         COMMENT ON CONSTRAINT orders_no_overlap ON d.orders IS 'no overlap';\n\n\
         CREATE INDEX orders_lower_note ON d.orders USING btree (lower(note)) \
         WHERE (note IS NOT NULL);\n\n\
         COMMENT ON INDEX d.orders_lower_note IS 'lower';\n\n\
         CREATE TRIGGER orders_touch BEFORE UPDATE ON d.orders FOR EACH ROW \
         WHEN ((old.price IS DISTINCT FROM new.price)) EXECUTE FUNCTION d.touch();\n\n\
         COMMENT ON TRIGGER orders_touch ON d.orders IS 'touch';"
    );

    let mixed = round_trip(
        conn,
        &observer,
        relation("Mixed Case", RelationKind::Table),
        r#"DROP TABLE d."Mixed Case""#,
    )
    .await;
    assert_eq!(
        mixed,
        "CREATE UNLOGGED TABLE d.\"Mixed Case\" (\n    \
         \"Id\" integer GENERATED ALWAYS AS IDENTITY (SEQUENCE NAME d.mixed_id) NOT NULL,\n    \
         \"select\" text,\n    \
         CONSTRAINT \"Mixed Case_pkey\" PRIMARY KEY (\"Id\")\n\
         );"
    );
}

/// 상속 테이블, 파티션 테이블(하위 파티션 포함), 외부 테이블을 되돌려 확인한다.
#[tokio::test(flavor = "multi_thread")]
async fn inherited_partitioned_and_foreign_tables_round_trip() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    observer.batch_execute(TABLE_SEED).await.unwrap();
    let mut conn = connect(&config).await;
    let conn = &mut *conn;

    // 물려받은 열과 제약은 빼고 `INHERITS`로 적는다. 양쪽에 있는 열(`name`)은 적는다.
    let child = round_trip(
        conn,
        &observer,
        relation("child", RelationKind::Table),
        "DROP TABLE d.child",
    )
    .await;
    assert_eq!(
        child,
        "CREATE TABLE d.child (\n    \
         name text DEFAULT 'x'::text,\n    \
         extra text\n\
         )\n\
         INHERITS (d.base);"
    );

    // 파티션과 하위 파티션은 부모 뒤에 차례로, 파티션 테이블의 인덱스는 파티션까지 만드는 꼴로 적는다.
    let events = round_trip(
        conn,
        &observer,
        relation("events", RelationKind::PartitionedTable),
        "DROP TABLE d.events",
    )
    .await;
    assert_eq!(
        events,
        "CREATE TABLE d.events (\n    \
         id bigint NOT NULL,\n    \
         at date NOT NULL,\n    \
         kind text NOT NULL,\n    \
         CONSTRAINT events_pkey PRIMARY KEY (id, at, kind)\n\
         )\n\
         PARTITION BY RANGE (at);\n\n\
         CREATE TABLE d.events_2024 PARTITION OF d.events \
         FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')\n\
         PARTITION BY LIST (kind);\n\n\
         CREATE UNLOGGED TABLE d.events_rest PARTITION OF d.events DEFAULT\n\
         WITH (fillfactor='60');\n\n\
         CREATE TABLE d.events_2024_a PARTITION OF d.events_2024 FOR VALUES IN ('a');\n\n\
         CREATE TABLE d.events_2024_rest PARTITION OF d.events_2024 DEFAULT;\n\n\
         CREATE INDEX events_kind ON d.events USING btree (kind);"
    );
    // 파티션 하나를 열면 부모에 붙는 꼴이다.
    assert_eq!(
        text(
            conn.ddl(relation("events_2024_a", RelationKind::Table))
                .await
                .unwrap()
        ),
        "CREATE TABLE d.events_2024_a PARTITION OF d.events_2024 FOR VALUES IN ('a');"
    );
    // 파티션 자신의 UNLOGGED와 저장 옵션도 적는다.
    assert_eq!(
        text(
            conn.ddl(relation("events_rest", RelationKind::Table))
                .await
                .unwrap()
        ),
        "CREATE UNLOGGED TABLE d.events_rest PARTITION OF d.events DEFAULT\nWITH (fillfactor='60');"
    );

    let remote = round_trip(
        conn,
        &observer,
        relation("remote_items", RelationKind::ForeignTable),
        "DROP FOREIGN TABLE d.remote_items",
    )
    .await;
    assert_eq!(
        remote,
        "CREATE FOREIGN TABLE d.remote_items (\n    \
         id integer OPTIONS (column_name 'item_id') NOT NULL,\n    \
         label text COLLATE pg_catalog.\"C\",\n    \
         CONSTRAINT remote_items_id_check CHECK (id > 0)\n\
         )\n\
         SERVER remote\n\
         OPTIONS (schema_name 'public', table_name 'items');"
    );
}

const VIEW_SEED: &str = "CREATE SCHEMA d;
    CREATE FUNCTION d.touch() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RETURN NEW; END$$;
    CREATE TABLE d.orders (id integer PRIMARY KEY, price numeric, note text);
    CREATE VIEW d.big_orders WITH (security_barrier = true) AS
        SELECT id, price FROM d.orders WHERE price > 100 WITH CASCADED CHECK OPTION;
    COMMENT ON VIEW d.big_orders IS 'big';
    COMMENT ON COLUMN d.big_orders.price IS 'price';
    CREATE VIEW d.order_notes AS SELECT id, note FROM d.orders;
    CREATE TRIGGER order_notes_insert INSTEAD OF INSERT ON d.order_notes
        FOR EACH ROW EXECUTE FUNCTION d.touch();
    CREATE MATERIALIZED VIEW d.order_totals AS
        SELECT id, sum(price) AS total FROM d.orders GROUP BY id WITH NO DATA;
    CREATE UNIQUE INDEX order_totals_id ON d.order_totals (id);
    COMMENT ON MATERIALIZED VIEW d.order_totals IS 'totals';";

/// 뷰(검사 옵션, 저장 옵션, INSTEAD OF 트리거), 구체화된 뷰(인덱스, 채우지 않음)를 되돌려 확인한다.
#[tokio::test(flavor = "multi_thread")]
async fn views_round_trip() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    observer.batch_execute(VIEW_SEED).await.unwrap();
    let mut conn = connect(&config).await;
    let conn = &mut *conn;

    let big = round_trip(
        conn,
        &observer,
        relation("big_orders", RelationKind::View),
        "DROP VIEW d.big_orders",
    )
    .await;
    assert_eq!(
        big,
        "CREATE VIEW d.big_orders WITH (security_barrier='true') AS\n \
         SELECT id,\n    price\n   FROM d.orders\n  WHERE price > 100::numeric\n  \
         WITH CASCADED CHECK OPTION;\n\n\
         COMMENT ON VIEW d.big_orders IS 'big';\n\n\
         COMMENT ON COLUMN d.big_orders.price IS 'price';"
    );

    let notes = round_trip(
        conn,
        &observer,
        relation("order_notes", RelationKind::View),
        "DROP VIEW d.order_notes",
    )
    .await;
    assert!(
        notes.ends_with(
            ";\n\nCREATE TRIGGER order_notes_insert INSTEAD OF INSERT ON d.order_notes \
             FOR EACH ROW EXECUTE FUNCTION d.touch();"
        ),
        "{notes}"
    );

    let totals = round_trip(
        conn,
        &observer,
        relation("order_totals", RelationKind::MaterializedView),
        "DROP MATERIALIZED VIEW d.order_totals",
    )
    .await;
    assert_eq!(
        totals,
        "CREATE MATERIALIZED VIEW d.order_totals AS\n \
         SELECT id,\n    sum(price) AS total\n   FROM d.orders\n  GROUP BY id\n\
         WITH NO DATA;\n\n\
         COMMENT ON MATERIALIZED VIEW d.order_totals IS 'totals';\n\n\
         CREATE UNIQUE INDEX order_totals_id ON d.order_totals USING btree (id);"
    );
}

const OBJECT_SEED: &str = "CREATE SCHEMA d;
    CREATE TABLE d.counters (n bigint, m integer GENERATED ALWAYS AS IDENTITY);
    CREATE SEQUENCE d.q AS integer START WITH 5 INCREMENT BY 2 MINVALUE 1 MAXVALUE 1000
        CACHE 3 CYCLE OWNED BY d.counters.n;
    COMMENT ON SEQUENCE d.q IS 'q';
    CREATE FUNCTION d.f(a integer) RETURNS integer LANGUAGE sql IMMUTABLE AS 'SELECT a + 1';
    CREATE FUNCTION d.f(a text) RETURNS text LANGUAGE sql AS $$SELECT a || '!'$$;
    COMMENT ON FUNCTION d.f(integer) IS 'int';
    CREATE PROCEDURE d.reset(n integer) LANGUAGE sql AS 'SELECT 1';
    CREATE AGGREGATE d.total(integer) (SFUNC = int4pl, STYPE = integer);
    CREATE FUNCTION d.touch() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RETURN NEW; END$$;
    CREATE TABLE d.t (id integer PRIMARY KEY, code text);
    ALTER TABLE d.t ADD CONSTRAINT t_code_check CHECK (code <> '') NOT VALID;
    COMMENT ON CONSTRAINT t_code_check ON d.t IS 'check';
    CREATE INDEX t_lower_code ON d.t (lower(code)) WHERE code IS NOT NULL;
    COMMENT ON INDEX d.t_lower_code IS 'lower';
    CREATE TRIGGER t_touch BEFORE UPDATE ON d.t FOR EACH ROW
        WHEN (OLD.code IS DISTINCT FROM NEW.code) EXECUTE FUNCTION d.touch();
    COMMENT ON TRIGGER t_touch ON d.t IS 'touch';
    CREATE TABLE d.\"T\" (\"X\" integer);
    CREATE TABLE d.\"한글\" (\"열\" text);";

/// 함수(겹친 이름), 프로시저, 시퀀스, 인덱스, 제약, 트리거 하나의 DDL. 되돌려 확인한다.
#[tokio::test(flavor = "multi_thread")]
async fn objects_round_trip() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    observer.batch_execute(OBJECT_SEED).await.unwrap();
    let mut conn = connect(&config).await;
    let conn = &mut *conn;

    let int = round_trip(
        conn,
        &observer,
        in_schema(ObjectGroup::Functions, "f", Some("a integer")),
        "DROP FUNCTION d.f(integer)",
    )
    .await;
    assert_eq!(
        int,
        "CREATE OR REPLACE FUNCTION d.f(a integer)\n \
         RETURNS integer\n LANGUAGE sql\n IMMUTABLE\nAS $function$SELECT a + 1$function$;\n\n\
         COMMENT ON FUNCTION d.f(a integer) IS 'int';"
    );
    // 겹쳐 정의한 함수는 인자로 가른다.
    let text_f = text(
        conn.ddl(in_schema(ObjectGroup::Functions, "f", Some("a text")))
            .await
            .unwrap(),
    );
    assert!(
        text_f.starts_with("CREATE OR REPLACE FUNCTION d.f(a text)") && text_f.contains("a || '!'"),
        "{text_f}"
    );

    let reset = round_trip(
        conn,
        &observer,
        in_schema(ObjectGroup::Procedures, "reset", Some("IN n integer")),
        "DROP PROCEDURE d.reset(integer)",
    )
    .await;
    assert!(
        reset.starts_with("CREATE OR REPLACE PROCEDURE d.reset(IN n integer)"),
        "{reset}"
    );

    let q = round_trip(
        conn,
        &observer,
        in_schema(ObjectGroup::Sequences, "q", None),
        "DROP SEQUENCE d.q",
    )
    .await;
    assert_eq!(
        q,
        "CREATE SEQUENCE d.q\n    AS integer\n    START WITH 5\n    INCREMENT BY 2\n    \
         MINVALUE 1\n    MAXVALUE 1000\n    CACHE 3\n    CYCLE;\n\n\
         ALTER SEQUENCE d.q OWNED BY d.counters.n;\n\n\
         COMMENT ON SEQUENCE d.q IS 'q';"
    );

    let index = round_trip(
        conn,
        &observer,
        in_relation("t", ObjectGroup::Indexes, "t_lower_code"),
        "DROP INDEX d.t_lower_code",
    )
    .await;
    assert_eq!(
        index,
        "CREATE INDEX t_lower_code ON d.t USING btree (lower(code)) WHERE (code IS NOT NULL);\n\n\
         COMMENT ON INDEX d.t_lower_code IS 'lower';"
    );
    // 제약이 만든 인덱스는 그 제약으로 적는다.
    assert_eq!(
        text(
            conn.ddl(in_relation("t", ObjectGroup::Indexes, "t_pkey"))
                .await
                .unwrap()
        ),
        "ALTER TABLE d.t ADD CONSTRAINT t_pkey PRIMARY KEY (id);"
    );

    let check = round_trip(
        conn,
        &observer,
        in_relation("t", ObjectGroup::Constraints, "t_code_check"),
        "ALTER TABLE d.t DROP CONSTRAINT t_code_check",
    )
    .await;
    assert_eq!(
        check,
        "ALTER TABLE d.t ADD CONSTRAINT t_code_check CHECK (code <> ''::text) NOT VALID;\n\n\
         COMMENT ON CONSTRAINT t_code_check ON d.t IS 'check';"
    );

    let trigger = round_trip(
        conn,
        &observer,
        in_relation("t", ObjectGroup::Triggers, "t_touch"),
        "DROP TRIGGER t_touch ON d.t",
    )
    .await;
    assert_eq!(
        trigger,
        "CREATE TRIGGER t_touch BEFORE UPDATE ON d.t FOR EACH ROW \
         WHEN ((old.code IS DISTINCT FROM new.code)) EXECUTE FUNCTION d.touch();\n\n\
         COMMENT ON TRIGGER t_touch ON d.t IS 'touch';"
    );
}

/// 보일 수 없는 DDL(집계 함수, identity 시퀀스, 없는 객체, 자리에 없는 묶음)과 이름 찾기(대소문자, 한글, 인자 없는
/// 함수).
#[tokio::test(flavor = "multi_thread")]
async fn missing_and_unavailable_ddl() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(OBJECT_SEED)
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let cases = [
        (
            in_schema(ObjectGroup::Functions, "total", Some("integer")),
            Ddl::Unavailable(DdlGap::Unsupported),
        ),
        (
            in_schema(ObjectGroup::Sequences, "counters_m_seq", None),
            Ddl::Unavailable(DdlGap::PartOfTable),
        ),
        (
            in_schema(ObjectGroup::Functions, "f", Some("a numeric")),
            Ddl::Missing,
        ),
        // 프로시저 묶음에서 함수를 찾지 않는다.
        (
            in_schema(ObjectGroup::Procedures, "f", Some("a integer")),
            Ddl::Missing,
        ),
        (
            in_schema(ObjectGroup::Sequences, "nope", None),
            Ddl::Missing,
        ),
        (
            in_schema(ObjectGroup::Indexes, "t_lower_code", None),
            Ddl::Missing,
        ),
        (relation("nope", RelationKind::Table), Ddl::Missing),
        // 다른 관계의 이름으로는 찾지 않는다.
        (
            in_relation("counters", ObjectGroup::Indexes, "t_lower_code"),
            Ddl::Missing,
        ),
        (
            in_relation("t", ObjectGroup::Constraints, "nope"),
            Ddl::Missing,
        ),
        (
            in_relation("t", ObjectGroup::Triggers, "nope"),
            Ddl::Missing,
        ),
    ];
    for (target, expected) in cases {
        assert_eq!(conn.ddl(target).await.unwrap(), expected, "{target:?}");
    }
    // 대소문자만 다른 이름과 한글 이름은 그 객체다.
    for (name, expected) in [
        ("t", "CREATE TABLE d.t (\n    id integer NOT NULL,"),
        ("T", "CREATE TABLE d.\"T\" (\n    \"X\" integer\n);"),
        ("한글", "CREATE TABLE d.\"한글\" (\n    \"열\" text\n);"),
    ] {
        let ddl = text(conn.ddl(relation(name, RelationKind::Table)).await.unwrap());
        assert!(ddl.starts_with(expected), "{ddl}");
    }
    // 인자를 모르면 이름이 같은 첫 함수다(인자 표기의 바이트 순).
    let first = text(
        conn.ddl(in_schema(ObjectGroup::Functions, "f", None))
            .await
            .unwrap(),
    );
    assert!(
        first.starts_with("CREATE OR REPLACE FUNCTION d.f(a integer)"),
        "{first}"
    );
}

const DETAILS_SEED: &str = "CREATE SCHEMA d;
    CREATE TABLE d.orders (
        id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
        code integer GENERATED ALWAYS AS IDENTITY,
        price numeric NOT NULL DEFAULT 0,
        total numeric GENERATED ALWAYS AS (price * 2) STORED,
        half numeric GENERATED ALWAYS AS (price / 2) VIRTUAL,
        note text
    );
    COMMENT ON TABLE d.orders IS 'orders';
    COMMENT ON COLUMN d.orders.note IS '메모';
    INSERT INTO d.orders (price) SELECT g FROM generate_series(1, 500) g;
    CREATE INDEX orders_note ON d.orders (note);
    ANALYZE d.orders;
    CREATE TABLE d.fresh (x integer);
    CREATE TABLE d.events (id integer, at date) PARTITION BY RANGE (at);
    CREATE TABLE d.events_a PARTITION OF d.events FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');
    CREATE TABLE d.events_b PARTITION OF d.events FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');
    INSERT INTO d.events SELECT g, date '2024-06-01' + g FROM generate_series(1, 300) g;
    ANALYZE d.events;
    CREATE VIEW d.v AS SELECT id FROM d.orders;
    COMMENT ON VIEW d.v IS 'view';";

/// 관계 정보: 열의 값 출처와 주석, 행 수 어림, 크기, 저장 방식, 주석. 이름 범위 표도 본다.
#[tokio::test(flavor = "multi_thread")]
async fn relation_details_and_name_scopes() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(DETAILS_SEED)
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let orders = conn
        .relation_details("d", "orders")
        .await
        .unwrap()
        .expect("테이블이 있다");
    let metas: Vec<_> = orders.columns.iter().map(|c| c.meta.clone()).collect();
    assert_eq!(metas, conn.columns("d", "orders").await.unwrap());
    let sources: Vec<_> = orders.columns.iter().map(|c| c.source.clone()).collect();
    assert_eq!(
        sources[0],
        Some(ColumnSource::Identity(IdentityKind::ByDefault))
    );
    assert_eq!(
        sources[1],
        Some(ColumnSource::Identity(IdentityKind::Always))
    );
    assert_eq!(sources[2], Some(ColumnSource::Default("0".into())));
    assert!(
        matches!(&sources[3], Some(ColumnSource::Generated { expression, stored: true }) if expression.contains("price")),
        "{:?}",
        sources[3]
    );
    assert!(
        matches!(&sources[4], Some(ColumnSource::Generated { expression, stored: false }) if expression.contains("price")),
        "{:?}",
        sources[4]
    );
    assert_eq!(sources[5], None);
    assert_eq!(orders.columns[5].comment.as_deref(), Some("메모"));
    assert_eq!(orders.columns[0].comment, None);
    assert_eq!(orders.estimated_rows, Some(500));
    let sizes = orders.sizes.expect("테이블은 크기가 있다");
    assert!(sizes.table > 0 && sizes.indexes > 0, "{sizes:?}");
    assert_eq!(sizes.total, sizes.table + sizes.indexes);
    assert_eq!(orders.storage.as_deref(), Some("heap"));
    assert_eq!(orders.comment.as_deref(), Some("orders"));

    // `ANALYZE` 전에는 행 수를 모른다.
    let fresh = conn.relation_details("d", "fresh").await.unwrap().unwrap();
    assert_eq!(fresh.estimated_rows, None);

    // 파티션 테이블은 파티션의 합이다. 부모에는 행도 페이지도 없다.
    let events = conn.relation_details("d", "events").await.unwrap().unwrap();
    assert_eq!(events.estimated_rows, Some(300));
    let sizes = events.sizes.expect("파티션 테이블은 파티션 크기의 합이다");
    assert!(sizes.table > 0, "{sizes:?}");
    assert_eq!(sizes.total, sizes.table + sizes.indexes);

    let view = conn.relation_details("d", "v").await.unwrap().unwrap();
    assert_eq!(view.columns.len(), 1);
    assert_eq!(
        (view.estimated_rows, view.sizes, view.storage.as_deref()),
        (None, None, None)
    );
    assert_eq!(view.comment.as_deref(), Some("view"));

    assert_eq!(conn.relation_details("d", "nope").await.unwrap(), None);

    // #69 수행계획서 3.5절의 PostgreSQL 줄
    for (group, scope) in [
        (ObjectGroup::Functions, NameScope::Schema),
        (ObjectGroup::Procedures, NameScope::Schema),
        (ObjectGroup::Sequences, NameScope::Schema),
        (ObjectGroup::Indexes, NameScope::Schema),
        (ObjectGroup::Constraints, NameScope::Relation),
        (ObjectGroup::Triggers, NameScope::Relation),
    ] {
        assert_eq!(conn.name_scope(group), scope, "{group:?}");
    }
}
