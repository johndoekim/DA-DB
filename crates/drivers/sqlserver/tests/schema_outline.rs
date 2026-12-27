//! 구조 비교에 쓸 스키마의 구조(#174).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/schema_outline.rs"]
mod schema_outline;

use common::{MAIN, command, connect, start};
use schema_outline::{Case, differences, many_tables, nothing_is_empty, read, time_reading};

/// `{s}`는 스키마, `{n}`은 문자열 안에 쓸 그 이름이다.
const SETUP: &[&str] = &[
    "CREATE SCHEMA {s}",
    "CREATE TYPE {s}.phone FROM nvarchar(20)",
    "CREATE SEQUENCE {s}.numbers AS int START WITH 1",
    "CREATE TABLE {s}.users (
        id bigint CONSTRAINT users_id PRIMARY KEY,
        email nvarchar(100) NOT NULL,
        [Name] varchar(50) CONSTRAINT name_x DEFAULT 'x',
        phone {s}.phone,
        no int DEFAULT NEXT VALUE FOR {s}.numbers,
        amount decimal(10, 2) SPARSE,
        loud AS (upper([Name])) PERSISTED)",
    "CREATE TABLE {s}.orders (
        id int CONSTRAINT orders_id PRIMARY KEY NONCLUSTERED,
        user_id bigint CONSTRAINT to_user REFERENCES {s}.users (id) ON DELETE CASCADE,
        total decimal(10, 2) CONSTRAINT positive CHECK (total >= 0),
        code nvarchar(20) CONSTRAINT one_code UNIQUE)",
    "CREATE INDEX by_total ON {s}.orders (total DESC, user_id) INCLUDE (code) WHERE total > 0",
    "CREATE CLUSTERED INDEX by_user ON {s}.orders (user_id) WITH (FILLFACTOR = 80)",
    "CREATE TABLE {s}.bare (id int IDENTITY, kept int)",
    "CREATE VIEW {s}.big AS\r\n SELECT o.id, u.email FROM {s}.orders o JOIN {s}.users u ON u.id = o.user_id",
    "EXEC sys.sp_addextendedproperty N'MS_Description', N'사용자', N'SCHEMA', N'{n}', N'TABLE', N'users'",
    "EXEC sys.sp_addextendedproperty N'MS_Description', N'주소', N'SCHEMA', N'{n}', N'TABLE', N'users', N'COLUMN', N'email'",
];

/// `b`를 고친 뒤 달라지는 줄.
const CASES: &[Case] = &[
    (
        &["ALTER TABLE b.users ALTER COLUMN email nvarchar(80) NOT NULL"],
        &[
            "- users.2 email nvarchar(100) NOT NULL # 주소",
            "+ users.2 email nvarchar(80) NOT NULL # 주소",
        ],
    ),
    (
        &["ALTER TABLE b.users ALTER COLUMN email nvarchar(100) NULL"],
        &[
            "- users.2 email nvarchar(100) NOT NULL # 주소",
            "+ users.2 email nvarchar(100) # 주소",
        ],
    ),
    (
        &[
            "ALTER TABLE b.users ALTER COLUMN email nvarchar(100) COLLATE Korean_Wansung_CI_AS NOT NULL",
        ],
        &[
            "- users.2 email nvarchar(100) NOT NULL # 주소",
            "+ users.2 email nvarchar(100) NOT NULL COLLATE Korean_Wansung_CI_AS # 주소",
        ],
    ),
    (
        &["ALTER TABLE b.users ALTER COLUMN phone nvarchar(20)"],
        &["- users.4 phone phone", "+ users.4 phone nvarchar(20)"],
    ),
    (
        &[
            "ALTER TABLE b.users DROP CONSTRAINT name_x",
            "ALTER TABLE b.users ADD DEFAULT 'y' FOR [Name]",
        ],
        &[
            "- users.3 Name varchar(50) DEFAULT ('x')",
            "+ users.3 Name varchar(50) DEFAULT ('y')",
        ],
    ),
    (
        &["ALTER TABLE b.users ALTER COLUMN amount DROP SPARSE"],
        &[
            "- users.6 amount decimal(10,2) SPARSE",
            "+ users.6 amount decimal(10,2)",
        ],
    ),
    (
        &[
            "ALTER TABLE b.users ALTER COLUMN email ADD MASKED WITH (FUNCTION = 'partial(1, \"x\", 0)')",
        ],
        &[
            "- users.2 email nvarchar(100) NOT NULL # 주소",
            r#"+ users.2 email nvarchar(100) NOT NULL MASKED WITH (FUNCTION = N'partial(1, "x", 0)') # 주소"#,
        ],
    ),
    (
        &[
            "ALTER TABLE b.users DROP COLUMN loud",
            "ALTER TABLE b.users ADD loud AS (upper([Name]))",
        ],
        &[
            "- users.7 loud varchar(50) = (upper([Name])) STORED",
            "+ users.7 loud varchar(50) = (upper([Name]))",
        ],
    ),
    (
        &[
            "DROP TABLE b.bare",
            "CREATE TABLE b.bare (id int IDENTITY(5, 2), kept int)",
        ],
        &[
            "- bare.1 id int NOT NULL AutoIncrement",
            "+ bare.1 id int NOT NULL AutoIncrement IDENTITY(5,2)",
        ],
    ),
    (
        &[
            "DROP TABLE b.bare",
            "CREATE TABLE b.bare (id int NOT NULL, kept int)",
        ],
        &[
            "- bare.1 id int NOT NULL AutoIncrement",
            "+ bare.1 id int NOT NULL",
        ],
    ),
    (
        &["ALTER TABLE b.bare ADD guid uniqueidentifier ROWGUIDCOL"],
        &["+ bare.3 guid uniqueidentifier ROWGUIDCOL"],
    ),
    (
        &["CREATE NONCLUSTERED COLUMNSTORE INDEX wide ON b.bare (kept, id)"],
        &["+ bare Index wide: NONCLUSTERED COLUMNSTORE INDEX (kept, id)"],
    ),
    (
        &["ALTER TABLE b.orders DROP CONSTRAINT one_code"],
        &["- orders Unique one_code: UNIQUE NONCLUSTERED (code)"],
    ),
    (
        &["EXEC sys.sp_rename N'b.one_code', N'other_code', N'OBJECT'"],
        &[
            "- orders Unique one_code: UNIQUE NONCLUSTERED (code)",
            "+ orders Unique other_code: UNIQUE NONCLUSTERED (code)",
        ],
    ),
    (
        &[
            "ALTER TABLE b.orders DROP CONSTRAINT to_user",
            "ALTER TABLE b.orders ADD CONSTRAINT to_user FOREIGN KEY (user_id) REFERENCES a.users (id) ON UPDATE SET NULL",
        ],
        &[
            "- orders ForeignKey to_user: FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE",
            "+ orders ForeignKey to_user: FOREIGN KEY (user_id) REFERENCES a.users (id) ON UPDATE SET NULL",
        ],
    ),
    (
        &["ALTER TABLE b.orders NOCHECK CONSTRAINT to_user"],
        &[
            "- orders ForeignKey to_user: FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE",
            "+ orders ForeignKey to_user: FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE DISABLED",
        ],
    ),
    (
        &[
            "ALTER TABLE b.orders DROP CONSTRAINT positive",
            "ALTER TABLE b.orders ADD CONSTRAINT positive CHECK (total > 0)",
        ],
        &[
            "- orders Check positive: CHECK ([total]>=(0))",
            "+ orders Check positive: CHECK ([total]>(0))",
        ],
    ),
    (
        &[
            "DROP INDEX by_total ON b.orders",
            "CREATE UNIQUE INDEX by_total ON b.orders (total, user_id)",
        ],
        &[
            "- orders Index by_total: NONCLUSTERED INDEX (total DESC, user_id) INCLUDE (code) WHERE ([total]>(0))",
            "+ orders Index by_total: UNIQUE NONCLUSTERED INDEX (total, user_id)",
        ],
    ),
    (
        &["ALTER INDEX by_total ON b.orders DISABLE"],
        &[
            "- orders Index by_total: NONCLUSTERED INDEX (total DESC, user_id) INCLUDE (code) WHERE ([total]>(0))",
            "+ orders Index by_total: NONCLUSTERED INDEX (total DESC, user_id) INCLUDE (code) WHERE ([total]>(0)) DISABLED",
        ],
    ),
    (
        &[
            "CREATE CLUSTERED INDEX by_user ON b.orders (user_id) WITH (FILLFACTOR = 90, DROP_EXISTING = ON)",
        ],
        &[
            "- orders Index by_user: CLUSTERED INDEX (user_id) WITH (FILLFACTOR = 80)",
            "+ orders Index by_user: CLUSTERED INDEX (user_id) WITH (FILLFACTOR = 90)",
        ],
    ),
    (
        &[
            "EXEC sys.sp_dropextendedproperty N'MS_Description', N'SCHEMA', N'b', N'TABLE', N'users'",
        ],
        &["- users Table # 사용자", "+ users Table"],
    ),
    (
        &[
            "EXEC sys.sp_updateextendedproperty N'MS_Description', N'E', N'SCHEMA', N'b', N'TABLE', N'users', N'COLUMN', N'email'",
        ],
        &[
            "- users.2 email nvarchar(100) NOT NULL # 주소",
            "+ users.2 email nvarchar(100) NOT NULL # E",
        ],
    ),
    (
        &["ALTER VIEW b.big WITH SCHEMABINDING AS SELECT id, code FROM b.orders"],
        &[
            "- big View AS AS SELECT o.id, u.email FROM orders o JOIN users u ON u.id = o.user_id",
            "- big.2 email nvarchar(100) NOT NULL",
            "+ big View AS WITH SCHEMABINDING AS SELECT id, code FROM orders",
            "+ big.2 code nvarchar(20)",
        ],
    ),
    // 이름을 적는 방법과 줄바꿈만 다른 뷰는 같다.
    (
        &[
            "CREATE OR ALTER VIEW [b].[big] AS\n SELECT o.id, u.email FROM [b].orders o JOIN B.users u ON u.id = o.user_id",
        ],
        &[],
    ),
    (
        &["CREATE TABLE b.[New One] (id int)"],
        &["+ New One Table", "+ New One.1 id int"],
    ),
    // 비교하지 않는 것은 다르게 보이지 않는다.
    (
        &[
            "CREATE SEQUENCE b.others",
            "CREATE TRIGGER b.t ON b.orders AFTER INSERT AS SELECT 1",
            "CREATE PROCEDURE b.p AS SELECT 1",
        ],
        &[],
    ),
];

#[tokio::test]
async fn each_change_is_told() {
    let server = start(MAIN).await;
    let mut conn = connect(&server.config().await).await;
    for (schema, name) in [("a", "a"), ("[b]", "b"), ("[It's [C]]]", "It''s [C]")] {
        for sql in SETUP {
            command(
                conn.as_mut(),
                &sql.replace("{s}", schema).replace("{n}", name),
            )
            .await;
        }
    }
    let base = read(conn.as_mut(), "a").await;
    let same = read(conn.as_mut(), "b").await;
    assert_eq!(differences(&base, &same), [] as [&str; 0]);
    let quoted = read(conn.as_mut(), "It's [C]").await;
    assert_eq!(differences(&base, &quoted), [] as [&str; 0]);
    assert!(base.collation.is_some());
    nothing_is_empty(conn.as_mut(), "a").await;

    let mut wrong = Vec::new();
    for (changes, expected) in CASES {
        command(conn.as_mut(), "BEGIN TRANSACTION").await;
        for sql in *changes {
            command(conn.as_mut(), sql).await;
        }
        let found = differences(&base, &read(conn.as_mut(), "b").await);
        command(conn.as_mut(), "ROLLBACK").await;
        if found != *expected {
            wrong.push(format!("{changes:#?}\n{found:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(read(conn.as_mut(), "b").await, same);
}

/// 정의를 볼 권한이 없으면 같다고도 다르다고도 하지 않는다.
#[tokio::test]
async fn hidden_definitions_are_told() {
    let server = start(MAIN).await;
    let config = server.config().await;
    let mut owner = connect(&config).await;
    for sql in [
        "CREATE SCHEMA a",
        "CREATE TABLE a.t (id int, n int CONSTRAINT positive CHECK (n > 0))",
        "CREATE INDEX partial_id ON a.t (id) WHERE id > 0",
        "CREATE VIEW a.v AS SELECT id FROM a.t",
        "CREATE VIEW a.sealed WITH ENCRYPTION AS SELECT id FROM a.t",
        "CREATE USER reader WITHOUT LOGIN",
        "GRANT SELECT ON SCHEMA::a TO reader",
    ] {
        command(owner.as_mut(), sql).await;
    }
    let sealed = read(owner.as_mut(), "a").await;
    let view = |outline: &dadb_core::SchemaOutline, name: &str| {
        let found = outline.relations.iter().find(|found| &*found.name == name);
        found.expect("있는 뷰다").definition.clone()
    };
    assert_eq!(view(&sealed, "sealed"), None);
    assert_eq!(view(&sealed, "v").as_deref(), Some("AS SELECT id FROM t"));

    command(owner.as_mut(), "EXECUTE AS USER = 'reader'").await;
    let read_only = read(owner.as_mut(), "a").await;
    assert_eq!(view(&read_only, "v"), None);
    let table = read_only.relations.iter().find(|found| &*found.name == "t");
    let mut unread = table.expect("있는 테이블이다").unread.clone();
    unread.sort_unstable();
    assert_eq!(unread, ["partial_id".into(), "positive".into()]);
}

#[tokio::test]
#[ignore = "측정용(#174): 테이블 1,000개의 구조를 읽는 시간(release로 돌린다)"]
async fn many_tables_timing() {
    let server = start(MAIN).await;
    let mut conn = connect(&server.config().await).await;
    for sql in many_tables() {
        let sql = sql.replace("{home}", "dbo.").replace("{index}", "");
        command(conn.as_mut(), &sql.replace("{s}", "dbo")).await;
    }
    time_reading(conn.as_mut(), "dbo").await;
}
