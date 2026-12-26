//! 화면에서 만들고 고친 테이블(#172).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/table_design.rs"]
mod table_design;

use common::{command, connect, observer, start_postgres};
use dadb_core::{
    Connection, DesignFeature, RelationKind, SqlDialect, Value, alter_table_sql, supports,
};
use table_design::{Place, Types};

const TYPES: Types = Types {
    number: "int",
    text: "varchar(20)",
    longer_text: "text",
    amount: "numeric(10, 2)",
    wider_amount: "numeric(14, 4)",
};

fn place<'a>(conn: &'a mut dyn Connection, schema: &'a str) -> Place<'a> {
    Place {
        conn,
        dialect: SqlDialect::Postgres,
        schema,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tables_are_made_and_changed() {
    let (_pg, config) = start_postgres().await;
    let schema = "App \"1\"";
    let setup = "CREATE SCHEMA \"App \"\"1\"\"\"";
    observer(&config).await.batch_execute(setup).await.unwrap();
    let mut conn = connect(&config).await;
    let mut place = place(conn.as_mut(), schema);
    let [made, changed] = table_design::tables_are_made_and_changed(&mut place, &TYPES).await;
    assert_eq!(
        made,
        [
            "# 주문 '목록'\\\n둘째 줄",
            "id integer not null key auto",
            "group integer not null",
            "이름 \"a\" integer = 3 # 그대로",
            "state character varying(20) = 'new'::character varying # 상태",
            "Amount numeric(10,2) not null = 0",
            "note character varying(20) = 'it''s; -- x'::character varying # 지울 열",
            "check state check",
            "index by amount (Amount, state)",
            "primary (id)",
            "to Parent(Id) to_parent (group)",
            "unique (group, 이름 \"a\")"
        ]
    );
    assert_eq!(
        changed,
        [
            "# 고친 주석",
            "id integer not null key auto",
            "Group 2 integer not null",
            "이름 \"a\" integer = 3 # 그대로",
            "state text not null key = 'old'::text # 바꾼 ' 상태",
            "Amount numeric(14,4) = 0",
            "added integer not null = 5 # 더한 열",
            "primary (id, state)",
            "to Parent(Id) to_parent (Group 2)",
            "unique (Group 2, 이름 \"a\")",
            "unique amount once (Amount, id)",
            "unique index idx_renamed_id_added (id, added)"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn existing_tables_are_changed_safely() {
    let (_pg, config) = start_postgres().await;
    let setup = "CREATE SCHEMA app;
         CREATE COLLATION app.\"Kor\" (provider = icu, locale = 'ko');
         CREATE TYPE app.mood AS ENUM ('a', 'b');
         CREATE TABLE app.many (
             id bigint GENERATED ALWAYS AS IDENTITY (START 5 CACHE 7) PRIMARY KEY,
             old serial NOT NULL,
             name text COLLATE app.\"Kor\" DEFAULT 'x'::text NOT NULL,
             tags text[] DEFAULT ARRAY['a', 'b']::text[],
             feel app.mood DEFAULT 'a'::app.mood,
             twice bigint GENERATED ALWAYS AS (id * 2) STORED,
             at timestamptz(3) DEFAULT now()
         );
         COMMENT ON COLUMN app.many.name IS '이름';
         CREATE TABLE app.gone (id int PRIMARY KEY, a text, b int,
             CONSTRAINT once UNIQUE (a), CONSTRAINT plus CHECK (b > 0),
             CONSTRAINT apart EXCLUDE USING btree (b WITH =));
         CREATE INDEX \"By b\" ON app.gone (b);
         CREATE VIEW app.seen AS SELECT 1 AS x;
         CREATE FUNCTION app.\"F\"(a int, b text DEFAULT 'x') RETURNS int LANGUAGE sql AS 'SELECT 1';
         CREATE FUNCTION app.\"F\"() RETURNS int LANGUAGE sql AS 'SELECT 1';
         CREATE AGGREGATE app.every_int(int) (SFUNC = int4pl, STYPE = int);
         CREATE PROCEDURE app.act(INOUT a int) LANGUAGE sql AS 'SELECT 1';
         CREATE FUNCTION app.fire() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NEW; END';
         CREATE TRIGGER \"on gone\" BEFORE INSERT ON app.gone FOR EACH ROW EXECUTE FUNCTION app.fire();
         CREATE SEQUENCE app.counter;";
    observer(&config).await.batch_execute(setup).await.unwrap();
    let mut conn = connect(&config).await;
    let mut place = place(conn.as_mut(), "app");
    table_design::changes_keep_other_attributes(&mut place, "many").await;
    // 자동 번호 열의 시퀀스는 그 열과 함께만 지울 수 있다.
    observer(&config)
        .await
        .batch_execute("DROP TABLE app.many")
        .await
        .unwrap();
    let dropped = table_design::objects_are_renamed_and_dropped(&mut place, "gone", "seen").await;
    assert_eq!(
        dropped,
        [
            "Constraints apart",
            "Constraints gone_pkey",
            "Constraints once",
            "Constraints plus",
            "Indexes By b",
            "Triggers on gone",
            "Functions F",
            "Functions F",
            "Functions every_int",
            "Functions fire",
            "Procedures act",
            "Sequences counter"
        ]
    );
}

/// 저절로 바뀌지 않는 타입은 변환식을 써야 한다. 딸린 뷰가 있으면 함께 지우라고 해야 지워진다.
#[tokio::test(flavor = "multi_thread")]
async fn conversion_and_cascade() {
    let (_pg, config) = start_postgres().await;
    let setup = "CREATE TABLE public.t (a text DEFAULT '1'); INSERT INTO t VALUES ('12');
         CREATE VIEW public.v AS SELECT 1 AS x FROM public.t;";
    observer(&config).await.batch_execute(setup).await.unwrap();
    let mut conn = connect(&config).await;
    assert!(supports(SqlDialect::Postgres, DesignFeature::Conversion));
    let shape = conn.table_shape("public", "t").await.unwrap().unwrap();
    let design = dadb_core::TableDesign::new(("public", "t"), shape, Vec::new(), Vec::new());
    let mut draft = design.draft();
    draft.columns[0].type_text = "int".into();
    draft.columns[0].default = "7".into();
    let sql = |draft: &_| alter_table_sql(&design, draft, SqlDialect::Postgres).unwrap();
    let plain = sql(&draft).statements;
    assert!(conn.execute(&plain[0]).await.is_err(), "{plain:?}");
    draft.columns[0].conversion = "a::int + 1".into();
    command(conn.as_mut(), &sql(&draft).statements[0]).await;
    command(conn.as_mut(), "INSERT INTO t DEFAULT VALUES").await;
    let rows = common::all_rows(conn.as_mut(), "SELECT a FROM t").await;
    assert_eq!(rows, [[Value::Int(13)], [Value::Int(7)]]);

    let drop = |cascade| {
        let target = dadb_core::DropTarget::Relation {
            schema: "public",
            name: "t",
            kind: RelationKind::Table,
        };
        dadb_core::drop_sql(target, SqlDialect::Postgres, cascade).unwrap()
    };
    assert!(conn.execute(&drop(false)).await.is_err());
    command(conn.as_mut(), &drop(true)).await;
    assert_eq!(conn.relations("public").await.unwrap(), []);
}
