//! SSH 터널과 프록시로 연결한다. 실제 OpenSSH 서버, SOCKS5 프록시와 PostgreSQL 컨테이너를 쓴다.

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
use common::tls::{TestCa, TlsProtocol, Validity, ssl_in_use, start_tls_postgres};
use common::{
    CHUNK, all_rows, backend_pid, cancel_during, connect, first_chunk, observer, start_postgres,
    wait_until,
};
use dadb_core::{
    AccessMode, ConnectError, ConnectionConfig, Driver as _, Execution, LoginMethod, NetworkTarget,
    Password, QueryError, Route, SshFailure, Target, TlsMode, Tunnel, TunnelStream, Value,
};
use dadb_driver_postgres::PostgresDriver;
use proxy_server::ProxyServer;
use ssh_server::{SshServer, password_auth};
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ContainerAsync;

/// 로드맵 합격 기준: 취소하면 1초 안에 서버에서 쿼리가 멈춘다.
const CANCEL_LIMIT: Duration = Duration::from_secs(1);
/// SSH 서버만 아는 DB 서버의 이름.
const DB_HOST: &str = "db.internal";
/// 다 받지 않고 멈추면 SSH 창과 버퍼를 모두 채우는 결과(약 2 GB).
const BIG: &str = "SELECT g, repeat(md5(g::text), 30) FROM generate_series(1, 2000000) g";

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
            port: 5432,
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

    let Err(err) = PostgresDriver.connect(&config).await else {
        panic!("실패해야 한다");
    };

    assert!(
        matches!(
            &err,
            ConnectError::Ssh(SshFailure::TargetUnreachable { host, port: 5432 }) if host == DB_HOST
        ),
        "{err:?}"
    );
}

struct Tunneled {
    ssh: SshServer,
    /// SSH 서버를 거치지 않는 설정. 서버 상태를 볼 때 쓴다.
    direct: ConnectionConfig,
    editor: ConnectionConfig,
    tree: ConnectionConfig,
    tunnel: Arc<dyn Tunnel>,
    _postgres: ContainerAsync<Postgres>,
}

/// PostgreSQL 앞에 SSH 서버를 두고 터널을 연다. DB 주소는 SSH 서버에서 본 `db.internal:5432`다.
async fn tunnel_to(postgres: ContainerAsync<Postgres>, direct: ConnectionConfig) -> Tunneled {
    let ip = postgres
        .get_bridge_ip_address()
        .await
        .expect("컨테이너의 주소를 알아야 한다");
    let ssh = SshServer::start_with_hosts("", &[(DB_HOST, ip)]).await;
    let tunnel = dadb_ssh::open(ssh.config(password_auth()), ssh.known_hosts())
        .await
        .expect("SSH 서버에 로그인해야 한다");
    let (editor_path, tree_path) = (tunnel.editor(), tunnel.tree());
    tunnel.ready().await.expect("두 번째 로그인도 해야 한다");
    Tunneled {
        editor: through(&direct, &editor_path),
        tree: through(&direct, &tree_path),
        direct,
        ssh,
        tunnel: editor_path,
        _postgres: postgres,
    }
}

/// `path`로 가는 설정. DB는 그 길의 끝에서만 아는 이름이다.
fn through(direct: &ConnectionConfig, path: &Arc<dyn Tunnel>) -> ConnectionConfig {
    let mut config = direct.clone();
    let net = config.net();
    net.host = DB_HOST.into();
    net.port = 5432;
    net.route = Route::Tunnel(Arc::clone(path));
    config
}

async fn start() -> Tunneled {
    let (postgres, direct) = start_postgres().await;
    tunnel_to(postgres, direct).await
}

async fn connect_err(config: &ConnectionConfig) -> ConnectError {
    let Err(err) = PostgresDriver.connect(config).await else {
        panic!("연결되면 안 된다");
    };
    err
}

#[tokio::test(flavor = "multi_thread")]
async fn queries_and_streams_through_tunnel() {
    let tunneled = start().await;
    let mut editor = connect(&tunneled.editor).await;
    let mut tree = connect(&tunneled.tree).await;

    let rows = all_rows(
        &mut *editor,
        "SELECT g::int4, repeat('x', 100) FROM generate_series(1, 100000) g",
    )
    .await;

    assert_eq!(rows.len(), 100_000);
    assert_eq!(rows[99_999][0], Value::Int(100_000));
    let schemas = tree.schemas().await.expect("스키마를 읽어야 한다");
    assert!(schemas.iter().any(|schema| &*schema.name == "public"));
}

/// 큰 결과를 연 채로 트리를 읽고 취소한다. SSH 세션이 하나면 둘 다 막힌다.
#[tokio::test(flavor = "multi_thread")]
async fn open_result_can_be_cancelled_through_tunnel() {
    let tunneled = start().await;
    cancel_an_open_result(&tunneled.editor, &tunneled.tree).await;
}

/// SOCKS5 프록시로도 같다. 연결마다 프록시에 새로 닿으므로 받다 만 결과가 취소를 막지 않는다(#184).
#[tokio::test(flavor = "multi_thread")]
async fn open_result_can_be_cancelled_through_proxy() {
    let (postgres, direct) = start_postgres().await;
    let ip = postgres
        .get_bridge_ip_address()
        .await
        .expect("컨테이너의 주소를 알아야 한다");
    let proxy = ProxyServer::with_login(&[(DB_HOST, ip)]).await;
    let config = through(&direct, &dadb_ssh::through_proxy(proxy.config()));

    cancel_an_open_result(&config, &config).await;
}

async fn cancel_an_open_result(editor: &ConnectionConfig, tree: &ConnectionConfig) {
    let mut editor = connect(editor).await;
    let mut tree = connect(tree).await;
    let cancel = editor.cancel_handle();
    cancel.reset();

    {
        let Execution::Rows(mut stream) = editor.execute(BIG).await.expect("실행되어야 한다")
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
    assert_eq!(
        all_rows(&mut *editor, "SELECT 1::int4").await,
        vec![vec![Value::Int(1)]]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn running_query_is_cancelled_through_tunnel() {
    let tunneled = start().await;
    let observer = observer(&tunneled.direct).await;
    let mut conn = connect(&tunneled.editor).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();

    for _ in 0..5 {
        // 세션처럼 문장마다 앞 취소의 표시를 지운다.
        cancel.reset();
        let (result, took) = cancel_during(
            first_chunk(&mut *conn, "SELECT pg_sleep(60)"),
            &*cancel,
            &observer,
            pid,
        )
        .await;

        println!("취소 {took:?}");
        assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
        assert!(took < CANCEL_LIMIT, "{took:?}");
    }
}

/// `cancel`은 서버가 요청을 처리한 뒤에 돌아온다. 터널에서도 서버가 닫은 것이 전해져야 한다. 아니면 늦게 닿은
/// 취소가 다음 문장을 멈춘다.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_returns_after_server_handled_it() {
    const REPEATS: usize = 20;
    let tunneled = start().await;
    let mut conn = connect(&tunneled.editor).await;
    let cancel = conn.cancel_handle();

    let mut waits = Vec::with_capacity(REPEATS);
    for round in 0..REPEATS {
        {
            let Execution::Rows(mut stream) = conn
                .execute("SELECT generate_series(1, 100000)")
                .await
                .expect("실행되어야 한다")
            else {
                panic!("열이 있는 결과여야 한다");
            };
            stream.next_chunk(CHUNK).await.expect("행을 받아야 한다");
            tokio::time::sleep(Duration::from_millis(100)).await;
            let started = Instant::now();
            let sending = Arc::clone(&cancel);
            let sent = tokio::spawn(async move { sending.cancel().await });
            drop(stream);
            sent.await
                .expect("취소 작업이 끝나야 한다")
                .expect("취소 요청을 보내야 한다");
            waits.push(started.elapsed());
        }
        cancel.reset();

        let next = first_chunk(&mut *conn, "SELECT pg_sleep(0.05), 1").await;

        assert!(next.is_ok(), "{round}번째: {next:?}");
    }
    waits.sort();
    println!(
        "취소 요청 대기: 중앙값 {:?}, 최대 {:?}",
        waits[REPEATS / 2],
        waits[REPEATS - 1]
    );
    assert!(waits[REPEATS - 1] < CANCEL_LIMIT, "{waits:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_is_applied_through_tunnel() {
    let mut tunneled = start().await;
    tunneled.editor.access = AccessMode::ReadOnly;
    let mut conn = connect(&tunneled.editor).await;

    let result = conn.execute("CREATE TABLE t (a int4)").await;

    let Err(QueryError::Server(err)) = result else {
        panic!("서버가 쓰기를 거절해야 한다: {result:?}");
    };
    assert_eq!(&*err.sqlstate, "25006");
}

/// 로컬 포트로 넘기지 않으므로 DB 호스트 이름으로 인증서를 검증한다. 취소도 같은 검증으로 간다.
#[tokio::test(flavor = "multi_thread")]
async fn verify_full_works_through_tunnel() {
    let ca = TestCa::new("테스트 CA");
    let dir = tempfile::tempdir().unwrap();
    let cert = ca.issue(&[DB_HOST], Validity::Current);
    let (postgres, direct) = start_tls_postgres(&cert, TlsProtocol::Any).await;
    let mut tunneled = tunnel_to(postgres, direct).await;
    tunneled.editor.net().tls = TlsMode::VerifyFull {
        ca_file: Some(ca.write_pem(dir.path())),
    };
    let mut conn = connect(&tunneled.editor).await;
    assert!(ssl_in_use(&mut *conn).await);

    let observer = observer(&tunneled.direct).await;
    let pid = backend_pid(&mut *conn).await;
    let cancel = conn.cancel_handle();
    let (result, _) = cancel_during(
        first_chunk(&mut *conn, "SELECT pg_sleep(60)"),
        &*cancel,
        &observer,
        pid,
    )
    .await;

    assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
}

/// 연결을 버리면 서버 쪽 연결도 없어진다. 결과를 연 채로 버려도 같다.
#[tokio::test(flavor = "multi_thread")]
async fn dropping_connection_leaves_no_backend() {
    let tunneled = start().await;
    let observer = observer(&tunneled.direct).await;

    let mut idle = connect(&tunneled.editor).await;
    let idle_pid = backend_pid(&mut *idle).await;
    let mut busy = connect(&tunneled.editor).await;
    let busy_pid = backend_pid(&mut *busy).await;
    if let Execution::Rows(mut stream) = busy.execute(BIG).await.expect("실행되어야 한다") {
        stream
            .next_chunk(CHUNK)
            .await
            .expect("첫 묶음을 받아야 한다");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    // 앱은 버리기 전에 취소한다. 취소하지 않으면 남은 행을 다 받을 때까지 연결이 남는다.
    busy.cancel_handle()
        .cancel()
        .await
        .expect("취소 요청을 보내야 한다");

    drop(idle);
    drop(busy);

    for pid in [idle_pid, busy_pid] {
        let gone = wait_until(&observer, pid, |a| a.is_none(), Duration::from_secs(5)).await;
        assert!(gone.is_some(), "백엔드 {pid}가 남아 있다");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_database_is_reported() {
    let mut tunneled = start().await;
    tunneled.editor.net().port = 1;

    let err = connect_err(&tunneled.editor).await;

    let ConnectError::Ssh(SshFailure::TargetUnreachable { host, port }) = err else {
        panic!("DB에 닿지 못한 것이어야 한다: {err:?}");
    };
    assert_eq!((host.as_str(), port), (DB_HOST, 1));
}

/// 호스트가 소켓 경로 모양이어도 이 PC의 소켓으로 가지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn unix_path_does_not_bypass_tunnel() {
    let mut tunneled = start().await;
    tunneled.editor.net().host = "/var/run/postgresql".into();

    let err = connect_err(&tunneled.editor).await;

    assert!(matches!(err, ConnectError::Ssh(_)), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn lost_tunnel_ends_running_query() {
    let tunneled = start().await;
    let mut conn = connect(&tunneled.editor).await;

    let stopping = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        tunneled.ssh.stop().await;
    };
    let running = tokio::time::timeout(
        Duration::from_secs(10),
        first_chunk(&mut *conn, "SELECT pg_sleep(60)"),
    );
    let (result, ()) = tokio::join!(running, stopping);

    let result = result.expect("끊김을 바로 알아야 한다");
    assert!(
        matches!(result, Err(QueryError::ConnectionLost(_))),
        "{result:?}"
    );
    let lost = tunneled.tunnel.lost().expect("까닭이 있어야 한다");
    assert!(lost.starts_with("SSH 터널이 끊겼습니다"), "{lost}");
}

/// 바로 연결할 때와 터널로 연결할 때의 10만 행 시간.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "측정용: release 빌드에서 --ignored로 돌린다"]
async fn hundred_thousand_rows_time() {
    let tunneled = start().await;
    for (name, config) in [
        ("바로", &tunneled.direct),
        ("터널", &tunneled.editor),
        ("바로", &tunneled.direct),
        ("터널", &tunneled.editor),
    ] {
        let start = Instant::now();
        let mut conn = connect(config).await;
        let connected = start.elapsed();
        let start = Instant::now();
        let rows = all_rows(
            &mut *conn,
            "SELECT g, md5(g::text), now(), g * 1.5 FROM generate_series(1, 100000) g",
        )
        .await;
        println!(
            "{name}: 연결 {connected:?}, {}행 {:?}",
            rows.len(),
            start.elapsed()
        );
    }
}
