//! 실제 SOCKS5 프록시(Dante, `ssh -D`)로 확인한다. Docker가 필요하다.

#[allow(dead_code, reason = "openssh 시험과 함께 쓰는 도우미다")]
mod common;
#[path = "common/proxy.rs"]
mod proxy_server;

use std::sync::Arc;

use dadb_core::{Password, ProxyConfig, ProxyFailure, ProxyRefusal, SshConfig, SshFailure, Tunnel};
use dadb_ssh::{open, through_proxy};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use common::{ECHO_PORT, SshServer, key_path, password_auth};
use proxy_server::{BLOCKED_PORT, ProxyServer};

/// SSH 서버 컨테이너를 가리키는, 프록시만 아는 이름.
const INSIDE: &str = "inside.internal";

async fn ping(tunnel: &Arc<dyn Tunnel>, host: &str) {
    let mut stream = tunnel
        .connect(host, ECHO_PORT)
        .await
        .expect("이어져야 한다");
    stream.write_all(b"ping").await.expect("보내야 한다");
    let mut back = [0; 4];
    stream.read_exact(&mut back).await.expect("돌아와야 한다");
    assert_eq!(&back, b"ping");
}

async fn failure(proxy: ProxyConfig, host: &str, port: u16) -> ProxyFailure {
    match through_proxy(proxy).connect(host, port).await {
        Err(SshFailure::Proxy(failure)) => failure,
        Err(other) => panic!("프록시의 실패여야 한다: {other:?}"),
        Ok(_) => panic!("실패해야 한다"),
    }
}

fn refusal(failure: ProxyFailure) -> ProxyRefusal {
    match failure {
        ProxyFailure::Refused { reason, .. } => reason,
        other => panic!("프록시가 거절해야 한다: {other:?}"),
    }
}

/// 이름은 프록시가 찾고, 실패마다 알리는 이유가 다르다.
#[tokio::test]
async fn proxy_with_an_account_connects_and_explains_failures() {
    let ssh = SshServer::start("").await;
    let proxy = ProxyServer::with_login(&[(INSIDE, ssh.bridge_ip().await)]).await;

    ping(&through_proxy(proxy.config()), INSIDE).await;

    let mut wrong = proxy.config();
    wrong.login.as_mut().expect("계정이 있어야 한다").password = Password::new("wrong");
    let rejected = failure(wrong, INSIDE, ECHO_PORT).await;
    assert!(
        matches!(rejected, ProxyFailure::LoginRejected),
        "{rejected:?}"
    );
    let mut anonymous = proxy.config();
    anonymous.login = None;
    let required = failure(anonymous, INSIDE, ECHO_PORT).await;
    assert!(
        matches!(required, ProxyFailure::LoginRequired),
        "{required:?}"
    );

    let blocked = failure(proxy.config(), INSIDE, BLOCKED_PORT).await;
    assert_eq!(refusal(blocked), ProxyRefusal::NotAllowed);
    let closed = failure(proxy.config(), INSIDE, 7010).await;
    assert_eq!(refusal(closed), ProxyRefusal::ConnectionRefused);
    let unknown = failure(proxy.config(), "no-such-host.invalid", ECHO_PORT).await;
    println!("없는 이름: {unknown:?}");
    refusal(unknown);
}

/// 첫 SSH 서버에 프록시로 닿고, 로그인 둘과 채널이 모두 그 길로 간다.
#[tokio::test]
async fn ssh_server_is_reached_through_the_proxy() {
    let ssh = SshServer::start("").await;
    let proxy = ProxyServer::with_login(&[]).await;
    let config = SshConfig {
        proxy: Some(proxy.config()),
        jumps: Vec::new(),
        server: ssh.address_from_jump(password_auth()).await,
    };

    let tunnel = open(config, ssh.known_hosts_from_jump().await)
        .await
        .expect("로그인해야 한다");
    let (editor, tree) = (tunnel.editor(), tunnel.tree());
    tunnel.ready().await.expect("두 번째 로그인도 해야 한다");

    ping(&editor, "127.0.0.1").await;
    ping(&tree, "127.0.0.1").await;
}

/// `ssh -D`는 계정 없이 받고, 이름을 SSH 서버에서 찾는다.
#[tokio::test]
async fn openssh_dynamic_forwarding_works_as_a_proxy() {
    let ssh = SshServer::start("").await;
    let key = std::fs::read_to_string(key_path("ed25519"))
        .expect("시험용 키가 있어야 한다")
        .replace("\r\n", "\n");
    let host = ssh.bridge_ip().await.to_string();
    let proxy = ProxyServer::dynamic_forwarding(common::USER, &host, key).await;

    ping(&through_proxy(proxy.config()), "localhost").await;

    // 닿지 못하면 답 없이 끊는다.
    let closed = failure(proxy.config(), "localhost", 7010).await;
    assert_eq!(refusal(closed), ProxyRefusal::Other);
}
