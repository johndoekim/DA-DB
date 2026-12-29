//! 프로세스 안 SSH 서버로 로그인, 스트림, 세션 둘의 수명을 확인한다.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use dadb_core::{Password, SshAuth, SshConfig, SshFailure, SshServer, Tunnel, TunnelStream};
use russh::keys::{Algorithm, HashAlg};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::time::timeout;

use crate::known_hosts::KnownHostsFile;
use crate::test_server::{Options, Rule, TestServer, wait_until};
use crate::{SshTunnel, open};

pub(crate) const PASSWORD: &str = "s3cr3t-ssh";

pub(crate) fn password_auth(password: &str) -> SshAuth {
    SshAuth::Password(Password::new(password))
}

pub(crate) fn key_auth(name: &str) -> SshAuth {
    SshAuth::KeyFile {
        path: key_path(name),
        passphrase: Password::new(""),
    }
}

fn key_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/keys")
        .join(name)
}

pub(crate) fn address(port: u16, auth: SshAuth) -> SshServer {
    SshServer {
        host: "127.0.0.1".into(),
        port,
        user: "dev".into(),
        auth,
    }
}

pub(crate) fn config(port: u16, auth: SshAuth) -> SshConfig {
    SshConfig {
        proxy: None,
        jumps: Vec::new(),
        server: address(port, auth),
    }
}

async fn try_open(server: &TestServer, auth: SshAuth) -> Result<SshTunnel, SshFailure> {
    open(config(server.port, auth), server.known_hosts()).await
}

async fn failure(server: &TestServer, auth: SshAuth) -> SshFailure {
    expect_failure(try_open(server, auth).await)
}

pub(crate) fn expect_failure<T>(result: Result<T, SshFailure>) -> SshFailure {
    match result {
        Ok(_) => panic!("실패해야 한다"),
        Err(failure) => failure,
    }
}

/// 두 세션을 모두 연 터널의 에디터 길과 트리 길.
async fn tunnels(server: &TestServer) -> (Arc<dyn Tunnel>, Arc<dyn Tunnel>) {
    let tunnel = try_open(server, password_auth(PASSWORD)).await.unwrap();
    let both = (tunnel.editor(), tunnel.tree());
    tunnel.ready().await.unwrap();
    both
}

pub(crate) async fn password_server() -> TestServer {
    TestServer::start(Options::new(Rule::Password(PASSWORD))).await
}

pub(crate) async fn echo(stream: &mut Box<dyn TunnelStream>, text: &[u8]) -> Vec<u8> {
    stream.write_all(text).await.unwrap();
    let mut back = vec![0; text.len()];
    timeout(Duration::from_secs(5), stream.read_exact(&mut back))
        .await
        .expect("5초 안에 돌아와야 한다")
        .unwrap();
    back
}

#[tokio::test]
async fn bytes_go_through_both_tunnels() {
    let server = password_server().await;
    let (editor, tree) = tunnels(&server).await;

    for tunnel in [&editor, &tree] {
        let mut main = tunnel.connect("echo", 5432).await.unwrap();
        let mut cancel = tunnel.connect_cancel("echo", 5432).await.unwrap();

        assert_eq!(echo(&mut main, b"hello").await, b"hello");
        assert_eq!(echo(&mut cancel, b"cancel").await, b"cancel");
    }
    assert_eq!(server.count("login"), 2);
    assert_eq!(server.count("open echo:5432"), 4);
    assert_eq!(editor.lost(), None);
}

#[tokio::test]
async fn wrong_password_fails_once() {
    let server = password_server().await;

    let failure = failure(&server, password_auth("wrong-ssh-pw")).await;

    assert!(
        matches!(failure, SshFailure::AuthRejected { .. }),
        "{failure:?}"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(server.log(), ["none", "password", "auth failed"]);
}

#[tokio::test]
async fn keyboard_interactive_only_server() {
    let server = TestServer::start(Options::new(Rule::Interactive {
        password: PASSWORD,
        then: None,
    }))
    .await;

    let tunnel = try_open(&server, password_auth(PASSWORD)).await.unwrap();
    tunnel.ready().await.unwrap();
    assert_eq!(server.count("login"), 2);
    assert_eq!(server.count("password"), 0);

    let failure = failure(&server, password_auth("wrong-ssh-pw")).await;
    assert!(
        matches!(failure, SshFailure::AuthRejected { .. }),
        "{failure:?}"
    );
    assert_eq!(server.count("auth failed"), 1);
}

#[tokio::test]
async fn second_question_is_unsupported() {
    let server = TestServer::start(Options::new(Rule::Interactive {
        password: PASSWORD,
        then: Some("Verification code: "),
    }))
    .await;

    let failure = failure(&server, password_auth(PASSWORD)).await;

    assert!(
        matches!(failure, SshFailure::MoreStepsRequired),
        "{failure:?}"
    );
}

#[tokio::test]
async fn keys_sign_with_sha2() {
    let server = TestServer::start(Options::new(Rule::AnyKey)).await;

    for (key, algorithm) in [
        ("ed25519", "publickey ssh-ed25519"),
        ("ecdsa", "publickey ecdsa-sha2-nistp256"),
        ("rsa", "publickey rsa-sha2-512"),
    ] {
        try_open(&server, key_auth(key))
            .await
            .unwrap_or_else(|failure| panic!("{key}: {failure:?}"));

        assert!(server.count(algorithm) >= 1, "{key}: {:?}", server.log());
    }
}

#[tokio::test]
async fn rejected_key_reports_accepted_methods() {
    let server = TestServer::start(Options::new(Rule::NoKey)).await;

    let failure = failure(&server, key_auth("ed25519")).await;

    let SshFailure::AuthRejected { accepted } = failure else {
        panic!("인증 거절이어야 한다: {failure:?}");
    };
    assert_eq!(accepted, ["publickey"]);
}

#[tokio::test]
async fn second_factor_after_key_is_unsupported() {
    let server = TestServer::start(Options::new(Rule::KeyThenPassword)).await;

    let failure = failure(&server, key_auth("ed25519")).await;

    assert!(
        matches!(failure, SshFailure::MoreStepsRequired),
        "{failure:?}"
    );
}

/// 비밀번호 방식인데 서버가 키만 받는다. 비밀번호를 보내지 않는다.
#[tokio::test]
async fn password_is_not_sent_to_key_only_server() {
    let server = TestServer::start(Options::new(Rule::AnyKey)).await;

    let failure = failure(&server, password_auth(PASSWORD)).await;

    let SshFailure::AuthRejected { accepted } = failure else {
        panic!("인증 거절이어야 한다: {failure:?}");
    };
    assert_eq!(accepted, ["publickey"]);
    assert_eq!(server.log(), ["none"]);
}

#[tokio::test]
async fn unknown_host_key_stops_before_auth() {
    let server = password_server().await;

    let failure =
        expect_failure(open(config(server.port, password_auth(PASSWORD)), Vec::new()).await);

    let SshFailure::UnknownHostKey(key) = failure else {
        panic!("처음 보는 호스트여야 한다: {failure:?}");
    };
    let offered = &server.host_keys[0];
    assert_eq!((key.host.as_str(), key.port), ("127.0.0.1", server.port));
    assert_eq!(key.key_type, "ED25519");
    assert_eq!(
        key.fingerprint,
        offered.fingerprint(HashAlg::Sha256).to_string()
    );
    assert!(
        key.fingerprint.starts_with("SHA256:"),
        "{}",
        key.fingerprint
    );
    assert!(
        key.openssh.starts_with("ssh-ed25519 AAAA"),
        "{}",
        key.openssh
    );
    assert_eq!(key.openssh.split(' ').count(), 2, "{}", key.openssh);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(server.log().is_empty(), "{:?}", server.log());
}

/// 사용자가 믿겠다고 해서 저장한 키(`dadb-config`)로 다시 연결된다.
#[tokio::test]
async fn trusted_host_is_known() {
    let server = password_server().await;
    let dir = tempfile::tempdir().unwrap();
    let known = || {
        dadb_config::read_known_hosts(dir.path(), None)
            .unwrap()
            .into_iter()
            .map(|(path, text)| KnownHostsFile { path, text })
            .collect::<Vec<_>>()
    };
    let config = config(server.port, password_auth(PASSWORD));
    let failure = expect_failure(open(config.clone(), known()).await);
    let SshFailure::UnknownHostKey(key) = failure else {
        panic!("처음 보는 호스트여야 한다: {failure:?}");
    };

    dadb_config::trust_host(dir.path(), &key).unwrap();

    let tunnel = open(config, known()).await.unwrap();
    tunnel.ready().await.unwrap();
}

#[tokio::test]
async fn changed_host_key_is_refused() {
    let server = password_server().await;
    let other = std::fs::read_to_string(key_path("ed25519_enc.pub")).unwrap();
    let known = vec![KnownHostsFile {
        path: "app/known_hosts".into(),
        text: format!("# 첫 줄\n[127.0.0.1]:{} {other}", server.port),
    }];

    let failure = expect_failure(open(config(server.port, password_auth(PASSWORD)), known).await);

    let SshFailure::HostKeyChanged { file, line, .. } = failure else {
        panic!("바뀐 키여야 한다: {failure:?}");
    };
    assert_eq!((file, line), (PathBuf::from("app/known_hosts"), 2));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(server.log().is_empty(), "{:?}", server.log());
}

/// 서버에 키가 여럿이면 저장된 종류를 요구한다. 그래서 바뀐 것으로 잘못 보지 않는다.
#[tokio::test]
async fn known_key_type_is_requested_first() {
    let server = TestServer::start(Options {
        host_keys: vec![Algorithm::Ed25519, Algorithm::Rsa { hash: None }],
        ..Options::new(Rule::Password(PASSWORD))
    })
    .await;
    let rsa_only = vec![KnownHostsFile {
        path: "known_hosts".into(),
        text: format!(
            "[127.0.0.1]:{} {}\n",
            server.port,
            server.host_keys[1].to_openssh().unwrap()
        ),
    }];

    let tunnel = open(config(server.port, password_auth(PASSWORD)), rsa_only)
        .await
        .unwrap();

    tunnel.ready().await.unwrap();
}

#[tokio::test]
async fn unreachable_server_is_reported() {
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();

    let failure = expect_failure(open(config(port, password_auth(PASSWORD)), Vec::new()).await);

    assert!(matches!(failure, SshFailure::Unreachable(_)), "{failure:?}");
}

/// SSH가 아닌 서버에 붙은 경우.
#[tokio::test]
async fn non_ssh_server_is_unreachable() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0; 64];
        let _ = socket.read(&mut buf).await;
        let _ = socket.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
    });

    let opened = timeout(
        Duration::from_secs(8),
        open(config(port, password_auth(PASSWORD)), Vec::new()),
    );
    let failure = expect_failure(opened.await.expect("시간 제한 전에 알아야 한다"));

    assert!(matches!(failure, SshFailure::Unreachable(_)), "{failure:?}");
}

/// 인사를 보내지 않는 서버에 로그인하다 버리면 소켓이 남지 않는다. 남으면 SSH 서버가 로그인 시간 초과로 세어 이 PC의
/// 주소를 막을 수 있다(OpenSSH `PerSourcePenalties`).
#[tokio::test]
async fn abandoned_login_closes_socket() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let login = tokio::spawn(open(config(port, password_auth(PASSWORD)), Vec::new()));
    let (socket, _) = listener.accept().await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;

    login.abort();

    assert_fully_closed(socket).await;
}

/// SSH가 아닌 서버에서 실패한 로그인도 소켓을 남기지 않는다.
#[tokio::test]
async fn failed_handshake_closes_socket() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let login = tokio::spawn(open(config(port, password_auth(PASSWORD)), Vec::new()));
    let (mut socket, _) = listener.accept().await.unwrap();

    // 서버는 연결을 열어 둔다. 인사에 맞지 않는 글을 계속 받으면 로그인이 먼저 실패한다.
    let line = [b'x'; 1024];
    while !login.is_finished() {
        let _ = socket.write_all(&line).await;
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    expect_failure(login.await.unwrap());
    assert_fully_closed(socket).await;
}

/// 상대가 두 방향을 모두 닫았는지. 보내는 쪽만 닫고 읽기를 쥐고 있으면 쓰기가 계속된다.
async fn assert_fully_closed(mut socket: tokio::net::TcpStream) {
    let closed = async {
        let mut buf = [0; 1024];
        while socket.read(&mut buf).await.is_ok_and(|read| read > 0) {}
        while socket.write_all(b"x").await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(5), closed)
        .await
        .expect("5초 안에 소켓이 닫혀야 한다");
}

#[tokio::test]
async fn open_failures_are_told_apart() {
    let server = password_server().await;
    let (editor, _) = tunnels(&server).await;

    let failure = expect_failure(editor.connect("closed", 5432).await);
    let SshFailure::TargetUnreachable { host, port } = failure else {
        panic!("닿지 않는 DB여야 한다: {failure:?}");
    };
    assert_eq!((host.as_str(), port), ("closed", 5432));
    let failure = expect_failure(editor.connect("forbidden", 5432).await);
    assert!(
        matches!(failure, SshFailure::ForwardingRefused),
        "{failure:?}"
    );
    // 실패한 뒤에도 터널은 그대로다.
    let mut stream = editor.connect("echo", 5432).await.unwrap();
    assert_eq!(echo(&mut stream, b"still").await, b"still");
}

/// 끝없는 결과를 받다 멈춘 동안에도 트리와 취소가 된다.
#[tokio::test]
async fn paused_editor_channel_does_not_block_control() {
    let server = password_server().await;
    let (editor, tree) = tunnels(&server).await;
    let mut result = editor.connect("flood", 5432).await.unwrap();
    let mut first = [0; 8];
    result.read_exact(&mut first).await.unwrap();
    // 창과 버퍼가 다 차서 데이터 세션이 멈출 때까지 기다린다.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let mut tree_stream = tree.connect("echo", 5432).await.unwrap();
    assert_eq!(echo(&mut tree_stream, b"tree").await, b"tree");
    let mut cancel = timeout(Duration::from_secs(1), editor.connect_cancel("echo", 5432))
        .await
        .expect("취소 연결이 1초 안에 열려야 한다")
        .unwrap();
    assert_eq!(echo(&mut cancel, b"cancel").await, b"cancel");
}

/// 멈춘 동안 서버가 보내는 양에 상한이 있다: SSH 창, 채널 버퍼, 받는 작업의 버퍼.
#[tokio::test]
async fn paused_channel_memory_is_bounded() {
    let server = password_server().await;
    let (editor, _) = tunnels(&server).await;
    let _result = editor.connect("flood", 5432).await.unwrap();

    tokio::time::sleep(Duration::from_secs(2)).await;

    let sent = server.flooded();
    assert!(sent < 12 << 20, "멈춘 동안 {sent}바이트를 보냈다");
}

/// 멈췄다 이어 받아도 빠지거나 뒤섞이지 않는다.
#[tokio::test]
async fn paused_result_continues_in_order() {
    let server = password_server().await;
    let (editor, _) = tunnels(&server).await;
    let mut result = editor.connect("flood", 5432).await.unwrap();
    let mut buf = vec![0; 64 * 1024];
    let mut expected = 0_u64;

    for round in 0..200 {
        if round % 50 == 25 {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        timeout(Duration::from_secs(5), result.read_exact(&mut buf))
            .await
            .expect("이어서 와야 한다")
            .unwrap();
        for number in buf.as_chunks::<8>().0 {
            assert_eq!(*number, expected.to_le_bytes());
            expected += 1;
        }
    }
}

#[tokio::test]
async fn dropped_stream_closes_channel() {
    let server = password_server().await;
    let (editor, _) = tunnels(&server).await;
    let idle = editor.connect("echo", 5432).await.unwrap();
    let mut busy = editor.connect("flood", 5432).await.unwrap();
    let mut first = [0; 8];
    busy.read_exact(&mut first).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    drop(idle);
    drop(busy);

    server.wait_for("echo closed").await;
    server.wait_for("flood closed").await;
    // 세션은 그대로라 새 연결을 열 수 있다.
    let mut next = editor.connect("echo", 5432).await.unwrap();
    assert_eq!(echo(&mut next, b"next").await, b"next");
}

/// 버리기 직전에 쓴 것(DB의 작별 인사)이 서버에 닿는다. 소켓을 닫을 때와 같다.
#[tokio::test]
async fn written_bytes_survive_drop() {
    let server = password_server().await;
    let (editor, tree) = tunnels(&server).await;
    let mut stream = editor.connect("sink", 5432).await.unwrap();

    stream.write_all(&vec![7; 20_000]).await.unwrap();
    drop(stream);
    drop((editor, tree));

    server.wait_for("sink received 20000").await;
}

/// 세션은 기다리던 읽기와 쓰기를 버리고 다른 일을 한다. 버려도 바이트가 빠지지 않는다.
#[tokio::test]
async fn cancelled_reads_and_writes_lose_nothing() {
    let server = password_server().await;
    let (editor, _) = tunnels(&server).await;
    let stream = editor.connect("echo", 5432).await.unwrap();
    let (mut read, mut write) = tokio::io::split(stream);
    let sent: Vec<u8> = (0..1_000_000_u32).flat_map(u32::to_le_bytes).collect();
    let expected = sent.clone();

    let writer = tokio::spawn(async move {
        let mut at = 0;
        while at < sent.len() {
            // 짧은 시간 제한으로 쓰기를 자주 버린다.
            if let Ok(written) = timeout(Duration::from_micros(50), write.write(&sent[at..])).await
            {
                at += written.unwrap();
            }
        }
        write
    });
    let mut received = Vec::new();
    let mut buf = vec![0; 7_000];
    while received.len() < expected.len() {
        if let Ok(read) = timeout(Duration::from_micros(50), read.read(&mut buf)).await {
            let read = read.unwrap();
            assert_ne!(read, 0, "끝까지 와야 한다");
            received.extend_from_slice(&buf[..read]);
        }
    }

    writer.await.unwrap();
    assert!(received == expected, "보낸 것과 받은 것이 같아야 한다");
}

#[tokio::test]
async fn half_close_reaches_the_server() {
    let server = password_server().await;
    let (editor, _) = tunnels(&server).await;
    let mut stream = editor.connect("echo", 5432).await.unwrap();

    stream.write_all(b"last").await.unwrap();
    stream.shutdown().await.unwrap();

    let mut rest = Vec::new();
    timeout(Duration::from_secs(5), stream.read_to_end(&mut rest))
        .await
        .expect("서버가 끝을 알려야 한다")
        .unwrap();
    assert_eq!(rest, b"last");
    server.wait_for("echo eof").await;
}

/// 서버(DB)가 먼저 닫으면 남은 바이트를 받고 끝이 온다. 터널이 끊긴 것이 아니다.
#[tokio::test]
async fn server_close_is_end_of_stream() {
    let server = password_server().await;
    let (editor, _) = tunnels(&server).await;
    let mut stream = editor.connect("bye", 5432).await.unwrap();

    let mut rest = Vec::new();
    timeout(Duration::from_secs(5), stream.read_to_end(&mut rest))
        .await
        .expect("끝이 와야 한다")
        .unwrap();

    assert_eq!(rest, b"bye");
    assert_eq!(editor.lost(), None);
}

#[tokio::test]
async fn losing_one_session_closes_the_other() {
    for killed in [0, 1] {
        let server = password_server().await;
        let (editor, tree) = tunnels(&server).await;
        let mut editor_stream = editor.connect("echo", 5432).await.unwrap();
        let mut tree_stream = tree.connect("echo", 5432).await.unwrap();
        assert_eq!(echo(&mut editor_stream, b"a").await, b"a");
        assert_eq!(echo(&mut tree_stream, b"b").await, b"b");

        server.kill(killed);

        for stream in [&mut editor_stream, &mut tree_stream] {
            let mut buf = [0; 8];
            let read = timeout(Duration::from_secs(5), stream.read(&mut buf))
                .await
                .expect("끊김을 알아야 한다");
            let err = read.expect_err("끝이 아니라 에러여야 한다").to_string();
            assert!(err.starts_with("SSH 터널이 끊겼습니다"), "{err}");
        }
        for tunnel in [&editor, &tree] {
            let lost = tunnel.lost().expect("끊긴 까닭이 있어야 한다");
            assert!(lost.starts_with("SSH 터널이 끊겼습니다"), "{lost}");
            let failure = expect_failure(tunnel.connect_cancel("echo", 5432).await);
            assert!(matches!(failure, SshFailure::Lost(_)), "{failure:?}");
        }
        wait_until("두 세션이 모두 닫힌다", || {
            server.open_sessions() == 0
        })
        .await;
    }
}

/// 끝없는 결과를 받다 멈춘 채로 다른 세션이 끊겨도 함께 닫힌다.
#[tokio::test]
async fn paused_session_closes_when_the_other_is_lost() {
    let server = password_server().await;
    let (editor, _tree) = tunnels(&server).await;
    let _result = editor.connect("flood", 5432).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;

    server.kill(1);

    wait_until("두 세션이 모두 닫힌다", || {
        server.open_sessions() == 0
    })
    .await;
}

#[tokio::test]
async fn dropping_everything_closes_both_sessions() {
    let server = password_server().await;
    let (editor, tree) = tunnels(&server).await;
    let stream = editor.connect("echo", 5432).await.unwrap();
    assert_eq!(server.open_sessions(), 2);

    drop((editor, tree));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(server.open_sessions(), 2, "스트림이 남아 있으면 열려 있다");
    drop(stream);

    wait_until("두 세션이 모두 닫힌다", || {
        server.open_sessions() == 0
    })
    .await;
}

#[tokio::test]
async fn dropping_tunnel_before_ready_closes_everything() {
    let server = password_server().await;

    drop(try_open(&server, password_auth(PASSWORD)).await.unwrap());

    wait_until("세션이 모두 닫힌다", || server.open_sessions() == 0).await;
}

#[tokio::test]
async fn second_login_failure_reaches_ready() {
    let server = TestServer::start(Options {
        max_logins: 1,
        ..Options::new(Rule::Password(PASSWORD))
    })
    .await;
    let tunnel = try_open(&server, password_auth(PASSWORD)).await.unwrap();
    let editor = tunnel.editor();

    let failure = expect_failure(tunnel.ready().await);

    assert!(
        matches!(failure, SshFailure::AuthRejected { .. }),
        "{failure:?}"
    );
    // 제어 세션이 없으므로 취소 연결은 바로 실패한다.
    let cancel = timeout(Duration::from_secs(1), editor.connect_cancel("echo", 5432))
        .await
        .expect("기다리지 않고 실패해야 한다");
    assert!(cancel.is_err());
}

/// 여는 도중에 버리면, 늦게 열린 채널을 닫는다. 서버 쪽 DB 연결이 남지 않는다.
#[tokio::test]
async fn abandoned_open_closes_channel() {
    let server = password_server().await;
    let (editor, _) = tunnels(&server).await;

    let opened = timeout(Duration::from_millis(50), editor.connect("slow", 5432)).await;

    assert!(opened.is_err(), "아직 열리지 않았어야 한다");
    server.wait_for("sink closed").await;
}

/// SSH 서버가 DB에 닿으려고 오래 기다리는 동안 앱이 그만두면 세션도 닫힌다.
#[tokio::test]
async fn abandoned_open_does_not_keep_sessions() {
    let server = password_server().await;
    let (editor, tree) = tunnels(&server).await;
    let opened = timeout(Duration::from_millis(50), editor.connect("stuck", 5432)).await;
    assert!(opened.is_err(), "열리지 않아야 한다");

    drop((editor, tree));

    wait_until("두 세션이 모두 닫힌다", || {
        server.open_sessions() == 0
    })
    .await;
}

/// 여는 도중 버린 채널이 둘이어도 세션이 남지 않는다. 버린 작업끼리 서로를 터널을 쓰는 곳으로 세지 않는다.
#[tokio::test]
async fn two_abandoned_opens_do_not_keep_sessions() {
    let server = password_server().await;
    let (editor, tree) = tunnels(&server).await;
    for tunnel in [&editor, &tree] {
        let opened = timeout(Duration::from_millis(50), tunnel.connect("stuck", 5432)).await;
        assert!(opened.is_err(), "열리지 않아야 한다");
    }

    drop((editor, tree));

    wait_until("두 세션이 모두 닫힌다", || {
        server.open_sessions() == 0
    })
    .await;
}

/// 인증 성공 직후 서버가 끊은 세션을 성공으로 보지 않는다. 끊김이 로그인 작업보다 먼저 닿으면 로그인이 실패하고,
/// 나중에 닿으면 터널이 끊긴 것으로 알린다. 어느 쪽이든 죽은 세션을 쓰는 터널이 성공으로 남지 않는다.
#[tokio::test]
async fn drop_right_after_auth_is_a_failure() {
    // 첫 로그인은 데이터 세션, 두 번째는 제어 세션이다.
    for login in [1, 2] {
        let server = TestServer::start(Options {
            drop_after_auth: Some(login),
            ..Options::new(Rule::Password(PASSWORD))
        })
        .await;

        let failure = match try_open(&server, password_auth(PASSWORD)).await {
            Err(failure) => failure,
            Ok(tunnel) => {
                let editor = tunnel.editor();
                if let Err(failure) = tunnel.ready().await {
                    failure
                } else {
                    wait_until("터널이 끊긴 것을 안다", || editor.lost().is_some()).await;
                    SshFailure::Lost(editor.lost().unwrap_or_default())
                }
            }
        };

        assert_eq!(server.count("dropped after auth"), 1, "{login}");
        let after_auth = matches!(&failure, SshFailure::Other(source)
            if source.to_string() == "인증 직후 SSH 서버가 연결을 끊었습니다");
        assert!(
            after_auth || matches!(failure, SshFailure::Lost(_)),
            "{login}: {failure:?}"
        );
    }
}

#[tokio::test]
async fn errors_have_no_secrets() {
    let server = password_server().await;
    let wrong_passphrase = SshAuth::KeyFile {
        path: key_path("ed25519_enc"),
        passphrase: Password::new("wrong-s3cr3t"),
    };

    for failure in [
        failure(&server, password_auth("wrong-s3cr3t")).await,
        failure(&server, wrong_passphrase).await,
    ] {
        let shown = format!("{failure} {failure:?}");

        assert!(!shown.contains("s3cr3t"), "{shown}");
    }
}
