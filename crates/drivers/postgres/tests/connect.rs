#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::net::TcpListener;
use std::time::Instant;

use common::{all_rows, connect, start_postgres};
use dadb_core::{ConnectError, Driver, Password, Value};
use dadb_driver_postgres::{CONNECT_TIMEOUT, PostgresDriver};

#[tokio::test(flavor = "multi_thread")]
async fn connects_and_runs_a_query() {
    let (_pg, config) = start_postgres().await;
    let mut conn = connect(&config).await;

    assert_eq!(PostgresDriver.id(), "postgres");
    assert_eq!(
        all_rows(&mut *conn, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_is_rejected_without_leaking_it() {
    let (_pg, mut config) = start_postgres().await;
    config.password = Password::new("wrong-pw-7f3a");

    let Err(err) = PostgresDriver.connect(&config).await else {
        panic!("연결이 실패해야 한다");
    };

    let ConnectError::Rejected(server) = &err else {
        panic!("서버가 거절해야 한다: {err:?}");
    };
    assert_eq!(&*server.sqlstate, "28P01");
    assert!(!err.to_string().contains("wrong-pw-7f3a"), "{err}");
    assert!(!format!("{err:?}").contains("wrong-pw-7f3a"), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_database_is_rejected() {
    let (_pg, mut config) = start_postgres().await;
    config.database = "no_such_db".into();

    let Err(err) = PostgresDriver.connect(&config).await else {
        panic!("연결이 실패해야 한다");
    };

    let ConnectError::Rejected(server) = &err else {
        panic!("서버가 거절해야 한다: {err:?}");
    };
    assert_eq!(&*server.sqlstate, "3D000");
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_port_is_unreachable() {
    let (_pg, mut config) = start_postgres().await;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    config.host = "127.0.0.1".into();
    config.port = listener.local_addr().unwrap().port();
    drop(listener);

    let start = Instant::now();
    let Err(err) = PostgresDriver.connect(&config).await else {
        panic!("연결이 실패해야 한다");
    };

    assert!(matches!(err, ConnectError::Unreachable(_)), "{err:?}");
    assert!(start.elapsed() < CONNECT_TIMEOUT, "{:?}", start.elapsed());
}
