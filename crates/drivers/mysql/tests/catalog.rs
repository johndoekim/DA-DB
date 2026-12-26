//! 스키마 트리 조회를 서버로 확인한다: 시스템 DB, 관계 종류, 열 순서와 키, 지금 DB, 이름(한글, 따옴표,
//! 백슬래시, 대소문자만 다른 이름), 저장 프로그램을 나눠 실행하기, 객체 묶음(#68).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/links.rs"]
mod links;

use common::NetConfig as _;

use dadb_core::{
    ColumnFill, ColumnKey, ColumnMeta, Connection, ConstraintKind, Execution, ForeignTarget,
    GroupParent, IndexKey, Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope,
    OtherDatabases, QueryError, ReferencingKey, RelationInfo, RelationKind, RoutineKind,
    SqlDialect, TriggerEvent, TriggerTiming, statements_to_run,
};

use common::{MARIADB_LATEST, MYSQL_LATEST, Running, Server, all_rows, connect, start};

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

fn relation(name: &str, kind: RelationKind) -> RelationInfo {
    RelationInfo {
        name: name.into(),
        kind,
    }
}

fn column(name: &str, type_name: &str, nullability: Nullability, key: ColumnKey) -> ColumnMeta {
    ColumnMeta {
        name: name.into(),
        type_name: type_name.into(),
        nullability,
        key,
        fill: ColumnFill::Client,
    }
}

async fn checks(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.root_config().await).await;
    let conn: &mut dyn Connection = conn.as_mut();

    // 시스템 DB는 숨긴다.
    let schemas: Vec<_> = conn
        .schemas()
        .await
        .expect("스키마를 읽어야 한다")
        .into_iter()
        .map(|schema| schema.name.to_string())
        .collect();
    for hidden in ["mysql", "information_schema", "performance_schema", "sys"] {
        assert!(!schemas.iter().any(|name| name == hidden), "{schemas:?}");
    }
    assert!(schemas.iter().any(|name| name == "test"), "{schemas:?}");
    // 스키마 목록이 이미 서버의 DB라 다른 DB를 따로 보이지 않는다(#161).
    assert_eq!(conn.other_databases(), OtherDatabases::None);

    // 관계 종류와 이름순.
    setup(
        conn,
        &[
            "CREATE TABLE b_table (id INT UNSIGNED PRIMARY KEY, name VARCHAR(20) NOT NULL, note TEXT)",
            "CREATE VIEW a_view AS SELECT id FROM b_table",
        ],
    )
    .await;
    if server.is_mariadb() {
        setup(
            conn,
            &[
                "CREATE TABLE c_versioned (a INT) WITH SYSTEM VERSIONING",
                "CREATE SEQUENCE d_sequence",
            ],
        )
        .await;
    }
    let relations = conn.relations("test").await.expect("관계를 읽어야 한다");
    let mut expected = vec![
        relation("a_view", RelationKind::View),
        relation("b_table", RelationKind::Table),
    ];
    if server.is_mariadb() {
        expected.push(relation("c_versioned", RelationKind::Table));
    }
    assert_eq!(relations, expected, "{server:?}");

    // 열: 정의 순서, 타입(서버의 COLUMN_TYPE 그대로. MariaDB는 정수 표시 폭을 붙인다), NOT NULL, 기본 키.
    let id_type = if server.is_mariadb() {
        "int(10) unsigned"
    } else {
        "int unsigned"
    };
    assert_eq!(
        conn.columns("test", "b_table")
            .await
            .expect("열을 읽어야 한다"),
        [
            column("id", id_type, Nullability::NotNull, ColumnKey::Primary),
            column(
                "name",
                "varchar(20)",
                Nullability::NotNull,
                ColumnKey::Plain
            ),
            column("note", "text", Nullability::Nullable, ColumnKey::Plain),
        ]
    );

    // 없는 스키마와 관계는 빈 목록이다.
    assert_eq!(conn.relations("nope").await.expect("읽어야 한다"), []);
    assert_eq!(conn.columns("test", "nope").await.expect("읽어야 한다"), []);

    server_filled_columns_are_told_apart(conn).await;
    referencing_keys_are_found(conn).await;
    linked_rows_open(conn).await;
    names_survive_quoting(conn).await;
    search_path_follows_database(&running, conn).await;
    stored_program_is_created_through_split(conn).await;
    objects_are_listed(server, conn).await;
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

/// 참조하는 외래 키(#158): 다른 DB, 여러 열, 자기 참조. 만든 것은 다시 지운다.
async fn referencing_keys_are_found(conn: &mut dyn Connection) {
    setup(
        conn,
        &[
            "CREATE TABLE `부모` (a INT UNIQUE, b INT, boss INT, PRIMARY KEY (a, b), \
               FOREIGN KEY (boss) REFERENCES `부모` (a))",
            "CREATE DATABASE links",
            "CREATE TABLE links.child (y INT, x INT, \
               FOREIGN KEY (x, y) REFERENCES test.`부모` (a, b))",
        ],
    )
    .await;

    assert_eq!(
        conn.referencing_keys("test", "부모")
            .await
            .expect("외래 키를 읽어야 한다"),
        [
            referencing("links", "child", &["x", "y"], &["a", "b"]),
            referencing("test", "부모", &["boss"], &["a"]),
        ]
    );
    assert_eq!(
        conn.referencing_keys("links", "child")
            .await
            .expect("외래 키를 읽어야 한다"),
        []
    );
    setup(conn, &["DROP DATABASE links", "DROP TABLE `부모`"]).await;
}

/// 외래 키로 이어진 행을 여는 문장(#158)이 행을 찾는다. 따옴표와 백슬래시, 소수, 시각, 바이트가 든 키다. 만든 것은
/// 다시 지운다.
async fn linked_rows_open(conn: &mut dyn Connection) {
    let key = "code VARCHAR(40), num DECIMAL(10, 2), at DATETIME(6), raw VARBINARY(16)";
    let columns = "code, num, at, raw";
    let row = r"'O''Neil \\ 한글', 1.50, '2026-12-26 10:00:00.123456', X'00FF'";
    setup(
        conn,
        &[
            "CREATE DATABASE links",
            &format!("CREATE TABLE links.`주문` (no INT, {key}, PRIMARY KEY ({columns}))"),
            &format!(
                "CREATE TABLE item (no INT, {key}, \
                   FOREIGN KEY ({columns}) REFERENCES links.`주문` ({columns}))"
            ),
            &format!("INSERT INTO links.`주문` VALUES (1, {row}), (2, 'x', 1, NOW(), X'01')"),
            &format!(
                "INSERT INTO item VALUES (11, {row}), (12, {row}), (13, NULL, NULL, NULL, NULL)"
            ),
        ],
    )
    .await;

    let my = SqlDialect::MySql;
    assert_eq!(
        links::linked_rows(conn, my, "SELECT * FROM item ORDER BY no", 1).await,
        ["→ 주문: 1"]
    );
    assert_eq!(
        links::linked_rows(conn, my, "SELECT * FROM links.`주문` ORDER BY no", 0).await,
        ["← item: 11, 12"]
    );
    setup(conn, &["DROP TABLE item", "DROP DATABASE links"]).await;
}

/// 서버가 값을 정하는 열(#157)은 자동 번호와 생성 열이다. 식으로 된 기본값(`DEFAULT_GENERATED`)이 있는 열은 값을 줄 수
/// 있다. 테이블은 다시 지운다.
async fn server_filled_columns_are_told_apart(conn: &mut dyn Connection) {
    use ColumnFill::{Client, Server};
    setup(
        conn,
        &["CREATE TABLE filled (id INT AUTO_INCREMENT PRIMARY KEY, \
             made TIMESTAMP DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP, \
             code VARCHAR(40) DEFAULT (UUID()), \
             plain INT, \
             twice INT GENERATED ALWAYS AS (plain * 2) VIRTUAL, \
             thrice INT GENERATED ALWAYS AS (plain * 3) STORED)"],
    )
    .await;

    let columns = conn
        .columns("test", "filled")
        .await
        .expect("열을 읽어야 한다");

    let fills: Vec<_> = columns.iter().map(|c| (&*c.name, c.fill)).collect();
    assert_eq!(
        fills,
        [
            ("id", Server),
            ("made", Client),
            ("code", Client),
            ("plain", Client),
            ("twice", Server),
            ("thrice", Server),
        ]
    );
    setup(conn, &["DROP TABLE filled"]).await;
}

/// 한글, 따옴표, 백슬래시, 대소문자만 다른 이름도 그 관계만 찾는다(이름은 16진 리터럴로 넣는다).
async fn names_survive_quoting(conn: &mut dyn Connection) {
    setup(
        conn,
        &[
            "CREATE TABLE `주문` (`금액` INT)",
            r"CREATE TABLE `a'b\c` (x INT)",
            "CREATE TABLE `Case` (upper_col INT)",
            "CREATE TABLE `case` (lower_col INT)",
        ],
    )
    .await;
    let names: Vec<_> = conn
        .relations("test")
        .await
        .expect("관계를 읽어야 한다")
        .into_iter()
        .map(|relation| relation.name.to_string())
        .collect();
    for name in ["주문", r"a'b\c", "Case", "case"] {
        assert!(names.iter().any(|found| found == name), "{name}: {names:?}");
    }
    // 대소문자만 다른 이름은 읽을 때마다 같은 순서다(바이트 순서).
    let at = |wanted: &str| names.iter().position(|found| found == wanted);
    assert!(at("Case") < at("case"), "{names:?}");
    let column_names = |columns: Vec<ColumnMeta>| -> Vec<String> {
        columns.into_iter().map(|c| c.name.to_string()).collect()
    };
    assert_eq!(
        column_names(conn.columns("test", "주문").await.expect("읽어야 한다")),
        ["금액"]
    );
    assert_eq!(
        column_names(conn.columns("test", r"a'b\c").await.expect("읽어야 한다")),
        ["x"]
    );
    assert_eq!(
        column_names(conn.columns("test", "Case").await.expect("읽어야 한다")),
        ["upper_col"]
    );
    assert_eq!(
        column_names(conn.columns("test", "case").await.expect("읽어야 한다")),
        ["lower_col"]
    );
}

/// 지금 DB가 스키마 없이 쓴 이름을 찾는 곳이다. DB 없이 연결하면 빈 목록이다.
async fn search_path_follows_database(running: &Running, conn: &mut dyn Connection) {
    let names: Vec<_> = conn
        .search_path()
        .await
        .expect("읽어야 한다")
        .into_iter()
        .map(|schema| schema.name.to_string())
        .collect();
    assert_eq!(names, ["test"]);

    let mut config = running.root_config().await;
    config.net().database = String::new();
    let mut without_db = connect(&config).await;
    assert_eq!(without_db.search_path().await.expect("읽어야 한다"), []);
}

/// 에디터가 나누는 그대로 실행하면 저장 프로그램이 만들어진다(본문의 `;`에서 나누지 않는다).
async fn stored_program_is_created_through_split(conn: &mut dyn Connection) {
    let script = "CREATE TABLE audit (n INT);\n\
        CREATE PROCEDURE add_audit(IN v INT)\n\
        BEGIN\n\
          DECLARE x INT DEFAULT 0;\n\
          IF v > 0 THEN SET x = v; ELSE SET x = -v; END IF;\n\
          CASE WHEN x > 100 THEN SET x = 100; ELSE BEGIN END; END CASE;\n\
          INSERT INTO audit VALUES (x);\n\
        END;\n\
        CREATE TRIGGER audit_check BEFORE INSERT ON audit FOR EACH ROW\n\
        BEGIN\n\
          IF NEW.n IS NULL THEN SET NEW.n = 0; END IF;\n\
        END;\n\
        CALL add_audit(-7);";
    let statements = statements_to_run(script, 0..script.len(), SqlDialect::MySql);
    assert_eq!(statements.len(), 4, "{statements:?}");
    for range in statements {
        let sql = &script[range];
        run(conn, sql)
            .await
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
    }
    assert_eq!(
        all_rows(conn, "SELECT n FROM audit").await,
        [[dadb_core::Value::Int(7)]]
    );
}

fn texts(items: &[&str]) -> Box<[Box<str>]> {
    items.iter().map(|item| (*item).into()).collect()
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

fn trigger(name: &str, timing: TriggerTiming, event: TriggerEvent) -> ObjectInfo {
    ObjectInfo {
        name: Some(name.into()),
        detail: ObjectDetail::Trigger {
            timing,
            events: Box::new([event]),
        },
    }
}

fn relation_scope(relation: &str) -> ObjectScope<'_> {
    ObjectScope::Relation {
        schema: "objs",
        relation,
    }
}

/// 새 묶음(#68): 묶음 표가 서버 종류를 따르고, 묶음마다 객체와 정보가 맞다. 다른 확인과 섞이지 않게 DB `objs`에 만든다.
async fn objects_are_listed(server: Server, conn: &mut dyn Connection) {
    let mariadb = server.is_mariadb();
    let mut statements = vec![
        "CREATE DATABASE objs",
        "CREATE TABLE objs.parent (a INT, b INT, PRIMARY KEY (a, b), UNIQUE KEY parent_ba (b, a))",
        "CREATE TABLE objs.child (
             id INT PRIMARY KEY,
             code VARCHAR(20) UNIQUE,
             pa INT,
             pb INT,
             qty INT,
             KEY child_multi (pa, pb),
             CONSTRAINT child_qty_check CHECK (qty > 0),
             CONSTRAINT child_parent_fk FOREIGN KEY (pb, pa) REFERENCES objs.parent (b, a)
         )",
        "CREATE TRIGGER objs.child_before BEFORE INSERT ON objs.child FOR EACH ROW SET NEW.qty = COALESCE(NEW.qty, 1)",
        "CREATE TRIGGER objs.child_after AFTER DELETE ON objs.child FOR EACH ROW SET @deleted = 1",
        "CREATE FUNCTION objs.touch(a INT, s VARCHAR(10)) RETURNS INT DETERMINISTIC RETURN a",
        "CREATE FUNCTION objs.`한글`() RETURNS INT DETERMINISTIC RETURN 1",
        "CREATE PROCEDURE objs.reset(IN n INT, OUT m INT) SET m = n",
        "CREATE TABLE objs.`Case` (x INT PRIMARY KEY)",
        "CREATE TABLE objs.`case` (y INT PRIMARY KEY, KEY k_y (y))",
        r"CREATE TABLE objs.`a'b\c` (x INT, KEY `k'\` (x))",
        // 이름이 같은 다른 종류의 제약: 외래 키와 유일 인덱스(검사 제약은 아래 MySQL 서버에서).
        "CREATE TABLE objs.target (id INT PRIMARY KEY)",
        "CREATE TABLE objs.same (
             id INT PRIMARY KEY,
             pid INT,
             UNIQUE KEY fk_p (pid),
             CONSTRAINT fk_p FOREIGN KEY (pid) REFERENCES objs.target (id),
             UNIQUE KEY u_id (id)
         )",
        // 대소문자만 다른 DB에 이름이 같은 함수.
        "CREATE DATABASE `R`",
        "CREATE DATABASE `r`",
        "CREATE FUNCTION `R`.f(a INT) RETURNS INT DETERMINISTIC RETURN a",
        "CREATE FUNCTION `r`.f(b VARCHAR(5)) RETURNS INT DETERMINISTIC RETURN 1",
    ];
    if mariadb {
        statements.push("CREATE SEQUENCE objs.s1");
    } else {
        // MariaDB에는 식 인덱스가 없다.
        statements.push("CREATE INDEX child_lower ON objs.child ((lower(code)))");
        // MariaDB는 검사 제약 이름이 인덱스 이름과 겹치는 것을 막는다.
        statements.push("ALTER TABLE objs.same ADD CONSTRAINT u_id CHECK (id > 0)");
    }
    setup(conn, &statements).await;
    schema_objects_are_listed(mariadb, conn).await;
    relation_objects_are_listed(mariadb, conn).await;
    relation_names_are_kept_apart(mariadb, conn).await;
}

/// 스키마 묶음: 묶음 표는 서버 종류를 따르고, 함수 인자는 방식 없이, 프로시저 인자는 방식과 함께다.
async fn schema_objects_are_listed(mariadb: bool, conn: &mut dyn Connection) {
    let int = if mariadb { "int(11)" } else { "int" };

    // 묶음 표는 서버 종류(핸드셰이크의 서버 버전 글자)를 따른다.
    let schema_groups: &[ObjectGroup] = if mariadb {
        &[
            ObjectGroup::Functions,
            ObjectGroup::Procedures,
            ObjectGroup::Sequences,
        ]
    } else {
        &[ObjectGroup::Functions, ObjectGroup::Procedures]
    };
    assert_eq!(conn.object_groups(GroupParent::Schema), schema_groups);
    assert_eq!(
        conn.object_groups(GroupParent::Relation(RelationKind::Table)),
        [
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers
        ]
    );
    assert_eq!(
        conn.object_groups(GroupParent::Relation(RelationKind::View)),
        []
    );

    let objs = ObjectScope::Schema("objs");
    assert_eq!(
        conn.objects(objs, ObjectGroup::Functions)
            .await
            .expect("읽어야 한다"),
        [
            routine(
                "touch",
                RoutineKind::Function,
                &format!("a {int}, s varchar(10)")
            ),
            routine("한글", RoutineKind::Function, ""),
        ]
    );
    assert_eq!(
        conn.objects(objs, ObjectGroup::Procedures)
            .await
            .expect("읽어야 한다"),
        [routine(
            "reset",
            RoutineKind::Procedure,
            &format!("IN n {int}, OUT m {int}")
        )]
    );
    // 대소문자만 다른 DB는 늘 같은 순서다(바이트 순서).
    let schemas: Vec<String> = conn
        .schemas()
        .await
        .expect("읽어야 한다")
        .into_iter()
        .map(|schema| schema.name.to_string())
        .collect();
    let at = |wanted: &str| schemas.iter().position(|found| found == wanted);
    assert!(at("R").is_some() && at("R") < at("r"), "{schemas:?}");
    // 대소문자만 다른 DB의 같은 이름 함수는 제 DB의 인자만 갖는다.
    assert_eq!(
        conn.objects(ObjectScope::Schema("R"), ObjectGroup::Functions)
            .await
            .expect("읽어야 한다"),
        [routine("f", RoutineKind::Function, &format!("a {int}"))]
    );
    assert_eq!(
        conn.objects(ObjectScope::Schema("r"), ObjectGroup::Functions)
            .await
            .expect("읽어야 한다"),
        [routine("f", RoutineKind::Function, "b varchar(5)")]
    );
    let sequences = conn
        .objects(objs, ObjectGroup::Sequences)
        .await
        .expect("읽어야 한다");
    if mariadb {
        assert_eq!(
            sequences,
            [ObjectInfo {
                name: Some("s1".into()),
                detail: ObjectDetail::Sequence,
            }]
        );
    } else {
        assert_eq!(sequences, []);
    }
}

/// 관계 묶음: 제약(외래 키 대상 열 순서 포함), 인덱스(식 인덱스는 식), 트리거. 없는 자리는 빈 목록이다.
async fn relation_objects_are_listed(mariadb: bool, conn: &mut dyn Connection) {
    let child = relation_scope("child");
    assert_eq!(
        conn.objects(child, ObjectGroup::Constraints)
            .await
            .expect("읽어야 한다"),
        [
            constraint("PRIMARY", ConstraintKind::PrimaryKey, &["id"]),
            constraint(
                "child_parent_fk",
                ConstraintKind::ForeignKey(ForeignTarget {
                    schema: "objs".into(),
                    relation: "parent".into(),
                    columns: texts(&["b", "a"]),
                }),
                &["pb", "pa"],
            ),
            constraint("child_qty_check", ConstraintKind::Check, &[]),
            constraint("code", ConstraintKind::Unique, &["code"]),
        ]
    );
    let mut indexes = vec![
        index("PRIMARY", IndexKey::Primary, &["id"]),
        index("child_multi", IndexKey::Plain, &["pa", "pb"]),
        index("child_parent_fk", IndexKey::Plain, &["pb", "pa"]),
        index("code", IndexKey::Unique, &["code"]),
    ];
    if !mariadb {
        indexes.insert(1, index("child_lower", IndexKey::Plain, &["lower(`code`)"]));
    }
    assert_eq!(
        conn.objects(child, ObjectGroup::Indexes)
            .await
            .expect("읽어야 한다"),
        indexes
    );
    assert_eq!(
        conn.objects(child, ObjectGroup::Triggers)
            .await
            .expect("읽어야 한다"),
        [
            trigger("child_after", TriggerTiming::After, TriggerEvent::Delete),
            trigger("child_before", TriggerTiming::Before, TriggerEvent::Insert),
        ]
    );

    // 없는 자리는 빈 목록이다.
    assert_eq!(
        conn.objects(ObjectScope::Schema("nope"), ObjectGroup::Functions)
            .await
            .expect("읽어야 한다"),
        []
    );
    assert_eq!(
        conn.objects(relation_scope("nope"), ObjectGroup::Indexes)
            .await
            .expect("읽어야 한다"),
        []
    );
}

/// 대소문자만 다른 이름, 따옴표·백슬래시 이름도 그 관계만 찾는다. 이름이 같은 다른 종류의 제약도 섞이지 않는다.
async fn relation_names_are_kept_apart(mariadb: bool, conn: &mut dyn Connection) {
    assert_eq!(
        conn.objects(relation_scope("Case"), ObjectGroup::Constraints)
            .await
            .expect("읽어야 한다"),
        [constraint("PRIMARY", ConstraintKind::PrimaryKey, &["x"])]
    );
    assert_eq!(
        conn.objects(relation_scope("case"), ObjectGroup::Constraints)
            .await
            .expect("읽어야 한다"),
        [constraint("PRIMARY", ConstraintKind::PrimaryKey, &["y"])]
    );
    assert_eq!(
        conn.objects(relation_scope("Case"), ObjectGroup::Indexes)
            .await
            .expect("읽어야 한다"),
        [index("PRIMARY", IndexKey::Primary, &["x"])]
    );
    assert_eq!(
        conn.objects(relation_scope("case"), ObjectGroup::Indexes)
            .await
            .expect("읽어야 한다"),
        [
            index("PRIMARY", IndexKey::Primary, &["y"]),
            index("k_y", IndexKey::Plain, &["y"]),
        ]
    );
    assert_eq!(
        conn.objects(relation_scope(r"a'b\c"), ObjectGroup::Indexes)
            .await
            .expect("읽어야 한다"),
        [index(r"k'\", IndexKey::Plain, &["x"])]
    );

    // 이름이 같아도 종류가 다른 제약은 제 열과 대상만 갖는다.
    let mut same = vec![
        constraint("PRIMARY", ConstraintKind::PrimaryKey, &["id"]),
        constraint(
            "fk_p",
            ConstraintKind::ForeignKey(ForeignTarget {
                schema: "objs".into(),
                relation: "target".into(),
                columns: texts(&["id"]),
            }),
            &["pid"],
        ),
        constraint("fk_p", ConstraintKind::Unique, &["pid"]),
        constraint("u_id", ConstraintKind::Unique, &["id"]),
    ];
    if !mariadb {
        same.insert(3, constraint("u_id", ConstraintKind::Check, &[]));
    }
    assert_eq!(
        conn.objects(relation_scope("same"), ObjectGroup::Constraints)
            .await
            .expect("읽어야 한다"),
        same
    );
}

#[tokio::test]
async fn mysql_latest_catalog() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest_catalog() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}
