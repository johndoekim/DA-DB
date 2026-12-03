//! 스키마 트리 조회를 서버로 확인한다: 시스템 DB, 관계 종류, 열 순서와 키, 지금 DB, 이름(한글, 따옴표,
//! 백슬래시, 대소문자만 다른 이름), 저장 프로그램을 나눠 실행하기.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::NetConfig as _;

use dadb_core::{
    ColumnKey, ColumnMeta, Connection, Execution, Nullability, QueryError, RelationInfo,
    RelationKind, SqlDialect, statements_to_run,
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

    names_survive_quoting(conn).await;
    search_path_follows_database(&running, conn).await;
    stored_program_is_created_through_split(conn).await;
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

#[tokio::test]
async fn mysql_latest_catalog() {
    checks(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest_catalog() {
    checks(Server::MariaDb(MARIADB_LATEST)).await;
}
