#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::{Duration, Instant};

use common::{backend_pid, connect, observer, start_postgres, wait_until};
use dadb_core::{
    AccessMode, ColumnKey, ColumnMeta, Nullability, QueryError, RelationKind, SqlDialect,
    completion_keywords, quote_identifier,
};

/// 취소한 조회가 멈추기를 기다리는 시간. 로드맵 합격 기준(1초)과 같다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);

fn names<T>(items: &[T], name: impl Fn(&T) -> &str) -> Vec<String> {
    items.iter().map(|item| name(item).to_owned()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn schemas_hide_system_schemas() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    observer
        .batch_execute(
            "CREATE SCHEMA app; CREATE SCHEMA \"Mixed Case\"; CREATE TEMP TABLE tmp (x int);",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let schemas = conn.schemas().await.unwrap();

    assert_eq!(
        names(&schemas, |s| &s.name),
        ["Mixed Case", "app", "public"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn relations_list_kinds_and_hide_partitions() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA app;
             CREATE TABLE app.t (id int);
             CREATE INDEX t_id ON app.t (id);
             CREATE SEQUENCE app.seq;
             CREATE TABLE app.p (d date) PARTITION BY RANGE (d);
             CREATE TABLE app.p_2026 PARTITION OF app.p FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
             CREATE VIEW app.v AS SELECT 1 AS x;
             CREATE MATERIALIZED VIEW app.m AS SELECT 1 AS x;
             CREATE FOREIGN DATA WRAPPER w;
             CREATE SERVER s FOREIGN DATA WRAPPER w;
             CREATE FOREIGN TABLE app.f (x int) SERVER s;",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let relations = conn.relations("app").await.unwrap();

    let listed: Vec<(&str, RelationKind)> = relations
        .iter()
        .map(|relation| (&*relation.name, relation.kind))
        .collect();
    assert_eq!(
        listed,
        [
            ("f", RelationKind::ForeignTable),
            ("m", RelationKind::MaterializedView),
            ("p", RelationKind::PartitionedTable),
            ("t", RelationKind::Table),
            ("v", RelationKind::View),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn columns_follow_definition_order() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA app;
             CREATE TABLE app.c (b text NOT NULL, a int, x varchar(255), d timestamptz, PRIMARY KEY (a, b));
             ALTER TABLE app.c DROP COLUMN x;",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let columns = conn.columns("app", "c").await.unwrap();

    let column = |name: &str, type_name: &str, nullability, key| ColumnMeta {
        name: name.into(),
        type_name: type_name.into(),
        nullability,
        key,
    };
    assert_eq!(
        columns,
        [
            column("b", "text", Nullability::NotNull, ColumnKey::Primary),
            column("a", "integer", Nullability::NotNull, ColumnKey::Primary),
            column(
                "d",
                "timestamp with time zone",
                Nullability::Nullable,
                ColumnKey::Plain
            ),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn names_arrive_unquoted() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute(
            "CREATE SCHEMA \"Mixed Case\";
             CREATE TABLE \"Mixed Case\".\"a\"\"b\" (x int);
             CREATE TABLE \"Mixed Case\".\"한글\" (x int);",
        )
        .await
        .unwrap();
    let mut conn = connect(&config).await;

    let relations = conn.relations("Mixed Case").await.unwrap();

    assert_eq!(names(&relations, |r| &r.name), ["a\"b", "한글"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_objects_are_empty() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    assert_eq!(conn.relations("nope").await.unwrap(), []);
    assert_eq!(conn.columns("public", "nope").await.unwrap(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn catalog_works_on_read_only_connection() {
    let (_pg, mut config) = start_postgres().await;
    config.access = AccessMode::ReadOnly;
    let mut conn = connect(&config).await;

    let schemas = conn.schemas().await.unwrap();

    assert_eq!(names(&schemas, |s| &s.name), ["public"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn schemas_query_can_be_cancelled() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let mut conn = connect(&config).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();
    // 조회가 pg_namespace를 읽으려다 잠금을 기다리게 한다. 관찰용 연결이 트랜잭션을 연 채로 둔다.
    observer
        .batch_execute("BEGIN; LOCK TABLE pg_catalog.pg_namespace IN ACCESS EXCLUSIVE MODE;")
        .await
        .expect("pg_namespace를 잠글 수 있어야 한다");

    let canceller = async {
        wait_until(
            &observer,
            pid,
            |a| a.and_then(|a| a.wait_event.as_deref()) == Some("relation"),
            Duration::from_secs(5),
        )
        .await
        .expect("조회가 잠금을 기다려야 한다");
        let start = Instant::now();
        cancel.cancel().await.expect("취소 요청을 보내야 한다");
        start
    };
    let (result, start) = tokio::join!(conn.schemas(), canceller);

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
    assert!(start.elapsed() < CANCEL_LIMIT, "{:?}", start.elapsed());
    observer.batch_execute("ROLLBACK").await.unwrap();
    cancel.reset();
    let schemas = conn.schemas().await.unwrap();
    assert_eq!(names(&schemas, |s| &s.name), ["public"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn quote_identifier_agrees_with_server() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let extra = [
        "users", "Users", "my table", "a\"b", "한글", "_x", "x1", "1x", "a$b", "",
    ];
    let mut names: Vec<(String, String, Option<String>)> = observer
        .query(
            "SELECT word, quote_ident(word), catcode::text FROM pg_get_keywords()",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), Some(row.get(2))))
        .collect();
    let extra: Vec<String> = extra.iter().map(|name| (*name).to_owned()).collect();
    for row in observer
        .query(
            "SELECT n, quote_ident(n) FROM unnest($1::text[]) AS n",
            &[&extra],
        )
        .await
        .unwrap()
    {
        names.push((row.get(0), row.get(1), None));
    }

    // 키워드 목록은 다른 버전에서 예약어가 된 단어를 더해 넉넉하게 둘 수 있다. 그런 단어는 이 서버에서
    // 비예약어(`U`)라 서버는 감싸지 않는다. 그 밖에는 서버 결과와 글자까지 같아야 한다.
    for (name, server, catcode) in &names {
        let ours = quote_identifier(name, SqlDialect::Postgres);
        if server != name {
            assert_eq!(
                &*ours, server,
                "서버가 감싸는 이름은 우리도 같게 감싼다: {name:?}"
            );
        } else if ours != name.as_str() {
            assert_eq!(
                catcode.as_deref(),
                Some("U"),
                "우리만 감싸는 이름은 비예약어 키워드뿐이다: {name:?}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn completion_keywords_cover_server() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    let ours = completion_keywords(SqlDialect::Postgres);
    let missing: Vec<String> = observer
        .query("SELECT upper(word) FROM pg_get_keywords() ORDER BY 1", &[])
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<_, String>(0))
        .filter(|word| ours.binary_search(&word.as_str()).is_err())
        .collect();
    assert!(
        missing.is_empty(),
        "자동완성 키워드 목록에 서버 키워드가 빠졌다: {missing:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn search_path_defaults_to_public() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    let path = names(&conn.search_path().await.unwrap(), |schema| &schema.name);

    assert_eq!(path, ["public"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn search_path_follows_set_and_skips_missing() {
    let (_pg, config) = start_postgres().await;
    observer(&config)
        .await
        .batch_execute("CREATE SCHEMA app")
        .await
        .unwrap();
    let mut conn = connect(&config).await;
    drop(
        conn.execute("SET search_path = app, nope, public")
            .await
            .unwrap(),
    );

    let path = names(&conn.search_path().await.unwrap(), |schema| &schema.name);

    assert_eq!(path, ["app", "public"]);
}
