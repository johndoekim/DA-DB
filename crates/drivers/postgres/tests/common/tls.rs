//! TLS 테스트 도우미: TLS를 켠 PostgreSQL 컨테이너.

use dadb_core::{Connection, ConnectionConfig, Value};
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

use super::{POSTGRES_TAG, all_rows, config_for};

#[path = "../../../../core/tests/common/ca.rs"]
mod ca;

#[allow(unused_imports, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
pub use ca::{TestCa, TestCert, Validity};

/// 서버가 받는 TLS 버전.
#[derive(Debug, Clone, Copy)]
pub enum TlsProtocol {
    /// 서버 기본값(TLS 1.2, 1.3).
    Any,
    /// TLS 1.2까지만 받는다. 오래된 서버를 흉내 낸다.
    Tls12Only,
}

/// TLS를 켠 `postgres:18-alpine` 컨테이너를 띄운다. 설정의 모드는 `Prefer`다.
pub async fn start_tls_postgres(
    cert: &TestCert,
    protocol: TlsProtocol,
) -> (ContainerAsync<Postgres>, ConnectionConfig) {
    start_postgres_with(cert, protocol, "", &[]).await
}

/// `client_ca`가 서명한 인증서를 요구하는 서버(#182). 평문으로는 비밀번호만으로 붙는다(관찰용 연결).
///
/// `carol`은 인증서의 CN으로 인증하고, 나머지 사용자는 인증서와 비밀번호를 함께 낸다.
pub async fn start_client_cert_postgres(
    cert: &TestCert,
    protocol: TlsProtocol,
    client_ca: &TestCa,
) -> (ContainerAsync<Postgres>, ConnectionConfig) {
    const REQUIRE_CERT: &str = concat!(
        "cp /tmp/tls/client-ca.crt \"$PGDATA/\"\n",
        "echo \"ssl_ca_file = 'client-ca.crt'\" >> \"$PGDATA/postgresql.conf\"\n",
        "cat > \"$PGDATA/pg_hba.conf\" <<'EOF'\n",
        "local all all trust\n",
        "hostssl all carol all cert\n",
        "hostssl all all all scram-sha-256 clientcert=verify-ca\n",
        "hostnossl all all all scram-sha-256\n",
        "EOF\n",
        "psql -U postgres -c 'CREATE ROLE carol LOGIN'\n",
    );
    let files = [("/tmp/tls/client-ca.crt", client_ca.pem())];
    start_postgres_with(cert, protocol, REQUIRE_CERT, &files).await
}

/// 초기화 스크립트가 postgres 사용자로 돌며 인증서와 키를 데이터 폴더에 복사하고 TLS를 켠다. 서버는 키
/// 파일의 소유자와 권한을 확인하는데, 컨테이너에 복사한 파일은 소유자를 정할 수 없어서 이렇게 한다.
async fn start_postgres_with(
    cert: &TestCert,
    protocol: TlsProtocol,
    more_script: &str,
    more_files: &[(&str, String)],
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
    script.push_str(more_script);
    let request = Postgres::default()
        .with_tag(POSTGRES_TAG)
        .with_copy_to("/tmp/tls/server.crt", cert.cert_pem.clone().into_bytes())
        .with_copy_to("/tmp/tls/server.key", cert.key_pem.clone().into_bytes())
        .with_copy_to("/docker-entrypoint-initdb.d/10-tls.sh", script.into_bytes());
    let container = more_files
        .iter()
        .fold(request, |request, (path, text)| {
            request.with_copy_to(*path, text.clone().into_bytes())
        })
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
