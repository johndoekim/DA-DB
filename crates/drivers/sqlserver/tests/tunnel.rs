//! SSH 터널과 프록시로 연결한다. 실제 OpenSSH 서버, SOCKS5 프록시와 SQL Server 컨테이너를 쓴다.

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

use common::{CHUNK, MAIN, NetConfig as _, Running, connect, scalar, start};
use dadb_core::{
    AccessMode, CommitMode, ConnectError, ConnectionConfig, ConnectionPurpose, Driver as _,
    Execution, LoginMethod, NetworkTarget, Password, QueryError, Route, SshFailure, Target,
    TlsMode, Transport, Tunnel, TunnelStream, Value,
};
use dadb_driver_sqlserver::SqlServerDriver;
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
            port: 1433,
            user: "u".into(),
            login: LoginMethod::Password,
            password: Password::new("pw"),
            database: String::new(),
            tls: TlsMode::Disable,
            route: Route::Tunnel(Arc::new(SilentTunnel)),
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: ConnectionPurpose::Editor,
        commit: CommitMode::Auto,
    };

    let Err(err) = SqlServerDriver.connect(&config).await else {
        panic!("실패해야 한다");
    };

    assert!(
        matches!(
            &err,
            ConnectError::Ssh(SshFailure::TargetUnreachable { host, port: 1433 }) if host == DB_HOST
        ),
        "{err:?}"
    );
}

struct Tunneled {
    editor: ConnectionConfig,
    tree: ConnectionConfig,
    _ssh: SshServer,
    _sqlserver: Running,
}

async fn tunneled() -> Tunneled {
    let sqlserver = start(MAIN).await;
    let ssh = SshServer::start_with_hosts("", &[(DB_HOST, sqlserver.bridge_ip().await)]).await;
    let tunnel = dadb_ssh::open(ssh.config(password_auth()), ssh.known_hosts())
        .await
        .expect("SSH 서버에 로그인해야 한다");
    let (editor, tree) = (tunnel.editor(), tunnel.tree());
    tunnel.ready().await.expect("두 번째 로그인도 해야 한다");
    let direct = sqlserver.config().await;
    Tunneled {
        editor: through(&direct, editor),
        tree: through(&direct, tree),
        _ssh: ssh,
        _sqlserver: sqlserver,
    }
}

/// `path`로 가는 설정. DB는 그 길의 끝에서만 아는 이름이다.
fn through(direct: &ConnectionConfig, path: Arc<dyn Tunnel>) -> ConnectionConfig {
    let mut config = direct.clone();
    let net = config.net();
    net.host = DB_HOST.into();
    net.port = 1433;
    net.route = Route::Tunnel(path);
    config
}

/// 큰 결과를 연 채로 다른 길의 조회와 취소가 된다. TLS와 읽기 전용도 터널 안에서 된다.
///
/// 취소 요청은 결과를 받던 그 연결로 나간다. 받는 쪽이 밀려 있어도 보내는 쪽은 막히지 않아야 한다.
#[tokio::test(flavor = "multi_thread")]
async fn works_through_tunnel() {
    let tunneled = tunneled().await;
    query_and_cancel(&tunneled.editor, &tunneled.tree).await;
}

/// SOCKS5 프록시로도 같다(#184).
#[tokio::test(flavor = "multi_thread")]
async fn works_through_proxy() {
    let sqlserver = start(MAIN).await;
    let proxy = ProxyServer::with_login(&[(DB_HOST, sqlserver.bridge_ip().await)]).await;
    let direct = sqlserver.config().await;
    let config = through(&direct, dadb_ssh::through_proxy(proxy.config()));

    query_and_cancel(&config, &config).await;
}

async fn query_and_cancel(editor_config: &ConnectionConfig, tree: &ConnectionConfig) {
    let mut editor = connect(editor_config).await;
    let mut tree = connect(tree).await;
    assert_eq!(scalar(&mut *tree, "SELECT 1").await, Value::Int(1));
    // 다 받지 않고 멈추면 SSH 창과 버퍼를 모두 채운다(약 800 MB).
    let big = "SELECT TOP (100000) REPLICATE('x', 8000) \
               FROM sys.all_columns AS a CROSS JOIN sys.all_columns AS b";
    let cancel = editor.cancel_handle();
    cancel.reset();

    {
        let Execution::Rows(mut stream) = editor.execute(big).await.expect("실행되어야 한다")
        else {
            panic!("열이 있는 결과여야 한다");
        };
        stream
            .next_chunk(CHUNK)
            .await
            .expect("첫 묶음을 받아야 한다");
        tokio::time::sleep(Duration::from_secs(2)).await;

        let start = Instant::now();
        assert_eq!(scalar(&mut *tree, "SELECT 2").await, Value::Int(2));
        let tree_took = start.elapsed();
        let start = Instant::now();
        cancel.cancel().await.expect("취소 요청을 보내야 한다");
        let cancel_took = start.elapsed();
        let end = loop {
            match stream.next_chunk(CHUNK).await {
                Ok(Some(_)) => {}
                other => break other.map(|_| ()),
            }
        };

        assert!(matches!(end, Err(QueryError::Cancelled)), "{end:?}");
        assert!(tree_took < CANCEL_LIMIT, "{tree_took:?}");
        assert!(cancel_took < CANCEL_LIMIT, "{cancel_took:?}");
    }
    cancel.reset();
    assert_eq!(scalar(&mut *editor, "SELECT 1").await, Value::Int(1));

    let mut config = editor_config.clone();
    config.net().tls = TlsMode::Require;
    config.access = AccessMode::ReadOnly;
    let mut conn = connect(&config).await;
    assert_eq!(conn.transport(), Transport::Tls);
    let err = common::failure(&mut *conn, "CREATE TABLE t (a int)").await;
    assert_eq!(err.native_code, Some(3_930));
}
