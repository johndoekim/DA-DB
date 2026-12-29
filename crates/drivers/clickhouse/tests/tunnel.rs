//! SSH 터널과 프록시로 연결한다. 실제 OpenSSH 서버, SOCKS5 프록시와 `ClickHouse` 컨테이너를 쓴다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "dadb-ssh의 시험과 함께 쓰는 도우미다")]
#[path = "../../../ssh/tests/common/proxy.rs"]
mod proxy_server;
#[allow(dead_code, reason = "dadb-ssh의 시험과 함께 쓰는 도우미다")]
#[path = "../../../ssh/tests/common/mod.rs"]
mod ssh_server;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    CHUNK, HTTP, LATEST, NetConfig as _, Running, all_rows, connect, connect_err, failed, start,
};
use dadb_core::{
    AccessMode, ConnectError, ConnectionConfig, ConnectionPurpose, Execution, QueryError, Route,
    SshFailure, Tunnel, Value,
};
use proxy_server::ProxyServer;
use ssh_server::{SshServer, password_auth};

/// 로드맵 합격 기준: 취소하면 1초 안에 멈춘다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);
/// 길의 끝에서만 아는 DB 서버의 이름.
const DB_HOST: &str = "db.internal";
/// 서버가 막힌 보내기를 끊는 시간(30초)을 두 번 넘긴다.
const PAUSE: Duration = Duration::from_secs(75);

struct Tunneled {
    editor: ConnectionConfig,
    tree: ConnectionConfig,
    _ssh: SshServer,
    _server: Running,
}

async fn tunneled() -> Tunneled {
    let server = start(LATEST).await;
    let ssh = SshServer::start_with_hosts("", &[(DB_HOST, server.bridge_ip().await)]).await;
    let tunnel = dadb_ssh::open(ssh.config(password_auth()), ssh.known_hosts())
        .await
        .expect("SSH 서버에 로그인해야 한다");
    let (editor, tree) = (tunnel.editor(), tunnel.tree());
    tunnel.ready().await.expect("두 번째 로그인도 해야 한다");
    let direct = server.config().await;
    Tunneled {
        editor: through(&direct, editor, ConnectionPurpose::Editor),
        tree: through(&direct, tree, ConnectionPurpose::Catalog),
        _ssh: ssh,
        _server: server,
    }
}

/// `path`로 가는 설정. DB는 그 길의 끝에서만 아는 이름이다.
fn through(
    direct: &ConnectionConfig,
    path: Arc<dyn Tunnel>,
    purpose: ConnectionPurpose,
) -> ConnectionConfig {
    let mut config = direct.clone();
    config.purpose = purpose;
    let net = config.net();
    net.host = DB_HOST.into();
    net.port = HTTP;
    net.route = Route::Tunnel(path);
    config
}

/// 큰 결과를 연 채로 다른 길의 조회와 취소가 되고, 멈춰 둔 결과가 끊기지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn results_work_through_tunnel() {
    let tunneled = tunneled().await;
    cancel_an_open_result(&tunneled.editor, &tunneled.tree).await;
    paused_result_continues(&tunneled.editor).await;

    let mut config = tunneled.editor.clone();
    config.access = AccessMode::ReadOnly;
    let mut conn = connect(&config).await;
    let sql = "CREATE TABLE t (n UInt8) ENGINE = Memory";
    assert_eq!(failed(&mut *conn, sql).await, 164);

    // 호스트가 소켓 경로 모양이어도 터널로만 간다.
    config.net().host = "/var/run/clickhouse.sock".into();
    let err = connect_err(&config).await;
    assert!(
        matches!(err, ConnectError::Ssh(SshFailure::TargetUnreachable { .. })),
        "{err:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn results_work_through_proxy() {
    let server = start(LATEST).await;
    let proxy = ProxyServer::with_login(&[(DB_HOST, server.bridge_ip().await)]).await;
    let direct = server.config().await;
    let path = || dadb_ssh::through_proxy(proxy.config());
    let editor = through(&direct, path(), ConnectionPurpose::Editor);
    let tree = through(&direct, path(), ConnectionPurpose::Catalog);

    cancel_an_open_result(&editor, &tree).await;
    paused_result_continues(&editor).await;
}

async fn cancel_an_open_result(editor: &ConnectionConfig, tree: &ConnectionConfig) {
    let mut editor = connect(editor).await;
    let mut tree = connect(tree).await;
    let cancel = editor.cancel_handle();
    cancel.reset();
    {
        // 다 받지 않고 멈추면 길의 버퍼를 모두 채운다.
        let big = "SELECT number, repeat('x', 1000) FROM numbers(100000000000)";
        let Execution::Rows(mut stream) = editor.execute(big).await.expect("실행되어야 한다")
        else {
            panic!("열이 있는 결과여야 한다");
        };
        let first = stream.next_chunk(CHUNK).await.expect("행을 받아야 한다");
        assert!(first.is_some());
        tokio::time::sleep(Duration::from_secs(2)).await;

        let start = Instant::now();
        let found = all_rows(&mut *tree, "SELECT count() > 0 FROM system.databases").await;
        assert_eq!(found, [[Value::Int(1)]]);
        let tree_took = start.elapsed();
        let start = Instant::now();
        cancel.cancel().await.expect("취소 요청을 보내야 한다");
        let cancel_took = start.elapsed();
        let end = loop {
            match stream.next_chunk(CHUNK).await {
                Ok(Some(_)) => {}
                other => break other,
            }
        };
        let end_took = start.elapsed();

        assert!(matches!(end, Err(QueryError::Cancelled)), "{end:?}");
        assert!(tree_took < CANCEL_LIMIT, "{tree_took:?}");
        assert!(cancel_took < CANCEL_LIMIT, "{cancel_took:?}");
        // 막힌 서버의 답을 1초까지 기다린다.
        assert!(end_took < CANCEL_LIMIT * 2, "{end_took:?}");
    }
    cancel.reset();
    assert_eq!(all_rows(&mut *editor, "SELECT 1").await.len(), 1);
}

async fn paused_result_continues(config: &ConnectionConfig) {
    const ROWS: usize = 200_000;
    let mut conn = connect(config).await;
    let sql = format!("SELECT number, repeat('x', 1000) FROM numbers({ROWS})");
    let Execution::Rows(mut stream) = conn.execute(&sql).await.expect("실행되어야 한다")
    else {
        panic!("열이 있는 결과여야 한다");
    };
    let first = stream.next_chunk(CHUNK).await.expect("행을 받아야 한다");
    let got = first.expect("행이 있다").row_count();
    tokio::time::sleep(PAUSE).await;
    assert!(!stream.fully_read(), "아직 보내는 중이어야 한다");
    let rest = common::remaining_rows(stream.as_mut()).await;
    assert_eq!(got + rest.len(), ROWS);
}
