//! 서버의 다른 DB(#161)를 서버로 확인한다: 들어갈 수 있는 것만 나오는지, 받은 이름으로 그대로 연결되는지, `USE`를 따라가는
//! 지금 DB의 이름.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::{MAIN, NetConfig as _, PASSWORD, command, connect, failure, scalar, start};
use dadb_core::{
    AccessMode, Connection, ConnectionConfig, ConnectionPurpose, OtherDatabases, Value,
};

const ODD: &str = "My ]'DB' 한글";

fn on(config: &ConnectionConfig, database: &str) -> ConnectionConfig {
    let mut config = config.clone();
    config.net().database = database.into();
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

fn current(conn: &dyn Connection) -> String {
    conn.database_watch()
        .expect("지금 DB를 알려 줘야 한다")
        .get()
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn databases_list_what_can_be_opened_and_follow_use() {
    let running = start(MAIN).await;
    let config = running.config().await;
    let mut conn = connect(&config).await;
    assert_eq!(conn.other_databases(), OtherDatabases::Listed);
    // DB 이름을 적지 않으면 로그인의 기본 DB다.
    assert_eq!(current(&*conn), "master");
    for sql in [
        "CREATE DATABASE sales",
        "CREATE DATABASE [My ]]'DB' 한글]",
        "CREATE DATABASE stopped",
        "ALTER DATABASE stopped SET OFFLINE",
        &format!("CREATE LOGIN reader WITH PASSWORD = '{PASSWORD}'"),
        "USE sales; CREATE USER reader FOR LOGIN reader; USE master",
    ] {
        command(&mut *conn, sql).await;
    }

    assert_eq!(names(&mut *conn).await, [ODD, "sales"]);

    // 결과가 있는 문장 안에서 바꿔도 따라간다.
    assert_eq!(
        scalar(&mut *conn, "USE sales; SELECT DB_NAME()").await,
        Value::Text("sales".into())
    );
    assert_eq!(current(&*conn), "sales");
    assert_eq!(names(&mut *conn).await, [ODD]);
    failure(&mut *conn, "USE nowhere").await;
    assert_eq!(current(&*conn), "sales");

    let mut tree = on(&config, ODD);
    tree.purpose = ConnectionPurpose::Catalog;
    tree.access = AccessMode::ReadOnly;
    let mut tree = connect(&tree).await;
    assert_eq!(current(&*tree), ODD);
    assert_eq!(names(&mut *tree).await, ["sales"]);

    let mut reader = config.clone();
    reader.net().user = "reader".into();
    let mut reader = connect(&reader).await;
    assert_eq!(names(&mut *reader).await, ["sales"]);
}
