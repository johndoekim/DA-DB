//! 서버의 다른 DB(#161)를 서버로 확인한다: 들어갈 수 있는 것만 나오는지, 받은 이름으로 그대로 연결되는지, 지금 DB의 이름.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{all_rows, connect, observer, start_postgres};
use dadb_core::{Connection, ConnectionConfig, OtherDatabases, Password, Target, Value};

fn on(config: &ConnectionConfig, database: &str) -> ConnectionConfig {
    let mut config = config.clone();
    match &mut config.target {
        Target::Network(network) => network.database = database.into(),
        Target::File(_) => panic!("네트워크 대상이어야 한다"),
    }
    config
}

async fn names(conn: &mut dyn Connection) -> Vec<String> {
    conn.databases()
        .await
        .expect("DB 목록을 읽어야 한다")
        .into_iter()
        .map(|database| database.name.into())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn databases_list_what_can_be_opened() {
    let (_pg, config) = start_postgres().await;
    let observer = observer(&config).await;
    // CREATE DATABASE는 트랜잭션 안에서 돌지 않아 한 문장씩 보낸다.
    for sql in [
        "CREATE DATABASE sales",
        "CREATE DATABASE \"My \"\"DB\"\" 한글\"",
        "CREATE DATABASE closed ALLOW_CONNECTIONS false",
        "CREATE DATABASE a_template IS_TEMPLATE true",
        "CREATE DATABASE private",
        "REVOKE CONNECT ON DATABASE private FROM PUBLIC",
        "CREATE ROLE reader LOGIN PASSWORD 'reader'",
    ] {
        observer.batch_execute(sql).await.unwrap();
    }
    let mut conn = connect(&config).await;
    assert_eq!(conn.other_databases(), OtherDatabases::Listed);

    // 시험 컨테이너의 연결은 `postgres` DB다.
    assert_eq!(
        names(&mut *conn).await,
        ["My \"DB\" 한글", "private", "sales"]
    );

    let mut other = connect(&on(&config, "My \"DB\" 한글")).await;
    assert_eq!(
        all_rows(&mut *other, "SELECT current_database()::text").await,
        [[Value::Text("My \"DB\" 한글".into())]]
    );
    assert_eq!(
        other.database_watch().map(|watch| watch.get().to_string()),
        Some("My \"DB\" 한글".into())
    );
    assert_eq!(names(&mut *other).await, ["postgres", "private", "sales"]);

    let mut reader = config.clone();
    if let Target::Network(network) = &mut reader.target {
        network.user = "reader".into();
        network.password = Password::new("reader");
    }
    let mut reader = connect(&reader).await;
    assert_eq!(names(&mut *reader).await, ["My \"DB\" 한글", "sales"]);
}
