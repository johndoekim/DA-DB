//! DDL과 관계 정보(#69). 객체를 만들고 DDL을 읽은 뒤, 지우고 그 DDL을 다시 실행해 DDL과 트리가 그대로인지 본다
//! (되돌려 확인). MySQL 서버와 MariaDB 서버의 최신판에서 확인한다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{
    ColumnSource, Connection, Ddl, DdlGap, DdlTarget, Execution, GroupParent, IdentityKind,
    NameScope, ObjectGroup, ObjectScope, Password, QueryError, RelationKind, SqlDialect,
    statements_to_run,
};

use common::{MARIADB_LATEST, MYSQL_LATEST, NetConfig as _, Server, connect, start};

async fn run(conn: &mut dyn Connection, sql: &str) -> Result<(), QueryError> {
    if let Execution::Rows(mut stream) = conn.execute(sql).await? {
        while stream.next_chunk(common::CHUNK).await?.is_some() {}
    }
    Ok(())
}

async fn setup(conn: &mut dyn Connection, statements: &[&str]) {
    for sql in statements {
        run(conn, sql)
            .await
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
    }
}

fn text(ddl: Ddl) -> String {
    match ddl {
        Ddl::Text(text) => text,
        other => panic!("DDL 글이 와야 한다: {other:?}"),
    }
}

/// 트리가 보는 DB `test`와, 관계마다 그 DDL(서버의 `SHOW CREATE` 글이라 서버가 아는 것을 다 담는다).
async fn snapshot(conn: &mut dyn Connection) -> Vec<String> {
    let mut seen = Vec::new();
    for relation in conn.relations("test").await.expect("관계 목록") {
        let columns = conn
            .columns("test", &relation.name)
            .await
            .expect("관계의 열");
        let ddl = conn
            .ddl(DdlTarget::Relation {
                schema: "test",
                name: &relation.name,
                kind: relation.kind,
            })
            .await
            .expect("관계의 DDL");
        seen.push(format!("{relation:?} {columns:?}\n{ddl:?}"));
        for group in conn.object_groups(GroupParent::Relation(relation.kind)) {
            let scope = ObjectScope::Relation {
                schema: "test",
                relation: &relation.name,
            };
            let objects = conn.objects(scope, *group).await.expect("관계의 묶음");
            seen.push(format!("{} {group:?} {objects:?}", relation.name));
        }
    }
    for group in conn.object_groups(GroupParent::Schema) {
        let objects = conn
            .objects(ObjectScope::Schema("test"), *group)
            .await
            .expect("스키마의 묶음");
        seen.push(format!("{group:?} {objects:?}"));
    }
    seen
}

/// DDL을 읽고, `drop`으로 지운 뒤 그 DDL을 에디터의 문장 나누기대로 실행한다. 다시 읽은 DDL과 트리가 처음과 같아야
/// 한다. 읽은 DDL을 돌려준다.
async fn round_trip(conn: &mut dyn Connection, target: DdlTarget<'_>, drop: &str) -> String {
    let ddl = text(conn.ddl(target).await.expect("DDL을 읽는다"));
    let before = snapshot(conn).await;
    setup(conn, &[drop]).await;
    for range in statements_to_run(&ddl, 0..ddl.len(), SqlDialect::MySql) {
        let sql = &ddl[range];
        run(conn, sql)
            .await
            .unwrap_or_else(|err| panic!("{sql}\n{err:?}"));
    }
    let again = conn.ddl(target).await.expect("DDL을 다시 읽는다");
    assert_eq!(text(again), ddl, "다시 읽은 DDL");
    assert_eq!(snapshot(conn).await, before, "트리:\n{ddl}");
    ddl
}

fn relation(name: &str, kind: RelationKind) -> DdlTarget<'_> {
    DdlTarget::Relation {
        schema: "test",
        name,
        kind,
    }
}

fn in_schema(group: ObjectGroup, name: &str) -> DdlTarget<'_> {
    DdlTarget::Object {
        scope: ObjectScope::Schema("test"),
        group,
        name,
        arguments: None,
    }
}

fn in_relation<'a>(relation: &'a str, group: ObjectGroup, name: &'a str) -> DdlTarget<'a> {
    DdlTarget::Object {
        scope: ObjectScope::Relation {
            schema: "test",
            relation,
        },
        group,
        name,
        arguments: None,
    }
}

const SEED: &[&str] = &[
    "CREATE TABLE parent (id INT PRIMARY KEY, code VARCHAR(20) NOT NULL)",
    "CREATE TABLE orders (
        id INT NOT NULL AUTO_INCREMENT,
        parent_id INT,
        price DECIMAL(10,2) NOT NULL DEFAULT 0 COMMENT 'it''s\\nprice',
        qty INT NOT NULL DEFAULT 1,
        total DECIMAL(12,2) AS (price * qty) STORED,
        half DECIMAL(12,2) AS (price / 2) VIRTUAL,
        note VARCHAR(100) COMMENT '메모',
        PRIMARY KEY (id),
        UNIQUE KEY u_note (note),
        KEY `한글 키` (qty),
        CONSTRAINT fk_parent FOREIGN KEY (parent_id) REFERENCES parent (id) ON DELETE CASCADE,
        CONSTRAINT price_ok CHECK (price >= 0)
    ) ENGINE=InnoDB COMMENT='주문'",
    "CREATE TRIGGER orders_touch BEFORE UPDATE ON orders FOR EACH ROW
     BEGIN
       IF NEW.qty < 0 THEN SET NEW.qty = 0; END IF;
     END",
    "CREATE VIEW big_orders AS SELECT id, price FROM orders WHERE price > 100
     WITH CASCADED CHECK OPTION",
    "CREATE FUNCTION add_one(a INT) RETURNS INT DETERMINISTIC RETURN a + 1",
    "CREATE PROCEDURE reset_qty(IN n INT)
     BEGIN
       UPDATE orders SET qty = n;
     END",
    // 같은 이름의 고유 키와 외래 키
    "CREATE TABLE same (id INT, p INT, UNIQUE KEY fk_p (p),
        CONSTRAINT fk_p FOREIGN KEY (p) REFERENCES parent (id))",
    // 백틱, 따옴표, 백슬래시, 한글 이름
    "CREATE TABLE `a``b` (`x'y` INT, `역\\슬래시` INT, KEY `k``1` (`x'y`))",
    // 대소문자만 다른 이름(리눅스 서버)
    "CREATE TABLE `Case` (id INT)",
    "CREATE TABLE `case` (id BIGINT)",
    // 열에 적은 검사 제약: MariaDB 서버는 열 줄 안에 두고 열 이름을 제약 이름으로 쓴다.
    "CREATE TABLE checked (qty INT CHECK (qty >= 0))",
];

async fn checks(server: Server) {
    let running = start(server).await;
    let mut root = connect(&running.root_config().await).await;
    let conn: &mut dyn Connection = root.as_mut();
    // 바이너리 로그를 켠 MySQL 서버에서 SUPER 권한이 없는 사용자(`dadb`)도 함수를 만들게 한다.
    setup(conn, &["SET GLOBAL log_bin_trust_function_creators = 1"]).await;
    setup(conn, SEED).await;
    if server.is_mariadb() {
        setup(
            conn,
            &["CREATE SEQUENCE seq START WITH 5 INCREMENT BY 2 MINVALUE 1 MAXVALUE 1000 CACHE 3"],
        )
        .await;
    }

    round_trips(conn, server).await;
    object_round_trips(conn).await;
    key_lines(conn, server).await;
    missing_and_names(conn).await;
    details(conn).await;
    low_privilege(conn, &running).await;
}

/// 테이블(트리거 포함), 뷰, 함수, 프로시저, 시퀀스를 되돌려 확인한다.
async fn round_trips(conn: &mut dyn Connection, server: Server) {
    let orders = round_trip(
        conn,
        relation("orders", RelationKind::Table),
        "DROP TABLE orders",
    )
    .await;
    assert!(orders.starts_with("CREATE TABLE `orders` (\n"), "{orders}");
    assert!(
        orders.contains("COMMENT 'it''s\\nprice'") && orders.contains("COMMENT='주문'"),
        "{orders}"
    );
    // 테이블 뒤에 트리거가 온다. 소유자(DEFINER)는 넣지 않는다.
    assert!(
        orders.contains(";\n\nCREATE TRIGGER") && orders.ends_with("END;"),
        "{orders}"
    );
    assert!(!orders.contains("DEFINER="), "{orders}");

    let view = round_trip(
        conn,
        relation("big_orders", RelationKind::View),
        "DROP VIEW big_orders",
    )
    .await;
    assert!(
        view.starts_with("CREATE ALGORITHM=UNDEFINED SQL SECURITY DEFINER VIEW `big_orders` AS "),
        "{view}"
    );
    assert!(view.ends_with("WITH CASCADED CHECK OPTION;"), "{view}");

    let function = round_trip(
        conn,
        in_schema(ObjectGroup::Functions, "add_one"),
        "DROP FUNCTION add_one",
    )
    .await;
    assert!(
        function.starts_with("CREATE FUNCTION `add_one`(a INT) RETURNS int"),
        "{function}"
    );
    let procedure = round_trip(
        conn,
        in_schema(ObjectGroup::Procedures, "reset_qty"),
        "DROP PROCEDURE reset_qty",
    )
    .await;
    assert!(
        procedure.starts_with("CREATE PROCEDURE `reset_qty`(IN n INT)")
            && procedure.ends_with("END;"),
        "{procedure}"
    );
    if server.is_mariadb() {
        let sequence = round_trip(
            conn,
            in_schema(ObjectGroup::Sequences, "seq"),
            "DROP SEQUENCE seq",
        )
        .await;
        assert!(
            sequence.starts_with("CREATE SEQUENCE `seq` start with 5"),
            "{sequence}"
        );
    }
}

/// 인덱스, 제약, 트리거, 이름에 백틱이 든 테이블을 되돌려 확인한다.
async fn object_round_trips(conn: &mut dyn Connection) {
    let index = round_trip(
        conn,
        in_relation("orders", ObjectGroup::Indexes, "u_note"),
        "ALTER TABLE orders DROP INDEX u_note",
    )
    .await;
    assert_eq!(
        index,
        "ALTER TABLE orders ADD UNIQUE KEY `u_note` (`note`);"
    );
    let foreign = round_trip(
        conn,
        in_relation("orders", ObjectGroup::Constraints, "fk_parent"),
        "ALTER TABLE orders DROP FOREIGN KEY fk_parent",
    )
    .await;
    assert_eq!(
        foreign,
        "ALTER TABLE orders ADD CONSTRAINT `fk_parent` FOREIGN KEY (`parent_id`) \
         REFERENCES `parent` (`id`) ON DELETE CASCADE;"
    );
    let check = round_trip(
        conn,
        in_relation("orders", ObjectGroup::Constraints, "price_ok"),
        "ALTER TABLE orders DROP CONSTRAINT price_ok",
    )
    .await;
    assert!(
        check.starts_with("ALTER TABLE orders ADD CONSTRAINT `price_ok` CHECK ("),
        "{check}"
    );
    let trigger = round_trip(
        conn,
        in_relation("orders", ObjectGroup::Triggers, "orders_touch"),
        "DROP TRIGGER orders_touch",
    )
    .await;
    assert!(
        trigger.starts_with("CREATE TRIGGER") && trigger.ends_with("END;"),
        "{trigger}"
    );

    let quoted = round_trip(
        conn,
        relation("a`b", RelationKind::Table),
        "DROP TABLE `a``b`",
    )
    .await;
    assert!(quoted.starts_with("CREATE TABLE `a``b` (\n"), "{quoted}");
}

/// 인덱스와 제약의 DDL은 `SHOW CREATE TABLE`의 그 줄이다.
async fn key_lines(conn: &mut dyn Connection, server: Server) {
    let cases = [
        (
            in_relation("orders", ObjectGroup::Indexes, "PRIMARY"),
            "ALTER TABLE orders ADD PRIMARY KEY (`id`);",
        ),
        (
            in_relation("orders", ObjectGroup::Constraints, "PRIMARY"),
            "ALTER TABLE orders ADD PRIMARY KEY (`id`);",
        ),
        (
            in_relation("orders", ObjectGroup::Indexes, "한글 키"),
            "ALTER TABLE orders ADD KEY `한글 키` (`qty`);",
        ),
        // 외래 키가 만든 인덱스
        (
            in_relation("orders", ObjectGroup::Indexes, "fk_parent"),
            "ALTER TABLE orders ADD KEY `fk_parent` (`parent_id`);",
        ),
        // 같은 이름의 인덱스는 인덱스만, 제약은 둘 다다.
        (
            in_relation("same", ObjectGroup::Indexes, "fk_p"),
            "ALTER TABLE same ADD UNIQUE KEY `fk_p` (`p`);",
        ),
        (
            in_relation("same", ObjectGroup::Constraints, "fk_p"),
            "ALTER TABLE same ADD UNIQUE KEY `fk_p` (`p`);\n\n\
             ALTER TABLE same ADD CONSTRAINT `fk_p` FOREIGN KEY (`p`) REFERENCES `parent` (`id`);",
        ),
        (
            in_relation("a`b", ObjectGroup::Indexes, "k`1"),
            "ALTER TABLE `a``b` ADD KEY `k``1` (`x'y`);",
        ),
    ];
    for (target, expected) in cases {
        assert_eq!(
            text(conn.ddl(target).await.expect("서버가 답한다")),
            expected,
            "{target:?}"
        );
    }

    // 열에 적은 검사 제약: MySQL 서버는 테이블 줄로 옮기고, MariaDB 서버는 열 줄 안에 둔다.
    let checks = conn
        .objects(
            ObjectScope::Relation {
                schema: "test",
                relation: "checked",
            },
            ObjectGroup::Constraints,
        )
        .await
        .expect("서버가 답한다");
    let name = checks[0].name.as_deref().expect("검사 제약은 이름이 있다");
    let ddl = conn
        .ddl(in_relation("checked", ObjectGroup::Constraints, name))
        .await
        .expect("서버가 답한다");
    if server.is_mariadb() {
        assert_eq!(ddl, Ddl::Unavailable(DdlGap::PartOfTable), "{name}");
    } else {
        let ddl = text(ddl);
        assert!(
            ddl.starts_with(&format!(
                "ALTER TABLE checked ADD CONSTRAINT `{name}` CHECK"
            )),
            "{ddl}"
        );
    }
}

/// 없는 객체와 이름 찾기(대소문자만 다른 이름).
async fn missing_and_names(conn: &mut dyn Connection) {
    let cases = [
        relation("nope", RelationKind::Table),
        in_schema(ObjectGroup::Functions, "nope"),
        // 함수 묶음에서 프로시저를 찾지 않는다.
        in_schema(ObjectGroup::Functions, "reset_qty"),
        in_schema(ObjectGroup::Sequences, "orders"),
        in_relation("orders", ObjectGroup::Indexes, "nope"),
        in_relation("orders", ObjectGroup::Constraints, "nope"),
        in_relation("orders", ObjectGroup::Triggers, "nope"),
        // 다른 테이블의 트리거는 찾지 않는다.
        in_relation("parent", ObjectGroup::Triggers, "orders_touch"),
        in_relation("nope", ObjectGroup::Indexes, "PRIMARY"),
    ];
    for target in cases {
        assert_eq!(
            conn.ddl(target).await.expect("서버가 답한다"),
            Ddl::Missing,
            "{target:?}"
        );
    }
    for (name, column) in [("Case", "`id` int"), ("case", "`id` bigint")] {
        let ddl = text(
            conn.ddl(relation(name, RelationKind::Table))
                .await
                .expect("서버가 답한다"),
        );
        assert!(
            ddl.starts_with(&format!("CREATE TABLE `{name}` (\n  {column}")),
            "{ddl}"
        );
    }
}

/// 관계 정보: 엔진, 행 수 어림, 크기, 주석, 열의 값 출처와 주석. 이름 범위 표도 본다.
async fn details(conn: &mut dyn Connection) {
    setup(
        conn,
        &[
            "INSERT INTO parent VALUES (1, 'a')",
            "INSERT INTO orders (parent_id, price, qty) VALUES (1, 10, 1), (1, 20, 2), (1, 30, 3)",
            "ANALYZE TABLE orders",
        ],
    )
    .await;
    let orders = conn
        .relation_details("test", "orders")
        .await
        .expect("서버가 답한다")
        .expect("테이블이 있다");
    let metas: Vec<_> = orders.columns.iter().map(|c| c.meta.clone()).collect();
    assert_eq!(
        metas,
        conn.columns("test", "orders").await.expect("서버가 답한다")
    );
    let sources: Vec<_> = orders.columns.iter().map(|c| c.source.clone()).collect();
    assert_eq!(
        sources[0],
        Some(ColumnSource::Identity(IdentityKind::AutoIncrement))
    );
    assert_eq!(sources[1], None);
    assert_eq!(sources[2], Some(ColumnSource::Default("0.00".into())));
    assert!(
        matches!(&sources[4], Some(ColumnSource::Generated { expression, stored: true }) if expression.contains("price")),
        "{:?}",
        sources[4]
    );
    assert!(
        matches!(&sources[5], Some(ColumnSource::Generated { expression, stored: false }) if expression.contains("price")),
        "{:?}",
        sources[5]
    );
    assert_eq!(orders.columns[2].comment.as_deref(), Some("it's\nprice"));
    assert_eq!(orders.columns[6].comment.as_deref(), Some("메모"));
    assert_eq!(orders.columns[0].comment, None);
    assert_eq!(orders.estimated_rows, Some(3));
    let sizes = orders.sizes.expect("테이블은 크기가 있다");
    assert!(sizes.table > 0, "{sizes:?}");
    assert_eq!(sizes.total, sizes.table + sizes.indexes);
    assert_eq!(orders.storage.as_deref(), Some("InnoDB"));
    assert_eq!(orders.comment.as_deref(), Some("주문"));

    let view = conn
        .relation_details("test", "big_orders")
        .await
        .expect("서버가 답한다")
        .expect("뷰가 있다");
    assert_eq!(view.columns.len(), 2);
    assert_eq!(
        (
            view.estimated_rows,
            view.sizes,
            view.storage.as_deref(),
            view.comment.as_deref()
        ),
        (None, None, None, None)
    );
    assert_eq!(
        conn.relation_details("test", "nope")
            .await
            .expect("서버가 답한다"),
        None
    );

    // #69 수행계획서 3.5절의 MySQL·MariaDB 줄
    for (group, scope) in [
        (ObjectGroup::Functions, NameScope::Schema),
        (ObjectGroup::Procedures, NameScope::Schema),
        (ObjectGroup::Sequences, NameScope::Schema),
        (ObjectGroup::Triggers, NameScope::Schema),
        (ObjectGroup::Indexes, NameScope::Relation),
        (ObjectGroup::Constraints, NameScope::Relation),
    ] {
        assert_eq!(conn.name_scope(group), scope, "{group:?}");
    }
}

/// 함수 실행 권한만 있는 사용자는 남(root)이 만든 함수의 글을 받지 못한다. 시험 사용자(`dadb`, DB `test`의 모든
/// 권한)는 자기가 만든 함수의 글을 받는다.
async fn low_privilege(root: &mut dyn Connection, running: &common::Running) {
    setup(
        root,
        &[
            "CREATE USER low IDENTIFIED BY 'low-test-pw'",
            "GRANT SELECT ON test.parent TO low",
            "GRANT EXECUTE ON FUNCTION test.add_one TO low",
        ],
    )
    .await;
    let mut config = running.config().await;
    config.net().user = "low".into();
    config.net().password = Password::new("low-test-pw");
    let mut low = connect(&config).await;
    assert_eq!(
        low.ddl(in_schema(ObjectGroup::Functions, "add_one"))
            .await
            .expect("서버가 답한다"),
        Ddl::Unavailable(DdlGap::NoPrivilege)
    );

    let mut user = connect(&running.config().await).await;
    let conn: &mut dyn Connection = user.as_mut();
    setup(
        conn,
        &["CREATE FUNCTION mine() RETURNS INT DETERMINISTIC RETURN 1"],
    )
    .await;
    let mine = text(
        conn.ddl(in_schema(ObjectGroup::Functions, "mine"))
            .await
            .expect("서버가 답한다"),
    );
    assert!(mine.starts_with("CREATE FUNCTION `mine`()"), "{mine}");
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_latest() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_latest() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}
