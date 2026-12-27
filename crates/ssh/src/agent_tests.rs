//! 에이전트의 키로 로그인하는 시험. 시험용 에이전트만 쓴다.

use std::sync::Arc;
use std::time::Duration;

use dadb_core::{AgentProblem, SshAuth, SshFailure};
use russh::keys::{HashAlg, PrivateKey};

use crate::agent::AgentPlaces;
use crate::jump_tests::NO_AGENT;
use crate::test_agent::{Answer, Held, TestAgent, unused_path};
use crate::test_server::{Options, Rule, TestServer};
use crate::tests::{config, expect_failure};
use crate::{SshTunnel, open_with};

fn key(name: &str) -> Arc<PrivateKey> {
    let text = match name {
        "ed25519" => include_str!("../tests/keys/ed25519"),
        "ecdsa" => include_str!("../tests/keys/ecdsa"),
        "rsa" => include_str!("../tests/keys/rsa"),
        other => panic!("시험용 키가 없다: {other}"),
    };
    Arc::new(russh::keys::decode_secret_key(text, None).unwrap())
}

fn held(names: &[&str]) -> Vec<Held> {
    names
        .iter()
        .map(|name| Held {
            key: key(name),
            answer: Answer::Sign,
        })
        .collect()
}

fn fingerprint(name: &str) -> String {
    key(name).fingerprint(HashAlg::Sha256).to_string()
}

/// `accepted` 키만 받는 서버.
async fn server_for(accepted: &str) -> TestServer {
    TestServer::start(Options::new(Rule::Key(key(accepted).public_key().clone()))).await
}

async fn open_at(server: &TestServer, places: AgentPlaces) -> Result<SshTunnel, SshFailure> {
    let config = config(server.port, SshAuth::Agent);
    open_with(config, server.known_hosts(), places).await
}

async fn problem(server: &TestServer, places: AgentPlaces) -> AgentProblem {
    match expect_failure(open_at(server, places).await) {
        SshFailure::Agent(problem) => problem,
        other => panic!("에이전트의 문제여야 한다: {other:?}"),
    }
}

/// 거절된 키는 확인만 하고 서명하지 않는다. 두 번째 로그인은 통한 키부터 내밀어 거절을 남기지 않는다.
#[tokio::test]
async fn finds_the_key_the_server_takes() {
    let agent = TestAgent::start(held(&["ecdsa", "rsa", "ed25519"]));
    let server = server_for("ed25519").await;

    let tunnel = open_at(&server, agent.places()).await.unwrap();
    tunnel.ready().await.unwrap();

    assert_eq!(server.count("login"), 2);
    assert_eq!(
        server.offered(),
        ["ecdsa", "rsa", "ed25519", "ed25519"].map(fingerprint)
    );
    assert_eq!(agent.signed(), ["ed25519", "ed25519"].map(fingerprint));
}

/// 서버가 SHA-2를 받으므로 에이전트에도 SHA-2 서명을 청한다. 서명이 다르면 서버가 거절한다.
#[tokio::test]
async fn rsa_key_in_agent_signs_with_sha2() {
    let agent = TestAgent::start(held(&["rsa"]));
    let server = server_for("rsa").await;

    let tunnel = open_at(&server, agent.places()).await.unwrap();
    tunnel.ready().await.unwrap();

    assert_eq!(
        server.count("publickey rsa-sha2-512"),
        2,
        "{:?}",
        server.log()
    );
}

/// 사용자가 확인 창에서 거절한 키는 건너뛴다. 남은 키가 없으면 에이전트의 문제로 알린다.
#[tokio::test]
async fn declined_key_is_skipped() {
    let mut keys = held(&["ecdsa", "ed25519"]);
    keys[0].answer = Answer::Decline;
    let server = TestServer::start(Options::new(Rule::AnyKey)).await;

    let agent = TestAgent::start(keys.clone());
    let tunnel = open_at(&server, agent.places()).await.unwrap();
    tunnel.ready().await.unwrap();
    assert_eq!(agent.signed(), ["ed25519", "ed25519"].map(fingerprint));

    keys.truncate(1);
    let agent = TestAgent::start(keys);
    let problem = problem(&server, agent.places()).await;
    assert!(matches!(problem, AgentProblem::Failed(_)), "{problem:?}");
}

#[tokio::test]
async fn refused_keys_are_an_auth_rejection() {
    let agent = TestAgent::start(held(&["ecdsa", "ed25519"]));
    let server = TestServer::start(Options::new(Rule::NoKey)).await;

    let failure = expect_failure(open_at(&server, agent.places()).await);

    let SshFailure::AuthRejected { accepted } = failure else {
        panic!("인증 거절이어야 한다: {failure:?}");
    };
    assert_eq!(accepted, ["publickey"]);
    assert_eq!(agent.signed(), [""; 0]);
}

/// 서버는 거절한 키를 세다가 연결을 끊는다(OpenSSH `MaxAuthTries`). 이 서버는 둘을 거절하고 셋째에서 끊는다.
#[tokio::test]
async fn too_many_keys_are_told() {
    let agent = TestAgent::start(held(&["ecdsa", "rsa", "ed25519"]));
    let server = TestServer::start(Options {
        max_auth_attempts: 2,
        ..Options::new(Rule::Key(key("ed25519").public_key().clone()))
    })
    .await;

    assert_eq!(
        problem(&server, agent.places()).await,
        AgentProblem::TooManyKeys { offered: 3 }
    );
}

#[tokio::test]
async fn missing_and_empty_agents_are_told_apart() {
    let server = TestServer::start(Options::new(Rule::AnyKey)).await;
    let dir = tempfile::tempdir().unwrap();
    let nobody = AgentPlaces {
        openssh: Some(unused_path(&dir)),
        ..NO_AGENT
    };
    let empty = TestAgent::start(Vec::new());

    assert_eq!(problem(&server, nobody).await, AgentProblem::NotRunning);
    assert_eq!(problem(&server, NO_AGENT).await, AgentProblem::NotRunning);
    assert_eq!(problem(&server, empty.places()).await, AgentProblem::NoKeys);
}

/// 에이전트의 확인 창을 끝없이 기다리지는 않는다. 실제 제한은 다른 방식보다 길다.
#[tokio::test]
async fn waiting_agent_is_given_up() {
    let mut keys = held(&["ed25519"]);
    keys[0].answer = Answer::Wait;
    let agent = TestAgent::start(keys);
    let server = TestServer::start(Options::new(Rule::AnyKey)).await;
    let places = AgentPlaces {
        wait: Duration::from_millis(300),
        ..agent.places()
    };

    assert_eq!(problem(&server, places).await, AgentProblem::NoAnswer);
    assert!(AgentPlaces::of_this_pc().wait > crate::LOGIN_TIMEOUT);
}
