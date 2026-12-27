//! 시험용 CA와 인증서. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.
//!
//! 인증서와 키는 테스트마다 새로 만든다.

use std::path::{Path, PathBuf};

use dadb_core::{ClientCert, Password};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, date_time_ymd,
};

/// 서버 인증서의 유효 기간.
#[derive(Debug, Clone, Copy)]
pub enum Validity {
    /// 지금 유효하다.
    Current,
    /// 2001년에 끝났다.
    Expired,
}

/// 인증서와 개인 키(PEM).
pub struct TestCert {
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
    pub fn issue(&self, names: &[&str], validity: Validity) -> TestCert {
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
        TestCert {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
        }
    }

    /// `name`(인증서의 CN)의 클라이언트 인증서를 발급한다(#182).
    pub fn issue_client(&self, name: &str) -> TestCert {
        let mut params =
            CertificateParams::new(Vec::<String>::new()).expect("인증서 칸을 만들어야 한다");
        params.distinguished_name.push(DnType::CommonName, name);
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        let key = KeyPair::generate().expect("클라이언트 키를 만들어야 한다");
        let cert = params
            .signed_by(&key, &self.issuer)
            .expect("클라이언트 인증서에 서명해야 한다");
        TestCert {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
        }
    }
}

impl TestCert {
    /// `dir`에 인증서와 키를 쓰고 그 자리를 돌려준다. 키에는 암호가 없다.
    pub fn write_client(&self, dir: &Path) -> ClientCert {
        let write = |name: &str, text: &str| {
            let path = dir.join(name);
            std::fs::write(&path, text).expect("인증서와 키 파일을 써야 한다");
            path
        };
        ClientCert {
            cert_file: write("client.crt", &self.cert_pem),
            key_file: write("client.key", &self.key_pem),
            passphrase: Password::new(""),
        }
    }
}
