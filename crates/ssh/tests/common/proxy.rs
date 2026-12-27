//! 시험용 SOCKS5 프록시 컨테이너. Docker가 필요하다. 드라이버의 시험도 이 파일을 쓴다.

use std::net::IpAddr;
use std::time::Duration;

use dadb_core::{Password, ProxyConfig, ProxyLogin};
use testcontainers_modules::testcontainers::core::{Host, IntoContainerPort as _, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner as _;
use testcontainers_modules::testcontainers::{ContainerAsync, GenericImage, ImageExt as _};

pub const USER: &str = "socks";
pub const PASSWORD: &str = "proxy-test-pw";
/// 계정을 받는 프록시가 규칙으로 막는 포트.
pub const BLOCKED_PORT: u16 = 7009;

/// 포트가 열리면 알린다. 열렸는지 보려고 연결하지 않는다.
const READY: &str = "
until netstat -ltn | grep -q ':1080 '; do sleep 0.1; done
echo 'proxy ready'
wait";

/// 계정을 요구하는 Dante.
const DANTE: &str = r#"set -e
apk add -q --no-cache dante-server
adduser -D -H -s /bin/false socks
echo "socks:proxy-test-pw" | chpasswd 2>/dev/null
cat > /etc/sockd.conf <<'CONF'
logoutput: stderr
internal: 0.0.0.0 port = 1080
external: eth0
clientmethod: none
socksmethod: username
user.privileged: root
user.unprivileged: nobody
client pass { from: 0.0.0.0/0 to: 0.0.0.0/0 }
socks block { from: 0.0.0.0/0 to: 0.0.0.0/0 port = 7009 }
socks pass { from: 0.0.0.0/0 to: 0.0.0.0/0 command: connect }
CONF
sockd -f /etc/sockd.conf &"#;

pub struct ProxyServer {
    _container: ContainerAsync<GenericImage>,
    port: u16,
    login: Option<ProxyLogin>,
}

impl ProxyServer {
    /// 계정([`USER`], [`PASSWORD`])을 요구하는 프록시. `hosts`는 프록시만 아는 이름과 IP 주소다.
    pub async fn with_login(hosts: &[(&str, IpAddr)]) -> Self {
        let login = ProxyLogin {
            user: USER.into(),
            password: Password::new(PASSWORD),
        };
        Self::start(DANTE, Vec::new(), hosts, Some(login)).await
    }

    /// `ssh -D`로 연 프록시. 이어 주는 곳은 SSH 서버다.
    pub async fn dynamic_forwarding(ssh_user: &str, ssh_host: &str, key: String) -> Self {
        let script = format!(
            "set -e
apk add -q --no-cache openssh-client
cp /dadb/key /root/key && chmod 600 /root/key
ssh -N -D 0.0.0.0:1080 -i /root/key -o StrictHostKeyChecking=no {ssh_user}@{ssh_host} &"
        );
        Self::start(&script, vec![("/dadb/key", key)], &[], None).await
    }

    async fn start(
        script: &str,
        files: Vec<(&str, String)>,
        hosts: &[(&str, IpAddr)],
        login: Option<ProxyLogin>,
    ) -> Self {
        let mut image = GenericImage::new("alpine", "3.22")
            .with_exposed_port(1080.tcp())
            .with_wait_for(WaitFor::message_on_stdout("proxy ready"))
            .with_startup_timeout(Duration::from_secs(120))
            .with_cmd(["sh", "-c", &format!("{script}{READY}")]);
        for (path, text) in files {
            image = image.with_copy_to(path, text.into_bytes());
        }
        for (name, ip) in hosts {
            image = image.with_host(*name, Host::Addr(*ip));
        }
        let container = image
            .start()
            .await
            .expect("Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다");
        let port = container
            .get_host_port_ipv4(1080)
            .await
            .expect("1080 포트가 열려 있어야 한다");
        Self {
            _container: container,
            port,
            login,
        }
    }

    /// 이 PC에서 본 주소와 계정.
    pub fn config(&self) -> ProxyConfig {
        ProxyConfig {
            host: "127.0.0.1".into(),
            port: self.port,
            login: self.login.clone(),
        }
    }
}
