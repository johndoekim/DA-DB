//! DDL과 관계 정보(#77). 객체를 만들고 DDL을 읽은 뒤, 지우고 그 DDL로 다시 만들어 서버의 카탈로그가 그대로인지 본다. 견줄 때는
//! 드라이버가 읽는 칸이 아니라 카탈로그 뷰의 모든 칸을 본다. 드라이버가 모르는 속성이 빠져도 드러난다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    AccessMode, ColumnSource, Connection, ConnectionPurpose, Ddl, DdlGap, DdlTarget, Execution,
    IdentityKind, ObjectGroup, ObjectScope, Password, RelationDetails, RelationKind, SqlDialect,
    Value, split_statements,
};

use common::{MAIN, NetConfig as _, Running, command, connect, remaining_rows, start};

const DB: &str = "ddl";

async fn connect_as(
    running: &Running,
    (user, password): (&str, &str),
    purpose: ConnectionPurpose,
    access: AccessMode,
) -> Box<dyn Connection> {
    let mut config = running.config().await;
    config.purpose = purpose;
    config.access = access;
    config.net().database = DB.into();
    config.net().user = user.into();
    config.net().password = Password::new(password);
    connect(&config).await
}

async fn setup(conn: &mut dyn Connection, batches: &[&str]) {
    for sql in batches {
        command(conn, sql).await;
    }
}

/// 다시 만들면 늘 달라지는 칸: 번호와 만든 때. 이름이 다른 칸에 있으면(`shown`) `name`도 뺀다.
const VOLATILE: [&str; 13] = [
    "object_id",
    "parent_object_id",
    "parent_id",
    "major_id",
    "index_id",
    "default_object_id",
    "constraint_object_id",
    "referenced_object_id",
    "unique_index_id",
    "key_index_id",
    "create_date",
    "modify_date",
    "last_value",
];

/// 관계 하나의 카탈로그 전부를 읽는 조회. `{id}`는 그 관계의 번호다. 서버가 지은 이름은 `shown`에서 `자동`이 된다.
const VIEWS: [(&str, &str); 14] = [
    ("tables", "SELECT * FROM sys.tables WHERE object_id = {id}"),
    (
        "columns",
        "SELECT * FROM sys.columns WHERE object_id = {id} ORDER BY column_id",
    ),
    (
        "identity",
        "SELECT * FROM sys.identity_columns WHERE object_id = {id}",
    ),
    (
        "computed",
        "SELECT * FROM sys.computed_columns WHERE object_id = {id} ORDER BY column_id",
    ),
    (
        "masked",
        "SELECT * FROM sys.masked_columns WHERE object_id = {id} ORDER BY column_id",
    ),
    (
        "defaults",
        "SELECT CASE is_system_named WHEN 1 THEN N'자동' ELSE name END AS shown, * \
         FROM sys.default_constraints WHERE parent_object_id = {id} ORDER BY parent_column_id",
    ),
    (
        "indexes",
        "SELECT COALESCE(CASE k.is_system_named WHEN 1 THEN N'자동' END, i.name) AS shown, \
                (SELECT MAX(p.data_compression_desc) FROM sys.partitions p \
                 WHERE p.object_id = i.object_id AND p.index_id = i.index_id) AS packed, i.* \
         FROM sys.indexes i LEFT JOIN sys.key_constraints k \
           ON k.parent_object_id = i.object_id AND k.unique_index_id = i.index_id \
         WHERE i.object_id = {id} ORDER BY i.type, i.name",
    ),
    (
        "index columns",
        "SELECT COALESCE(CASE k.is_system_named WHEN 1 THEN N'자동' END, i.name) AS shown, ic.* \
         FROM sys.index_columns ic \
         JOIN sys.indexes i ON i.object_id = ic.object_id AND i.index_id = ic.index_id \
         LEFT JOIN sys.key_constraints k ON k.parent_object_id = i.object_id \
          AND k.unique_index_id = i.index_id \
         WHERE ic.object_id = {id} ORDER BY i.type, i.name, ic.index_column_id",
    ),
    (
        "statistics",
        "SELECT s.name, s.no_recompute FROM sys.stats s JOIN sys.indexes i \
           ON i.object_id = s.object_id AND i.index_id = s.stats_id \
         WHERE s.object_id = {id} AND i.is_primary_key = 0 AND i.is_unique_constraint = 0 ORDER BY s.name",
    ),
    (
        "checks",
        "SELECT CASE is_system_named WHEN 1 THEN N'자동' ELSE name END AS shown, * \
         FROM sys.check_constraints WHERE parent_object_id = {id} ORDER BY definition",
    ),
    (
        "foreign keys",
        "SELECT CASE f.is_system_named WHEN 1 THEN N'자동' ELSE f.name END AS shown, \
                OBJECT_NAME(f.referenced_object_id) AS target, f.*, fc.* \
         FROM sys.foreign_keys f JOIN sys.foreign_key_columns fc \
           ON fc.constraint_object_id = f.object_id \
         WHERE f.parent_object_id = {id} ORDER BY target, f.name, fc.constraint_column_id",
    ),
    (
        "triggers",
        "SELECT t.*, m.* FROM sys.triggers t JOIN sys.sql_modules m \
           ON m.object_id = t.object_id WHERE t.parent_id = {id} ORDER BY t.name",
    ),
    (
        "module",
        "SELECT * FROM sys.sql_modules WHERE object_id = {id}",
    ),
    (
        "comments",
        "SELECT e.class, COALESCE(i.name, c.name, o.name) AS target, e.name AS property, e.value, \
                SQL_VARIANT_PROPERTY(e.value, 'BaseType') AS type \
         FROM sys.extended_properties e JOIN sys.objects o ON o.object_id = e.major_id \
         LEFT JOIN sys.columns c ON e.class = 1 AND c.object_id = e.major_id AND c.column_id = e.minor_id \
         LEFT JOIN sys.indexes i ON e.class = 7 AND i.object_id = e.major_id AND i.index_id = e.minor_id \
         WHERE e.class IN (1, 7) AND (o.object_id = {id} OR o.parent_object_id = {id}) \
         ORDER BY e.class, target, e.name",
    ),
];

/// 관계 하나의 카탈로그. 줄마다 `뷰: 칸=값, …`이다.
async fn catalog_of(conn: &mut dyn Connection, name: &str) -> Vec<String> {
    let id = format!("OBJECT_ID(N'{}')", name.replace('\'', "''"));
    let mut lines = Vec::new();
    for (view, sql) in VIEWS {
        let sql = sql.replace("{id}", &id);
        let Execution::Rows(mut stream) = conn.execute(&sql).await.expect("카탈로그를 읽는다")
        else {
            panic!("열 있는 결과여야 한다: {sql}");
        };
        let names: Vec<String> = stream
            .columns()
            .iter()
            .map(|column| column.name.to_string())
            .collect();
        let shown = names.iter().any(|name| name == "shown");
        for row in remaining_rows(stream.as_mut()).await.expect("행을 읽는다") {
            let cells: Vec<String> = names
                .iter()
                .zip(&row)
                .filter(|(name, _)| !VOLATILE.contains(&name.as_str()))
                .filter(|(name, _)| !(shown && name.as_str() == "name"))
                .map(|(name, value)| format!("{name}={value:?}"))
                .collect();
            lines.push(format!("{view}: {}", cells.join(", ")));
        }
    }
    lines
}

fn text(ddl: Ddl) -> String {
    match ddl {
        Ddl::Text(text) => text,
        other => panic!("DDL 글이 와야 한다: {other:?}"),
    }
}

async fn ddl_of(conn: &mut dyn Connection, target: DdlTarget<'_>) -> Ddl {
    conn.ddl(target).await.expect("DDL을 읽는다")
}

fn relation<'a>(schema: &'a str, name: &'a str, kind: RelationKind) -> DdlTarget<'a> {
    DdlTarget::Relation { schema, name, kind }
}

fn table(name: &str) -> DdlTarget<'_> {
    relation("app", name, RelationKind::Table)
}

fn in_schema(group: ObjectGroup, name: &str) -> DdlTarget<'_> {
    DdlTarget::Object {
        scope: ObjectScope::Schema("app"),
        group,
        name,
        arguments: None,
    }
}

fn in_relation<'a>(relation: &'a str, group: ObjectGroup, name: &'a str) -> DdlTarget<'a> {
    DdlTarget::Object {
        scope: ObjectScope::Relation {
            schema: "app",
            relation,
        },
        group,
        name,
        arguments: None,
    }
}

/// 두 연결: 만드는 에디터와 읽는 트리.
struct Connections {
    editor: Box<dyn Connection>,
    tree: Box<dyn Connection>,
}

impl Connections {
    async fn setup(&mut self, batches: &[&str]) {
        setup(self.editor.as_mut(), batches).await;
    }

    async fn ddl(&mut self, target: DdlTarget<'_>) -> Ddl {
        ddl_of(self.tree.as_mut(), target).await
    }

    /// DDL을 읽고, `drop`으로 지운 뒤 그 DDL을 에디터가 나누는 대로 실행한다. `owner`(관계)의 카탈로그와 다시 읽은 DDL이
    /// 처음과 같아야 한다. 읽은 DDL을 돌려준다.
    async fn round_trip(&mut self, target: DdlTarget<'_>, owner: &str, drop: &str) -> String {
        let ddl = text(self.ddl(target).await);
        let before = catalog_of(self.editor.as_mut(), owner).await;
        self.setup(&[drop]).await;
        assert_eq!(self.ddl(target).await, Ddl::Missing, "{drop}");
        for range in split_statements(&ddl, SqlDialect::SqlServer) {
            let sql = &ddl[range];
            if let Err(err) = self.editor.execute(sql).await {
                panic!("{sql}\n{err:?}");
            }
        }
        let after = catalog_of(self.editor.as_mut(), owner).await;
        assert_eq!(after.len(), before.len(), "{ddl}\n{after:#?}\n{before:#?}");
        for (after, before) in after.iter().zip(&before) {
            assert_eq!(after, before, "{ddl}");
        }
        assert_eq!(text(self.ddl(target).await), ddl, "다시 읽은 DDL");
        ddl
    }
}

#[tokio::test]
async fn ddl_recreates_objects() {
    checks(MAIN).await;
}

#[tokio::test]
#[ignore = "다른 버전(릴리스 전에 돌린다)"]
async fn ddl_recreates_objects_on_other_versions() {
    for tag in ["2017-latest", "2019-latest", "2025-latest"] {
        checks(tag).await;
    }
}

async fn checks(tag: &str) {
    let running = start(tag).await;
    let mut master = connect(&running.config().await).await;
    setup(
        master.as_mut(),
        &[
            "CREATE DATABASE ddl COLLATE Latin1_General_CI_AS",
            "USE ddl",
            "CREATE SCHEMA app",
            // DB의 정렬을 바꾸면 이미 만든 열만 옛 정렬로 남는다.
            "CREATE TYPE app.Old FROM varchar(10)",
            "CREATE TABLE app.older (a app.Old, b varchar(10))",
            "USE master",
            // 서버와 다른 정렬. 카탈로그의 글은 DB의 정렬이라 서버의 것과 견주면 에러가 난다.
            "ALTER DATABASE ddl COLLATE Korean_Wansung_CI_AS",
        ],
    )
    .await;
    let sa = ("sa", common::PASSWORD);
    let mut both = Connections {
        editor: connect_as(
            &running,
            sa,
            ConnectionPurpose::Editor,
            AccessMode::ReadWrite,
        )
        .await,
        tree: connect_as(
            &running,
            sa,
            ConnectionPurpose::Catalog,
            AccessMode::ReadOnly,
        )
        .await,
    };
    both.setup(SEED).await;

    tables_are_recreated(&mut both).await;
    comments_are_kept(&mut both).await;
    disabled_key_is_recreated(&mut both).await;
    unnamed_disabled_constraint_is_recreated(&mut both).await;
    table_parts_are_recreated(&mut both).await;
    modules_are_recreated(&mut both).await;
    renamed_modules_use_their_new_name(&mut both).await;
    sequences_are_recreated(&mut both).await;
    unusual_tables_are_announced(&mut both).await;
    if matches!(tag, "2022-latest" | "2025-latest") {
        newer_settings(&mut both).await;
    }
    missing_objects(&mut both).await;
    details(&mut both).await;
    limited_login(&running, &mut both).await;
    uncommitted_changes_do_not_block(&mut both).await;
}

const SEED: &[&str] = &[
    "CREATE TYPE app.Code FROM varchar(10) NOT NULL",
    "CREATE XML SCHEMA COLLECTION app.Shape AS N'<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\"><xs:element name=\"a\" type=\"xs:int\"/></xs:schema>'",
    "CREATE SEQUENCE app.numbers AS int START WITH 5",
    "CREATE TABLE app.parent (a int NOT NULL, b int NOT NULL, c int NULL,
        CONSTRAINT pk_parent PRIMARY KEY (b, a DESC), UNIQUE (c))",
    "CREATE TABLE app.[Order Items] (
        id int IDENTITY(10,5) NOT FOR REPLICATION CONSTRAINT [pk items] PRIMARY KEY NONCLUSTERED
            WITH (FILLFACTOR = 70, PAD_INDEX = ON),
        code app.Code,
        number int NOT NULL DEFAULT (NEXT VALUE FOR app.numbers),
        name nvarchar(50) COLLATE Latin1_General_100_CI_AS NULL,
        memo nvarchar(max) NULL,
        price decimal(18,2) NOT NULL CONSTRAINT [df price] DEFAULT (0) CHECK (price < 1000000),
        at datetime2(3) DEFAULT (sysutcdatetime()),
        total AS (price * 2) PERSISTED,
        kept AS (isnull(price, 0)) PERSISTED NOT NULL,
        loose AS (price + 1),
        guid uniqueidentifier ROWGUIDCOL NOT NULL DEFAULT newid(),
        pa int NULL, pb int NULL, up int NULL,
        version rowversion,
        rare int SPARSE NULL,
        shape xml(app.Shape), plain xml, whole xml(DOCUMENT app.Shape),
        flag bit NOT NULL DEFAULT 1,
        CONSTRAINT ck_price CHECK (price >= 0),
        CONSTRAINT ck_copy CHECK NOT FOR REPLICATION (pa <> pb),
        UNIQUE (code),
        CONSTRAINT uq_name UNIQUE (name DESC, price) WITH (IGNORE_DUP_KEY = ON),
        CONSTRAINT fk_parent FOREIGN KEY (pb, pa) REFERENCES app.parent (b, a)
            ON DELETE SET NULL ON UPDATE CASCADE,
        CONSTRAINT fk_self FOREIGN KEY (up) REFERENCES app.[Order Items] (id),
        FOREIGN KEY (rare) REFERENCES app.parent (c) NOT FOR REPLICATION)",
    "CREATE CLUSTERED INDEX ix_first ON app.[Order Items] (at)",
    "CREATE UNIQUE INDEX ix_filtered ON app.[Order Items] (pa, pb DESC) INCLUDE (name, code)
        WHERE pa IS NOT NULL AND name <> N'it''s'
        WITH (FILLFACTOR = 80, ALLOW_PAGE_LOCKS = OFF, ALLOW_ROW_LOCKS = OFF)",
    "CREATE INDEX ix_off ON app.[Order Items] (price)",
    "ALTER INDEX ix_off ON app.[Order Items] DISABLE",
    "CREATE NONCLUSTERED COLUMNSTORE INDEX ix_cs ON app.[Order Items] (price, pa) WHERE price > 1",
    "ALTER TABLE app.[Order Items] NOCHECK CONSTRAINT ck_price",
    "ALTER TABLE app.[Order Items] NOCHECK CONSTRAINT fk_self",
    "CREATE TRIGGER app.tr_first ON app.[Order Items] AFTER INSERT, UPDATE AS SELECT 1 -- 끝",
    "CREATE TRIGGER app.tr_off ON app.[Order Items] FOR DELETE AS BEGIN SELECT 1; SELECT 2; END",
    "DISABLE TRIGGER app.tr_off ON app.[Order Items]",
    "EXEC sp_addextendedproperty 'MS_Description', N'주문의 ''항목''
둘째 줄', 'SCHEMA','app','TABLE','Order Items'",
    "EXEC sp_addextendedproperty 'MS_Description', N'이름', 'SCHEMA','app','TABLE','Order \
     Items','COLUMN','name'",
    // 옛 서버는 가린 열이 있는 테이블의 뷰에 인덱스를 만들지 못한다.
    "CREATE TABLE app.masked (mail varchar(100) MASKED WITH (FUNCTION = 'email()') NULL,
        phone varchar(20) MASKED WITH (FUNCTION = 'partial(1,\"it''s\",0)') NOT NULL)",
    "CREATE TABLE app.heap (a int NULL, b varchar(max)) WITH (DATA_COMPRESSION = ROW)",
    // 희소 열이 있는 테이블은 압축할 수 없어 따로 둔다.
    "CREATE TABLE app.packed (a int CONSTRAINT pk_packed PRIMARY KEY WITH (DATA_COMPRESSION = PAGE), b int)",
    "CREATE INDEX ix_packed ON app.packed (b) WITH (DATA_COMPRESSION = ROW)",
    "CREATE TABLE app.store (a int NULL, b int NULL, INDEX cci CLUSTERED COLUMNSTORE)",
    "ALTER INDEX cci ON app.store REBUILD WITH (DATA_COMPRESSION = COLUMNSTORE_ARCHIVE)",
    // 제약이 아닌 고유 인덱스를 가리키는 외래 키. 인덱스보다 먼저 만들 수 없다.
    "CREATE TABLE app.tree (id int NOT NULL, up int NULL, other int NULL)",
    "CREATE UNIQUE INDEX ux_tree ON app.tree (id)",
    "ALTER TABLE app.tree ADD FOREIGN KEY (up) REFERENCES app.tree (id)",
    "ALTER TABLE app.tree ADD CONSTRAINT fk_other FOREIGN KEY (other) REFERENCES app.tree (id)",
    "ALTER TABLE app.tree NOCHECK CONSTRAINT fk_other",
    "CREATE TABLE app.options (a int NOT NULL CONSTRAINT pk_options PRIMARY KEY, b int, c int,
        CONSTRAINT uq_options UNIQUE (b), UNIQUE (c))",
    "CREATE INDEX ix_options ON app.options (c) WITH (STATISTICS_NORECOMPUTE = ON)",
    "CREATE NONCLUSTERED COLUMNSTORE INDEX cs_options ON app.options (a, c) WITH (COMPRESSION_DELAY = 10)",
    "ALTER INDEX uq_options ON app.options DISABLE",
    "CREATE TRIGGER app.tr_options ON app.options AFTER INSERT AS SELECT 1",
    "EXEC sp_addextendedproperty 'MS_Description', N'인덱스', \
     'SCHEMA','app','TABLE','options','INDEX','ix_options'",
    "EXEC sp_addextendedproperty 'MS_Description', N'키', \
     'SCHEMA','app','TABLE','options','CONSTRAINT','pk_options'",
    "EXEC sp_addextendedproperty 'MS_Description', N'트리거', \
     'SCHEMA','app','TABLE','options','TRIGGER','tr_options'",
    "CREATE SCHEMA [my ]] app's]",
    "CREATE TABLE [my ]] app's].[주문 ]]'내역] ([금액 1] int CONSTRAINT [pk ]]1] PRIMARY KEY, \
     [select] int)",
];

/// 테이블: 열, 키, 제약, 인덱스, 트리거, 주석.
async fn tables_are_recreated(both: &mut Connections) {
    let items = both
        .round_trip(
            table("Order Items"),
            "app.[Order Items]",
            "DROP TABLE app.[Order Items]",
        )
        .await;
    assert!(
        items.starts_with("CREATE TABLE app.[Order Items] (\n    id int IDENTITY(10,5)"),
        "{items}"
    );
    // 서버가 지은 이름은 글에 없다.
    for made_up in ["DF__", "CK__", "UQ__", "FK__"] {
        assert!(!items.contains(made_up), "{made_up}: {items}");
    }
    let heap = both
        .round_trip(table("heap"), "app.heap", "DROP TABLE app.heap")
        .await;
    assert_eq!(
        heap,
        "CREATE TABLE app.heap (\n    a int NULL,\n    b varchar(max) NULL\n)\nWITH (DATA_COMPRESSION = ROW)"
    );
    for (name, drop) in [
        ("masked", "DROP TABLE app.masked"),
        ("packed", "DROP TABLE app.packed"),
        ("options", "DROP TABLE app.options"),
        ("store", "DROP TABLE app.store"),
        ("tree", "DROP TABLE app.tree"),
    ] {
        both.round_trip(table(name), &format!("app.{name}"), drop)
            .await;
    }
    let odd = "[my ]] app's].[주문 ]]'내역]";
    let quoted = both
        .round_trip(
            relation("my ] app's", "주문 ]'내역", RelationKind::Table),
            odd,
            &format!("DROP TABLE {odd}"),
        )
        .await;
    assert_eq!(
        quoted,
        "CREATE TABLE [my ]] app's].[주문 ]]'내역] (\n    [금액 1] int NOT NULL,\n    [select] int NULL,\n    \
         CONSTRAINT [pk ]]1] PRIMARY KEY CLUSTERED ([금액 1])\n)"
    );
}

/// 주석의 글은 길거나 줄 끝에 `\`가 있어도 그대로다.
async fn comments_are_kept(both: &mut Connections) {
    both.setup(&[
        "CREATE TABLE app.noted (a int, b int, c int)",
        // 리터럴로 쓰면 서버가 `\`와 줄바꿈을 지운다.
        "DECLARE @text nvarchar(100) = N'C:\\' + NCHAR(13) + NCHAR(10) + N'경로\\' + NCHAR(10) + N'끝\\'
         EXEC sp_addextendedproperty 'MS_Description', @text, 'SCHEMA','app','TABLE','noted','COLUMN','a'",
        "DECLARE @text varchar(7500) = REPLICATE('a', 7499) + 'z'
         EXEC sp_addextendedproperty 'MS_Description', @text, 'SCHEMA','app','TABLE','noted','COLUMN','b'",
        "DECLARE @text nvarchar(3750) = REPLICATE(N'가', 3750)
         EXEC sp_addextendedproperty 'MS_Description', @text, 'SCHEMA','app','TABLE','noted','COLUMN','c'",
    ])
    .await;
    both.round_trip(table("noted"), "app.noted", "DROP TABLE app.noted")
        .await;
}

/// 꺼 둔 고유 제약은 하나만 볼 때도 끄는 문장이 따라온다.
async fn disabled_key_is_recreated(both: &mut Connections) {
    for group in [ObjectGroup::Constraints, ObjectGroup::Indexes] {
        let ddl = both
            .round_trip(
                in_relation("options", group, "uq_options"),
                "app.options",
                "ALTER TABLE app.options DROP CONSTRAINT uq_options",
            )
            .await;
        assert!(
            ddl.ends_with("ALTER INDEX uq_options ON app.options DISABLE"),
            "{ddl}"
        );
    }
}

/// 이름 없이 만들어 꺼 둔 제약. 끄는 문장이 이름을 쓰므로 서버가 지은 이름을 글에 남긴다.
async fn unnamed_disabled_constraint_is_recreated(both: &mut Connections) {
    both.setup(&[
        "CREATE TABLE app.idle (a int NULL CHECK (a > 0), b int UNIQUE, c int DEFAULT 1,
            d int REFERENCES app.parent (c))",
        "ALTER TABLE app.idle NOCHECK CONSTRAINT ALL",
        "ALTER INDEX ALL ON app.idle DISABLE",
    ])
    .await;
    for kind in ["C", "UQ", "D", "F"] {
        both.setup(&[&format!(
            "DECLARE @name sysname = (SELECT name FROM sys.objects
                                      WHERE parent_object_id = OBJECT_ID('app.idle') AND type = '{kind}')
             EXEC sp_addextendedproperty 'MS_Description', N'제약', 'SCHEMA','app','TABLE','idle','CONSTRAINT', @name"
        )])
        .await;
    }
    let ddl = text(both.ddl(table("idle")).await);
    // 서버가 지은 이름은 다시 만들면 달라질 수 있어 주석을 달 곳이 없다.
    assert!(!ddl.contains("MS_Description"), "{ddl}");
    assert!(
        ddl.contains("CONSTRAINT CK__idle__a__")
            && ddl.contains("NOCHECK CONSTRAINT CK__idle__a__"),
        "{ddl}"
    );
    both.setup(&["DROP TABLE app.idle"]).await;
    for range in split_statements(&ddl, SqlDialect::SqlServer) {
        both.setup(&[&ddl[range]]).await;
    }
    assert_eq!(text(both.ddl(table("idle")).await), ddl);
}

/// 인덱스, 제약, 트리거는 따로 다시 만든다.
async fn table_parts_are_recreated(both: &mut Connections) {
    use ObjectGroup::{Constraints, Indexes, Triggers};
    let drop_index = |name: &str| format!("DROP INDEX {name} ON app.[Order Items]");
    let drop_constraint =
        |name: &str| format!("ALTER TABLE app.[Order Items] DROP CONSTRAINT {name}");
    for (group, name, drop, expected) in [
        (
            Indexes,
            "ix_filtered",
            drop_index("ix_filtered"),
            "CREATE UNIQUE NONCLUSTERED INDEX ix_filtered ON app.[Order Items] (pa, pb DESC)",
        ),
        (
            Indexes,
            "ix_off",
            drop_index("ix_off"),
            "CREATE NONCLUSTERED INDEX ix_off ON app.[Order Items] (price)\nGO\n\nALTER INDEX ix_off",
        ),
        (
            Indexes,
            "ix_cs",
            drop_index("ix_cs"),
            "CREATE NONCLUSTERED COLUMNSTORE INDEX ix_cs",
        ),
        // 고유 제약의 인덱스는 제약으로 만든다.
        (
            Indexes,
            "uq_name",
            drop_constraint("uq_name"),
            "ALTER TABLE app.[Order Items] ADD CONSTRAINT uq_name UNIQUE NONCLUSTERED (name DESC, price)",
        ),
        (
            Constraints,
            "uq_name",
            drop_constraint("uq_name"),
            "ALTER TABLE app.[Order Items] ADD CONSTRAINT uq_name UNIQUE",
        ),
        (
            Constraints,
            "ck_price",
            drop_constraint("ck_price"),
            "ALTER TABLE app.[Order Items] ADD CONSTRAINT ck_price CHECK ([price]>=(0))\nGO\n\n\
             ALTER TABLE app.[Order Items] NOCHECK CONSTRAINT ck_price",
        ),
        (
            Constraints,
            "fk_parent",
            drop_constraint("fk_parent"),
            "ALTER TABLE app.[Order Items] ADD CONSTRAINT fk_parent FOREIGN KEY (pb, pa) \
             REFERENCES app.parent (b, a) ON DELETE SET NULL ON UPDATE CASCADE",
        ),
        (
            Triggers,
            "tr_first",
            "DROP TRIGGER app.tr_first".to_owned(),
            "CREATE TRIGGER app.tr_first ON app.[Order Items]",
        ),
    ] {
        let target = in_relation("Order Items", group, name);
        let ddl = both.round_trip(target, "app.[Order Items]", &drop).await;
        assert!(ddl.starts_with(expected), "{name}: {ddl}");
    }
}

/// 뷰, 함수, 프로시저는 서버가 저장한 글이다. 만들 때의 설정까지 같아야 한다.
async fn modules_are_recreated(both: &mut Connections) {
    both.setup(&[
        // 줄 주석으로 끝나는 글. 뒤에 무엇을 붙이면 주석 안에 든다.
        "CREATE VIEW app.v_items WITH SCHEMABINDING AS SELECT id, price, flag FROM app.[Order \
         Items] -- 끝",
        "CREATE UNIQUE CLUSTERED INDEX ix_v ON app.v_items (id)",
        "CREATE INDEX ix_v2 ON app.v_items (price)",
        "CREATE TRIGGER app.tr_v ON app.v_items INSTEAD OF DELETE AS SELECT 1",
        "EXEC sp_addextendedproperty 'MS_Description', N'뷰', 'SCHEMA','app','VIEW','v_items'",
        "EXEC sp_addextendedproperty 'MS_Description', N'번호', \
         'SCHEMA','app','VIEW','v_items','COLUMN','id'",
        "CREATE FUNCTION app.f_scalar(@a int, @b nvarchar(20) = N'x') RETURNS int AS BEGIN RETURN @a END",
        "SET QUOTED_IDENTIFIER OFF",
        "SET ANSI_NULLS OFF",
        "CREATE PROCEDURE app.p_old AS\nSELECT \"text\" AS a;\nSELECT 2;",
        "SET QUOTED_IDENTIFIER ON",
        "SET ANSI_NULLS ON",
        "CREATE PROCEDURE app.p_secret WITH ENCRYPTION AS SELECT 1",
        "CREATE TABLE app.guarded (a int NULL)",
        "CREATE TRIGGER app.tr_secret ON app.guarded WITH ENCRYPTION FOR INSERT AS SELECT 1",
    ])
    .await;
    let view = both
        .round_trip(
            relation("app", "v_items", RelationKind::View),
            "app.v_items",
            "DROP VIEW app.v_items",
        )
        .await;
    assert!(view.starts_with("CREATE VIEW app.v_items WITH"), "{view}");
    both.round_trip(
        in_schema(ObjectGroup::Functions, "f_scalar"),
        "app.f_scalar",
        "DROP FUNCTION app.f_scalar",
    )
    .await;
    let old = both
        .round_trip(
            in_schema(ObjectGroup::Procedures, "p_old"),
            "app.p_old",
            "DROP PROCEDURE app.p_old",
        )
        .await;
    assert!(
        old.starts_with("SET ANSI_NULLS OFF\nGO\n\nSET QUOTED_IDENTIFIER OFF\nGO\n\nCREATE")
            && old.ends_with("GO\n\nSET ANSI_NULLS ON\nGO\n\nSET QUOTED_IDENTIFIER ON"),
        "{old}"
    );
    // 암호화된 글은 볼 수 없다. 테이블의 DDL에서는 그 사실을 알린다.
    let secret = in_schema(ObjectGroup::Procedures, "p_secret");
    assert_eq!(both.ddl(secret).await, Ddl::Unavailable(DdlGap::Encrypted));
    let guarded = text(both.ddl(table("guarded")).await);
    assert!(
        guarded.contains("-- 이 DDL에 없는 것: 암호화된 트리거 tr_secret"),
        "{guarded}"
    );
}

/// `sp_rename`과 스키마 옮기기는 저장된 글을 고치지 않는다. 스키마 없이 만든 글도 지금 스키마로 만든다.
async fn renamed_modules_use_their_new_name(both: &mut Connections) {
    both.setup(&[
        "CREATE OR ALTER VIEW dbo.old_view AS SELECT 1 AS a",
        "ALTER SCHEMA app TRANSFER dbo.old_view",
        "CREATE PROC bare_proc AS SELECT 1",
        "EXEC sp_rename 'app.old_view', 'new view'",
        "EXEC sp_rename 'dbo.bare_proc', 'other_proc'",
        "CREATE TABLE dbo.old_table (a int NULL)",
        "CREATE TRIGGER tr_moved ON old_table FOR INSERT AS SELECT 1",
        "EXEC sp_rename 'dbo.old_table', 'new table'",
        "ALTER SCHEMA app TRANSFER dbo.[new table]",
    ])
    .await;
    let moved = both
        .round_trip(
            in_relation("new table", ObjectGroup::Triggers, "tr_moved"),
            "app.none",
            "DROP TRIGGER app.tr_moved",
        )
        .await;
    assert_eq!(
        moved,
        "CREATE TRIGGER app.tr_moved ON app.[new table] FOR INSERT AS SELECT 1"
    );
    let table = text(both.ddl(table("new table")).await);
    assert!(table.ends_with(&moved), "{table}");
    let view = text(
        both.ddl(relation("app", "new view", RelationKind::View))
            .await,
    );
    assert!(view.contains("VIEW app.[new view] AS"), "{view}");
    let proc = text(
        both.ddl(DdlTarget::Object {
            scope: ObjectScope::Schema("dbo"),
            group: ObjectGroup::Procedures,
            name: "other_proc",
            arguments: None,
        })
        .await,
    );
    assert_eq!(proc, "CREATE PROC dbo.other_proc AS SELECT 1");
}

async fn sequences_are_recreated(both: &mut Connections) {
    both.setup(&[
        "CREATE SEQUENCE app.s_all AS bigint START WITH 5 INCREMENT BY -2 MINVALUE -100 MAXVALUE 100 CYCLE CACHE 10",
        "CREATE SEQUENCE app.s_plain",
        "CREATE SEQUENCE app.s_wide AS decimal(38,0) NO CACHE",
    ])
    .await;
    let state = "SELECT s.name, CONVERT(nvarchar(50), start_value), CONVERT(nvarchar(50), increment), \
                 CONVERT(nvarchar(50), minimum_value), CONVERT(nvarchar(50), maximum_value), \
                 is_cycling, is_cached, cache_size, TYPE_NAME(user_type_id), precision \
                 FROM sys.sequences s WHERE name LIKE 's[_]%' ORDER BY name";
    let before = common::rows(both.editor.as_mut(), state).await;
    for name in ["s_all", "s_plain", "s_wide"] {
        both.round_trip(
            in_schema(ObjectGroup::Sequences, name),
            "app.none",
            &format!("DROP SEQUENCE app.{name}"),
        )
        .await;
    }
    assert_eq!(common::rows(both.editor.as_mut(), state).await, before);
}

/// 글로 다 옮기지 못하는 테이블은 첫 줄이 알린다. 조용히 다른 테이블이 되지 않는다.
async fn unusual_tables_are_announced(both: &mut Connections) {
    both.setup(&[
        "CREATE TABLE app.temporal (id int PRIMARY KEY,
            f datetime2 GENERATED ALWAYS AS ROW START, t datetime2 GENERATED ALWAYS AS ROW END,
            PERIOD FOR SYSTEM_TIME (f, t)) WITH (SYSTEM_VERSIONING = ON)",
        "CREATE PARTITION FUNCTION pf (int) AS RANGE LEFT FOR VALUES (10, 20)",
        "CREATE PARTITION SCHEME [my ps] AS PARTITION pf ALL TO ([PRIMARY])",
        "CREATE TABLE app.parted (a int NOT NULL, b int, CONSTRAINT pk_parted PRIMARY KEY (a)) ON [my ps] (a)",
        "CREATE INDEX ix_parted ON app.parted (b)",
        "CREATE VIEW app.v_parted WITH SCHEMABINDING AS SELECT a, b FROM app.parted",
        "CREATE UNIQUE CLUSTERED INDEX ix_v_parted ON app.v_parted (a) ON [my ps] (a)",
        "ALTER DATABASE ddl ADD FILEGROUP [second fg]",
        "ALTER DATABASE ddl ADD FILE (NAME = second, FILENAME = '/var/opt/mssql/data/second.ndf', SIZE = 8MB) TO FILEGROUP [second fg]",
        "CREATE TABLE app.placed (a int) ON [second fg]",
        "CREATE TABLE app.node (a int) AS NODE",
        "CREATE DEFAULT app.zero AS 0",
        "CREATE TABLE app.bound (a int NULL)",
        "EXEC sp_bindefault 'app.zero', 'app.bound.a'",
        "CREATE TABLE app.docs (id int PRIMARY KEY, x xml, g geography)",
        "CREATE PRIMARY XML INDEX ix_xml ON app.docs (x)",
        "CREATE SPATIAL INDEX ix_map ON app.docs (g)",
        "SET ANSI_PADDING OFF; SET ANSI_NULLS OFF",
        "CREATE TABLE app.unpadded (a varchar(10), b nvarchar(10), c varbinary(10))",
        "SET ANSI_PADDING ON; SET ANSI_NULLS ON",
        "CREATE TABLE app.tuned (a int PRIMARY KEY, b varchar(max))",
        "ALTER TABLE app.tuned SET (LOCK_ESCALATION = DISABLE)",
        "EXEC sp_tableoption 'app.tuned', 'large value types out of row', 1",
        "ALTER DATABASE ddl SET CHANGE_TRACKING = ON",
        "ALTER TABLE app.tuned ENABLE CHANGE_TRACKING",
    ])
    .await;
    for (name, parts) in [
        (
            "temporal",
            &[
                "시스템 버전 관리",
                "서버가 채우는 열 f",
                "서버가 채우는 열 t",
            ][..],
        ),
        ("parted", &["파티션 구성표 [my ps]"]),
        ("placed", &["파일 그룹 [second fg]"]),
        ("node", &["그래프 노드"]),
        ("bound", &["따로 만들어 붙인 기본값이나 규칙 a"]),
        ("docs", &["XML 인덱스 ix_xml", "SPATIAL 인덱스 ix_map"]),
        (
            "unpadded",
            &[
                "ANSI_NULLS를 끄고 만든 것",
                "ANSI_PADDING을 끄고 만든 열 a",
                "ANSI_PADDING을 끄고 만든 열 c",
            ],
        ),
        ("tuned", &["LOCK_ESCALATION", "out of row", "변경 추적"]),
        ("older", &["DB와 정렬이 다른 열 a"]),
    ] {
        let ddl = text(both.ddl(table(name)).await);
        let first = ddl.lines().next().unwrap_or_default();
        assert!(first.starts_with("-- 이 DDL에 없는 것: "), "{name}: {ddl}");
        for part in parts {
            assert_eq!(first.matches(part).count(), 1, "{name} {part}: {first}");
        }
    }
    // 사용자가 만든 타입에는 `COLLATE`를 붙일 수 없다.
    let older = text(both.ddl(table("older")).await);
    assert!(
        older.contains(
            "\n    a app.Old NULL,\n    b varchar(10) COLLATE Latin1_General_CI_AS NULL\n"
        ),
        "{older}"
    );
    // 하나만 볼 때도 알린다.
    let note = "-- 이 DDL에 없는 것: 파티션 구성표 [my ps]\n";
    for (group, name, statement) in [
        (ObjectGroup::Indexes, "ix_parted", "CREATE NONCLUSTERED"),
        (ObjectGroup::Constraints, "pk_parted", "ALTER TABLE"),
        (ObjectGroup::Indexes, "pk_parted", "ALTER TABLE"),
    ] {
        let ddl = text(both.ddl(in_relation("parted", group, name)).await);
        assert!(ddl.starts_with(&format!("{note}{statement}")), "{ddl}");
    }
    // 뷰의 글 앞에 적으면 다시 만들 때 서버가 뷰의 글로 저장한다.
    let view = text(
        both.ddl(relation("app", "v_parted", RelationKind::View))
            .await,
    );
    assert!(
        view.starts_with("CREATE VIEW app.v_parted") && view.contains(&format!("GO\n\n{note}")),
        "{view}"
    );
    assert_eq!(
        both.ddl(in_relation("docs", ObjectGroup::Indexes, "ix_xml"))
            .await,
        Ddl::Unavailable(DdlGap::Unsupported)
    );
}

/// 2022부터 있는 설정.
async fn newer_settings(both: &mut Connections) {
    both.setup(&[
        "CREATE TABLE app.packed_xml (id int CONSTRAINT pk_xml PRIMARY KEY WITH (XML_COMPRESSION = ON), x xml)",
        "CREATE TABLE app.ordered (a int NULL, b int NULL)",
        "CREATE CLUSTERED COLUMNSTORE INDEX cci_ordered ON app.ordered ORDER (b)",
    ])
    .await;
    let xml = both
        .round_trip(
            table("packed_xml"),
            "app.packed_xml",
            "DROP TABLE app.packed_xml",
        )
        .await;
    assert!(xml.contains("WITH (XML_COMPRESSION = ON)"), "{xml}");
    let note = "-- 이 DDL에 없는 것: 열 저장 인덱스의 차례(ORDER) cci_ordered\n";
    for target in [
        table("ordered"),
        in_relation("ordered", ObjectGroup::Indexes, "cci_ordered"),
    ] {
        let ddl = text(both.ddl(target).await);
        assert!(ddl.starts_with(note), "{ddl}");
    }
}

async fn missing_objects(both: &mut Connections) {
    for target in [
        table("nope"),
        // 테이블도 뷰도 아닌 것.
        table("p_old"),
        relation("nope", "heap", RelationKind::Table),
        in_schema(ObjectGroup::Functions, "nope"),
        in_schema(ObjectGroup::Sequences, "nope"),
        in_schema(ObjectGroup::Indexes, "ix_first"),
        in_relation("Order Items", ObjectGroup::Indexes, "nope"),
        in_relation("Order Items", ObjectGroup::Constraints, "nope"),
        // 다른 테이블의 트리거와 인덱스.
        in_relation("parent", ObjectGroup::Triggers, "tr_first"),
        in_relation("parent", ObjectGroup::Indexes, "ix_first"),
    ] {
        assert_eq!(both.ddl(target).await, Ddl::Missing, "{target:?}");
    }
}

async fn details_of(conn: &mut dyn Connection, name: &str) -> RelationDetails {
    conn.relation_details("app", name)
        .await
        .expect("관계 정보를 읽는다")
        .expect("관계가 있다")
}

fn source<'a>(details: &'a RelationDetails, name: &str) -> Option<&'a ColumnSource> {
    details
        .columns
        .iter()
        .find(|column| &*column.meta.name == name)
        .expect("열이 있다")
        .source
        .as_ref()
}

async fn details(both: &mut Connections) {
    both.setup(&[
        "INSERT INTO app.packed VALUES (1, 1), (2, 2), (3, 3)",
        // 행 밖에 두는 큰 값.
        "CREATE TABLE app.large (a varbinary(max))",
        "INSERT INTO app.large VALUES (CAST(REPLICATE(CAST('x' AS varchar(max)), 1048576) AS varbinary(max)))",
        "INSERT INTO app.heap SELECT value, REPLICATE('x', 100) FROM STRING_SPLIT(REPLICATE('1,', 999) + '1', ',')",
    ])
    .await;
    let tree = both.tree.as_mut();
    let items = details_of(tree, "Order Items").await;
    assert_eq!(items.comment.as_deref(), Some("주문의 '항목'\n둘째 줄"));
    assert_eq!(items.storage.as_deref(), Some("CLUSTERED"));
    assert_eq!(items.estimated_rows, Some(0));
    assert_eq!(
        source(&items, "id"),
        Some(&ColumnSource::Identity(IdentityKind::AutoIncrement))
    );
    assert_eq!(
        source(&items, "price"),
        Some(&ColumnSource::Default("((0))".into()))
    );
    assert_eq!(
        source(&items, "total"),
        Some(&ColumnSource::Generated {
            expression: "([price]*(2))".into(),
            stored: true,
        })
    );
    assert_eq!(source(&items, "memo"), None);
    let name = items
        .columns
        .iter()
        .find(|column| &*column.meta.name == "name")
        .expect("열이 있다");
    assert_eq!(name.comment.as_deref(), Some("이름"));
    assert_eq!(&*name.meta.type_name, "nvarchar(50)");

    let heap = details_of(tree, "heap").await;
    assert_eq!(heap.storage.as_deref(), Some("HEAP"));
    assert_eq!(heap.estimated_rows, Some(1000));
    let sizes = heap.sizes.expect("크기가 있다");
    assert!(sizes.table > 8192 && sizes.indexes == 0, "{sizes:?}");
    assert_eq!(sizes.total, sizes.table);

    // 인덱스의 행은 세지 않고, 크기는 따로 센다.
    let packed = details_of(tree, "packed").await;
    assert_eq!(packed.estimated_rows, Some(3));
    assert!(packed.sizes.expect("크기가 있다").indexes > 0);
    let large = details_of(tree, "large").await.sizes.expect("크기가 있다");
    assert!(large.table > 1_048_576, "{large:?}");

    let plain = details_of(tree, "new view").await;
    assert_eq!(
        (plain.storage, plain.estimated_rows, plain.sizes),
        (None, None, None)
    );
    assert_eq!(
        tree.relation_details("app", "nope").await.expect("읽는다"),
        None
    );
}

/// 정의를 볼 권한이 없으면 서버는 식을 NULL로 준다. 빠진 것을 알리지 않으면 다른 테이블의 글이 된다.
async fn limited_login(running: &Running, both: &mut Connections) {
    both.setup(&[
        "CREATE LOGIN reader WITH PASSWORD = 'dadb-Test-pw2'",
        "CREATE USER reader FOR LOGIN reader",
        "GRANT SELECT ON app.[Order Items] TO reader",
        "GRANT SELECT ON app.heap TO reader",
        "GRANT EXECUTE ON app.f_scalar TO reader",
        "CREATE TYPE app.Number FROM int",
        "CREATE SEQUENCE app.hidden_type AS app.Number",
        "GRANT UPDATE ON app.hidden_type TO reader",
        "GRANT SELECT ON app.older TO reader",
    ])
    .await;
    let mut reader = connect_as(
        running,
        ("reader", "dadb-Test-pw2"),
        ConnectionPurpose::Catalog,
        AccessMode::ReadWrite,
    )
    .await;
    let reader = reader.as_mut();
    let items = text(ddl_of(reader, table("Order Items")).await);
    let first = items.lines().next().unwrap_or_default();
    for hidden in [
        "볼 권한이 없는 기본값 price",
        "볼 권한이 없는 계산 식 total",
        "볼 권한이 없는 제약 ck_price",
        "볼 권한이 없는 제약 fk_parent",
        "볼 권한이 없는 인덱스 ix_filtered",
        "볼 권한이 없는 타입의 열 code",
        "볼 권한이 없는 XML 스키마의 열 shape",
    ] {
        assert!(first.contains(hidden), "{hidden}: {first}");
    }
    // 사용자가 만든 타입은 바탕 타입으로 적는다. 열이 빠지면 안 된다.
    assert!(items.contains("\n    code varchar(10) NOT NULL"), "{items}");
    let older = text(ddl_of(reader, table("older")).await);
    assert!(
        older.contains("\n    a varchar(10) COLLATE Latin1_General_CI_AS NULL")
            && older.contains("\n    b varchar(10) COLLATE Latin1_General_CI_AS NULL"),
        "{older}"
    );
    let sequence = text(ddl_of(reader, in_schema(ObjectGroup::Sequences, "hidden_type")).await);
    assert!(
        sequence.starts_with("-- 이 DDL에 없는 것: 볼 권한이 없는 타입")
            && sequence.contains("CREATE SEQUENCE app.hidden_type AS int"),
        "{sequence}"
    );
    assert!(!items.contains("ix_filtered ON"), "{items}");
    let denied = Ddl::Unavailable(DdlGap::NoPrivilege);
    for target in [
        in_schema(ObjectGroup::Functions, "f_scalar"),
        in_relation("Order Items", ObjectGroup::Indexes, "ix_filtered"),
        in_relation("Order Items", ObjectGroup::Constraints, "ck_price"),
    ] {
        assert_eq!(ddl_of(reader, target).await, denied, "{target:?}");
    }
    // 숨긴 것이 없는 테이블은 같은 글이다.
    assert_eq!(
        ddl_of(reader, table("heap")).await,
        both.ddl(table("heap")).await
    );
    let heap = details_of(reader, "heap").await;
    assert_eq!(heap.estimated_rows, Some(1000));
}

/// 커밋하지 않은 변경이 있어도 읽는다. 편집을 시작할 때 관계 정보를 읽으므로 기다리면 안 된다.
async fn uncommitted_changes_do_not_block(both: &mut Connections) {
    both.setup(&[
        "BEGIN TRAN",
        "INSERT INTO app.parent (a, b, c) VALUES (1, 1, 1)",
        "CREATE TABLE app.fresh (id int NULL)",
    ])
    .await;
    let wait = std::time::Duration::from_secs(5);
    let read = async {
        details_of(both.tree.as_mut(), "parent").await;
        text(ddl_of(both.tree.as_mut(), table("parent")).await);
        text(ddl_of(both.tree.as_mut(), table("fresh")).await)
    };
    let fresh = tokio::time::timeout(wait, read)
        .await
        .expect("잠금을 기다리지 않는다");
    assert_eq!(fresh, "CREATE TABLE app.fresh (\n    id int NULL\n)");
    command(both.editor.as_mut(), "ROLLBACK").await;
    assert_eq!(
        common::scalar(both.editor.as_mut(), "SELECT COUNT(*) FROM app.parent").await,
        Value::Int(0)
    );
}
