//! 에러에서 로그에 남겨도 되는 것만 꺼내기: 갈래의 이름, 에러 코드, OS의 에러 번호.
//!
//! 에러의 글은 보지 않는다. 서버의 글에는 행의 값이, 파일 에러에는 경로가, TLS 에러에는 호스트가 들어 있다.

use std::error::Error;
use std::{fmt, io};

use dadb_core::{
    AgentProblem, AuthFailure, BoxError, ClientCertRefusal, ClientKeyProblem, ConnectError,
    KeyFileProblem, ProxyFailure, ProxyRefusal, QueryError, ServerError, SshFailure, TlsFailure,
};

use crate::csv_file::FileError;
use crate::import_feed::{FeedError, SourceError};
use crate::session::{AlterFailure, ImportFailure, SaveFailure};

/// 에러 하나에서 남기는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorKind {
    /// 우리가 나눈 갈래.
    name: &'static str,
    sqlstate: Option<SqlState>,
    /// DB 고유 에러 번호(MySQL 1064 등).
    native_code: Option<i32>,
    /// 원인을 따라가다 만난 OS 에러.
    io: Option<IoKind>,
}

/// SQL 표준 에러 코드. 영문자와 숫자 다섯 자가 아니면 담지 않는다. 드라이버가 다른 글을 넣어도 로그에 가지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SqlState([u8; 5]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IoKind {
    kind: io::ErrorKind,
    /// OS의 에러 번호(Windows 10061 연결 거절, 112 디스크 가득 참 등).
    os: Option<i32>,
}

impl SqlState {
    fn parse(text: &str) -> Option<Self> {
        let code: [u8; 5] = text.as_bytes().try_into().ok()?;
        code.iter()
            .all(u8::is_ascii_alphanumeric)
            .then_some(Self(code))
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "error={}", self.name)?;
        if let Some(SqlState(code)) = self.sqlstate {
            f.write_str(" sqlstate=")?;
            code.iter()
                .try_for_each(|byte| write!(f, "{}", char::from(*byte)))?;
        }
        if let Some(code) = self.native_code {
            write!(f, " code={code}")?;
        }
        if let Some(io) = self.io {
            write!(f, " io={:?}", io.kind)?;
            if let Some(os) = io.os {
                write!(f, " os={os}")?;
            }
        }
        Ok(())
    }
}

impl ErrorKind {
    fn named(name: &'static str) -> Self {
        Self {
            name,
            sqlstate: None,
            native_code: None,
            io: None,
        }
    }

    fn server(name: &'static str, error: &ServerError) -> Self {
        Self {
            sqlstate: SqlState::parse(&error.sqlstate),
            native_code: error.native_code,
            ..Self::named(name)
        }
    }

    /// 드라이버가 준 원인에서 OS 에러만 찾는다.
    fn caused(name: &'static str, cause: &BoxError) -> Self {
        Self::of_file(name, &**cause)
    }

    /// 파일을 다루다 난 에러. `name`은 우리가 붙이는 갈래다.
    pub fn of_file(name: &'static str, error: &(dyn Error + 'static)) -> Self {
        Self {
            io: find_io(error),
            ..Self::named(name)
        }
    }

    pub fn of_connect(error: &ConnectError) -> Self {
        match error {
            ConnectError::Unreachable(cause) => Self::caused("unreachable", cause),
            ConnectError::Rejected(server) => Self::server("rejected", server),
            ConnectError::Tls(failure) => Self::of_tls(failure),
            ConnectError::Auth(AuthFailure::UnsupportedMethod { .. }) => {
                Self::named("auth-unsupported-method")
            }
            ConnectError::Auth(AuthFailure::Other(cause)) => Self::caused("auth", cause),
            ConnectError::ReadOnlyNotApplied => Self::named("read-only-not-applied"),
            ConnectError::Ssh(failure) => Self::of_ssh(failure),
            ConnectError::UnsupportedTarget => Self::named("unsupported-target"),
        }
    }

    fn of_tls(failure: &TlsFailure) -> Self {
        Self::named(match failure {
            TlsFailure::ServerRefused => "tls-server-refused",
            TlsFailure::UnknownIssuer => "tls-unknown-issuer",
            TlsFailure::NameMismatch { .. } => "tls-name-mismatch",
            TlsFailure::Expired { .. } => "tls-expired",
            TlsFailure::NotYetValid { .. } => "tls-not-yet-valid",
            TlsFailure::Revoked => "tls-revoked",
            TlsFailure::CaFile { .. } => "tls-ca-file",
            TlsFailure::ClientCertFile { .. } => "tls-client-cert-file",
            TlsFailure::ClientKeyFile { problem, .. } => match problem {
                ClientKeyProblem::Unreadable(_) => "tls-client-key-unreadable",
                ClientKeyProblem::BadFormat => "tls-client-key-format",
                ClientKeyProblem::PassphraseNeeded => "tls-client-key-passphrase-needed",
                ClientKeyProblem::WrongPassphrase => "tls-client-key-wrong-passphrase",
                ClientKeyProblem::UnsupportedEncryption => "tls-client-key-encryption",
                ClientKeyProblem::WrongCertificate => "tls-client-key-mismatch",
            },
            TlsFailure::ClientCertRefused(refusal) => match refusal {
                ClientCertRefusal::Required => "tls-client-cert-required",
                ClientCertRefusal::UnknownIssuer => "tls-client-cert-unknown-issuer",
                ClientCertRefusal::Expired => "tls-client-cert-expired",
                ClientCertRefusal::Revoked => "tls-client-cert-revoked",
                ClientCertRefusal::Other => "tls-client-cert-refused",
                ClientCertRefusal::Closed => "tls-client-cert-closed",
            },
            TlsFailure::Other { source, .. } => return Self::caused("tls", source),
        })
    }

    fn of_ssh(failure: &SshFailure) -> Self {
        Self::named(match failure {
            SshFailure::Unreachable(cause) => return Self::caused("ssh-unreachable", cause),
            SshFailure::UnknownHostKey(_) => "ssh-unknown-host-key",
            SshFailure::HostKeyChanged { .. } => "ssh-host-key-changed",
            SshFailure::RevokedHostKey(_) => "ssh-host-key-revoked",
            SshFailure::AuthRejected { .. } => "ssh-auth-rejected",
            SshFailure::MoreStepsRequired => "ssh-more-steps",
            SshFailure::KeyFile { problem, .. } => match problem {
                KeyFileProblem::Unreadable(_) => "ssh-key-unreadable",
                KeyFileProblem::BadFormat => "ssh-key-format",
                KeyFileProblem::PassphraseNeeded => "ssh-key-passphrase-needed",
                KeyFileProblem::WrongPassphrase => "ssh-key-passphrase-wrong",
            },
            SshFailure::Agent(problem) => match problem {
                AgentProblem::NotRunning => "ssh-agent-not-running",
                AgentProblem::NoKeys => "ssh-agent-no-keys",
                AgentProblem::TooManyKeys { .. } => "ssh-agent-too-many-keys",
                AgentProblem::NoAnswer => "ssh-agent-no-answer",
                AgentProblem::Failed(_) => "ssh-agent",
            },
            SshFailure::Proxy(failure) => return Self::of_proxy(failure),
            // 서버의 주소는 적지 않으므로 어느 서버에서 났는지는 구분하지 않는다.
            SshFailure::AtJump { failure, .. } => return Self::of_ssh(failure),
            SshFailure::ForwardingRefused => "ssh-forwarding-refused",
            SshFailure::TargetUnreachable { .. } => "ssh-target-unreachable",
            SshFailure::Lost(_) => "ssh-lost",
            SshFailure::Other(cause) => return Self::caused("ssh", cause),
        })
    }

    /// 주소와 계정은 적지 않는다.
    fn of_proxy(failure: &ProxyFailure) -> Self {
        Self::named(match failure {
            ProxyFailure::Unreachable(_) => "proxy-unreachable",
            ProxyFailure::NotSocks5 => "proxy-not-socks5",
            ProxyFailure::LoginRequired => "proxy-login-required",
            ProxyFailure::LoginUnsupported => "proxy-login-unsupported",
            ProxyFailure::LoginRejected => "proxy-login-rejected",
            ProxyFailure::BadLength(_) => "proxy-length",
            ProxyFailure::Closed => "proxy-closed",
            ProxyFailure::NoAnswer { .. } => "proxy-no-answer",
            ProxyFailure::Refused { reason, .. } => match reason {
                ProxyRefusal::NotAllowed => "proxy-not-allowed",
                ProxyRefusal::Unreachable => "proxy-target-unreachable",
                ProxyRefusal::ConnectionRefused => "proxy-target-refused",
                ProxyRefusal::AddressType => "proxy-address-type",
                ProxyRefusal::Other => "proxy-refused",
            },
        })
    }

    pub fn of_query(error: &QueryError) -> Self {
        match error {
            QueryError::Cancelled => Self::named("cancelled"),
            QueryError::Server(server) => Self::server("server", server),
            QueryError::ConnectionLost(cause) => Self::caused("connection-lost", cause),
            QueryError::ParametersUnsupported { .. } => Self::named("parameters"),
            QueryError::Decode { .. } => Self::named("decode"),
            QueryError::ClientCopy(_) => Self::named("client-copy"),
            QueryError::Unexpected(cause) => Self::caused("unexpected", cause),
        }
    }

    /// 셀 편집을 저장하지 못한 까닭.
    pub fn of_edit_save(failure: &SaveFailure) -> Self {
        match failure {
            SaveFailure::Wrap(error)
            | SaveFailure::Check(error)
            | SaveFailure::Statement { error, .. }
            | SaveFailure::Commit(error) => Self::of_query(error),
            SaveFailure::TransactionFailed => Self::named("transaction-failed"),
            SaveFailure::NoSavepoint => Self::named("no-savepoint"),
            SaveFailure::Cancelled => Self::named("cancelled"),
            SaveFailure::Conflict(_) => Self::named("conflict"),
            SaveFailure::RowsAffected { .. } => Self::named("rows-affected"),
            SaveFailure::NotReturned { .. } => Self::named("not-returned"),
            SaveFailure::CommitRolledBack => Self::named("commit-rolled-back"),
        }
    }

    /// 구조를 바꾸지 못한 까닭(#172).
    pub fn of_alter(failure: &AlterFailure) -> Self {
        match failure {
            AlterFailure::Cancelled => Self::named("cancelled"),
            AlterFailure::OpenTransaction => Self::named("open-transaction"),
            AlterFailure::Changed => Self::named("structure-changed"),
            AlterFailure::Transaction(failure) => Self::of_edit_save(failure),
            AlterFailure::Read(error) | AlterFailure::Statement { error, .. } => {
                Self::of_query(error)
            }
        }
    }

    /// 파일이나 다른 DB의 행을 넣지 못한 까닭. 값은 남기지 않는다.
    pub fn of_import(failure: &ImportFailure) -> Self {
        match failure {
            ImportFailure::Cancelled => Self::named("cancelled"),
            ImportFailure::Transaction(failure) => Self::of_edit_save(failure),
            ImportFailure::Rows { error, .. } => Self::of_query(error),
            ImportFailure::Feed(FeedError::File(error)) => match error {
                FileError::Io(error) => Self::of_file("file", error),
                FileError::Changed => Self::named("file-changed"),
                FileError::Encoding { .. } => Self::named("file-encoding"),
                FileError::Csv(_) => Self::named("file-csv"),
                FileError::Row(_) => Self::named("file-row"),
            },
            ImportFailure::Feed(FeedError::Source(error)) => match error {
                SourceError::Query(error) => Self::of_query(error),
                SourceError::ColumnsChanged => Self::named("source-columns-changed"),
                SourceError::Row(_) => Self::named("source-row"),
            },
            ImportFailure::Feed(FeedError::Stopped) => Self::named("feed-stopped"),
        }
    }
}

/// 에러의 원인을 따라가다 처음 만난 OS 에러.
fn find_io(error: &(dyn Error + 'static)) -> Option<IoKind> {
    let mut next = Some(error);
    while let Some(error) = next {
        if let Some(io) = error.downcast_ref::<io::Error>() {
            return Some(IoKind {
                kind: io.kind(),
                os: io.raw_os_error(),
            });
        }
        next = error.source();
    }
    None
}

#[cfg(test)]
mod tests {
    use std::io;

    use dadb_core::{
        AgentProblem, AuthFailure, ClientKeyProblem, ConnectError, HostKey, KeyFileProblem,
        QueryError, ServerClosed, ServerError, SshFailure, TlsFailure, TlsMode,
    };

    use super::ErrorKind;

    /// 글이 들어가는 칸마다 넣는 값. 한 줄 글에 하나도 없어야 한다.
    const SECRET: &str = "kim@example.com";

    fn server(sqlstate: &str) -> ServerError {
        ServerError {
            sqlstate: sqlstate.into(),
            message: format!("Key (email)=({SECRET}) already exists").into(),
            detail: Some(SECRET.into()),
            hint: Some(SECRET.into()),
            position: Some(3),
            native_code: Some(1062),
        }
    }

    fn host_key() -> HostKey {
        HostKey {
            host: SECRET.into(),
            port: 22,
            key_type: SECRET.into(),
            fingerprint: SECRET.into(),
            openssh: SECRET.into(),
        }
    }

    fn refused() -> io::Error {
        io::Error::new(io::ErrorKind::ConnectionRefused, SECRET)
    }

    /// 연결 에러의 모든 갈래에 값을 넣어도 이름과 코드만 남는다.
    #[test]
    fn connect_errors_keep_only_kind_and_codes() {
        let tls = |failure| ConnectError::Tls(failure);
        let key_file = |problem| {
            ConnectError::Ssh(SshFailure::KeyFile {
                path: SECRET.into(),
                problem,
            })
        };
        let cases = [
            (
                ConnectError::Unreachable(Box::new(refused())),
                "error=unreachable io=ConnectionRefused",
            ),
            (
                ConnectError::Rejected(server("28P01")),
                "error=rejected sqlstate=28P01 code=1062",
            ),
            // 코드 칸에 다른 글이 들어 있으면 버린다.
            (
                ConnectError::Rejected(server(SECRET)),
                "error=rejected code=1062",
            ),
            (tls(TlsFailure::ServerRefused), "error=tls-server-refused"),
            (tls(TlsFailure::UnknownIssuer), "error=tls-unknown-issuer"),
            (
                tls(TlsFailure::NameMismatch {
                    host: SECRET.into(),
                    presented: vec![SECRET.into()],
                }),
                "error=tls-name-mismatch",
            ),
            (
                tls(TlsFailure::CaFile {
                    path: SECRET.into(),
                    reason: SECRET.into(),
                }),
                "error=tls-ca-file",
            ),
            (
                tls(TlsFailure::Other {
                    source: SECRET.into(),
                    mode: TlsMode::Prefer,
                }),
                "error=tls",
            ),
            (
                ConnectError::Auth(AuthFailure::Other(SECRET.into())),
                "error=auth",
            ),
            (
                ConnectError::Ssh(SshFailure::Unreachable(Box::new(refused()))),
                "error=ssh-unreachable io=ConnectionRefused",
            ),
            (
                ConnectError::Ssh(SshFailure::UnknownHostKey(Box::new(host_key()))),
                "error=ssh-unknown-host-key",
            ),
            (
                ConnectError::Ssh(SshFailure::HostKeyChanged {
                    key: Box::new(host_key()),
                    file: SECRET.into(),
                    line: 3,
                }),
                "error=ssh-host-key-changed",
            ),
            (
                ConnectError::Ssh(SshFailure::AuthRejected {
                    accepted: vec![SECRET.into()],
                }),
                "error=ssh-auth-rejected",
            ),
            (
                key_file(KeyFileProblem::Unreadable(SECRET.into())),
                "error=ssh-key-unreadable",
            ),
            (
                ConnectError::Ssh(SshFailure::TargetUnreachable {
                    host: SECRET.into(),
                    port: 5432,
                }),
                "error=ssh-target-unreachable",
            ),
            (
                ConnectError::Ssh(SshFailure::Agent(AgentProblem::Failed(SECRET.into()))),
                "error=ssh-agent",
            ),
            (
                ConnectError::Ssh(SshFailure::AtJump {
                    host: SECRET.into(),
                    port: 22,
                    failure: Box::new(SshFailure::Unreachable(Box::new(refused()))),
                }),
                "error=ssh-unreachable io=ConnectionRefused",
            ),
            (
                ConnectError::Ssh(SshFailure::Lost(SECRET.into())),
                "error=ssh-lost",
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(ErrorKind::of_connect(&error).to_string(), expected);
        }
    }

    #[test]
    fn client_certificate_errors_keep_only_kind() {
        let cases = [
            (
                TlsFailure::ClientCertFile {
                    path: SECRET.into(),
                    reason: SECRET.into(),
                },
                "error=tls-client-cert-file",
            ),
            (
                TlsFailure::ClientKeyFile {
                    path: SECRET.into(),
                    problem: ClientKeyProblem::Unreadable(SECRET.into()),
                },
                "error=tls-client-key-unreadable",
            ),
        ];
        for (failure, expected) in cases {
            let error = ConnectError::Tls(failure);
            assert_eq!(ErrorKind::of_connect(&error).to_string(), expected);
        }
    }

    #[test]
    fn query_errors_keep_only_kind_and_codes() {
        let closed = ServerClosed {
            message: SECRET.into(),
            source: Box::new(refused()),
        };
        let cases = [
            (QueryError::Cancelled, "error=cancelled"),
            (
                QueryError::Server(server("23505")),
                "error=server sqlstate=23505 code=1062",
            ),
            (
                QueryError::ConnectionLost(Box::new(closed)),
                "error=connection-lost io=ConnectionRefused",
            ),
            (
                QueryError::Decode {
                    column: SECRET.into(),
                    source: SECRET.into(),
                },
                "error=decode",
            ),
            (QueryError::Unexpected(SECRET.into()), "error=unexpected"),
        ];
        for (error, expected) in cases {
            assert_eq!(ErrorKind::of_query(&error).to_string(), expected);
        }
    }

    /// 파일 에러는 OS의 번호까지 남긴다. 경로는 남지 않는다.
    #[test]
    fn file_errors_keep_os_code() {
        let missing = std::fs::read(std::env::temp_dir().join(SECRET)).unwrap_err();
        assert_eq!(
            ErrorKind::of_file("write", &missing).to_string(),
            "error=write io=NotFound os=2"
        );
    }
}
