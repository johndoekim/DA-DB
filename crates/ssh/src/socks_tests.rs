//! 프록시를 거치는 연결(#184). 프록시만 거치는 길과, 프록시를 거쳐 첫 SSH 서버에 닿는 터널.

use std::time::Duration;

use dadb_core::{ProxyFailure, ProxyField, ProxyRefusal, SshConfig, SshFailure};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::socks::{connect, connect_within};
use crate::test_proxy::{Manner, TestProxy};
use crate::tests::{PASSWORD, address, expect_failure, password_auth, password_server};
use crate::{SshTunnel, open, through_proxy};

/// 연결되자마자 `hello`를 보내고, 받은 것을 돌려주는 서버의 포트.
async fn greeter() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                stream.write_all(b"hello").await.unwrap();
                let (mut read, mut write) = stream.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    port
}

async fn failed(proxy: &TestProxy, host: &str) -> ProxyFailure {
    match connect(&proxy.config(), host, 5432).await {
        Ok(_) => panic!("실패해야 한다"),
        Err(failure) => failure,
    }
}

/// 이름은 찾지 않고 그대로, IP 주소는 주소로 보낸다. 상대의 첫 인사를 잃지 않고, 취소 연결도 같은 길로 간다.
#[tokio::test]
async fn bytes_go_through_the_proxy() {
    let port = greeter().await;
    for account in [None, Some(("dev", "s3cr3t"))] {
        let proxy = TestProxy::start(Manner::Forward, account).await;
        let path = through_proxy(proxy.config());

        let mut main = path.connect("db.internal", port).await.unwrap();
        let mut cancel = path.connect_cancel("127.0.0.1", port).await.unwrap();

        for stream in [&mut main, &mut cancel] {
            let mut hello = [0; 5];
            stream.read_exact(&mut hello).await.unwrap();
            assert_eq!(&hello, b"hello");
            stream.write_all(b"ping!").await.unwrap();
            stream.read_exact(&mut hello).await.unwrap();
            assert_eq!(&hello, b"ping!");
        }
        assert_eq!(
            proxy.asked(),
            [
                format!("name:db.internal:{port}"),
                format!("ipv4:127.0.0.1:{port}")
            ]
        );
        assert!(path.lost().is_none());
    }
}

#[tokio::test]
async fn ipv6_address_is_sent_as_an_address() {
    let proxy = TestProxy::start(Manner::Refuse(4), None).await;

    let failure = failed(&proxy, "2001:db8::7").await;

    assert_eq!(proxy.asked(), ["ipv6:2001:db8::7:5432"]);
    assert!(matches!(failure, ProxyFailure::Refused { .. }), "{failure}");
}

/// 계정을 적었어도 프록시가 묻지 않으면 보내지 않고 연결된다.
#[tokio::test]
async fn login_problems_are_told_apart() {
    let port = greeter().await;
    let open_proxy = TestProxy::start(Manner::Forward, None).await;
    let account = open_proxy.config_as(Some(("dev", "s3cr3t")));
    assert!(connect(&account, "db", port).await.is_ok());

    let closed = TestProxy::start(Manner::Forward, Some(("dev", "s3cr3t"))).await;
    let try_as = async |account| {
        let config = closed.config_as(account);
        connect(&config, "db", port).await.unwrap_err()
    };
    let nobody = try_as(None).await;
    assert!(matches!(nobody, ProxyFailure::LoginRequired), "{nobody}");
    let wrong = try_as(Some(("dev", "wrong"))).await;
    assert!(matches!(wrong, ProxyFailure::LoginRejected), "{wrong}");
    assert!(!format!("{wrong:?}{wrong}").contains("wrong"));
    assert_eq!(closed.asked(), [""; 0]);
}

/// 프록시가 거절한 까닭. 답의 나머지를 보내지 않는 프록시도 기다리지 않는다.
#[tokio::test]
async fn refusals_have_reasons() {
    for (reply, expected) in [
        (1, ProxyRefusal::Other),
        (2, ProxyRefusal::NotAllowed),
        (3, ProxyRefusal::Unreachable),
        (4, ProxyRefusal::Unreachable),
        (5, ProxyRefusal::ConnectionRefused),
        (6, ProxyRefusal::Unreachable),
        (7, ProxyRefusal::Other),
        (8, ProxyRefusal::AddressType),
    ] {
        let proxy = TestProxy::start(Manner::Refuse(reply), None).await;
        match failed(&proxy, "db").await {
            ProxyFailure::Refused { host, port, reason } => {
                assert_eq!((host.as_str(), port, reason), ("db", 5432, expected));
            }
            other => panic!("{reply}: {other}"),
        }
    }
}

/// 닿지 못하면 답 없이 끊는 프록시(`ssh -D`)도 그 주소에 닿지 못한 것으로 알린다.
#[tokio::test]
async fn closing_instead_of_answering_is_a_refusal() {
    let proxy = TestProxy::start(Manner::Forward, None).await;
    let nothing = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed = nothing.local_addr().unwrap().port();
    drop(nothing);

    let failure = connect(&proxy.config(), "db", closed).await.unwrap_err();

    assert!(
        matches!(
            &failure,
            ProxyFailure::Refused { host, port, reason: ProxyRefusal::Other }
                if host == "db" && *port == closed
        ),
        "{failure}"
    );
}

/// SOCKS5로 답하지 않는 서버. HTTP 프록시와 SSH 서버, 내밀지 않은 로그인 방식을 고른 것이다.
#[tokio::test]
async fn other_servers_are_told_apart() {
    for answer in [
        &b"HTTP/1.1 400 Bad Request\r\n\r\n"[..],
        b"SSH-2.0-OpenSSH_9.9\r\n",
        b"\x05\x02",
    ] {
        let proxy = TestProxy::start(Manner::Say(answer), None).await;
        let failure = failed(&proxy, "db").await;
        assert!(matches!(failure, ProxyFailure::NotSocks5), "{failure}");
    }
    let silent = TestProxy::start(Manner::Say(b""), None).await;
    let failure = failed(&silent, "db").await;
    assert!(matches!(failure, ProxyFailure::Closed), "{failure}");

    let gone = TestProxy::start(Manner::Silent, None).await.config();
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let config = dadb_core::ProxyConfig { port, ..gone };
    let failure = connect(&config, "db", 5432).await.unwrap_err();
    assert!(matches!(failure, ProxyFailure::Unreachable(_)), "{failure}");
}

#[tokio::test]
async fn silent_proxy_is_given_up() {
    let proxy = TestProxy::start(Manner::Silent, None).await;

    let limit = Duration::from_millis(300);
    let failure = connect_within(limit, &proxy.config(), "db", 5432)
        .await
        .unwrap_err();

    match failure {
        ProxyFailure::NoAnswer { host, port } => assert_eq!((host.as_str(), port), ("db", 5432)),
        other => panic!("{other}"),
    }
}

/// SOCKS5는 길이를 한 바이트로 적는다. 자르지 않고 알린다.
#[tokio::test]
async fn values_that_do_not_fit_are_refused() {
    let proxy = TestProxy::start(Manner::Forward, None).await;
    let long = "a".repeat(256);
    for (account, host, field) in [
        (None, long.as_str(), ProxyField::Host),
        (Some((long.as_str(), "pw")), "db", ProxyField::User),
        (Some(("dev", long.as_str())), "db", ProxyField::Password),
        (Some(("dev", "")), "db", ProxyField::Password),
    ] {
        let failure = connect(&proxy.config_as(account), host, 5432)
            .await
            .unwrap_err();
        assert!(
            matches!(failure, ProxyFailure::BadLength(told) if told == field),
            "{field:?}: {failure}"
        );
    }
    assert_eq!(proxy.asked(), [""; 0]);
}

/// 첫 SSH 서버에만 프록시로 닿는다. 그 뒤는 SSH 서버가 이어 준다. 두 세션이 저마다 프록시를 거친다.
#[tokio::test]
async fn first_ssh_server_is_reached_through_the_proxy() {
    let (jump, last) = (password_server().await, password_server().await);
    let proxy = TestProxy::start(Manner::Forward, Some(("dev", "s3cr3t"))).await;
    let config = SshConfig {
        proxy: Some(proxy.config()),
        jumps: vec![address(jump.port, password_auth(PASSWORD))],
        server: address(last.port, password_auth(PASSWORD)),
    };
    let known = [jump.known_hosts(), last.known_hosts()].concat();

    let tunnel = open(config, known).await.unwrap();
    let editor = tunnel.editor();
    tunnel.ready().await.unwrap();

    let asked = format!("ipv4:127.0.0.1:{}", jump.port);
    assert_eq!(proxy.asked(), [asked.clone(), asked]);
    let mut stream = editor.connect("127.0.0.1", greeter().await).await.unwrap();
    let mut hello = [0; 5];
    stream.read_exact(&mut hello).await.unwrap();
    assert_eq!(&hello, b"hello");
}

/// 프록시에서 막힌 것은 점프 서버의 실패가 아니다. 호스트 키도 묻지 않는다.
#[tokio::test]
async fn proxy_failure_is_not_blamed_on_the_ssh_server() {
    let server = password_server().await;
    let proxy = TestProxy::start(Manner::Refuse(2), None).await;
    for jumps in [0, 1] {
        let config = SshConfig {
            proxy: Some(proxy.config()),
            jumps: vec![address(server.port, password_auth(PASSWORD)); jumps],
            server: address(server.port, password_auth(PASSWORD)),
        };

        let failure = expect_failure::<SshTunnel>(open(config, Vec::new()).await);

        match failure {
            SshFailure::Proxy(ProxyFailure::Refused { port, reason, .. }) => {
                assert_eq!((port, reason), (server.port, ProxyRefusal::NotAllowed));
            }
            other => panic!("{other:?}"),
        }
    }
}
