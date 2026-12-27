//! 연결 맺기: 서버 인사 → (TLS 요청) → 인증.
//!
//! TLS는 서버 인사의 능력에 TLS가 있을 때만 쓸 수 있다. "가능하면"은 없으면 평문으로 가고, "필수" 이상은
//! [`TlsFailure::ServerRefused`]다. 인증은 `mysql_native_password`와 `caching_sha2_password`이고, 서버가 방식을
//! 바꾸자고 하면(auth switch) 한 번 따른다.
//!
//! `caching_sha2_password` 전체 인증(서버 캐시에 없는 사용자)은 비밀번호 자체를 보낸다. TLS면 그대로, 평문이면
//! 서버 공개키를 받아 RSA로 암호화해 보낸다. 공개키를 검증하지 않으므로 평문 연결을 가로채는 중간자는 비밀번호를
//! 얻을 수 있다. "가능하면" 모드의 PostgreSQL 연결도 서버가 평문 비밀번호를 요구하면 보내므로 같은 수준이고,
//! 막으려면 "필수" 이상을 쓴다(Task #27 수행계획서 3.4절).

use std::collections::HashMap;
use std::sync::Arc;

use dadb_core::{
    AuthFailure, ConnectError, NetworkTarget, ProductVersion, Route, TlsFailure, TlsMode,
    Transport, tr,
};
use dadb_driver_net::{CancelRoute, CertificateOffer, NetStream};
use mysql_common::constants::CapabilityFlags;
use mysql_common::io::ParseBuf;
use mysql_common::packets::{
    AuthPlugin, AuthSwitchRequest, HandshakePacket, HandshakeResponse, SslRequest,
};
use mysql_common::proto::MySerialize as _;
use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use tokio_rustls::TlsConnector;

use crate::auth::{self, Method, method, method_name, scramble, xor_with_nonce};
use crate::backup::server_version;
use crate::capabilities::client_capabilities;
use crate::error::{no_answer, server_error, tls_failure, unreachable};
use crate::packet::Packets;
use crate::stream::Stream;

/// 서버에 알리는 패킷 최대 크기(16 MiB). 이보다 큰 행도 받을 수 있다(서버의 `max_allowed_packet`이 정한다).
const MAX_PACKET: u32 = 16 * 1024 * 1024;

/// `utf8mb4_general_ci`. TLS 요청에 넣는 문자셋이다(인증 응답은 `mysql_common`이 서버 버전으로 정한다).
const UTF8MB4_GENERAL_CI: u8 = 45;

/// 인증이 어느 길로 끝났는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthPath {
    /// `mysql_native_password`.
    Native,
    /// `caching_sha2_password`, 서버 캐시로 확인(비밀번호를 보내지 않았다).
    Sha2Fast,
    /// `caching_sha2_password` 전체 인증, TLS 안에서 비밀번호를 보냈다.
    Sha2FullTls,
    /// `caching_sha2_password` 전체 인증, 평문 연결에서 서버 공개키로 암호화해 보냈다.
    Sha2FullRsa,
}

/// 서버 종류. 핸드셰이크의 서버 버전 글자로 가른다. MariaDB 서버는 그 안에 이름을 넣는다(`11.8.2-MariaDB-ubu2404`,
/// 옛 클라이언트용 머리를 붙인 `5.5.5-10.11.6-MariaDB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavor {
    MySql,
    MariaDb,
}

impl Flavor {
    pub(crate) fn of(server_version: &[u8]) -> Self {
        const MARIADB: &[u8] = b"mariadb";
        if server_version
            .windows(MARIADB.len())
            .any(|window| window.eq_ignore_ascii_case(MARIADB))
        {
            Self::MariaDb
        } else {
            Self::MySql
        }
    }
}

/// 인증을 마친 연결.
pub(crate) struct Established {
    pub packets: Packets<Stream>,
    /// 서버 종류.
    pub flavor: Flavor,
    /// 서버 버전. MariaDB 서버는 옛 클라이언트용 머리(`5.5.5`)일 수 있어 종류와 함께 본다.
    pub version: (u16, u16, u16),
    /// 서버의 제품과 버전(#171).
    pub server: Option<ProductVersion>,
    /// 서버와 맞춘 능력.
    pub capabilities: CapabilityFlags,
    /// 서버의 연결 번호. `KILL QUERY`가 가리킨다.
    pub connection_id: u32,
    pub transport: Transport,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "인증이 어느 길로 끝났는지는 시험만 읽는다(평문 RSA 전체 인증 확인)"
        )
    )]
    pub auth: AuthPath,
}

/// 서버에 연결하고 인증까지 마친다. 같은 길로 취소 연결을 여는 손잡이를 함께 준다. 시간 제한은 부르는 쪽이 건다.
///
/// `/`로 시작하는 호스트(유닉스 소켓)는 바로 연결할 때 받지 않는다. 이 드라이버는 TCP만 쓴다.
#[cfg(test)]
pub(crate) async fn establish(
    config: &NetworkTarget,
) -> Result<(Established, CancelRoute), ConnectError> {
    let tls = tls_config(config).await?;
    establish_as(config, tls.as_ref(), crate::PROGRAM_NAME).await
}

/// 이 연결에 쓸 TLS 설정. TLS를 쓰지 않는 모드면 없다. CA 파일과 클라이언트 인증서를 여기서 한 번만 읽고, 취소 연결도 같은 것을
/// 쓴다(#182). 읽지 못하면 서버에 닿기 전에 알린다.
pub(crate) async fn tls_config(
    config: &NetworkTarget,
) -> Result<Option<Arc<ClientConfig>>, ConnectError> {
    if config.tls == TlsMode::Disable {
        return Ok(None);
    }
    dadb_driver_net::client_config(&config.tls, config.client_cert.as_deref())
        .await
        .map(|tls| Some(Arc::new(tls)))
        .map_err(ConnectError::Tls)
}

/// [`establish`]와 같고, 서버에 알리는 앱 이름(`program_name`)을 준다(연결 용도마다 다르다).
pub(crate) async fn establish_as(
    config: &NetworkTarget,
    tls: Option<&Arc<ClientConfig>>,
    program_name: &str,
) -> Result<(Established, CancelRoute), ConnectError> {
    if matches!(config.route, Route::Direct) && config.host.starts_with('/') {
        return Err(unreachable(tr!(
            "MySQL 드라이버는 소켓 경로를 쓰지 않습니다(TCP 호스트를 입력하세요)",
            "The MySQL driver does not support socket paths (enter a TCP host)"
        )));
    }
    let (stream, cancel) = dadb_driver_net::dial(config).await?;
    Ok((handshake(stream, config, tls, program_name).await?, cancel))
}

/// 이미 맺은 연결로 인사와 인증을 한다. `tls`는 [`tls_config`]가 만든 것이다.
pub(crate) async fn handshake(
    stream: NetStream,
    config: &NetworkTarget,
    tls: Option<&Arc<ClientConfig>>,
    program_name: &str,
) -> Result<Established, ConnectError> {
    let mut packets = Packets::new(Stream::Plain(stream));
    let greeting = packets.read().await.map_err(unreachable)?;
    if greeting.first() == Some(&0xFF) {
        return Err(ConnectError::Rejected(server_error(
            greeting,
            CapabilityFlags::empty(),
        )));
    }
    let hello = ParseBuf(greeting)
        .parse::<HandshakePacket<'_>>(())
        .map_err(|_| {
            unreachable(tr!(
                "MySQL·MariaDB 서버의 응답이 아닙니다",
                "This is not a response from a MySQL or MariaDB server"
            ))
        })?
        .into_owned();
    let server = hello.capabilities();
    let required = CapabilityFlags::CLIENT_PROTOCOL_41
        | CapabilityFlags::CLIENT_SECURE_CONNECTION
        | CapabilityFlags::CLIENT_PLUGIN_AUTH;
    if !server.contains(required) {
        return Err(unreachable(tr!(
            "지원하지 않는 서버입니다(MySQL 5.5 이전)",
            "Unsupported server (older than MySQL 5.5)"
        )));
    }

    let tls = match (tls, server.contains(CapabilityFlags::CLIENT_SSL)) {
        (Some(tls), true) => Some(tls),
        (Some(_), false) if config.tls != TlsMode::Prefer => {
            return Err(ConnectError::Tls(TlsFailure::ServerRefused));
        }
        (Some(_), false) | (None, _) => None,
    };
    let use_tls = tls.is_some();
    let capabilities = client_capabilities(server, use_tls, !config.database.is_empty());
    let offer = match tls {
        Some(tls) => {
            let (encrypted, offer) = start_tls(packets, capabilities, config, tls).await?;
            packets = encrypted;
            Some(offer)
        }
        None => None,
    };

    let nonce = hello.nonce();
    // 서버 기본 방식을 지원하지 않으면 native로 응답한다. 사용자의 방식이 다르면 서버가 바꾸자고 한다.
    let first = hello
        .auth_plugin_name_ref()
        .and_then(method)
        .unwrap_or(Method::Native);
    let password = config.password.expose();
    let response = HandshakeResponse::new(
        Some(scramble(first, password, &nonce)),
        hello.server_version_parsed().unwrap_or((5, 5, 5)),
        Some(config.user.as_bytes()),
        (!config.database.is_empty()).then_some(config.database.as_bytes()),
        Some(AuthPlugin::from_bytes(method_name(first))),
        capabilities,
        Some(HashMap::from([(
            "program_name".to_owned(),
            program_name.to_owned(),
        )])),
        MAX_PACKET,
    );
    let mut bytes = Vec::new();
    response.serialize(&mut bytes);
    let answered = async {
        packets.write(&bytes).await?;
        packets.wait_answer().await
    };
    answered.await.map_err(|err| match &offer {
        Some(offer) => no_answer(err, &config.host, offer),
        None => unreachable(err),
    })?;
    let auth = authenticate(&mut packets, capabilities, first, nonce, password, use_tls).await?;
    Ok(Established {
        packets,
        flavor: Flavor::of(hello.server_version_ref()),
        version: hello.server_version_parsed().unwrap_or((0, 0, 0)),
        server: server_version(hello.server_version_ref()),
        capabilities,
        connection_id: hello.connection_id(),
        transport: if use_tls {
            Transport::Tls
        } else {
            Transport::Plain
        },
        auth,
    })
}

/// TLS 요청을 보내고 TLS로 바꾼다. 클라이언트 인증서를 내밀었는지의 기록을 함께 준다.
async fn start_tls(
    mut packets: Packets<Stream>,
    capabilities: CapabilityFlags,
    config: &NetworkTarget,
    tls: &ClientConfig,
) -> Result<(Packets<Stream>, CertificateOffer), ConnectError> {
    let tls_failed = |failure| ConnectError::Tls(failure);
    let mut request = Vec::new();
    SslRequest::new(capabilities, MAX_PACKET, UTF8MB4_GENERAL_CI).serialize(&mut request);
    packets.write(&request).await.map_err(unreachable)?;
    let (stream, seq) = packets.into_parts().map_err(unreachable)?;
    let Stream::Plain(plain) = stream else {
        return Err(unreachable(tr!(
            "이미 TLS로 연결되어 있습니다",
            "The connection already uses TLS"
        )));
    };
    let server_name = ServerName::try_from(config.host.clone())
        .map_err(|err| tls_failed(dadb_driver_net::other_failure(err, &config.tls)))?;
    let mut tls = tls.clone();
    let offer = CertificateOffer::watch(&mut tls);
    let stream = TlsConnector::from(Arc::new(tls))
        .connect(server_name, plain)
        .await
        .map_err(|err| tls_failed(tls_failure(&err, &config.host, &config.tls, &offer)))?;
    Ok((Packets::with_seq(Stream::Tls(Box::new(stream)), seq), offer))
}

/// 인증 응답을 보낸 뒤 서버와 주고받아 인증을 마친다.
async fn authenticate(
    packets: &mut Packets<Stream>,
    capabilities: CapabilityFlags,
    mut current: Method,
    mut nonce: Vec<u8>,
    password: &str,
    tls: bool,
) -> Result<AuthPath, ConnectError> {
    let mut switched = false;
    let mut path = match current {
        Method::Native => AuthPath::Native,
        Method::CachingSha2 => AuthPath::Sha2Fast,
    };
    loop {
        let payload = packets.read().await.map_err(unreachable)?;
        match payload.first() {
            Some(0x00) => return Ok(path),
            Some(0xFF) => return Err(ConnectError::Rejected(server_error(payload, capabilities))),
            Some(0xFE) if !switched => {
                let request = ParseBuf(payload)
                    .parse::<AuthSwitchRequest<'_>>(())
                    .map_err(other_auth)?;
                let Some(next) = method(request.auth_plugin().as_bytes()) else {
                    return Err(ConnectError::Auth(AuthFailure::UnsupportedMethod {
                        supported: auth::SUPPORTED,
                    }));
                };
                nonce = trim_nul(request.plugin_data()).to_vec();
                switched = true;
                current = next;
                path = match next {
                    Method::Native => AuthPath::Native,
                    Method::CachingSha2 => AuthPath::Sha2Fast,
                };
                let response = scramble(next, password, &nonce);
                packets.write(&response).await.map_err(unreachable)?;
            }
            Some(0x01) if current == Method::CachingSha2 => match payload.get(1) {
                // 빠른 인증 성공. 이어서 OK가 온다.
                Some(0x03) => {}
                // 전체 인증.
                Some(0x04) if tls => {
                    let mut clear = password.as_bytes().to_vec();
                    clear.push(0);
                    packets.write(&clear).await.map_err(unreachable)?;
                    path = AuthPath::Sha2FullTls;
                }
                Some(0x04) => {
                    packets.write(&[0x02]).await.map_err(unreachable)?;
                    let key = packets.read().await.map_err(unreachable)?;
                    let pem = key
                        .get(1..)
                        .ok_or_else(|| other_auth(tr!("빈 공개키", "Empty public key")))?;
                    let encrypted =
                        mysql_common::crypto::encrypt(&xor_with_nonce(password, &nonce), pem)
                            .map_err(|err| other_auth(err.to_string()))?;
                    packets.write(&encrypted).await.map_err(unreachable)?;
                    path = AuthPath::Sha2FullRsa;
                }
                _ => {
                    return Err(other_auth(tr!(
                        "caching_sha2_password 응답이 맞지 않습니다",
                        "The caching_sha2_password response is not valid"
                    )));
                }
            },
            _ => {
                return Err(other_auth(tr!(
                    "인증 응답이 맞지 않습니다",
                    "The authentication response is not valid"
                )));
            }
        }
    }
}

fn other_auth(err: impl Into<dadb_core::BoxError>) -> ConnectError {
    ConnectError::Auth(AuthFailure::Other(err.into()))
}

/// 인증 전환 요청의 난수 끝에 붙은 NUL을 뗀다.
fn trim_nul(data: &[u8]) -> &[u8] {
    data.strip_suffix(&[0]).unwrap_or(data)
}
