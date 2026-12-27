//! 드라이버가 돌려주는 에러. 상황별로 나누고, 갈래는 화면이 다르게 반응해야 하는 단위로 둔다.

use std::path::PathBuf;

use crate::connection::TlsMode;
use crate::sql_check::ClientCopy;
use crate::tunnel::SshFailure;
use crate::value::Date;
use crate::{tr, tr_format};

/// 드라이버 크레이트의 원인 에러를 담는 상자. core는 드라이버의 에러 타입을 모른다.
pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// DB 서버가 돌려준 에러.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}{}", codes_text(.sqlstate, *.native_code))]
pub struct ServerError {
    /// SQL 표준 에러 코드(예: `42601` 문법 오류). SQLSTATE가 없는 DB(SQLite)는 빈 글자다.
    pub sqlstate: Box<str>,
    /// 서버가 준 메시지.
    pub message: Box<str>,
    /// 서버가 덧붙인 자세한 설명.
    pub detail: Option<Box<str>>,
    /// 서버가 제안한 해결 방법.
    pub hint: Option<Box<str>>,
    /// 에러가 난 곳. SQL 안의 글자 위치이고 1부터 센다(바이트가 아니다).
    pub position: Option<u32>,
    /// DB 고유 에러 번호(예: MySQL 1064). SQLSTATE가 뭉뚱그린 값(`HY000`)인 DB에서 사용자는 이 번호로 찾는다.
    /// PostgreSQL 서버처럼 SQLSTATE가 그 역할을 하는 DB는 `None`이다.
    pub native_code: Option<i32>,
}

/// 메시지 뒤에 붙일 에러 코드. 있는 것만 쓰고 둘 다 없으면 비어 있다.
fn codes_text(sqlstate: &str, code: Option<i32>) -> String {
    match (sqlstate, code) {
        ("", None) => String::new(),
        ("", Some(code)) => tr_format!(" (오류 {code})", " (error {code})"),
        (sqlstate, None) => format!(" (SQLSTATE {sqlstate})"),
        (sqlstate, Some(code)) => tr_format!(
            " (SQLSTATE {sqlstate}, 오류 {code})",
            " (SQLSTATE {sqlstate}, error {code})"
        ),
    }
}

/// 연결하지 못했을 때의 에러.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// 서버에 닿지 못했다(주소, 포트, 시간 초과).
    #[error("{}", tr!("서버에 연결하지 못했습니다", "Could not connect to the server"))]
    Unreachable(#[source] BoxError),
    /// 서버가 연결을 거절했다(인증 실패, DB 없음, 연결 수 초과 등).
    #[error("{}", tr_format!(
        "서버가 연결을 거절했습니다: {0}",
        "The server refused the connection: {0}",
        .0
    ))]
    Rejected(ServerError),
    /// TLS 연결이나 서버 인증서 검증에 실패했다.
    #[error("{}", tr!("TLS 연결에 실패했습니다", "The TLS connection failed"))]
    Tls(TlsFailure),
    /// 클라이언트 쪽에서 인증을 마치지 못했다(서버가 요구한 방식을 지원하지 않는 경우 등). 서버가
    /// 비밀번호를 거절한 것은 [`ConnectError::Rejected`]다.
    #[error("{}", tr!("인증하지 못했습니다", "Could not authenticate"))]
    Auth(AuthFailure),
    /// 읽기 전용 연결을 요청했는데 DB에 읽기 전용을 걸지 못했거나 걸렸는지 확인하지 못했다. 쓰기가 되는
    /// 연결을 돌려주지 않으려고 실패로 본다(연결 풀러가 시작 매개변수를 버리는 경우 등).
    #[error("{}", tr!("읽기 전용을 걸지 못했습니다", "Could not make the connection read-only"))]
    ReadOnlyNotApplied,
    /// SSH 터널을 열지 못했거나 터널로 DB에 닿지 못했다.
    #[error("{}", tr!(
        "SSH 터널로 연결하지 못했습니다",
        "Could not connect through the SSH tunnel"
    ))]
    Ssh(#[source] SshFailure),
    /// 드라이버가 받지 않는 모양의 연결 대상이다(네트워크 드라이버에 파일 경로 등). 화면은 연결하기 전에
    /// 프로필과 드라이버의 모양을 맞춰 보므로 손으로 고친 연결 목록에서만 닿는다.
    #[error("{}", tr!(
        "이 드라이버로 열 수 없는 연결 대상입니다",
        "This driver cannot open this kind of connection"
    ))]
    UnsupportedTarget,
}

/// 클라이언트 쪽에서 인증을 마치지 못한 까닭.
#[derive(Debug)]
pub enum AuthFailure {
    /// 서버가 요구한 인증 방식을 드라이버가 지원하지 않는다.
    UnsupportedMethod {
        /// 드라이버가 지원하는 방식 이름. 화면이 안내에 쓴다.
        supported: &'static [&'static str],
    },
    /// 그 밖의 실패(서버가 보낸 인증 응답이 맞지 않는 경우 등).
    Other(BoxError),
}

/// TLS 연결에 실패한 까닭. 화면이 사용자에게 다르게 안내해야 하는 단위로 나눈다.
///
/// 비밀번호는 담지 않는다. 호스트, CA 파일 경로, 인증서 이름은 공개 정보라 화면에 보여도 된다.
#[derive(Debug)]
pub enum TlsFailure {
    /// TLS가 필요한 모드인데 서버가 TLS를 받지 않는다.
    ServerRefused,
    /// 서버 인증서를 발급한 기관을 믿을 수 없다(자체 서명 포함).
    UnknownIssuer,
    /// 서버 인증서의 이름이 연결한 호스트와 다르다.
    NameMismatch {
        /// 연결한 호스트.
        host: String,
        /// 인증서에 적힌 이름. 알 수 없으면 비어 있다.
        presented: Vec<String>,
    },
    /// 서버 인증서의 유효 기간이 끝났다.
    Expired {
        /// 끝난 날(UTC). 알 수 없으면 `None`.
        not_after: Option<Date>,
    },
    /// 서버 인증서의 유효 기간이 아직 시작되지 않았다.
    NotYetValid {
        /// 시작하는 날(UTC). 알 수 없으면 `None`.
        not_before: Option<Date>,
    },
    /// 서버 인증서가 폐기되었다.
    Revoked,
    /// CA 인증서 파일을 읽지 못했다.
    CaFile {
        /// 연결 설정의 CA 파일 경로.
        path: PathBuf,
        /// 읽지 못한 이유.
        reason: String,
    },
    /// 클라이언트 인증서 파일을 읽지 못했다(#182).
    ClientCertFile {
        /// 연결 설정의 인증서 파일 경로.
        path: PathBuf,
        /// 읽지 못한 이유.
        reason: String,
    },
    /// 클라이언트 인증서의 개인 키를 쓰지 못했다.
    ClientKeyFile {
        /// 연결 설정의 개인 키 파일 경로.
        path: PathBuf,
        /// 쓰지 못한 이유.
        problem: ClientKeyProblem,
    },
    /// 서버가 클라이언트 인증서를 요구했거나, 내민 인증서를 받지 않았다.
    ClientCertRefused(ClientCertRefusal),
    /// 그 밖의 TLS 실패(핸드셰이크 실패 등).
    Other {
        /// 원인.
        source: BoxError,
        /// 연결에 쓴 모드. 화면은 평문을 이미 받아들인 모드("가능하면")에만 암호화를 끄라고 안내한다.
        mode: TlsMode,
    },
}

/// 클라이언트 인증서의 개인 키를 쓰지 못한 까닭. 키의 내용과 암호는 담지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientKeyProblem {
    /// 파일을 읽지 못했다(없는 파일, 권한 등). OS가 알려 준 까닭을 담는다.
    Unreadable(String),
    /// 개인 키가 들어 있지 않거나, 읽을 수 있는 형식이 아니다.
    BadFormat,
    /// 암호가 걸린 키인데 암호가 비어 있다.
    PassphraseNeeded,
    /// 암호가 틀렸다.
    WrongPassphrase,
    /// 읽지 못하는 방식으로 암호가 걸렸다(옛 PEM 암호화, PKCS#5 v1.5).
    UnsupportedEncryption,
    /// 인증서의 키가 아니다.
    WrongCertificate,
}

/// 서버가 클라이언트 인증서를 받지 않은 까닭. [`ClientCertRefusal::Closed`] 말고는 서버가 TLS 경고로 알린 것이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientCertRefusal {
    /// 인증서를 요구하는데 내밀지 않았다.
    Required,
    /// 발급한 기관을 서버가 모른다.
    UnknownIssuer,
    /// 유효 기간이 끝났다.
    Expired,
    /// 폐기되었다.
    Revoked,
    /// 그 밖의 까닭으로 받지 않았다. 서버는 자세한 것을 서버 로그에만 남긴다.
    Other,
    /// 인증서를 내민 뒤 서버의 첫 응답을 받기 전에 끊겼다. TLS 1.3 서버는 우리가 로그인을 보낸 뒤에 거절하므로, 거절한 까닭이
    /// 끊김에 가려질 수 있다.
    Closed,
}

/// 쿼리를 실행하거나 결과를 받을 때의 에러.
#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    /// 사용자가 요청한 취소로 멈췄다. 시간 초과로 멈춘 것은 [`QueryError::Server`]다.
    #[error("{}", tr!("쿼리가 취소되었습니다", "The query was canceled"))]
    Cancelled,
    /// 서버가 에러를 돌려줬다. 문법 오류도 여기에 온다.
    #[error(transparent)]
    Server(ServerError),
    /// 연결이 끊겼다. 다시 연결해야 한다.
    #[error("{}", tr!("연결이 끊겼습니다", "The connection was lost"))]
    ConnectionLost(#[source] BoxError),
    /// 매개변수(`$1` 등)가 값 없이 온 SQL이다. 서버에서 실행하기 전에 막는다.
    #[error("{}", tr!(
        "값을 넣지 않은 매개변수가 있어 실행할 수 없습니다",
        "The SQL has parameters without values"
    ))]
    ParametersUnsupported {
        /// SQL에 든 매개변수 수.
        count: usize,
    },
    /// 결과를 받는 도중 어느 열의 값을 해석하지 못했다. 그 뒤의 행은 받지 않는다.
    #[error("{}", tr_format!(
        "열 \"{column}\"의 값을 해석하지 못했습니다",
        "Could not decode a value in column \"{column}\""
    ))]
    Decode {
        /// 값을 해석하지 못한 열의 이름.
        column: Box<str>,
        /// 해석하지 못한 까닭.
        #[source]
        source: BoxError,
    },
    /// 클라이언트와 데이터를 주고받는 `COPY`(`FROM STDIN`, `TO STDOUT`)라 보내지 않았다. 연결은 그대로다.
    #[error("{}", tr!(
        "COPY의 STDIN·STDOUT은 실행할 수 없습니다",
        "COPY with STDIN or STDOUT cannot be run"
    ))]
    ClientCopy(ClientCopy),
    /// 드라이버가 처리하지 못한 응답을 받았다.
    #[error("{}", tr!(
        "드라이버가 예상하지 못한 응답입니다",
        "The driver received an unexpected response"
    ))]
    Unexpected(#[source] BoxError),
}

impl QueryError {
    /// 연결이 끊겼을 때 서버가 끊으며 보낸 까닭(서버 메시지). 서버가 말 없이 끊었거나 끊김이 아니면 `None`(#75).
    #[must_use]
    pub fn lost_reason(&self) -> Option<&str> {
        match self {
            Self::ConnectionLost(cause) => cause
                .downcast_ref::<ServerClosed>()
                .map(|closed| closed.message.as_str()),
            _ => None,
        }
    }

    /// 사용자의 SQL 앞에 `prefix`를 붙여 보냈을 때, 에러 위치를 사용자의 SQL 안의 위치로 바꾼다. 붙인 글 안을 가리키면
    /// 위치를 버린다.
    #[must_use]
    pub fn after_prefix(mut self, prefix: &str) -> Self {
        if let Self::Server(error) = &mut self {
            let added = u32::try_from(prefix.chars().count()).unwrap_or(u32::MAX);
            error.position = error
                .position
                .and_then(|position| position.checked_sub(added))
                .filter(|position| *position > 0);
        }
        self
    }
}

/// 서버가 연결을 끊으며 보낸 메시지를 담은 끊김 원인(PostgreSQL의 FATAL 등). 드라이버가
/// [`QueryError::ConnectionLost`]에 담고, 화면은 [`QueryError::lost_reason`]으로 꺼낸다(#75).
#[derive(Debug, thiserror::Error)]
#[error("{}", tr_format!(
    "서버가 연결을 끊었습니다: {message}",
    "The server closed the connection: {message}"
))]
pub struct ServerClosed {
    /// 서버 메시지(`terminating connection due to administrator command` 등).
    pub message: String,
    /// 드라이버의 원래 에러.
    #[source]
    pub source: BoxError,
}

/// 새 DB 파일을 만들지 못했을 때의 에러. 글은 경로를 담지 않는다(화면이 경로를 따로 보인다).
#[derive(Debug, thiserror::Error)]
pub enum CreateFileError {
    /// 파일 DB 드라이버가 아니라 파일을 만들지 않는다.
    #[error("{}", tr!(
        "이 드라이버는 DB 파일을 만들지 않습니다",
        "This driver does not create database files"
    ))]
    Unsupported,
    /// 그 경로에 이미 파일이 있다. 그 파일은 건드리지 않았다.
    #[error("{}", tr!("이미 있는 파일입니다", "The file already exists"))]
    Exists,
    /// 파일을 만들거나 DB 머리를 쓰지 못했다(폴더가 없음, 권한 등).
    #[error("{}", tr!("파일을 만들지 못했습니다", "Could not create the file"))]
    Io(#[source] BoxError),
}

/// 취소 요청을 보내지 못했을 때의 에러.
#[derive(Debug, thiserror::Error)]
pub enum CancelError {
    /// 서버에 닿지 못했다.
    #[error("{}", tr!("취소 요청을 보내지 못했습니다", "Could not send the cancel request"))]
    Unreachable(#[source] BoxError),
}

#[cfg(test)]
mod tests {
    use super::{ConnectError, QueryError, ServerClosed, ServerError};
    use crate::{Language, with_language};

    fn server_error(sqlstate: &str, message: &str) -> ServerError {
        ServerError {
            sqlstate: sqlstate.into(),
            message: message.into(),
            detail: None,
            hint: None,
            position: None,
            native_code: None,
        }
    }

    /// 끼워 넣은 값과 원인까지 앱의 언어로 나온다.
    #[test]
    fn errors_follow_language() {
        let texts = || {
            let refused = ServerError {
                native_code: Some(1045),
                ..server_error("28000", "Access denied")
            };
            let decode = QueryError::Decode {
                column: "a".into(),
                source: "x".into(),
            };
            [
                ConnectError::Rejected(refused).to_string(),
                decode.to_string(),
                QueryError::Cancelled.to_string(),
            ]
        };
        assert_eq!(
            with_language(Language::English, texts),
            [
                "The server refused the connection: Access denied (SQLSTATE 28000, error 1045)",
                "Could not decode a value in column \"a\"",
                "The query was canceled",
            ]
        );
        assert_eq!(texts()[2], "쿼리가 취소되었습니다");
    }

    #[test]
    fn server_error_shows_native_code() {
        let err = ServerError {
            native_code: Some(1064),
            ..server_error("42000", "You have an error in your SQL syntax")
        };

        assert_eq!(
            err.to_string(),
            "You have an error in your SQL syntax (SQLSTATE 42000, 오류 1064)"
        );
    }

    #[test]
    fn server_error_without_sqlstate_shows_only_what_it_has() {
        let err = ServerError {
            native_code: Some(1),
            ..server_error("", "near \"x\": syntax error")
        };

        assert_eq!(err.to_string(), "near \"x\": syntax error (오류 1)");
        assert_eq!(server_error("", "no code").to_string(), "no code");
    }

    #[test]
    fn server_error_displays_message_and_sqlstate() {
        let err = server_error("42601", "syntax error at or near \"SELEC\"");

        assert_eq!(
            err.to_string(),
            "syntax error at or near \"SELEC\" (SQLSTATE 42601)"
        );
    }

    #[test]
    fn rejected_connect_error_shows_server_message() {
        let err = ConnectError::Rejected(server_error(
            "28P01",
            "password authentication failed for user \"postgres\"",
        ));

        let shown = err.to_string();

        assert!(shown.starts_with("서버가 연결을 거절했습니다: "), "{shown}");
        assert!(shown.ends_with("(SQLSTATE 28P01)"), "{shown}");
    }

    #[test]
    fn lost_reason_is_the_server_message() {
        let closed = ServerClosed {
            message: "terminating connection due to administrator command".into(),
            source: "closed".into(),
        };
        assert_eq!(
            QueryError::ConnectionLost(Box::new(closed)).lost_reason(),
            Some("terminating connection due to administrator command")
        );
        assert_eq!(
            QueryError::ConnectionLost("closed".into()).lost_reason(),
            None
        );
        assert_eq!(QueryError::Cancelled.lost_reason(), None);
    }

    #[test]
    fn query_server_error_is_transparent() {
        let err = server_error("42601", "syntax error");

        assert_eq!(QueryError::Server(err.clone()).to_string(), err.to_string());
    }
}
