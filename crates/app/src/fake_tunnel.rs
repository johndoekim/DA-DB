//! 테스트용 가짜 SSH 터널. SSH 서버 없이 여는 순서와 실패를 정한다.
//!
//! 여는 길마다 연 일을 `log`에 남긴다: `open`(로그인), `ready`(두 번째 로그인), `{editor|tree} {main|cancel}
//! 호스트:포트`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use dadb_core::{HostKey, ProxyConfig, SshConfig, SshFailure, Tunnel, TunnelConfig, TunnelStream};

use crate::tunnel::{OpenedTunnel, TunnelOpener};

#[derive(Default)]
pub struct FakeOpener {
    /// 받은 SSH 설정. 비밀값까지 본다.
    pub configs: Mutex<Vec<SshConfig>>,
    /// SSH 없이 받은 프록시 설정.
    pub proxies: Mutex<Vec<ProxyConfig>>,
    pub log: Arc<Mutex<Vec<String>>>,
    /// 첫 로그인의 실패. 앞에서부터 하나씩 쓰고, 다 쓰면 성공한다.
    pub failures: Mutex<VecDeque<SshFailure>>,
    /// 두 번째 로그인의 실패. 한 번 쓴다.
    pub ready_failure: Mutex<Option<SshFailure>>,
    /// 끊긴 까닭. 넣으면 연 터널이 모두 끊긴 것이 된다.
    pub lost: Arc<Mutex<Option<String>>>,
}

impl FakeOpener {
    pub fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    pub fn fail_with(&self, failure: SshFailure) {
        self.failures.lock().unwrap().push_back(failure);
    }

    fn path(&self, name: &'static str) -> Arc<dyn Tunnel> {
        Arc::new(FakeTunnel {
            name,
            log: Arc::clone(&self.log),
            lost: Arc::clone(&self.lost),
        })
    }
}

#[async_trait::async_trait]
impl TunnelOpener for FakeOpener {
    async fn open(&self, config: TunnelConfig) -> Result<OpenedTunnel, SshFailure> {
        match config {
            TunnelConfig::Ssh(config) => self.configs.lock().unwrap().push(config),
            TunnelConfig::Proxy(proxy) => self.proxies.lock().unwrap().push(proxy),
        }
        self.log.lock().unwrap().push("open".into());
        if let Some(failure) = self.failures.lock().unwrap().pop_front() {
            return Err(failure);
        }
        let failure = self.ready_failure.lock().unwrap().take();
        let log = Arc::clone(&self.log);
        Ok(OpenedTunnel {
            editor: self.path("editor"),
            tree: self.path("tree"),
            ready: Box::pin(async move {
                log.lock().unwrap().push("ready".into());
                failure.map_or(Ok(()), Err)
            }),
        })
    }
}

struct FakeTunnel {
    name: &'static str,
    log: Arc<Mutex<Vec<String>>>,
    lost: Arc<Mutex<Option<String>>>,
}

impl FakeTunnel {
    fn open(&self, kind: &str, host: &str, port: u16) -> Box<dyn TunnelStream> {
        let name = self.name;
        self.log
            .lock()
            .unwrap()
            .push(format!("{name} {kind} {host}:{port}"));
        Box::new(tokio::io::empty())
    }
}

#[async_trait::async_trait]
impl Tunnel for FakeTunnel {
    async fn connect(&self, host: &str, port: u16) -> Result<Box<dyn TunnelStream>, SshFailure> {
        Ok(self.open("main", host, port))
    }

    async fn connect_cancel(
        &self,
        host: &str,
        port: u16,
    ) -> Result<Box<dyn TunnelStream>, SshFailure> {
        Ok(self.open("cancel", host, port))
    }

    fn lost(&self) -> Option<String> {
        self.lost.lock().unwrap().clone()
    }
}

/// 처음 보는 호스트 키.
pub fn fake_host_key() -> HostKey {
    HostKey {
        host: "bastion.example.com".into(),
        port: 2222,
        key_type: "ED25519".into(),
        fingerprint: "SHA256:8F9VQwK3dp7fwWLZK72t5hOPot34".into(),
        openssh: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP6UG1Wpq02F8lMC".into(),
    }
}
