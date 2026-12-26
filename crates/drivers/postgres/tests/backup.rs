//! `pg_dump`, `pg_restore`, `psql`로 백업하고 복원하기(#171).

#[path = "../../../core/tests/common/backup.rs"]
mod backup;
#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use backup::{Tools, inside, restore};
use common::{NetConfig as _, POSTGRES_TAG, connect, observer, start_postgres};
use dadb_core::{
    BackupContent, BackupFormat, BackupOption, BackupScope, ConnectionConfig, Driver as _,
    ToolOutcome,
};
use dadb_driver_postgres::PostgresDriver;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ContainerAsync;

/// 이름에 큰따옴표, 대문자, 한글, 무늬 글자가 들었고 테이블끼리 기댄다.
const SHOP: &str = r#"
    CREATE SCHEMA app;
    CREATE SCHEMA "We""ird";
    CREATE TYPE app.state AS ENUM ('새것', 'old');
    CREATE TABLE app.people (id serial PRIMARY KEY, name text NOT NULL, photo bytea, state app.state);
    CREATE TABLE app."주문.*" (id int PRIMARY KEY, who int REFERENCES app.people, note text);
    CREATE TABLE "We""ird"."A""b" (id int PRIMARY KEY, name text);
    CREATE TABLE "We""ird"."Ab" (id int PRIMARY KEY);
    CREATE VIEW app.names AS SELECT name FROM app.people;
    CREATE FUNCTION app.twice(n int) RETURNS int LANGUAGE sql AS $$ SELECT n * 2 $$;
    CREATE INDEX people_name ON app.people (lower(name));
    COMMENT ON TABLE app.people IS '사람 ''들''';
    INSERT INTO app.people (name, photo, state) VALUES
        ('가나 🙂', '\x00ff0a0d', '새것'), (E'줄\n바꿈\t\\. \\N', NULL, 'old'), ('', '', NULL);
    INSERT INTO app."주문.*" VALUES (1, 1, 'it''s'), (2, 3, NULL);
    INSERT INTO "We""ird"."A""b" VALUES (1, 'x');
"#;

/// 서버와 그 안의 도구. 이 이미지는 `127.0.0.1`에서 온 연결의 비밀번호를 묻지 않아, 컨테이너의 다른 주소로 붙는다.
async fn tools<'c>(container: &'c ContainerAsync<Postgres>, password: &str) -> Tools<'c, Postgres> {
    let address = container
        .get_bridge_ip_address()
        .await
        .expect("컨테이너의 주소를 알아야 한다");
    Tools {
        container,
        commands: PostgresDriver
            .backup_tools()
            .expect("백업 도구가 있는 드라이버다"),
        target: inside(&address.to_string(), 5432, ("postgres", password)),
    }
}

/// `database`에서 `sql`을 실행한다.
async fn run(config: &ConnectionConfig, database: &str, sql: &str) {
    let mut config = config.clone();
    config.net().database = database.into();
    let client = observer(&config).await;
    client
        .batch_execute(sql)
        .await
        .expect("시험 문장이 실행되어야 한다");
}

/// `database`에 있는 테이블과 뷰의 이름.
async fn relations(config: &ConnectionConfig, database: &str) -> Vec<String> {
    let mut config = config.clone();
    config.net().database = database.into();
    let client = observer(&config).await;
    let rows = client
        .query(
            "SELECT table_schema || '/' || table_name FROM information_schema.tables
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema') ORDER BY 1",
            &[],
        )
        .await
        .expect("테이블 목록을 읽어야 한다");
    rows.iter().map(|row| row.get(0)).collect()
}

/// DB 전체를 두 형식으로 백업해 빈 DB에 복원하면 구조와 데이터가 같다.
#[tokio::test]
async fn whole_database_comes_back() {
    let (container, config) = start_postgres().await;
    let tools = tools(&container, "postgres").await;
    run(&config, "postgres", "CREATE DATABASE \"가게 'one'\"").await;
    let shop = "가게 'one'";
    run(&config, shop, SHOP).await;

    let sql = (BackupFormat::Sql, BackupContent::All);
    let ended = tools
        .run(
            shop,
            &backup::backup(BackupScope::Database, sql, &[]),
            "/tmp/sql",
        )
        .await;
    assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
    let expected = tools.statements("/tmp/sql").await;
    assert!(expected.len() > 50, "{expected:?}");

    let archive = (BackupFormat::Archive, BackupContent::All);
    let ended = tools
        .run(
            shop,
            &backup::backup(BackupScope::Database, archive, &[]),
            "/tmp/archive",
        )
        .await;
    assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
    assert!(
        ended
            .messages
            .iter()
            .any(|line| line.contains("app.people")),
        "무엇을 하는지 알린다: {ended:?}"
    );

    for (format, dir) in [
        (BackupFormat::Sql, "/tmp/sql"),
        (BackupFormat::Archive, "/tmp/archive"),
    ] {
        assert_eq!(tools.format_in(dir).await, Some(format));
        let copy = format!("copy_{}", format.extension());
        run(&config, "postgres", &format!("CREATE DATABASE {copy}")).await;
        let ended = tools
            .run(&copy, &restore(BackupScope::Database, format, &[]), dir)
            .await;
        assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
        let again = format!("/tmp/again_{}", format.extension());
        tools
            .run(
                &copy,
                &backup::backup(BackupScope::Database, sql, &[]),
                &again,
            )
            .await;
        assert_eq!(tools.statements(&again).await, expected, "{format:?}");
    }
}

/// 고른 스키마와 테이블만 담는다. 이름의 특별한 글자는 글자 그대로 본다.
#[tokio::test]
async fn only_the_chosen_part_is_saved() {
    let (container, config) = start_postgres().await;
    let tools = tools(&container, "postgres").await;
    run(&config, "postgres", SHOP).await;
    // 이름을 글자 번호로 넘긴다. 한 글자만 다른 테이블이 함께 들어가지 않는지 본다.
    run(
        &config,
        "postgres",
        r#"CREATE SCHEMA "한글 B"; CREATE TABLE "한글 B"."주문😀1a" (); CREATE TABLE "한글 B"."주문가1a" ()"#,
    )
    .await;
    let table = |schema: &str, name: &str| BackupScope::Relation {
        schema: schema.into(),
        name: name.into(),
    };
    for (index, (scope, content, expected)) in [
        (
            BackupScope::Schema("app".into()),
            BackupContent::All,
            vec!["app/names", "app/people", "app/주문.*"],
        ),
        (
            BackupScope::Schema("We\"ird".into()),
            BackupContent::Structure,
            vec!["We\"ird/A\"b", "We\"ird/Ab"],
        ),
        (
            table("We\"ird", "A\"b"),
            BackupContent::All,
            vec!["We\"ird/A\"b"],
        ),
        (
            BackupScope::Schema("한글 B".into()),
            BackupContent::All,
            vec!["한글 B/주문가1a", "한글 B/주문😀1a"],
        ),
        (
            table("한글 B", "주문😀1a"),
            BackupContent::All,
            vec!["한글 B/주문😀1a"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (copy, dir) = (format!("part_{index}"), format!("/tmp/part_{index}"));
        run(&config, "postgres", &format!("CREATE DATABASE {copy}")).await;
        // 테이블만 담은 파일에는 스키마를 만드는 문장이 없다.
        if let BackupScope::Relation { schema, .. } = &scope {
            let schema = schema.replace('"', "\"\"");
            run(&config, &copy, &format!("CREATE SCHEMA \"{schema}\"")).await;
        }
        let kind = (BackupFormat::Archive, content);
        let ended = tools
            .run("postgres", &backup::backup(scope, kind, &[]), &dir)
            .await;
        assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
        let job = restore(BackupScope::Database, BackupFormat::Archive, &[]);
        let ended = tools.run(&copy, &job, &dir).await;
        assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
        assert_eq!(relations(&config, &copy).await, expected);
    }

    let missing = backup::backup(
        table("app", "없음"),
        (BackupFormat::Sql, BackupContent::All),
        &[],
    );
    let ended = tools.run("postgres", &missing, "/tmp/missing").await;
    assert_eq!(ended.outcome, ToolOutcome::Failed, "{ended:?}");
}

/// 실패하면 하나도 바뀌지 않는다. 먼저 지우기를 켜면 바꾸고, 건너뛰기를 켜면 없는 것만 만든다.
#[tokio::test]
async fn failed_restore_changes_nothing() {
    let (container, config) = start_postgres().await;
    let tools = tools(&container, "postgres").await;
    run(&config, "postgres", SHOP).await;
    let whole = [
        "We\"ird/A\"b",
        "We\"ird/Ab",
        "app/names",
        "app/people",
        "app/주문.*",
    ];
    let lose_one = "DROP TABLE IF EXISTS \"We\"\"ird\".\"Ab\"";
    let less: Vec<&str> = whole
        .into_iter()
        .filter(|name| *name != "We\"ird/Ab")
        .collect();
    for (format, dir) in [
        (BackupFormat::Archive, "/tmp/archive"),
        (BackupFormat::Sql, "/tmp/sql"),
    ] {
        run(
            &config,
            "postgres",
            "CREATE TABLE IF NOT EXISTS \"We\"\"ird\".\"Ab\" (id int PRIMARY KEY)",
        )
        .await;
        let kind = (format, BackupContent::All);
        tools
            .run(
                "postgres",
                &backup::backup(BackupScope::Database, kind, &[]),
                dir,
            )
            .await;
        run(&config, "postgres", lose_one).await;

        let job = restore(BackupScope::Database, format, &[]);
        let ended = tools.run("postgres", &job, dir).await;
        assert_eq!(ended.outcome, ToolOutcome::Failed, "{ended:?}");
        assert!(
            ended
                .messages
                .iter()
                .any(|line| line.contains("already exists")),
            "{ended:?}"
        );
        assert_eq!(relations(&config, "postgres").await, less, "{format:?}");

        let job = restore(BackupScope::Database, format, &[BackupOption::SkipErrors]);
        let ended = tools.run("postgres", &job, dir).await;
        assert_eq!(ended.outcome, ToolOutcome::SkippedErrors, "{ended:?}");
        assert_eq!(relations(&config, "postgres").await, whole, "{format:?}");
    }

    // 먼저 지우기는 압축 파일이면 복원할 때, SQL 파일이면 백업할 때 고른다.
    let drop = [BackupOption::DropFirst];
    let job = restore(BackupScope::Database, BackupFormat::Archive, &drop);
    let ended = tools.run("postgres", &job, "/tmp/archive").await;
    assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
    let kind = (BackupFormat::Sql, BackupContent::All);
    tools
        .run(
            "postgres",
            &backup::backup(BackupScope::Database, kind, &drop),
            "/tmp/dropping",
        )
        .await;
    let job = restore(BackupScope::Database, BackupFormat::Sql, &[]);
    let ended = tools.run("postgres", &job, "/tmp/dropping").await;
    assert_eq!(ended.outcome, ToolOutcome::Done, "{ended:?}");
    assert_eq!(relations(&config, "postgres").await, whole);
}

/// 비밀번호가 틀리면 묻지 않고 실패하고, 도구의 글에 비밀번호가 없다. 서버와 도구의 버전을 같게 읽는다.
#[tokio::test]
async fn wrong_password_fails_without_asking() {
    let (container, config) = start_postgres().await;
    let wrong = tools(&container, "wr0ng-pw").await;
    let job = backup::backup(
        BackupScope::Database,
        (BackupFormat::Sql, BackupContent::All),
        &[],
    );
    let ended = wrong.run("postgres", &job, "/tmp/none").await;
    assert_eq!(ended.outcome, ToolOutcome::Failed);
    let said = ended.messages.join("\n");
    assert!(said.contains("password authentication failed"), "{said}");
    assert!(!said.contains("wr0ng-pw"), "{said}");

    let server = connect(&config).await.server_version();
    let (_, tool) = wrong.program(job.task).await;
    assert_eq!(server, Some(tool));
    assert!(POSTGRES_TAG.starts_with(&tool.major.to_string()), "{tool}");
}
