//! SSH 터널과 프록시로 연결한다. 실제 OpenSSH 서버, SOCKS5 프록시와 MySQL 컨테이너를 쓴다.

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

use common::NetConfig as _;
use common::{CHUNK, MYSQL_LATEST, Running, Server, all_rows, connect, numbers_sql, start};
use dadb_core::{
    AccessMode, ConnectError, ConnectionConfig, Driver as _, Execution, LoginMethod, NetworkTarget,
    Password, QueryError, Route, SshFailure, Target, TlsMode, Transport, Tunnel, TunnelStream,
};
use dadb_driver_mysql::MySqlDriver;
use proxy_server::ProxyServer;
use ssh_server::{SshServer, password_auth};

/// 로드맵 합격 기준: 취소하면 1초 안에 멈춘다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);
/// SSH 서버만 아는 DB 서버의 이름.
const DB_HOST: &str = "db.internal";

/// SSH 서버가 DB에 닿지 못하고 답도 없는 터널(방화벽이 패킷을 버린다).
struct SilentTunnel;

#[async_trait::async_trait]
impl Tunnel for SilentTunnel {
    async fn connect(&self, _: &str, _: u16) -> Result<Box<dyn TunnelStream>, SshFailure> {
        std::future::pending().await
    }

    async fn connect_cancel(&self, _: &str, _: u16) -> Result<Box<dyn TunnelStream>, SshFailure> {
        std::future::pending().await
    }

    fn lost(&self) -> Option<String> {
        None
    }
}

/// 그 경우 시간 초과가 아니라, SSH 서버에서 DB에 닿지 못했다고 알린다. 드라이버의 연결 제한보다 먼저 알아야 한다.
#[tokio::test(start_paused = true)]
async fn silent_target_is_reported_as_unreachable_from_ssh_server() {
    let config = ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host: DB_HOST.into(),
            port: 3306,
            user: "u".into(),
            login: LoginMethod::Password,
            password: Password::new("pw"),
            database: String::new(),
            tls: TlsMode::Disable,
            route: Route::Tunnel(Arc::new(SilentTunnel)),
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: dadb_core::ConnectionPurpose::Editor,
        commit: dadb_core::CommitMode::Auto,
    };

    let Err(err) = MySqlDriver.connect(&config).await else {
        panic!("실패해야 한다");
    };

    assert!(
        matches!(
            &err,
            ConnectError::Ssh(SshFailure::TargetUnreachable { host, port: 3306 }) if host == DB_HOST
        ),
        "{err:?}"
    );
}

struct Tunneled {
    editor: ConnectionConfig,
    tree: ConnectionConfig,
    _ssh: SshServer,
    _mysql: Running,
}

async fn tunneled() -> Tunneled {
    let mysql = start(Server::MySql(MYSQL_LATEST)).await;
    let ssh = SshServer::start_with_hosts("", &[(DB_HOST, mysql.bridge_ip().await)]).await;
    let tunnel = dadb_ssh::open(ssh.config(password_auth()), ssh.known_hosts())
        .await
        .expect("SSH 서버에 로그인해야 한다");
    let (editor, tree) = (tunnel.editor(), tunnel.tree());
    tunnel.ready().await.expect("두 번째 로그인도 해야 한다");
    let direct = mysql.config().await;
    Tunneled {
        editor: through(&direct, editor),
        tree: through(&direct, tree),
        _ssh: ssh,
        _mysql: mysql,
    }
}

/// `path`로 가는 설정. DB는 그 길의 끝에서만 아는 이름이다.
fn through(direct: &ConnectionConfig, path: Arc<dyn Tunnel>) -> ConnectionConfig {
    let mut config = direct.clone();
    let net = config.net();
    net.host = DB_HOST.into();
    net.port = 3306;
    net.route = Route::Tunnel(path);
    config
}

/// 큰 결과를 연 채로 다른 길의 조회와 취소가 된다.
#[tokio::test(flavor = "multi_thread")]
async fn open_result_can_be_cancelled_through_tunnel() {
    let tunneled = tunneled().await;
    cancel_an_open_result(&tunneled.editor, &tunneled.tree).await;
}

/// SOCKS5 프록시로도 같다. 연결마다 프록시에 새로 닿으므로 받다 만 결과가 취소를 막지 않는다(#184).
#[tokio::test(flavor = "multi_thread")]
async fn open_result_can_be_cancelled_through_proxy() {
    let mysql = start(Server::MySql(MYSQL_LATEST)).await;
    let proxy = ProxyServer::with_login(&[(DB_HOST, mysql.bridge_ip().await)]).await;
    let direct = mysql.config().await;
    let config = through(&direct, dadb_ssh::through_proxy(proxy.config()));

    cancel_an_open_result(&config, &config).await;
}

async fn cancel_an_open_result(editor: &ConnectionConfig, tree: &ConnectionConfig) {
    let mut editor = connect(editor).await;
    let mut tree = connect(tree).await;
    assert_eq!(all_rows(&mut *tree, "SELECT 1").await.len(), 1);
    let numbers = numbers_sql(&mut *editor, 100_000).await;
    assert_eq!(all_rows(&mut *editor, &numbers).await.len(), 100_000);
    // 다 받지 않고 멈추면 SSH 창과 버퍼를 모두 채운다(약 900 MB).
    let big = format!("SELECT n, REPEAT(SHA2(n, 256), 150) FROM ({numbers}) AS t");
    let cancel = editor.cancel_handle();
    cancel.reset();

    {
        let Execution::Rows(mut stream) = editor.execute(&big).await.expect("실행되어야 한다")
        else {
            panic!("열이 있는 결과여야 한다");
        };
        stream
            .next_chunk(CHUNK)
            .await
            .expect("첫 묶음을 받아야 한다");
        tokio::time::sleep(Duration::from_secs(2)).await;

        let start = Instant::now();
        tree.schemas().await.expect("스키마를 읽어야 한다");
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

        assert!(matches!(end, Err(QueryError::Cancelled)), "{end:?}");
        assert!(tree_took < CANCEL_LIMIT, "{tree_took:?}");
        assert!(cancel_took < CANCEL_LIMIT, "{cancel_took:?}");
    }
    cancel.reset();
    assert_eq!(all_rows(&mut *editor, "SELECT 1").await.len(), 1);
}

/// 터널 안의 TLS와 읽기 전용.
#[tokio::test(flavor = "multi_thread")]
async fn tls_and_read_only_work_through_tunnel() {
    let mut tunneled = tunneled().await;
    tunneled.editor.net().tls = TlsMode::Require;
    tunneled.editor.access = AccessMode::ReadOnly;
    let mut conn = connect(&tunneled.editor).await;

    assert_eq!(conn.transport(), Transport::Tls);
    let result = conn.execute("CREATE TABLE t (a INT)").await;

    let Err(QueryError::Server(err)) = result else {
        panic!("서버가 쓰기를 거절해야 한다: {result:?}");
    };
    assert_eq!(err.native_code, Some(1792));
}

/// 호스트가 소켓 경로 모양이어도 터널로만 간다.
#[tokio::test(flavor = "multi_thread")]
async fn unix_path_goes_through_tunnel() {
    let mut tunneled = tunneled().await;
    tunneled.editor.net().host = "/var/run/mysqld/mysqld.sock".into();

    let Err(err) = MySqlDriver.connect(&tunneled.editor).await else {
        panic!("연결되면 안 된다");
    };

    assert!(matches!(err, ConnectError::Ssh(_)), "{err:?}");
}
