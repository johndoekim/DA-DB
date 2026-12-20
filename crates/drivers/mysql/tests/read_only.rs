//! 읽기 전용 연결: 걸고 확인한다, 데이터·스키마 쓰기는 서버가 거절한다(수행계획서 3.8절).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{AccessMode, ConnectError, Connection, Driver as _, Execution, QueryError, Value};
use dadb_driver_mysql::MySqlDriver;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use common::{
    MARIADB_LATEST, MARIADB_PREVIOUS, MYSQL_LATEST, MYSQL_PREVIOUS, NetConfig as _, Running,
    Server, all_rows, command, connect, start,
};

async fn run(conn: &mut dyn Connection, sql: &str) -> Result<(), QueryError> {
    if let Execution::Rows(mut stream) = conn.execute(sql).await? {
        while stream.next_chunk(common::CHUNK).await?.is_some() {}
    }
    Ok(())
}

/// 권한으로 거절되는 것과 가르려고 관리자(`root`)로 읽기 전용 연결을 연다.
async fn read_only_root(running: &Running) -> Box<dyn Connection> {
    let mut config = running.root_config().await;
    config.access = AccessMode::ReadOnly;
    connect(&config).await
}

async fn prepare(running: &Running) {
    let mut admin = connect(&running.root_config().await).await;
    for sql in [
        "CREATE TABLE ro (id INT PRIMARY KEY, v INT)",
        "INSERT INTO ro VALUES (1, 1)",
        "CREATE DATABASE ro_db",
    ] {
        run(admin.as_mut(), sql).await.expect("준비해야 한다");
    }
}

/// 약속: 데이터와 스키마 쓰기는 모두 거절된다. 하나라도 통과하면 실패다(멈추고 보고할 일).
#[expect(
    clippy::print_stdout,
    reason = "거절 번호와 기록 묶음 결과를 출력해 단계 보고서에 옮긴다"
)]
async fn writes_are_refused(server: Server) {
    let running = start(server).await;
    prepare(&running).await;
    let mut conn = read_only_root(&running).await;

    assert_eq!(
        all_rows(conn.as_mut(), "SELECT @@SESSION.transaction_read_only").await,
        [[Value::Int(1)]]
    );
    let mut passed = Vec::new();
    let mut codes = Vec::new();
    for sql in [
        "INSERT INTO ro VALUES (2, 2)",
        "UPDATE ro SET v = 3 WHERE id = 1",
        "DELETE FROM ro WHERE id = 1",
        "REPLACE INTO ro VALUES (1, 5)",
        "CREATE TABLE ro2 (a INT)",
        "ALTER TABLE ro ADD c INT",
        "DROP TABLE ro",
        "TRUNCATE ro",
        "CREATE DATABASE ro_db2",
        "DROP DATABASE ro_db",
    ] {
        match run(conn.as_mut(), sql).await {
            Ok(()) => passed.push(sql),
            Err(err) => codes.push((sql, common::native_code(&err))),
        }
    }
    println!("{server:?} 거절 번호: {codes:?}");
    assert!(
        passed.is_empty(),
        "{server:?}: 읽기 전용에서 통과한 쓰기: {passed:?}"
    );
    // 읽기는 된다.
    assert_eq!(
        all_rows(conn.as_mut(), "SELECT v FROM ro").await,
        [[Value::Int(1)]]
    );
}

#[tokio::test]
async fn mysql_latest_refuses_writes() {
    writes_are_refused(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mysql_previous_refuses_writes() {
    writes_are_refused(Server::MySql(MYSQL_PREVIOUS)).await;
}

#[tokio::test]
async fn mariadb_latest_refuses_writes() {
    writes_are_refused(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn mariadb_previous_refuses_writes() {
    writes_are_refused(Server::MariaDb(MARIADB_PREVIOUS)).await;
}

/// MariaDB 11.1 앞에는 `transaction_read_only` 변수가 없고 `tx_read_only`만 있다. 데비안 12·우분투 24.04의
/// 기본 MariaDB(10.11)에서도 읽기 전용 연결이 되어야 한다(시험 버전 밖이라 막지 않는다는 약속).
#[tokio::test]
async fn mariadb_10_11_read_only_is_applied() {
    let running = start(Server::MariaDb("10.11")).await;
    prepare(&running).await;
    let mut conn = read_only_root(&running).await;

    let err = run(conn.as_mut(), "INSERT INTO ro VALUES (2, 2)")
        .await
        .expect_err("읽기 전용이면 거절해야 한다");
    assert_eq!(common::native_code(&err), Some(1792), "{err:?}");
}

/// 기록: 서버 관리 문장과 임시 테이블. 약속에 넣지 않으므로 결과만 적고 실패로 보지 않는다.
#[expect(
    clippy::print_stdout,
    reason = "거절 번호와 기록 묶음 결과를 출력해 단계 보고서에 옮긴다"
)]
async fn server_admin_statements(server: Server) {
    let running = start(server).await;
    prepare(&running).await;
    let mut conn = read_only_root(&running).await;
    let persist = if server.is_mariadb() {
        "SET GLOBAL max_connections = 160"
    } else {
        "SET PERSIST max_connections = 160"
    };
    let mut results = Vec::new();
    for sql in [
        "SET GLOBAL max_connections = 150",
        persist,
        "SELECT 1 INTO OUTFILE '/tmp/dadb-ro.txt'",
        "CREATE USER 'ro_user'@'%' IDENTIFIED BY 'pw'",
        "GRANT SELECT ON test.* TO 'dadb'@'%'",
        "FLUSH PRIVILEGES",
        "CREATE TEMPORARY TABLE tmp (a INT)",
        "INSERT INTO tmp VALUES (1)",
    ] {
        let outcome = match run(conn.as_mut(), sql).await {
            Ok(()) => "통과".to_owned(),
            Err(err) => format!("거절 {:?}", common::native_code(&err)),
        };
        results.push(format!("{sql} → {outcome}"));
    }
    println!("{server:?}\n{}", results.join("\n"));
}

#[tokio::test]
async fn mysql_latest_admin_statements() {
    server_admin_statements(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test]
async fn mariadb_latest_admin_statements() {
    server_admin_statements(Server::MariaDb(MARIADB_LATEST)).await;
}

#[tokio::test]
async fn read_write_connection_can_write() {
    let running = start(Server::MySql(MYSQL_LATEST)).await;
    let mut conn = connect(&running.config().await).await;

    assert_eq!(
        all_rows(conn.as_mut(), "SELECT @@SESSION.transaction_read_only").await,
        [[Value::Int(0)]]
    );
    command(conn.as_mut(), "CREATE TABLE rw (a INT)").await;
    assert_eq!(
        command(conn.as_mut(), "INSERT INTO rw VALUES (1)").await,
        Some(1)
    );
}

/// 인증과 앞 설정 문장은 그대로 잇고, 클라이언트가 읽기 전용을 거는 문장을 보내면 양쪽을 끊는 프록시.
async fn start_cut_at_read_only_proxy(host: String, port: u16) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("프록시가 포트를 열 수 있어야 한다");
    let proxy_port = listener
        .local_addr()
        .expect("프록시 주소를 알아야 한다")
        .port();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(relay_until_read_only(client, host.clone(), port));
        }
    });
    proxy_port
}

async fn relay_until_read_only(client: TcpStream, host: String, port: u16) {
    let server = TcpStream::connect((host.as_str(), port))
        .await
        .expect("프록시가 서버에 닿아야 한다");
    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, mut server_write) = server.into_split();
    let to_client =
        tokio::spawn(async move { tokio::io::copy(&mut server_read, &mut client_write).await });
    // 패킷은 길이(3바이트, 리틀 엔디언)와 순번(1바이트) 뒤에 내용이 온다. `COM_QUERY`는 내용의 첫 바이트가 3이다.
    loop {
        let mut header = [0_u8; 4];
        if client_read.read_exact(&mut header).await.is_err() {
            break;
        }
        let length =
            usize::from(header[0]) | usize::from(header[1]) << 8 | usize::from(header[2]) << 16;
        let mut payload = vec![0_u8; length];
        client_read
            .read_exact(&mut payload)
            .await
            .expect("패킷을 읽어야 한다");
        let sets_read_only =
            payload.first() == Some(&3) && payload.windows(9).any(|window| window == b"READ ONLY");
        if sets_read_only {
            break;
        }
        server_write
            .write_all(&header)
            .await
            .expect("패킷을 넘겨야 한다");
        server_write
            .write_all(&payload)
            .await
            .expect("패킷을 넘겨야 한다");
    }
    to_client.abort();
}

/// 읽기 전용을 거는 사이 연결이 끊기면 연결 실패다. 연결 풀러 안내(`ReadOnlyNotApplied`)는 서버가 설정을 받지
/// 않았을 때만이다(#75, 20-7).
#[tokio::test]
async fn read_only_lost_connection_is_not_pooler() {
    let running = start(Server::MariaDb(MARIADB_LATEST)).await;
    let mut config = running.config().await;
    config.net().port =
        start_cut_at_read_only_proxy(config.net_ref().host.clone(), config.net_ref().port).await;
    config.net().host = "127.0.0.1".into();
    config.access = AccessMode::ReadOnly;

    let result = MySqlDriver.connect(&config).await;

    assert!(
        matches!(result, Err(ConnectError::Unreachable(_))),
        "{:?}",
        result.err()
    );
}
