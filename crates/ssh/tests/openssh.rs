//! 실제 OpenSSH 서버로 확인한다. Docker가 필요하다.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use dadb_core::{Password, SshAuth, SshConfig, SshFailure, Tunnel, TunnelStream};
use dadb_ssh::{SshTunnel, open};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::time::timeout;

use common::{COUNT_PORT, ECHO_PORT, FLOOD_PORT, PASSPHRASE, SshServer, key_auth, password_auth};

async fn try_open(server: &SshServer, auth: SshAuth) -> Result<SshTunnel, SshFailure> {
    open(server.config(auth), server.known_hosts()).await
}

async fn tunnels(server: &SshServer, auth: SshAuth) -> (Arc<dyn Tunnel>, Arc<dyn Tunnel>) {
    both_paths(try_open(server, auth).await).await
}

/// 점프 서버를 거친다. 두 서버의 인증 방식이 다르다.
async fn tunnels_through(
    jump: &SshServer,
    server: &SshServer,
) -> (Arc<dyn Tunnel>, Arc<dyn Tunnel>) {
    let config = SshConfig {
        proxy: None,
        jumps: vec![jump.address(password_auth())],
        server: server.address_from_jump(key_auth("ed25519", "")).await,
    };
    let known_hosts = [jump.known_hosts(), server.known_hosts_from_jump().await].concat();
    both_paths(open(config, known_hosts).await).await
}

async fn both_paths(opened: Result<SshTunnel, SshFailure>) -> (Arc<dyn Tunnel>, Arc<dyn Tunnel>) {
    let tunnel = opened.expect("로그인해야 한다");
    let both = (tunnel.editor(), tunnel.tree());
    tunnel.ready().await.expect("두 번째 로그인도 해야 한다");
    both
}

fn expect_failure<T>(result: Result<T, SshFailure>) -> SshFailure {
    match result {
        Ok(_) => panic!("실패해야 한다"),
        Err(failure) => failure,
    }
}

async fn ping(tunnel: &Arc<dyn Tunnel>) -> Duration {
    let start = Instant::now();
    let mut stream = tunnel
        .connect_cancel("127.0.0.1", ECHO_PORT)
        .await
        .expect("채널이 열려야 한다");
    stream.write_all(b"ping").await.expect("보내야 한다");
    let mut back = [0; 4];
    stream.read_exact(&mut back).await.expect("돌아와야 한다");
    assert_eq!(&back, b"ping");
    start.elapsed()
}

async fn read_zeros(server: &SshServer, stream: &mut Box<dyn TunnelStream>, mut bytes: usize) {
    let mut buf = vec![1; 64 << 10];
    while bytes > 0 {
        let read = timeout(Duration::from_secs(10), stream.read(&mut buf))
            .await
            .expect("이어서 와야 한다");
        let read = match read {
            Ok(read) => read,
            Err(err) => panic!("끊기지 않아야 한다: {err}\n{}", server.log().await),
        };
        assert_ne!(read, 0, "서버가 닫지 않아야 한다");
        assert!(buf[..read].iter().all(|byte| *byte == 0));
        bytes = bytes.saturating_sub(read);
    }
}

#[tokio::test]
async fn logs_in_with_password_and_keys() {
    let server = SshServer::start("").await;

    for (name, auth) in [
        ("비밀번호", password_auth()),
        ("ed25519", key_auth("ed25519", "")),
        ("ed25519_enc", key_auth("ed25519_enc", PASSPHRASE)),
        ("rsa", key_auth("rsa", "")),
        ("ed25519.ppk", key_auth("ed25519_enc.ppk", PASSPHRASE)),
    ] {
        let start = Instant::now();
        let (editor, tree) = tunnels(&server, auth).await;
        println!("{name}: 두 로그인 {:?}", start.elapsed());

        ping(&editor).await;
        ping(&tree).await;
    }

    let failure =
        expect_failure(try_open(&server, SshAuth::Password(Password::new("wrong-ssh-pw"))).await);
    let SshFailure::AuthRejected { accepted } = failure else {
        panic!("인증 거절이어야 한다: {failure:?}");
    };
    assert!(accepted.contains(&"password".to_owned()), "{accepted:?}");
    let failure = expect_failure(try_open(&server, key_auth("ecdsa_pem", "")).await);
    assert!(
        matches!(failure, SshFailure::AuthRejected { .. }),
        "{failure:?}"
    );
}

#[tokio::test]
async fn logs_in_with_keyboard_interactive() {
    let server = SshServer::start("PasswordAuthentication no").await;

    let (editor, _) = tunnels(&server, password_auth()).await;

    ping(&editor).await;
}

#[tokio::test]
async fn unreachable_targets_are_reported() {
    let server = SshServer::start("").await;
    let (editor, _) = tunnels(&server, password_auth()).await;

    for (host, port) in [("127.0.0.1", 1), ("no-such-host.invalid", 5432)] {
        let failure = expect_failure(editor.connect(host, port).await);

        assert!(
            matches!(failure, SshFailure::TargetUnreachable { .. }),
            "{host}: {failure:?}"
        );
    }
}

#[tokio::test]
async fn refused_forwarding_is_reported() {
    let server = SshServer::start("AllowTcpForwarding no").await;
    let (editor, _) = tunnels(&server, password_auth()).await;

    let failure = expect_failure(editor.connect("127.0.0.1", ECHO_PORT).await);

    assert!(
        matches!(failure, SshFailure::ForwardingRefused),
        "{failure:?}"
    );
}

/// SSH 창(2 MiB)보다 큰 것을 보낸다. 컨테이너가 받은 바이트를 세어 돌려준다.
///
/// 큰 데이터를 보내며 함께 받는 시험은 프로세스 안 서버로 한다. Docker Desktop의 포트 중계는 양방향으로 크게
/// 주고받을 때 양 끝이 받을 준비가 되어 있어도 멈추는 일이 있다
/// (`mydocs/troubleshootings/docker_desktop_relay.md`).
#[tokio::test]
async fn writes_larger_than_the_window_arrive() {
    const BYTES: usize = 32 << 20;
    let server = SshServer::start("").await;
    let (editor, _) = tunnels(&server, password_auth()).await;
    let mut stream = editor
        .connect("127.0.0.1", COUNT_PORT)
        .await
        .expect("채널이 열려야 한다");

    let sent = timeout(Duration::from_secs(20), async {
        stream.write_all(&vec![7; BYTES]).await?;
        stream.shutdown().await
    });
    sent.await
        .expect("멈추지 않아야 한다")
        .expect("보내야 한다");
    let mut counted = String::new();
    timeout(Duration::from_secs(10), stream.read_to_string(&mut counted))
        .await
        .expect("답이 와야 한다")
        .expect("끊기지 않아야 한다");

    assert_eq!(counted.trim(), BYTES.to_string());
}

#[tokio::test]
async fn stopping_the_server_is_seen_as_lost() {
    let server = SshServer::start("").await;
    let (editor, tree) = tunnels(&server, password_auth()).await;
    let mut stream = editor
        .connect("127.0.0.1", ECHO_PORT)
        .await
        .expect("채널이 열려야 한다");

    server.stop().await;

    let mut buf = [0; 8];
    let err = timeout(Duration::from_secs(5), stream.read(&mut buf))
        .await
        .expect("끊김을 바로 알아야 한다")
        .expect_err("끝이 아니라 에러여야 한다");
    assert!(
        err.to_string().starts_with("SSH 터널이 끊겼습니다"),
        "{err}"
    );
    assert!(editor.lost().is_some() && tree.lost().is_some());
}

/// 점프 서버를 거쳐 다른 컨테이너의 서버에 닿는다. 점프 서버가 없어지면 그 주소를 알린다(#183).
#[tokio::test]
async fn goes_through_a_jump_server() {
    let (jump, server) = tokio::join!(SshServer::start(""), SshServer::start(""));
    let (editor, tree) = tunnels_through(&jump, &server).await;

    ping(&editor).await;
    ping(&tree).await;

    jump.stop().await;
    let seen = timeout(Duration::from_secs(5), async {
        loop {
            if let Some(reason) = editor.lost() {
                return reason;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    let reason = seen.await.expect("끊김을 바로 알아야 한다");
    let address = format!("점프 서버 127.0.0.1:{}", jump.port);
    assert!(reason.contains(&address), "{reason}");
    assert!(tree.lost().is_some());
}

/// 실제 `ssh-agent`의 키로 로그인한다. 시험 전에 에이전트를 따로 띄우고 `tests/keys/ed25519`를 등록한다.
#[tokio::test]
#[ignore = "수동: ssh-agent sh -c 'ssh-add <키> && cargo test -p dadb-ssh --test openssh -- \
    --ignored real_agent'"]
async fn real_agent_logs_in() {
    let server = SshServer::start("").await;

    let (editor, tree) = tunnels(&server, SshAuth::Agent).await;

    ping(&editor).await;
    ping(&tree).await;
}

/// 끝없는 결과에서 조금만 받고 `paused`만큼 멈춘다. 그동안 트리와 취소가 되고, 이어 받을 수 있다.
/// 멈춘 동안 가장 느린 왕복을 돌려준다.
async fn pause_and_continue(
    server: &SshServer,
    (editor, tree): (Arc<dyn Tunnel>, Arc<dyn Tunnel>),
    paused: Duration,
) -> Duration {
    let mut result = editor
        .connect("127.0.0.1", FLOOD_PORT)
        .await
        .expect("채널이 열려야 한다");
    read_zeros(server, &mut result, 1 << 20).await;

    let start = Instant::now();
    let mut slowest = Duration::ZERO;
    while start.elapsed() < paused {
        tokio::time::sleep(Duration::from_secs(5)).await;
        slowest = slowest.max(ping(&editor).await).max(ping(&tree).await);
        assert_eq!(editor.lost(), None, "{:?} 뒤", start.elapsed());
    }

    assert!(
        slowest < Duration::from_secs(1),
        "멈춘 동안 가장 느린 왕복 {slowest:?}"
    );
    read_zeros(server, &mut result, 64 << 20).await;
    slowest
}

/// 답이 없으면 15초에 끊는 설정이다. 멈춘 채로 조금씩 받지 않으면 끊긴다.
const SHORT_KEEPALIVE: &str = "ClientAliveInterval 5\nClientAliveCountMax 3";

#[tokio::test]
async fn paused_channel_survives_server_keepalive() {
    let server = SshServer::start(SHORT_KEEPALIVE).await;
    let paths = tunnels(&server, password_auth()).await;

    pause_and_continue(&server, paths, Duration::from_secs(35)).await;
}

/// 점프 서버도 그동안 생존 신호의 답을 받아야 한다.
#[tokio::test]
async fn paused_channel_survives_keepalive_of_a_jump() {
    let (jump, server) = tokio::join!(
        SshServer::start(SHORT_KEEPALIVE),
        SshServer::start(SHORT_KEEPALIVE)
    );
    let paths = tunnels_through(&jump, &server).await;

    pause_and_continue(&server, paths, Duration::from_secs(35)).await;
}

/// 세션이 결과를 열어 두는 시간(5분)과 CIS 권고 수준의 생존 확인. 앱의 런타임처럼 작업 스레드 둘로 돌린다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "측정용: 5분이 걸린다. cargo test -p dadb-ssh --release --test openssh -- --ignored \
    --nocapture"]
async fn five_minutes_paused() {
    let server = SshServer::start("ClientAliveInterval 15\nClientAliveCountMax 3").await;
    let paths = tunnels(&server, password_auth()).await;

    let slowest = pause_and_continue(&server, paths, Duration::from_secs(300)).await;

    println!("5분 멈춤: 그동안 가장 느린 왕복 {slowest:?}");
}
