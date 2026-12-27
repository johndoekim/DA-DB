//! 시험용 OpenSSH 서버 컨테이너. Docker가 필요하다. 드라이버의 터널 시험도 이 파일을 쓴다.

use std::path::{Path, PathBuf};

use dadb_core::{Password, SshAuth, SshConfig, SshServer as SshAddress};
use dadb_ssh::KnownHostsFile;
use testcontainers_modules::testcontainers::core::{Host, IntoContainerPort as _, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner as _;
use testcontainers_modules::testcontainers::{ContainerAsync, GenericImage, ImageExt as _};

pub const USER: &str = "tunnel";
pub const PASSWORD: &str = "ssh-test-pw";
/// 암호가 있는 시험용 키의 암호.
pub const PASSPHRASE: &str = "key-pass";
/// 컨테이너 안에서 받은 것을 그대로 돌려주는 포트.
pub const ECHO_PORT: u16 = 7000;
/// 컨테이너 안에서 0을 끝없이 보내는 포트.
pub const FLOOD_PORT: u16 = 7001;
/// 컨테이너 안에서 받은 바이트 수를 돌려주는 포트. 쓰기를 닫으면 답한다.
pub const COUNT_PORT: u16 = 7002;

const DOCKER_HINT: &str = "Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다";

/// 서버를 띄우는 명령. 호스트 키는 시험용 `ecdsa`다. PAM을 쓰는 `sshd`라 `keyboard-interactive`도 된다.
const START: &str = r#"set -e
apk add -q --no-cache openssh-server-pam socat
adduser -D -s /bin/false tunnel
echo "tunnel:ssh-test-pw" | chpasswd 2>/dev/null
mkdir -p /run/sshd /home/tunnel/.ssh
cp /dadb/host_key /etc/ssh/dadb_host_key && chmod 600 /etc/ssh/dadb_host_key
cp /dadb/authorized_keys /home/tunnel/.ssh/authorized_keys
chown -R tunnel /home/tunnel/.ssh && chmod 700 /home/tunnel/.ssh && chmod 600 /home/tunnel/.ssh/authorized_keys
socat TCP-LISTEN:7000,fork,reuseaddr EXEC:cat &
socat -u OPEN:/dev/zero TCP-LISTEN:7001,fork,reuseaddr &
socat -t 10 TCP-LISTEN:7002,fork,reuseaddr EXEC:"wc -c" &
exec /usr/sbin/sshd.pam -D -e -f /dadb/sshd_config"#;

/// 기본 설정. `sshd`는 같은 항목이 여럿이면 앞의 것을 쓰므로 시험마다 더하는 줄을 앞에 둔다.
const CONFIG: &str = "HostKey /etc/ssh/dadb_host_key
AuthorizedKeysFile .ssh/authorized_keys
UsePAM yes
PasswordAuthentication yes
KbdInteractiveAuthentication yes
AllowTcpForwarding yes
PerSourcePenalties no
MaxStartups 100
";

pub struct SshServer {
    container: ContainerAsync<GenericImage>,
    pub port: u16,
}

impl SshServer {
    /// `settings`를 `sshd_config` 앞에 더해 띄운다.
    pub async fn start(settings: &str) -> Self {
        Self::start_with_hosts(settings, &[]).await
    }

    /// `hosts`는 SSH 서버가 아는 이름과 IP 주소다(DB 컨테이너 등).
    pub async fn start_with_hosts(settings: &str, hosts: &[(&str, std::net::IpAddr)]) -> Self {
        let keys = ["ed25519.pub", "ed25519_enc.pub", "rsa.pub"]
            .map(read_key)
            .concat();
        let mut image = GenericImage::new("alpine", "3.22")
            .with_exposed_port(22.tcp())
            .with_wait_for(WaitFor::message_on_stderr("Server listening on 0.0.0.0"))
            .with_copy_to("/dadb/host_key", read_key("ecdsa").into_bytes())
            .with_copy_to("/dadb/authorized_keys", keys.into_bytes())
            .with_copy_to(
                "/dadb/sshd_config",
                format!("{settings}\n{CONFIG}").into_bytes(),
            )
            .with_startup_timeout(std::time::Duration::from_secs(120))
            .with_cmd(["sh", "-c", START]);
        for (name, ip) in hosts {
            image = image.with_host(*name, Host::Addr(*ip));
        }
        let container = image.start().await.expect(DOCKER_HINT);
        let port = container
            .get_host_port_ipv4(22)
            .await
            .expect("22 포트가 열려 있어야 한다");
        Self { container, port }
    }

    /// 이 서버로 바로 가는 터널.
    pub fn config(&self, auth: SshAuth) -> SshConfig {
        SshConfig {
            proxy: None,
            jumps: Vec::new(),
            server: self.address(auth),
        }
    }

    /// 이 PC에서 본 주소와 계정.
    pub fn address(&self, auth: SshAuth) -> SshAddress {
        SshAddress {
            host: "127.0.0.1".into(),
            port: self.port,
            user: USER.into(),
            auth,
        }
    }

    /// 다른 컨테이너(점프 서버)에서 본 주소와 계정.
    pub async fn address_from_jump(&self, auth: SshAuth) -> SshAddress {
        SshAddress {
            host: self.bridge_ip().await.to_string(),
            port: 22,
            user: USER.into(),
            auth,
        }
    }

    pub async fn known_hosts_from_jump(&self) -> Vec<KnownHostsFile> {
        vec![KnownHostsFile {
            path: "known_hosts".into(),
            text: format!("{} {}", self.bridge_ip().await, read_key("ecdsa.pub")),
        }]
    }

    /// 다른 컨테이너에서 본 주소.
    pub async fn bridge_ip(&self) -> std::net::IpAddr {
        let ip = self.container.get_bridge_ip_address().await;
        ip.expect("컨테이너의 주소가 있어야 한다")
    }

    pub fn known_hosts(&self) -> Vec<KnownHostsFile> {
        vec![KnownHostsFile {
            path: "known_hosts".into(),
            text: format!("[127.0.0.1]:{} {}", self.port, read_key("ecdsa.pub")),
        }]
    }

    /// `sshd`의 로그. 시험이 실패한 까닭을 볼 때 쓴다.
    pub async fn log(&self) -> String {
        let log = self.container.stderr_to_vec().await.unwrap_or_default();
        String::from_utf8_lossy(&log).into_owned()
    }

    /// 컨테이너를 멈춘다(SSH 서버가 갑자기 없어진다).
    pub async fn stop(&self) {
        self.container
            .stop_with_timeout(Some(0))
            .await
            .expect("컨테이너를 멈출 수 있어야 한다");
    }
}

pub fn password_auth() -> SshAuth {
    SshAuth::Password(Password::new(PASSWORD))
}

pub fn key_auth(name: &str, passphrase: &str) -> SshAuth {
    SshAuth::KeyFile {
        path: key_path(name),
        passphrase: Password::new(passphrase),
    }
}

/// 시험용 키의 경로. 드라이버의 시험에서도 이 크레이트의 폴더를 가리킨다.
pub fn key_path(name: &str) -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let from_crate = here.join("tests/keys");
    let keys = if from_crate.exists() {
        from_crate
    } else {
        here.join("../../ssh/tests/keys")
    };
    keys.join(name)
}

fn read_key(name: &str) -> String {
    std::fs::read_to_string(key_path(name))
        .expect("시험용 키가 있어야 한다")
        .replace("\r\n", "\n")
}
