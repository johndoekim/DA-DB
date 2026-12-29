//! 연결하기: 소켓을 열고, 로그인하고, 쓸 수 있는 설정과 읽기 전용을 확인한다.

use std::hash::{BuildHasher as _, RandomState};
use std::io;
use std::time::Instant;

use dadb_core::{
    AccessMode, AuthFailure, ConnectError, ConnectionConfig, ConnectionPurpose, NetworkTarget,
    ProductVersion, SqlDialect, quote_identifier, tr,
};
use dadb_driver_net::{CertificateOffer, certificate_failure};

use crate::client::{Client, Failure, Param};
use crate::decode::strings;
use crate::endpoint::{Opened, open};
use crate::error::{AUTHENTICATION_FAILED, SETTING_REFUSED, unreachable};
use crate::exchange::{End, Exchange};
use crate::request::{Login, UnsendableLogin};
use crate::session::{SESSION_TOO_LONG, Session};
use crate::types::JsonForm;

/// 서버의 버전과 상태를 읽는 문장. 로그인, 데이터베이스, 설정이 되는지도 이 문장으로 안다.
const HELLO: &str = "SELECT version(), timezone(), toString(getSetting('readonly'))";

/// 이 드라이버가 스스로 묻는 답의 형식.
const FORMAT: &str = "RowBinary";

/// 답을 다 받아 둘 최대 크기.
const HELLO_LIMIT: usize = 64 * 1024;

/// JSON 열을 글자로 받는다.
const JSON_AS_TEXT: Param<'static> = ("output_format_binary_write_json_as_string", "1");

/// 모든 요청에 붙이는 설정.
const COMFORTS: [Param<'static>; 1] = [JSON_AS_TEXT];

const READ_ONLY: Param<'static> = ("readonly", "1");

/// 로그인을 마친 연결.
pub(crate) struct Established {
    pub client: Client,
    pub context: Context,
    pub server: Server,
}

/// 요청마다 붙이는 것.
pub(crate) struct Context {
    /// 이 연결의 이름. 세션과 문장의 이름이 여기서 나온다.
    pub name: String,
    /// 서버가 받은 설정만 있다.
    settings: Vec<Param<'static>>,
    place: Place,
}

/// 문장이 도는 자리.
enum Place {
    /// 서버에 남는 세션. `SET`, `USE`, 임시 테이블이 다음 문장까지 남는다. 편집기 연결이 쓴다.
    Session(Session),
    /// 세션 없이 이 데이터베이스에서 돈다. 비었으면 사용자의 기본 데이터베이스다. 트리 연결이 쓴다.
    Database(String),
}

impl Context {
    /// 요청에 붙일 매개변수. `format`은 문장이 형식을 정하지 않았을 때 결과가 오는 형식이다.
    ///
    /// 세션이 사라졌으면(서버가 다시 켜졌거나 한 시간 넘게 쉬었다) 새 세션을 조용히 만들지 않고 실패하게 한다. 새 세션에서
    /// 돌면 `USE`로 고른 데이터베이스가 아닌 곳에 쓸 수 있다.
    pub(crate) fn params<'a>(&'a self, format: &'a str) -> Vec<Param<'a>> {
        let mut params = vec![("default_format", format)];
        match &self.place {
            Place::Session(session) => {
                params.extend(session.params());
                params.push(("session_check", "1"));
            }
            Place::Database(name) if name.is_empty() => {}
            Place::Database(name) => params.push(("database", name)),
        }
        params.extend(&self.settings);
        params
    }

    /// 연결이 쓰는 세션. 트리 연결에는 없다.
    pub(crate) fn session(&self) -> Option<&Session> {
        match &self.place {
            Place::Session(session) => Some(session),
            Place::Database(_) => None,
        }
    }

    /// JSON 열의 값이 오는 모양.
    pub(crate) fn json_form(&self) -> JsonForm {
        if self.settings.contains(&JSON_AS_TEXT) {
            JsonForm::Text
        } else {
            JsonForm::Binary
        }
    }
}

/// 서버가 알려 준 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Server {
    pub version: String,
    /// 서버의 시간대 이름(`Asia/Seoul`).
    pub time_zone: String,
    /// 이 연결의 `readonly` 값. 1과 2는 쓰기를 거절하고, 스스로 풀 수 없다.
    read_only: String,
}

impl Server {
    /// `26.12.9.19`의 앞 두 자리.
    pub(crate) fn product(&self) -> Option<ProductVersion> {
        let mut parts = self.version.split('.').map(str::parse);
        let (major, minor) = (parts.next()?.ok()?, parts.next()?.ok()?);
        Some(ProductVersion {
            product: "ClickHouse",
            major,
            minor,
        })
    }
}

/// 서버에 연결하고 로그인까지 마친다. 읽기 전용을 청했으면 걸렸는지 확인한다. 시간 제한은 부르는 쪽이 건다.
pub(crate) async fn establish(
    target: &NetworkTarget,
    config: &ConnectionConfig,
) -> Result<Established, ConnectError> {
    let Opened {
        stream,
        endpoint,
        offer,
    } = open(target).await?;
    let password = Login::password(&target.user, &target.password).map_err(unsendable)?;
    // 비밀번호 없이 인증서만 쓰는 사용자는 인증서로 로그인한다. 서버가 받지 않으면 빈 비밀번호로 다시 해 본다.
    let by_certificate =
        offer.is_some() && target.client_cert.is_some() && target.password.expose().is_empty();
    let login = if by_certificate {
        Login::certificate(&target.user).map_err(unsendable)?
    } else {
        password.clone()
    };
    let mut client = Client::new(endpoint, stream, login, config.purpose.application_name());
    let name = unique_name();
    let mut ask = Ask {
        database: &target.database,
        session: match config.purpose {
            ConnectionPurpose::Editor => Some(Session::new(name.clone())),
            ConnectionPurpose::Catalog => None,
        },
        access: config.access,
    };
    let greeted = match greet(&mut client, &mut ask).await {
        Err(Failure::Server(err))
            if by_certificate && err.native_code == Some(AUTHENTICATION_FAILED) =>
        {
            client.set_login(password);
            greet(&mut client, &mut ask).await
        }
        other => other,
    };
    let refused = |err| refused(err, &target.host, offer.as_ref());
    let (settings, server) = greeted.map_err(refused)?;
    if config.access == AccessMode::ReadOnly && server.read_only == "0" {
        return Err(ConnectError::ReadOnlyNotApplied);
    }
    let context = Context {
        name,
        settings,
        place: match ask.session {
            Some(session) => Place::Session(session),
            None => Place::Database(target.database.clone()),
        },
    };
    if context.session().is_some() && !target.database.is_empty() {
        // 요청에 붙인 `database`는 세션에 남지 않는다.
        let sql = format!(
            "USE {}",
            quote_identifier(&target.database, SqlDialect::ClickHouse)
        );
        let (exchange, _) = client
            .send(&sql, &context.params(FORMAT))
            .await
            .map_err(refused)?;
        whole(&mut client, &exchange).await.map_err(refused)?;
    }
    Ok(Established {
        client,
        context,
        server,
    })
}

/// 겹치지 않는 이름. 서버의 세션과 쿼리를 가리킨다.
fn unique_name() -> String {
    // 표준 라이브러리의 해시 씨앗은 프로세스마다 임의의 값이고 부를 때마다 다르다.
    let random = || RandomState::new().hash_one(Instant::now());
    format!("dadb-{:016x}{:016x}", random(), random())
}

/// 로그인하며 묻는 것.
struct Ask<'a> {
    database: &'a str,
    session: Option<Session>,
    access: AccessMode,
}

/// 설정을 하나도 바꿀 수 없는 사용자가 있다(프로필의 `readonly = 1`). 붙일 수 있는 만큼만 붙인다. 이미 읽기 전용인 사용자는
/// `readonly`도 바꿀 수 없으므로 빼고 해 보고, 걸렸는지는 부르는 쪽이 서버의 값으로 본다.
async fn greet(
    client: &mut Client,
    ask: &mut Ask<'_>,
) -> Result<(Vec<Param<'static>>, Server), Failure> {
    let read_only: &[Param<'static>] = match ask.access {
        AccessMode::ReadOnly => &[READ_ONLY],
        AccessMode::ReadWrite => &[],
    };
    let mut attempts = vec![[&COMFORTS[..], read_only], [&[], read_only]];
    if ask.access == AccessMode::ReadOnly {
        attempts.extend([[&COMFORTS[..], &[]], [&[], &[]]]);
    }
    let mut last = None;
    for settings in attempts {
        let settings = settings.concat();
        match hello(client, ask, &settings).await {
            Err(Failure::Server(err))
                if err
                    .native_code
                    .is_some_and(|code| SETTING_REFUSED.contains(&code)) =>
            {
                last = Some(Failure::Server(err));
            }
            other => return other.map(|server| (settings, server)),
        }
    }
    Err(last.unwrap_or(Failure::Lost(None)))
}

/// 서버가 세션을 우리가 청한 만큼 두지 않으면, 두겠다는 만큼으로 다시 청한다.
async fn hello(
    client: &mut Client,
    ask: &mut Ask<'_>,
    settings: &[Param<'static>],
) -> Result<Server, Failure> {
    match hello_once(client, ask, settings).await {
        Err(Failure::Server(err))
            if err.native_code == Some(SESSION_TOO_LONG)
                && ask
                    .session
                    .as_mut()
                    .is_some_and(|session| session.shorten(&err.message)) =>
        {
            hello_once(client, ask, settings).await
        }
        other => other,
    }
}

async fn hello_once(
    client: &mut Client,
    ask: &Ask<'_>,
    settings: &[Param<'static>],
) -> Result<Server, Failure> {
    let mut params = vec![("default_format", FORMAT)];
    if !ask.database.is_empty() {
        params.push(("database", ask.database));
    }
    params.extend(ask.session.iter().flat_map(Session::params));
    params.extend(settings);
    let (exchange, _) = client.send(HELLO, &params).await?;
    let body = whole(client, &exchange).await?;
    let values = strings(&body)
        .ok()
        .and_then(|values| <[String; 3]>::try_from(values).ok());
    let [version, time_zone, read_only] = values.ok_or_else(|| {
        Failure::Foreign(
            tr!(
                "서버의 버전을 읽지 못했습니다",
                "Could not read the server version"
            )
            .to_owned(),
        )
    })?;
    Ok(Server {
        version,
        time_zone,
        read_only,
    })
}

/// 짧은 답을 끝까지 받는다.
async fn whole(client: &mut Client, exchange: &Exchange) -> Result<Vec<u8>, Failure> {
    let body = exchange.rest(HELLO_LIMIT).await;
    match exchange.end() {
        Some(End::Whole) => {
            client.keep(exchange);
            Ok(body)
        }
        end => Err(Failure::Lost(end)),
    }
}

fn unsendable(err: UnsendableLogin) -> ConnectError {
    ConnectError::Auth(AuthFailure::Other(err.into()))
}

/// 첫 요청이 실패한 것을 연결 에러로 바꾼다. TLS 1.3에서는 서버가 우리 인증서를 받지 않았다는 경고가 이때 온다.
fn refused(failure: Failure, host: &str, offer: Option<&CertificateOffer>) -> ConnectError {
    if let (Failure::Lost(Some(End::Cut(err))), Some(offer)) = (&failure, offer) {
        let kind = err
            .as_ref()
            .map_or(io::ErrorKind::UnexpectedEof, io::Error::kind);
        let told = err
            .as_ref()
            .and_then(io::Error::get_ref)
            .and_then(|inner| inner.downcast_ref::<rustls::Error>())
            .and_then(|tls| certificate_failure(tls, host));
        if let Some(problem) = told.or_else(|| offer.closed(kind)) {
            return ConnectError::Tls(problem);
        }
    }
    match failure.into_cause() {
        Ok(cause) => unreachable(cause),
        Err(err) => ConnectError::Rejected(err),
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::ProductVersion;

    use super::Server;

    #[test]
    fn version_keeps_two_numbers() {
        let product = |version: &str| {
            Server {
                version: version.into(),
                time_zone: "UTC".into(),
                read_only: "0".into(),
            }
            .product()
        };
        assert_eq!(
            product("26.12.9.19"),
            Some(ProductVersion {
                product: "ClickHouse",
                major: 26,
                minor: 12
            })
        );
        assert_eq!(product("nightly"), None);
    }
}
