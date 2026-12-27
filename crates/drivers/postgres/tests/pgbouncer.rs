//! pgbouncer(transaction 모드)를 거친 연결(#68, 24-8). PostgreSQL 컨테이너와 pgbouncer 컨테이너를 같은
//! Docker 네트워크에 두고, 앱은 pgbouncer에 붙는다.
//!
//! pgbouncer는 서버 연결을 셋 미리 열고(`min_pool_size`) 트랜잭션마다 돌아가며 쓰게 한다
//! (`server_round_robin`). 그래서 한 연결의 조회가 여러 서버 연결에 흩어진다. 준비 문장이 다른 서버 연결로
//! 가면 깨지는 경로를 드러낸다.
//!
//! DDL과 관계 정보 조회(#69)도 트리 연결이 하므로 같이 돈다.
//!
//! 에디터 실행은 준비와 실행이 두 왕복이라 다른 서버 연결로 갈 수 있다. pgbouncer가 준비 문장을 따라가지 않는
//! 설정(`max_prepared_statements = 0`)에서도 되게 소켓 층이 문장의 이름을 없앤다(`unnamed.rs`, #117).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{CHUNK, CHUNK_ROWS, POSTGRES_TAG, all_rows, command, connect, first_chunk, observer};
use dadb_core::{
    AccessMode, Connection, ConnectionConfig, ConnectionPurpose, Ddl, DdlTarget, Driver as _,
    Execution, GroupParent, LoginMethod, NetworkTarget, ObjectGroup, ObjectScope, Password,
    QueryError, RelationKind, Route, Target, TlsMode, Value,
};
use dadb_driver_postgres::PostgresDriver;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, GenericImage, ImageExt};

/// pgbouncer 이미지. 설정을 환경 변수로 받는다.
const PGBOUNCER_IMAGE: &str = "edoburu/pgbouncer";
const PGBOUNCER_TAG: &str = "latest";

struct Pooled {
    _postgres: ContainerAsync<Postgres>,
    _bouncer: ContainerAsync<GenericImage>,
    /// PostgreSQL 컨테이너에 바로 붙는 설정(준비용)
    direct: ConnectionConfig,
    /// pgbouncer를 거치는 설정
    through: ConnectionConfig,
}

/// PostgreSQL 컨테이너와 그 앞의 pgbouncer를 띄운다. `max_prepared_statements`가 `Some`이면 그 값으로 둔다.
async fn start_pooled(max_prepared_statements: Option<u32>) -> Pooled {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("시계가 1970년 뒤다")
        .as_nanos();
    let network = format!("dadb-pgbouncer-{}-{suffix}", std::process::id());
    let pg_name = format!("{network}-pg");
    let postgres = Postgres::default()
        .with_tag(POSTGRES_TAG)
        .with_network(&network)
        .with_container_name(&pg_name)
        .start()
        .await
        .expect("Docker가 켜져 있어야 한다");
    let direct = common::config_for(&postgres).await;
    let mut bouncer = GenericImage::new(PGBOUNCER_IMAGE, PGBOUNCER_TAG)
        .with_exposed_port(5432.tcp())
        .with_wait_for(WaitFor::message_on_stderr("process up"))
        .with_network(&network)
        .with_env_var("DB_HOST", &pg_name)
        .with_env_var("DB_USER", "postgres")
        .with_env_var("DB_PASSWORD", "postgres")
        .with_env_var("DB_NAME", "postgres")
        .with_env_var("AUTH_TYPE", "scram-sha-256")
        .with_env_var("POOL_MODE", "transaction")
        .with_env_var("MIN_POOL_SIZE", "3")
        .with_env_var("SERVER_ROUND_ROBIN", "1");
    if let Some(limit) = max_prepared_statements {
        bouncer = bouncer.with_env_var("MAX_PREPARED_STATEMENTS", limit.to_string());
    }
    let bouncer = bouncer.start().await.expect("pgbouncer가 떠야 한다");
    let port = bouncer
        .get_host_port_ipv4(5432)
        .await
        .expect("5432 포트가 열려 있어야 한다");
    let host = bouncer
        .get_host()
        .await
        .expect("컨테이너 호스트를 알아야 한다")
        .to_string();
    let through = ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host,
            port,
            user: "postgres".into(),
            login: LoginMethod::Password,
            password: Password::new("postgres"),
            database: "postgres".into(),
            tls: TlsMode::Prefer,
            route: Route::Direct,
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: ConnectionPurpose::Catalog,
        commit: dadb_core::CommitMode::Auto,
    };
    Pooled {
        _postgres: postgres,
        _bouncer: bouncer,
        direct,
        through,
    }
}

/// 준비용 객체: 스키마 묶음 셋과 관계 묶음 셋에 하나 이상씩 든다.
const SEED: &str = "CREATE SCHEMA app;
     CREATE TABLE app.t (id int PRIMARY KEY, code text);
     CREATE INDEX t_code ON app.t (code);
     CREATE FUNCTION app.f(a int) RETURNS int LANGUAGE sql AS 'SELECT a';
     CREATE PROCEDURE app.p() LANGUAGE sql AS 'SELECT 1';
     CREATE SEQUENCE app.s;
     CREATE FUNCTION app.noop() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NEW; END';
     CREATE TRIGGER t_touch BEFORE UPDATE ON app.t FOR EACH ROW EXECUTE FUNCTION app.noop();";

/// [`SEED`] 뒤 [`tree_round`]가 내는 요약. DDL은 문장 수다(테이블, 인덱스, 트리거).
const TREE_ROUND: [&str; 13] = [
    "schemas: 2",
    "relations: 1",
    "columns: 2",
    "search_path: 1",
    "Functions: 2",
    "Procedures: 1",
    "Sequences: 1",
    "Constraints: 1",
    "Indexes: 2",
    "Triggers: 1",
    "ddl t: 3",
    "ddl f: 1",
    "details: 2",
];

/// 트리 연결이 부르는 조회를 모두 한 번씩 부르고, 조회마다 개수나 에러 글을 적는다.
async fn tree_round(conn: &mut dyn Connection) -> Vec<String> {
    let mut seen = Vec::new();
    let mut note = |label: &str, result: Result<usize, QueryError>| {
        seen.push(match result {
            Ok(count) => format!("{label}: {count}"),
            Err(err) => format!("{label}: {err}"),
        });
    };
    note("schemas", conn.schemas().await.map(|list| list.len()));
    note(
        "relations",
        conn.relations("app").await.map(|list| list.len()),
    );
    note(
        "columns",
        conn.columns("app", "t").await.map(|list| list.len()),
    );
    note(
        "search_path",
        conn.search_path().await.map(|list| list.len()),
    );
    for group in conn.object_groups(GroupParent::Schema) {
        let result = conn.objects(ObjectScope::Schema("app"), *group).await;
        note(&format!("{group:?}"), result.map(|list| list.len()));
    }
    let table = ObjectScope::Relation {
        schema: "app",
        relation: "t",
    };
    for group in conn.object_groups(GroupParent::Relation(RelationKind::Table)) {
        let result = conn.objects(table, *group).await;
        note(&format!("{group:?}"), result.map(|list| list.len()));
    }
    let table_ddl = DdlTarget::Relation {
        schema: "app",
        name: "t",
        kind: RelationKind::Table,
    };
    note("ddl t", conn.ddl(table_ddl).await.map(statements));
    let function_ddl = DdlTarget::Object {
        scope: ObjectScope::Schema("app"),
        group: ObjectGroup::Functions,
        name: "f",
        arguments: Some("a integer"),
    };
    note("ddl f", conn.ddl(function_ddl).await.map(statements));
    note(
        "details",
        conn.relation_details("app", "t")
            .await
            .map(|details| details.map_or(0, |details| details.columns.len())),
    );
    seen
}

/// DDL 글의 문장 수. 글이 아니면 0이다.
fn statements(ddl: Ddl) -> usize {
    match ddl {
        Ddl::Text(text) => text.split("\n\n").count(),
        Ddl::Missing | Ddl::Unavailable(_) => 0,
    }
}

/// 트리 조회를 세 번 돈다. 서버 연결이 셋이라 조회마다 다른 서버 연결로 간다.
async fn check_tree(config: &ConnectionConfig) {
    let mut tree = connect(config).await;
    for round in 0..3 {
        assert_eq!(tree_round(&mut *tree).await, TREE_ROUND, "{round}번째");
    }
}

/// pgbouncer가 준비 문장을 따라가지 않아도 트리 조회는 된다(이름 없는 문장, `catalog.rs`).
#[tokio::test(flavor = "multi_thread")]
async fn tree_works_without_prepared_statement_tracking() {
    let pooled = start_pooled(Some(0)).await;
    observer(&pooled.direct)
        .await
        .batch_execute(SEED)
        .await
        .unwrap();

    check_tree(&pooled.through).await;
}

/// pgbouncer 기본 설정(준비 문장을 따라간다)에서 트리, 에디터 실행, 읽기 전용이 모두 된다. 읽기 전용 연결과 읽고
/// 쓰는 연결이 같은 서버 연결들을 나눠 써도 읽기 전용 연결의 쓰기는 늘 거절된다.
#[tokio::test(flavor = "multi_thread")]
async fn tree_editor_and_read_only_work_with_defaults() {
    let pooled = start_pooled(None).await;
    observer(&pooled.direct)
        .await
        .batch_execute(SEED)
        .await
        .unwrap();
    check_tree(&pooled.through).await;

    let mut editor_config = pooled.through.clone();
    editor_config.purpose = ConnectionPurpose::Editor;
    let mut editor = connect(&editor_config).await;
    let mut read_only_config = editor_config.clone();
    read_only_config.access = AccessMode::ReadOnly;
    let mut read_only = PostgresDriver
        .connect(&read_only_config)
        .await
        .expect("읽기 전용 연결이 pgbouncer를 거쳐 맺어져야 한다");
    for round in 0..3 {
        assert_eq!(
            all_rows(&mut *editor, "SELECT 1 AS one").await,
            [[Value::Int(1)]],
            "{round}번째"
        );
        assert_eq!(
            command(
                &mut *editor,
                &format!("INSERT INTO app.t VALUES ({round}, 'x')")
            )
            .await,
            Some(1),
            "{round}번째"
        );
        assert_eq!(
            all_rows(&mut *read_only, "SHOW transaction_read_only").await,
            [[Value::Text("on".into())]],
            "{round}번째"
        );
        let write = read_only
            .execute("CREATE TABLE app.written (x int)")
            .await
            .map(|_| ());
        assert!(
            matches!(&write, Err(QueryError::Server(err)) if &*err.sqlstate == "25006"),
            "{round}번째: {write:?}"
        );
    }
}

/// pgbouncer가 여는 서버 연결 수(`min_pool_size`).
const SERVERS: i64 = 3;

/// 준비 문장을 따라가지 않는 pgbouncer와, 그 앞의 에디터 연결 설정. [`SEED`]를 넣어 둔다.
///
/// pgbouncer는 앱이 붙은 뒤에 서버 연결을 하나씩 늘린다. 다 늘기를 기다려, 문장이 처음부터 여러 서버 연결로 가게 한다.
async fn start_untracked() -> (Pooled, ConnectionConfig) {
    let pooled = start_pooled(Some(0)).await;
    let direct = observer(&pooled.direct).await;
    direct
        .batch_execute(SEED)
        .await
        .expect("준비용 객체를 만들어야 한다");
    let first = observer(&pooled.through).await;
    let start = Instant::now();
    loop {
        first
            .batch_execute("SELECT 1")
            .await
            .expect("pgbouncer를 거쳐 실행되어야 한다");
        let servers: i64 = direct
            .query_one(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE backend_type = 'client backend' AND pid <> pg_backend_pid()",
                &[],
            )
            .await
            .expect("pg_stat_activity를 읽을 수 있어야 한다")
            .get(0);
        if servers >= SERVERS {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{servers}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut editor = pooled.through.clone();
    editor.purpose = ConnectionPurpose::Editor;
    (pooled, editor)
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

/// 준비 문장을 따라가지 않는 pgbouncer 앞에서 에디터가 하는 일이 모두 된다. 서버 연결이 셋이라 세 바퀴 돌면 문장마다
/// 준비와 실행이 다른 서버 연결로 간다.
#[tokio::test(flavor = "multi_thread")]
async fn editor_works_without_prepared_statement_tracking() {
    let (pooled, config) = start_untracked().await;
    observer(&pooled.direct)
        .await
        .batch_execute(
            "CREATE TYPE app.mood AS ENUM ('sad', 'happy');
             CREATE TABLE app.people (id int PRIMARY KEY, mood app.mood, paid money);
             INSERT INTO app.people VALUES (1, 'happy', 12.34);",
        )
        .await
        .unwrap();
    let mut editor = connect(&config).await;

    for round in 0..3 {
        // 처음 보는 타입(enum)은 타입을 조회하는 문장이 더 나간다. 그 문장은 연결 내내 다시 쓴다.
        let sql = "SELECT id, mood FROM app.people ORDER BY id";
        assert_eq!(
            all_rows(&mut *editor, sql).await,
            [[Value::Int(1), text("happy")]],
            "{round}번째"
        );
        let sql = "SELECT paid::numeric::text, paid FROM app.people";
        assert_eq!(
            all_rows(&mut *editor, sql).await[0][0],
            text("12.34"),
            "{round}번째"
        );
        let sql = format!("INSERT INTO app.t VALUES ({round}, 'x')");
        assert_eq!(command(&mut *editor, &sql).await, Some(1), "{round}번째");
        // 셀 편집의 저장처럼 트랜잭션 안에서 읽고 바꾼다.
        command(&mut *editor, "BEGIN").await;
        let sql = format!("SELECT code FROM app.t WHERE id = {round} FOR UPDATE");
        assert_eq!(all_rows(&mut *editor, &sql).await, [[text("x")]]);
        let sql = format!("UPDATE app.t SET code = 'y' WHERE id = {round}");
        assert_eq!(command(&mut *editor, &sql).await, Some(1), "{round}번째");
        command(&mut *editor, "COMMIT").await;
        let sql = "COPY app.people (id, mood) TO STDOUT";
        assert_eq!(
            all_rows(&mut *editor, sql).await,
            [[text("1"), text("happy")]],
            "{round}번째"
        );
        // 매개변수가 든 문장은 지금처럼 보내기 전에 막는다.
        let refused = editor.execute("SELECT $1::int").await.map(|_| ());
        assert!(
            matches!(refused, Err(QueryError::ParametersUnsupported { count: 1 })),
            "{round}번째: {refused:?}"
        );
        // 서버 에러는 그대로 보이고 연결은 계속 쓴다.
        let failed = editor
            .execute("SELECT 1 FROM app.missing")
            .await
            .map(|_| ());
        assert!(
            matches!(&failed, Err(QueryError::Server(err)) if &*err.sqlstate == "42P01"),
            "{round}번째: {failed:?}"
        );
    }
    assert_eq!(
        all_rows(&mut *editor, "SELECT count(*) FROM app.t WHERE code = 'y'").await,
        [[Value::Int(3)]]
    );
}

/// 큰 결과를 묶음으로 끝까지 받고, 도중에 놓아도 다음 문장이 된다.
#[tokio::test(flavor = "multi_thread")]
async fn editor_reads_chunks_without_prepared_statement_tracking() {
    let (_pooled, config) = start_untracked().await;
    let mut editor = connect(&config).await;
    let sql = "SELECT g, repeat('x', 100) FROM generate_series(1, 20000) g";

    for _ in 0..2 {
        let Execution::Rows(mut stream) = editor.execute(sql).await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        let mut next = 1;
        while let Some(chunk) = stream.next_chunk(CHUNK).await.unwrap() {
            assert!(chunk.row_count() <= CHUNK_ROWS);
            for ix in 0..chunk.row_count() {
                assert_eq!(chunk.row(ix).unwrap()[0], Value::Int(next));
                next += 1;
            }
        }
        assert_eq!(next, 20_001);
        drop(stream);

        let first = first_chunk(&mut *editor, sql).await.unwrap().unwrap();
        assert_eq!(first.row_count(), CHUNK_ROWS);
        assert_eq!(all_rows(&mut *editor, "SELECT 1").await, [[Value::Int(1)]]);
    }
}

/// 실행 중인 문장을 취소하면 1초 안에 서버에서 멈추고, 연결은 계속 쓴다.
#[tokio::test(flavor = "multi_thread")]
async fn editor_cancels_without_prepared_statement_tracking() {
    let (pooled, config) = start_untracked().await;
    let observer = observer(&pooled.direct).await;
    let mut editor = connect(&config).await;
    let cancel = editor.cancel_handle();
    // 풀러 뒤라 어느 서버 연결이 도는지는 미리 알 수 없다. 잠든 서버 연결의 수로 본다.
    let sleeping = async || -> i64 {
        observer
            .query_one(
                "SELECT count(*) FROM pg_stat_activity WHERE wait_event = 'PgSleep'",
                &[],
            )
            .await
            .unwrap()
            .get(0)
    };
    let until = async |count: i64| {
        let start = Instant::now();
        while sleeping().await != count {
            assert!(start.elapsed() < Duration::from_secs(5), "{count}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        start.elapsed()
    };

    for round in 0..3 {
        cancel.reset();
        let canceller = async {
            until(1).await;
            cancel.cancel().await.unwrap();
            until(0).await
        };
        let (result, took) =
            tokio::join!(first_chunk(&mut *editor, "SELECT pg_sleep(60)"), canceller);
        assert!(
            matches!(result, Err(QueryError::Cancelled)),
            "{round}번째: {result:?}"
        );
        assert!(took < Duration::from_secs(1), "{round}번째: {took:?}");
        cancel.reset();
        assert_eq!(all_rows(&mut *editor, "SELECT 1").await, [[Value::Int(1)]]);
    }
}

/// 같은 풀러를 쓰는 다른 프로그램이 `s0`, `s1`, …을 만들어 두었어도 우리 문장이 실행된다. `tokio-postgres`를 쓰는
/// 프로그램은 모두 이 이름을 쓴다.
#[tokio::test(flavor = "multi_thread")]
async fn statements_of_other_programs_are_not_run() {
    let (_pooled, config) = start_untracked().await;
    let other = observer(&config).await;
    // 문장 묶음 하나는 서버 연결 하나로 간다. 서버 연결마다 만든다. 이미 만든 연결이면 실패한다.
    let taken = (0..300)
        .map(|number| format!("PREPARE s{number} AS SELECT 'other' AS other"))
        .collect::<Vec<_>>()
        .join(";");
    let mut seeded = 0;
    for _ in 0..12 {
        if other.batch_execute(&taken).await.is_ok() {
            seeded += 1;
        }
    }
    assert_eq!(seeded, SERVERS, "서버 연결마다 만들어야 한다");

    let mut editor = connect(&config).await;
    for round in 0..6 {
        assert_eq!(
            all_rows(&mut *editor, "SELECT 'mine' AS mine").await,
            [[text("mine")]],
            "{round}번째"
        );
    }
}

/// 준비와 실행 사이에 다른 세션이 표의 열을 바꾸면 값을 잘못 읽지 않고 에러로 끝낸다. 연결은 계속 쓴다.
///
/// 처음 보는 enum 열이 있으면 준비한 뒤 타입을 조회한다. 그 조회가 읽는 `pg_range`를 잠가 그사이에 열을 바꾼다.
#[tokio::test(flavor = "multi_thread")]
async fn columns_changed_before_running_are_reported() {
    let (_pg, config) = common::start_postgres().await;
    let watcher = observer(&config).await;
    watcher
        .batch_execute(
            "CREATE TYPE mood AS ENUM ('sad', 'happy');
             CREATE TABLE people (mood mood);
             INSERT INTO people VALUES ('happy');",
        )
        .await
        .unwrap();
    let mut editor = connect(&config).await;
    let pid = common::backend_pid(&mut *editor).await;
    let changer = observer(&config).await;
    changer
        .batch_execute("BEGIN; LOCK TABLE pg_catalog.pg_range IN ACCESS EXCLUSIVE MODE")
        .await
        .unwrap();

    let change = async {
        common::wait_until(
            &watcher,
            pid,
            |activity| {
                activity.and_then(|activity| activity.wait_event.as_deref()) == Some("relation")
            },
            Duration::from_secs(5),
        )
        .await
        .expect("타입 조회가 잠금을 기다려야 한다");
        changer
            .batch_execute("ALTER TABLE people ADD COLUMN age int DEFAULT 7; COMMIT")
            .await
            .unwrap();
    };
    let (result, ()) = tokio::join!(first_chunk(&mut *editor, "SELECT * FROM people"), change);

    let Err(QueryError::Unexpected(err)) = result else {
        panic!("열이 바뀌었다고 알려야 한다: {result:?}");
    };
    assert!(err.to_string().contains("열이 바뀌어"), "{err}");
    assert_eq!(
        all_rows(&mut *editor, "SELECT * FROM people").await,
        [[text("happy"), Value::Int(7)]]
    );
}
