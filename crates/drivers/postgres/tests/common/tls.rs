//! TLS 테스트 도우미: 테스트용 CA와 서버 인증서, TLS를 켠 PostgreSQL 컨테이너.
//!
//! 인증서와 키는 테스트마다 새로 만든다. 저장소에 개인 키 파일을 두지 않는다.

use std::path::{Path, PathBuf};

use dadb_core::{Connection, ConnectionConfig, Value};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, date_time_ymd,
};
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

use super::{POSTGRES_TAG, all_rows, config_for};

/// 서버 인증서의 유효 기간.
#[derive(Debug, Clone, Copy)]
pub enum Validity {
    /// 지금 유효하다.
    Current,
    /// 2001년에 끝났다.
    Expired,
}

/// 서버가 받는 TLS 버전.
#[derive(Debug, Clone, Copy)]
pub enum TlsProtocol {
    /// 서버 기본값(TLS 1.2, 1.3).
    Any,
    /// TLS 1.2까지만 받는다. 오래된 서버를 흉내 낸다.
    Tls12Only,
}

/// 서버 인증서와 개인 키(PEM).
pub struct ServerCert {
    pub cert_pem: String,
    pub key_pem: String,
}

/// 테스트용 CA. 이 CA가 서명한 인증서는 OS 인증서 저장소에 없는 발급 기관의 것이다.
pub struct TestCa {
    issuer: CertifiedIssuer<'static, KeyPair>,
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

    /// `dir/ca.pem`에 CA 인증서를 쓰고 그 경로를 돌려준다.
    pub fn write_pem(&self, dir: &Path) -> PathBuf {
        let path = dir.join("ca.pem");
        std::fs::write(&path, self.pem()).expect("CA 파일을 써야 한다");
        path
    }

    /// `names`(DNS 이름이나 IP 주소)의 서버 인증서를 발급한다. IP 모양이면 IP 항목으로 들어간다.
    pub fn issue(&self, names: &[&str], validity: Validity) -> ServerCert {
        let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        let mut params =
            CertificateParams::new(names.clone()).expect("서버 인증서 이름이 맞아야 한다");
        params.distinguished_name.push(
            DnType::CommonName,
            names.first().map_or("server", String::as_str),
        );
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        if let Validity::Expired = validity {
            params.not_before = date_time_ymd(2000, 1, 1);
            params.not_after = date_time_ymd(2001, 1, 1);
        }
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

/// TLS를 켠 `postgres:18-alpine` 컨테이너를 띄운다. 설정의 모드는 `Prefer`다.
///
/// 초기화 스크립트가 postgres 사용자로 돌며 인증서와 키를 데이터 폴더에 복사하고 TLS를 켠다. 서버는 키
/// 파일의 소유자와 권한을 확인하는데, 컨테이너에 복사한 파일은 소유자를 정할 수 없어서 이렇게 한다.
pub async fn start_tls_postgres(
    cert: &ServerCert,
    protocol: TlsProtocol,
) -> (ContainerAsync<Postgres>, ConnectionConfig) {
    let mut script = String::from(concat!(
        "cp /tmp/tls/server.crt /tmp/tls/server.key \"$PGDATA/\"\n",
        "chmod 600 \"$PGDATA/server.key\"\n",
        "echo \"ssl = on\" >> \"$PGDATA/postgresql.conf\"\n",
    ));
    if let TlsProtocol::Tls12Only = protocol {
        script.push_str(
            "echo \"ssl_max_protocol_version = 'TLSv1.2'\" >> \"$PGDATA/postgresql.conf\"\n",
        );
    }
    let container = Postgres::default()
        .with_tag(POSTGRES_TAG)
        .with_copy_to("/tmp/tls/server.crt", cert.cert_pem.clone().into_bytes())
        .with_copy_to("/tmp/tls/server.key", cert.key_pem.clone().into_bytes())
        .with_copy_to("/docker-entrypoint-initdb.d/10-tls.sh", script.into_bytes())
        .start()
        .await
        .expect("Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다");
    let config = config_for(&container).await;
    (container, config)
}

/// 이 연결이 서버 쪽에서 TLS로 보이는지(`pg_stat_ssl`).
pub async fn ssl_in_use(conn: &mut dyn Connection) -> bool {
    match all_rows(
        conn,
        "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
    )
    .await
    .as_slice()
    {
        [row] => match row.as_slice() {
            [Value::Bool(ssl)] => *ssl,
            other => panic!("ssl 값이 bool이 아니다: {other:?}"),
        },
        other => panic!("pg_stat_ssl 행이 하나가 아니다: {other:?}"),
    }
}
