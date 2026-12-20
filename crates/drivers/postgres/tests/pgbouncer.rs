//! pgbouncer(transaction 모드)를 거친 연결(#68, 24-8). PostgreSQL 컨테이너와 pgbouncer 컨테이너를 같은
//! Docker 네트워크에 두고, 앱은 pgbouncer에 붙는다.
//!
//! pgbouncer는 서버 연결을 셋 미리 열고(`min_pool_size`) 트랜잭션마다 돌아가며 쓰게 한다
//! (`server_round_robin`). 그래서 한 연결의 조회가 여러 서버 연결에 흩어진다. 준비 문장이 다른 서버 연결로
//! 가면 깨지는 경로를 드러낸다.
//!
//! DDL과 관계 정보 조회(#69)도 트리 연결이 하므로 같이 돈다.
//!
//! 에디터 실행은 이름 있는 준비 문장이라 pgbouncer가 준비 문장을 따라가지 않는 설정(`max_prepared_statements = 0`)
//! 에서는 실패한다. 이 파일은 그 설정에서 트리만 확인한다(#68 최종 보고서의 남은 일).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{SystemTime, UNIX_EPOCH};

use common::{POSTGRES_TAG, all_rows, command, connect, observer};
use dadb_core::{
    AccessMode, Connection, ConnectionConfig, ConnectionPurpose, Ddl, DdlTarget, Driver as _,
    GroupParent, NetworkTarget, ObjectGroup, ObjectScope, Password, QueryError, RelationKind,
    Route, Target, TlsMode, Value,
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
            password: Password::new("postgres"),
            database: "postgres".into(),
            tls: TlsMode::Prefer,
            route: Route::Direct,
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
