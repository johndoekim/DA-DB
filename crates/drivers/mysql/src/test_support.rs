//! 시험용 MySQL·MariaDB 컨테이너와 TLS 인증서. Docker가 필요하다.

use std::time::Duration;

use dadb_core::{LoginMethod, NetworkTarget, Password, Route, TlsMode};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair,
};
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

/// 지금 LTS. 전체 시험을 돈다.
pub const MYSQL_LATEST: &str = "9.7";
pub const MARIADB_LATEST: &str = "12.3";
/// 이전 LTS. 아직 많이 쓴다. 기본 시험만 돈다.
pub const MYSQL_PREVIOUS: &str = "8.4";
pub const MARIADB_PREVIOUS: &str = "11.8";

/// 컨테이너가 만드는 사용자. 모듈이 만드는 DB `test`의 권한을 갖는다.
pub const USER: &str = "dadb";
pub const PASSWORD: &str = "dadb-test-pw";
pub const DATABASE: &str = "test";

const DOCKER_HINT: &str = "Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다";

/// 컨테이너가 준비될 때까지 기다리는 한도. `tests/common`과 같다. 여러 개를 함께 띄우면 기본 한도(60초)를 넘을 때가
/// 있다(#75, #114).
const STARTUP: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Copy)]
pub enum Server {
    MySql(&'static str),
    MariaDb(&'static str),
}

impl Server {
    pub fn is_mariadb(self) -> bool {
        matches!(self, Self::MariaDb(_))
    }
}

/// 띄운 컨테이너. 버리면 컨테이너를 지운다.
pub enum Running {
    MySql(ContainerAsync<Mysql>),
    MariaDb(ContainerAsync<Mariadb>),
}

impl Running {
    async fn port(&self) -> u16 {
        match self {
            Self::MySql(container) => container.get_host_port_ipv4(3306).await,
            Self::MariaDb(container) => container.get_host_port_ipv4(3306).await,
        }
        .expect("3306 포트가 열려 있어야 한다")
    }

    /// 이 서버에 붙는 설정. 호스트는 `localhost`, TLS는 끈다.
    pub async fn config(&self, user: &str, password: &str) -> NetworkTarget {
        NetworkTarget {
            host: "localhost".into(),
            port: self.port().await,
            user: user.into(),
            login: LoginMethod::Password,
            password: Password::new(password),
            database: DATABASE.into(),
            tls: TlsMode::Disable,
            route: Route::Direct,
            client_cert: None,
        }
    }
}

/// 서버에 더할 것: 넣을 파일과 서버 인자.
#[derive(Default)]
pub struct Setup {
    pub files: Vec<(&'static str, Vec<u8>)>,
    pub args: Vec<String>,
}

pub async fn start(server: Server, setup: Setup) -> Running {
    match server {
        Server::MySql(tag) => {
            let mut image = Mysql::default()
                .with_tag(tag)
                .with_env_var("MYSQL_USER", USER)
                .with_env_var("MYSQL_PASSWORD", PASSWORD)
                .with_startup_timeout(STARTUP);
            for (path, bytes) in setup.files {
                image = image.with_copy_to(path, bytes);
            }
            if !setup.args.is_empty() {
                image = image.with_cmd(setup.args);
            }
            Running::MySql(image.start().await.expect(DOCKER_HINT))
        }
        Server::MariaDb(tag) => {
            let mut image = Mariadb::default()
                .with_tag(tag)
                .with_env_var("MARIADB_USER", USER)
                .with_env_var("MARIADB_PASSWORD", PASSWORD)
                .with_startup_timeout(STARTUP);
            for (path, bytes) in setup.files {
                image = image.with_copy_to(path, bytes);
            }
            if !setup.args.is_empty() {
                image = image.with_cmd(setup.args);
            }
            Running::MariaDb(image.start().await.expect(DOCKER_HINT))
        }
    }
}

/// 시험용 CA. 서버 인증서를 발급한다.
pub struct TestCa {
    issuer: CertifiedIssuer<'static, KeyPair>,
}

pub struct ServerCert {
    pub cert_pem: String,
    pub key_pem: String,
}

impl TestCa {
    pub fn new(name: &str) -> Self {
        let mut params =
            CertificateParams::new(Vec::<String>::new()).expect("CA 인증서 칸을 만들어야 한다");
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().expect("CA 키를 만들어야 한다");
        Self {
            issuer: CertifiedIssuer::self_signed(params, key).expect("CA 인증서를 만들어야 한다"),
        }
    }

    pub fn pem(&self) -> String {
        self.issuer.pem()
    }

    pub fn issue(&self, names: &[&str]) -> ServerCert {
        let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        let mut params =
            CertificateParams::new(names.clone()).expect("서버 인증서 이름이 맞아야 한다");
        params.distinguished_name.push(
            DnType::CommonName,
            names.first().map_or("server", String::as_str),
        );
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let key = KeyPair::generate().expect("서버 키를 만들어야 한다");
        let cert = params
            .signed_by(&key, &self.issuer)
            .expect("서버 인증서에 서명해야 한다");
        ServerCert {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
        }
    }
}

/// 이 CA와 서버 인증서로 TLS를 켜는 설정.
pub fn tls_setup(ca: &TestCa, cert: &ServerCert) -> Setup {
    Setup {
        files: vec![
            ("/etc/dadb-tls/ca.pem", ca.pem().into_bytes()),
            (
                "/etc/dadb-tls/server.pem",
                cert.cert_pem.clone().into_bytes(),
            ),
            (
                "/etc/dadb-tls/server.key",
                cert.key_pem.clone().into_bytes(),
            ),
        ],
        args: vec![
            "--ssl-ca=/etc/dadb-tls/ca.pem".into(),
            "--ssl-cert=/etc/dadb-tls/server.pem".into(),
            "--ssl-key=/etc/dadb-tls/server.key".into(),
        ],
    }
}
