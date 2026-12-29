//! `DBeaver`의 TLS 처리기를 TLS 방식과 인증서 파일로 바꾸는 판단.
//!
//! 속성 이름은 설치된 `DBeaver` 25.3.2의 `SSLHandlerTrustStoreImpl`과 `PostgreConstants`에서 확인했다. `PostgreSQL`의 옛 판은
//! `rootCert`, `clientCert`, `clientKey`를 썼다.

use std::path::Path;

use dadb_core::{Text, tr_format};

use super::super::source::{Handler, SourceConnection};
use crate::client_cert::ClientCertInput;
use crate::path::{clean_path, is_usable_path};
use crate::profile::{PasswordStorage, TlsKind};

pub(super) const TLS_VERIFY_NOTE: Text = Text::new(
    "TLS 인증서 검증은 '인증서 검증(전체)'로 옮겼습니다. CA 파일이 없어 OS 인증서 저장소로 검증합니다",
    "TLS certificate verification was imported as 'Verify certificate (full)'. There is no CA \
     file, so the OS certificate store is used",
);
pub(super) const CERT_NOT_MOVED_NOTE: Text = Text::new(
    "옮기지 못한 인증서 파일이 있습니다. 키 저장소나 DBeaver 안에 저장한 인증서, 상대 경로는 가져올 수 \
     없습니다. 연결을 편집해 파일을 선택하세요",
    "Some certificate files were not imported. Certificates kept in a key store or inside DBeaver, \
     and relative paths, cannot be imported. Choose the files when you edit the connection",
);

/// 옮긴 TLS 설정.
pub(super) struct TlsSettings {
    pub kind: TlsKind,
    /// CA 파일. 검증하지 않으면 비었다.
    pub ca_file: String,
    /// 클라이언트 인증서. 키 암호는 정하지 않았다.
    pub client_cert: ClientCertInput,
}

/// 속성에 적힌 파일.
enum CertFile {
    /// 적지 않았다.
    None,
    /// 옮길 수 있는 경로.
    Path(String),
    /// 적었지만 옮길 수 없다(DBeaver 안에 저장한 내용, 상대 경로).
    Unusable,
}

impl CertFile {
    /// `names`의 앞 이름부터 본다. 내용은 `이름.value`에 있다.
    fn read(handler: &Handler, names: [&str; 2]) -> Self {
        if let Some(path) = names.iter().find_map(|name| handler.text(name)) {
            let path = clean_path(&path);
            return if is_usable_path(Path::new(path)) {
                Self::Path(path.to_owned())
            } else {
                Self::Unusable
            };
        }
        if handler.text(&format!("{}.value", names[0])).is_some() {
            Self::Unusable
        } else {
            Self::None
        }
    }

    fn path(self) -> Option<String> {
        match self {
            Self::Path(path) => Some(path),
            Self::None | Self::Unusable => None,
        }
    }
}

/// 켜진 TLS 처리기의 설정을 옮기고 알릴 것을 `notes`에 넣는다. `takes_client_cert`는 드라이버가 클라이언트 인증서를 받는지다.
pub(super) fn tls_settings(
    source: &SourceConnection,
    handler: &Handler,
    takes_client_cert: bool,
    notes: &mut Vec<String>,
) -> TlsSettings {
    let key_store = handler
        .text("ssl.method")
        .is_some_and(|method| method.eq_ignore_ascii_case("KEYSTORE"));
    let file = |names| {
        if key_store {
            CertFile::None
        } else {
            CertFile::read(handler, names)
        }
    };
    let ca = file(["ssl.ca.cert", "rootCert"]);
    let cert = file(["ssl.client.cert", "clientCert"]);
    let key = file(["ssl.client.key", "clientKey"]);

    let kind = tls_kind(source, handler, matches!(ca, CertFile::Path(_)));
    // 쓰지 않는 파일은 옮기지 않아도 연결이 같다.
    let verifies = kind.uses_ca_file();
    let presents = takes_client_cert && kind != TlsKind::Disable;
    let mut missed = key_store && (verifies || presents);
    missed |= verifies && matches!(ca, CertFile::Unusable);
    let ca_file = ca.path().filter(|_| verifies).unwrap_or_default();
    let mut client_cert = ClientCertInput::off();
    if presents {
        match (cert, key) {
            (CertFile::Path(cert_file), CertFile::Path(key_file)) => {
                client_cert = ClientCertInput {
                    enabled: true,
                    cert_file,
                    key_file,
                    secret: PasswordStorage::Ask,
                };
            }
            (CertFile::None, CertFile::None) => {}
            _ => missed = true,
        }
    }

    notes.push(if kind == TlsKind::VerifyFull && ca_file.is_empty() {
        TLS_VERIFY_NOTE.get().to_owned()
    } else {
        tr_format!(
            "TLS는 '{}'로 옮겼습니다",
            "TLS was imported as '{}'",
            kind.label()
        )
    });
    if missed {
        notes.push(CERT_NOT_MOVED_NOTE.get().to_owned());
    }
    TlsSettings {
        kind,
        ca_file,
        client_cert,
    }
}

/// 켜진 TLS 처리기의 방식. PostgreSQL 처리기는 libpq 이름의 `sslMode`를 쓰고, MySQL 처리기는 `ssl.verify.server`
/// (없으면 켜짐)로 서버 인증서를 검증한다. SQL Server 처리기는 연결의 "서버 인증서 신뢰"가 꺼져 있으면 검증하고, ClickHouse
/// 처리기는 `ssl.mode`가 `NONE`이 아니면 검증한다. 모르는 꼴이면 `필수`다.
///
/// 호스트 이름을 보지 않던 연결(`verify-ca`, MySQL)은 CA 파일을 옮길 수 있으면(`has_ca`) 그대로 `인증서 검증(CA만)`이다. CA 파일
/// 없이는 그 방식을 쓸 수 없어 `인증서 검증(전체)`(OS 인증서 저장소)로 옮긴다. 검증을 끈 채 옮기면 가로채기를 막지 못하고 알아채기도
/// 어렵다.
fn tls_kind(source: &SourceConnection, handler: &Handler, has_ca: bool) -> TlsKind {
    let ca_only = if has_ca {
        TlsKind::VerifyCa
    } else {
        TlsKind::VerifyFull
    };
    if let Some(mode) = handler.text("sslMode") {
        return match mode.to_ascii_lowercase().as_str() {
            "disable" => TlsKind::Disable,
            "allow" | "prefer" => TlsKind::Prefer,
            "verify-ca" => ca_only,
            "verify-full" => TlsKind::VerifyFull,
            _ => TlsKind::Require,
        };
    }
    if handler.id == "clickhouse-ssl" {
        return match handler.text("ssl.mode") {
            Some(mode) if mode.eq_ignore_ascii_case("NONE") => TlsKind::Require,
            _ => ca_only,
        };
    }
    if handler.id == "mssql_ssl" {
        return if source.trusts_server_certificate {
            TlsKind::Require
        } else {
            TlsKind::VerifyFull
        };
    }
    let mysql = source.provider.as_deref() == Some("mysql");
    if handler.flag("ssl.verify.server").unwrap_or(mysql) {
        ca_only
    } else {
        TlsKind::Require
    }
}
