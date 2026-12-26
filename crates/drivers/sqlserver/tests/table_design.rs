//! 화면에서 만들고 고친 테이블(#172).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/table_design.rs"]
mod table_design;

use common::{MAIN, command, connect, start};
use dadb_core::{EditScope, SqlDialect};
use table_design::{Place, Types};

const TYPES: Types = Types {
    number: "int",
    text: "nvarchar(20)",
    longer_text: "nvarchar(40)",
    amount: "decimal(10, 2)",
    wider_amount: "decimal(14, 4)",
};

#[tokio::test]
async fn tables_are_made_and_changed() {
    let server = start(MAIN).await;
    let mut conn = connect(&server.config().await).await;
    for sql in [
        "CREATE SCHEMA [App ]]'1]",
        "CREATE SCHEMA app",
        "CREATE TABLE app.many (
             id bigint IDENTITY(5, 2) PRIMARY KEY,
             name varchar(20) COLLATE Korean_Wansung_BIN NOT NULL CONSTRAINT DF_name DEFAULT 'x',
             amount decimal(10, 2) NULL DEFAULT 0,
             twice AS (id * 2) PERSISTED,
             thin int SPARSE NULL,
             hidden nvarchar(20) MASKED WITH (FUNCTION = 'default()') NULL,
             guid uniqueidentifier ROWGUIDCOL NOT NULL DEFAULT newid())",
        "CREATE TABLE app.gone (id int CONSTRAINT pk_gone PRIMARY KEY, a nvarchar(20), b int,
             CONSTRAINT once UNIQUE (a), CONSTRAINT plus CHECK (b > 0))",
        "CREATE INDEX [By b] ON app.gone (b)",
        "CREATE VIEW app.seen AS SELECT 1 AS x",
        "CREATE FUNCTION app.f(@a int) RETURNS int AS BEGIN RETURN @a END",
        "CREATE PROCEDURE app.act AS SELECT 1",
        "CREATE SEQUENCE app.counter",
        "CREATE TRIGGER app.[on gone] ON app.gone AFTER INSERT AS SET NOCOUNT ON",
    ] {
        command(conn.as_mut(), sql).await;
    }
    let mut place = Place {
        conn: conn.as_mut(),
        dialect: SqlDialect::SqlServer,
        schema: "app",
    };
    table_design::changes_keep_other_attributes(&mut place, "many").await;
    default_names_are_kept(&mut place).await;
    let dropped = table_design::objects_are_renamed_and_dropped(&mut place, "gone", "seen").await;
    assert_eq!(
        dropped,
        [
            "Constraints once",
            "Constraints pk_gone",
            "Constraints plus",
            "Indexes By b",
            "Triggers on gone",
            "Functions f",
            "Procedures act",
            "Sequences counter"
        ]
    );

    place.schema = "App ]'1";
    let [made, changed] = table_design::tables_are_made_and_changed(&mut place, &TYPES).await;
    assert_eq!(
        made,
        [
            "# 주문 '목록'\\\n둘째 줄",
            "id int not null key auto",
            "group int not null",
            "이름 \"a\" int = ((3)) # 그대로",
            "state nvarchar(20) = ('new') # 상태",
            "Amount decimal(10,2) not null = ((0))",
            "note nvarchar(20) = ('it''s; -- x') # 지울 열",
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
            "id int not null key auto",
            "Group 2 int not null",
            "이름 \"a\" int = ((3)) # 그대로",
            "state nvarchar(40) not null key = ('old') # 바꾼 ' 상태",
            "Amount decimal(14,4) = ((0))",
            "added int not null = ((5)) # 더한 열",
            "primary (id, state)",
            "to Parent(Id) to_parent (Group 2)",
            "unique (Group 2, 이름 \"a\")",
            "unique amount once (Amount, id)",
            "unique index idx_renamed_id_added (id, added)"
        ]
    );
}

/// 타입을 바꾸면 기본값 제약을 지웠다 다시 만든다. 사용자가 지은 이름과 정렬 규칙은 그대로다. 성질을 잃을 열은 이름만 바꾸게 한다.
async fn default_names_are_kept(place: &mut Place<'_>) {
    let before = place.definition("many").await;
    for (from, to) in [
        ("varchar(20)", "varchar(30)"),
        ("varchar(30)", "varchar(20)"),
    ] {
        place
            .alter("many", |design, draft| {
                let only_name = design.shape.columns.iter();
                let only_name: Vec<_> = only_name
                    .filter(|column| column.scope == EditScope::NameOnly)
                    .map(|column| &*column.name)
                    .collect();
                assert_eq!(only_name, ["twice", "thin", "hidden", "guid"]);
                let column = &mut draft.columns[1];
                assert_eq!(
                    column.type_text,
                    format!("{from} COLLATE Korean_Wansung_BIN")
                );
                column.type_text = column.type_text.replace(from, to);
            })
            .await;
    }
    assert_eq!(place.definition("many").await, before);
    assert!(before.contains("CONSTRAINT DF_name DEFAULT"), "{before}");
}
