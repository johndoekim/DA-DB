//! 점프 서버를 거치는 로그인의 시험.

use std::sync::Arc;
use std::time::Duration;

use dadb_core::{SshConfig, SshFailure, SshServer, Tunnel};
use tokio::time::timeout;

use crate::agent::AgentPlaces;
use crate::known_hosts::KnownHostsFile;
use crate::test_server::{TestServer, wait_until};
use crate::tests::{
    PASSWORD, address, echo, expect_failure, key_auth, password_auth, password_server,
};
use crate::{SshTunnel, open_with};

pub(crate) const NO_AGENT: AgentPlaces = AgentPlaces {
    openssh: None,
    #[cfg(windows)]
    pageant: false,
    wait: Duration::ZERO,
};

/// 서버들을 차례로 거친다. 마지막이 DB로 이어 주는 서버다.
fn through(servers: &[&TestServer]) -> SshConfig {
    let mut servers: Vec<SshServer> = servers
        .iter()
        .map(|server| address(server.port, password_auth(PASSWORD)))
        .collect();
    let server = servers.pop().unwrap();
    SshConfig {
        proxy: None,
        jumps: servers,
        server,
    }
}

fn known(servers: &[&TestServer]) -> Vec<KnownHostsFile> {
    servers
        .iter()
        .flat_map(|server| server.known_hosts())
        .collect()
}

async fn open(config: SshConfig, known: Vec<KnownHostsFile>) -> Result<SshTunnel, SshFailure> {
    open_with(config, known, NO_AGENT).await
}

async fn tunnels(servers: &[&TestServer]) -> (Arc<dyn Tunnel>, Arc<dyn Tunnel>) {
    let tunnel = open(through(servers), known(servers)).await.unwrap();
    let both = (tunnel.editor(), tunnel.tree());
    tunnel.ready().await.unwrap();
    both
}

#[tokio::test]
async fn bytes_go_through_two_jumps() {
    let (first, second, last) = (
        password_server().await,
        password_server().await,
        password_server().await,
    );

    let (editor, tree) = tunnels(&[&first, &second, &last]).await;

    for tunnel in [&editor, &tree] {
        let mut stream = tunnel.connect("echo", 5432).await.unwrap();
        assert_eq!(echo(&mut stream, b"hello").await, b"hello");
    }
    let forwarded = |to: &TestServer| format!("open 127.0.0.1:{}", to.port);
    assert_eq!(first.count(&forwarded(&second)), 2);
    assert_eq!(second.count(&forwarded(&last)), 2);
    assert_eq!(last.count("open echo:5432"), 2);
}

/// 다 받지 않은 결과가 점프 서버를 막아도 취소는 나간다.
#[tokio::test]
async fn paused_result_does_not_block_cancel() {
    let (jump, last) = (password_server().await, password_server().await);
    let (editor, _) = tunnels(&[&jump, &last]).await;
    let _paused = editor.connect("flood", 5432).await.unwrap();
    let mut before = u64::MAX;
    while before != last.flooded() {
        before = last.flooded();
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    let cancel = timeout(Duration::from_secs(5), editor.connect_cancel("echo", 5432));

    let mut cancel = cancel.await.expect("5초 안에 열려야 한다").unwrap();
    assert_eq!(echo(&mut cancel, b"cancel").await, b"cancel");
}

/// 점프 서버를 먼저 확인한다. 믿기 전에는 비밀번호를 보내지 않고 그 뒤의 서버에도 닿지 않는다.
#[tokio::test]
async fn each_host_key_is_checked_in_order() {
    let (jump, last) = (password_server().await, password_server().await);

    for (trusted, asked) in [(vec![], &jump), (vec![&jump], &last)] {
        let failure = expect_failure(open(through(&[&jump, &last]), known(&trusted)).await);

        let SshFailure::UnknownHostKey(key) = failure else {
            panic!("처음 보는 호스트 키여야 한다: {failure:?}");
        };
        assert_eq!(key.port, asked.port);
        assert_eq!(asked.log(), [""; 0]);
    }
    assert_eq!(jump.count("login"), 1);
}

#[tokio::test]
async fn failure_at_a_jump_has_its_address() {
    let (jump, last) = (password_server().await, password_server().await);
    let servers = [&jump, &last];
    let at_jump = |failure| match failure {
        SshFailure::AtJump { port, failure, .. } => (port, *failure),
        other => panic!("점프 서버의 실패여야 한다: {other:?}"),
    };

    let mut config = through(&servers);
    config.jumps[0].auth = password_auth("wrong-ssh-pw");
    let (port, failure) = at_jump(expect_failure(open(config, known(&servers)).await));
    assert_eq!(port, jump.port);
    assert!(
        matches!(failure, SshFailure::AuthRejected { .. }),
        "{failure:?}"
    );

    let mut config = through(&servers);
    config.jumps[0].auth = key_auth("no-such-key");
    let (port, failure) = at_jump(expect_failure(open(config, known(&servers)).await));
    assert_eq!(port, jump.port);
    assert!(matches!(failure, SshFailure::KeyFile { .. }), "{failure:?}");

    for (host, refused) in [("closed", false), ("forbidden", true)] {
        let mut config = through(&servers);
        config.server.host = host.into();
        let (port, failure) = at_jump(expect_failure(open(config, known(&servers)).await));
        assert_eq!(port, jump.port);
        let expected = if refused {
            matches!(failure, SshFailure::ForwardingRefused)
        } else {
            matches!(&failure, SshFailure::TargetUnreachable { host, .. } if host == "closed")
        };
        assert!(expected, "{host}: {failure:?}");
    }

    let mut config = through(&servers);
    config.server.auth = password_auth("wrong-ssh-pw");
    let failure = expect_failure(open(config, known(&servers)).await);
    assert!(
        matches!(failure, SshFailure::AuthRejected { .. }),
        "마지막 서버의 실패는 감싸지 않는다: {failure:?}"
    );
}

/// 로그인하다 실패해도, 다 쓰고 버려도 어느 서버에도 세션이 남지 않는다.
#[tokio::test]
async fn no_session_is_left_behind() {
    let (first, second, last) = (
        password_server().await,
        password_server().await,
        password_server().await,
    );
    let servers = [&first, &second, &last];
    let all_closed = || servers.iter().all(|server| server.open_sessions() == 0);

    let mut config = through(&servers);
    config.server.auth = password_auth("wrong-ssh-pw");
    expect_failure(open(config, known(&servers)).await);
    wait_until("실패한 로그인의 세션이 닫힘", all_closed).await;

    let (editor, tree) = tunnels(&servers).await;
    let stream = editor.connect("echo", 5432).await.unwrap();
    assert_eq!(first.open_sessions(), 2);
    drop((editor, tree, stream));
    wait_until("버린 터널의 세션이 닫힘", all_closed).await;
}

/// 점프 서버가 끊기면 그 주소가 까닭에 있고, 두 길이 함께 닫힌다.
#[tokio::test]
async fn lost_jump_is_named() {
    let (jump, last) = (password_server().await, password_server().await);
    let (editor, tree) = tunnels(&[&jump, &last]).await;

    jump.kill(0);

    wait_until("끊긴 것을 안다", || editor.lost().is_some()).await;
    let reason = editor.lost().unwrap();
    assert!(
        reason.contains(&format!("점프 서버 127.0.0.1:{}", jump.port)),
        "{reason}"
    );
    assert_eq!(tree.lost(), Some(reason));
    wait_until("모든 세션이 닫힘", || {
        jump.open_sessions() == 0 && last.open_sessions() == 0
    })
    .await;
}
