//! DB의 기본 도구(`pg_dump`, `mysqldump` 등)로 백업하고 복원하는 방법(#171).
//!
//! 드라이버가 [`BackupTools`]로 도구의 이름, 찾을 폴더, 인자와 환경 변수를 알려 주고, 앱이 도구를 찾아 실행한다. 여기의 함수는
//! 모두 순수 함수라 도구나 서버 없이 시험할 수 있다.
//!
//! 비밀번호는 [`ToolCommand::password`]에만 담는다. 인자에는 넣지 않는다. 명령줄은 다른 프로그램에 보이고 기록에 남는다.

use std::cmp::Ordering;
use std::ffi::OsString;
use std::fmt;

use crate::connection::{ClientCert, NetworkTarget, Password, TlsMode};
use crate::driver::Transport;
use crate::tr;

/// 백업 도구가 쓰는 파일의 이름. 앱은 빈 폴더를 만들어 도구를 그 안에서 돌리고, 끝나면 사용자가 고른 이름으로 바꾼다.
/// 도구가 한글 경로를 시스템 코드 페이지로만 읽어 경로를 인자로 넘길 수 없다.
pub const BACKUP_FILE: &str = "backup";

/// 서버나 도구의 제품과 버전.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductVersion {
    /// 제품 이름(`PostgreSQL`, `MySQL`, `MariaDB`).
    pub product: &'static str,
    /// 주 버전.
    pub major: u16,
    /// 부 버전.
    pub minor: u16,
}

impl fmt::Display for ProductVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}.{}", self.product, self.major, self.minor)
    }
}

/// 한 번에 백업하고 복원하는 가장 큰 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupUnit {
    /// 연결한 DB(PostgreSQL).
    Database,
    /// 스키마. DB와 스키마가 같은 것인 DB다(MySQL).
    Schema,
}

/// 백업할 것이나 복원할 곳.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupScope {
    /// 연결한 DB 전체.
    Database,
    /// 스키마 하나.
    Schema(String),
    /// 테이블이나 뷰 하나.
    Relation {
        /// 스키마 이름.
        schema: String,
        /// 관계 이름.
        name: String,
    },
}

/// 백업 파일의 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupFormat {
    /// 그 DB의 복원 도구만 읽는 압축 파일.
    Archive,
    /// SQL 문장이 든 글 파일.
    Sql,
}

impl BackupFormat {
    /// 파일 확장자.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            Self::Archive => "dump",
            Self::Sql => "sql",
        }
    }
}

/// 백업에 담을 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupContent {
    /// 구조와 데이터.
    All,
    /// 구조만.
    Structure,
    /// 데이터만.
    Data,
}

/// 켜고 끄는 선택 항목.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupOption {
    /// 같은 이름의 객체를 먼저 지운다. 백업이면 지우는 문장을 파일에 넣고, 복원이면 지우고 만든다.
    DropFirst,
    /// 소유자와 권한을 뺀다.
    NoOwnership,
    /// 저장 프로그램과 이벤트를 넣는다.
    Programs,
    /// 문장이 실패해도 계속한다. 끄면 실패한 곳에서 멈춘다.
    SkipErrors,
}

/// 도구가 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolTask {
    /// 파일로 백업한다.
    Backup {
        /// 만들 파일의 형식.
        format: BackupFormat,
        /// 담을 것.
        content: BackupContent,
    },
    /// 파일을 복원한다.
    Restore {
        /// 읽을 파일의 형식.
        format: BackupFormat,
    },
}

/// 도구 한 번 실행에 맡길 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolJob {
    /// 할 일.
    pub task: ToolTask,
    /// 백업할 것이나 복원할 곳.
    pub scope: BackupScope,
    /// 켠 선택 항목.
    pub options: Vec<BackupOption>,
}

impl ToolJob {
    /// 선택 항목을 켰는지.
    #[must_use]
    pub fn has(&self, option: BackupOption) -> bool {
        self.options.contains(&option)
    }
}

/// 도구가 연결할 서버.
#[derive(Debug, Clone, Copy)]
pub struct ToolEndpoint<'a> {
    /// 연결 설정.
    pub target: &'a NetworkTarget,
    /// SSH 터널을 거치면, 앱이 `127.0.0.1`에 열어 터널로 잇는 포트.
    pub local_port: Option<u16>,
    /// 앱이 맺은 연결이 실제로 암호화되었는지. "서버가 받으면 암호화"를 고를 수 없는 도구에 쓴다.
    pub transport: Transport,
    /// 도구가 인자와 환경 변수의 글자를 받는 방식.
    pub text: ToolText,
}

/// 도구가 인자와 환경 변수의 글자를 받는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolText {
    /// UTF-8 그대로 받는다.
    Utf8,
    /// Windows가 시스템 코드 페이지(한국어 Windows는 949)로 바꿔 준다. 스스로 유니코드로 읽지 않는 도구에는 영문, 숫자,
    /// 기호만 그대로 간다.
    CodePage,
}

impl ToolEndpoint<'_> {
    /// 도구가 연결할 포트.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.local_port.unwrap_or(self.target.port)
    }
}

/// 복원할 파일을 도구에 주는 길. 파일의 경로는 넘기지 않는다. 도구가 시스템 코드 페이지로만 읽어 깨질 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolInput {
    /// 표준 입력. 도구가 바이트 그대로 읽는다.
    Stdin,
    /// 이름으로 연 파일. `flag` 바로 뒤에 이름을 붙여 인자로 준다. Windows에서는 앱이 연 파이프의 이름, 그 밖에서는
    /// 표준 입력을 뜻하는 `-`다. 표준 입력을 글로 읽는 도구는 Windows에서 Ctrl-Z 바이트를 파일의 끝으로 보고 나머지를
    /// 버린 채 성공으로 끝난다.
    Named {
        /// 이름을 붙일 인자(`--file=`).
        flag: &'static str,
    },
}

/// 도구를 실행하는 방법. 백업은 지금 폴더의 [`BACKUP_FILE`]에 쓴다.
#[derive(Debug, Clone)]
pub struct ToolCommand {
    /// 인자. 비밀값은 없다.
    pub args: Vec<OsString>,
    /// 복원할 파일을 주는 길. 백업이면 쓰지 않는다.
    pub input: ToolInput,
    /// 더할 환경 변수. 비밀값은 없다.
    pub env: Vec<(&'static str, OsString)>,
    /// 비밀번호를 담을 환경 변수.
    pub password: (&'static str, Password),
    /// 넘기지 않을 환경 변수의 앞부분. 이 PC의 다른 설정이 도구를 다른 서버로 보내지 않게 한다.
    pub cleared: &'static [&'static str],
}

/// 이 연결 설정으로는 도구를 쓸 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ToolRefusal {
    /// 터널을 거치면 도구가 보는 주소가 인증서의 이름과 다르다.
    #[error("{}", tr!(
        "SSH 터널을 거치면 이 도구는 서버 인증서를 확인하지 못합니다. 연결 설정의 TLS 모드를 바꾸거나 \
         터널 없이 연결하세요",
        "Through an SSH tunnel, this tool cannot verify the server certificate. Change the TLS \
         mode of the connection or connect without a tunnel"
    ))]
    CertificateThroughTunnel,
    /// 도구가 OS 인증서 저장소를 쓰지 못한다.
    #[error("{}", tr!(
        "이 도구는 OS의 인증서 저장소를 쓰지 못합니다. 연결 설정에 CA 인증서 파일을 지정하세요",
        "This tool cannot use the certificate store of the OS. Choose a CA certificate file in the \
         connection settings"
    ))]
    CaFileNeeded,
    /// 사용자, DB, 테이블의 이름에 도구가 읽지 못하는 글자가 있다.
    #[error("{}", tr!(
        "Windows에서 이 도구는 한글처럼 영문이 아닌 글자가 든 이름을 읽지 못합니다. 이름에 영문만 쓰거나 다른 \
         도구를 고르세요",
        "On Windows, this tool cannot read names with non-English characters. Use names in \
         English letters or choose another tool"
    ))]
    NameCharacters,
    /// 비밀번호에 도구가 읽지 못하는 글자가 있다.
    #[error("{}", tr!(
        "Windows에서 이 도구는 한글처럼 영문이 아닌 글자가 든 비밀번호를 읽지 못합니다. 비밀번호가 영문, 숫자, 기호로 \
         된 사용자로 연결하세요",
        "On Windows, this tool cannot read passwords with non-English characters. Connect as a \
         user whose password has only English letters, digits, and symbols"
    ))]
    PasswordCharacters,
    /// 클라이언트 인증서의 키에 암호가 걸렸다. 도구는 키 암호를 터미널이나 명령줄로만 받는다. 명령줄은 이 PC의 다른 프로그램이
    /// 볼 수 있다(#182).
    #[error("{}", tr!(
        "클라이언트 인증서의 키에 암호가 있으면 이 도구를 쓸 수 없습니다. 키 암호를 도구에 안전하게 전달할 방법이 \
         없습니다. 암호가 없는 키로 연결하세요",
        "This tool cannot be used when the key of the client certificate has a passphrase, because \
         there is no safe way to pass the passphrase to it. Connect with a key without a passphrase"
    ))]
    EncryptedClientKey,
}

impl NetworkTarget {
    /// 도구에 경로로 넘길 클라이언트 인증서(#182). TLS를 쓰지 않는 연결이면 없다.
    ///
    /// # Errors
    ///
    /// 키 암호가 있으면 [`ToolRefusal::EncryptedClientKey`].
    pub fn tool_client_cert(&self) -> Result<Option<&ClientCert>, ToolRefusal> {
        match &self.client_cert {
            Some(_) if self.tls == TlsMode::Disable => Ok(None),
            Some(client) if !client.passphrase.expose().is_empty() => {
                Err(ToolRefusal::EncryptedClientKey)
            }
            client => Ok(client.as_deref()),
        }
    }
}

/// 시작하기 전에 알릴 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupCaution {
    /// 고른 것이 기대는 다른 스키마나 테이블은 파일에 들어가지 않는다.
    LeavesOutOthers,
    /// 도구가 파일에 든 명령을 이 PC에서 실행할 수 있다.
    RunsLocalCommands,
    /// 파일에 같은 이름의 테이블을 지우는 문장이 들었을 수 있다.
    MayDropTables,
    /// 같은 이름의 객체를 지우고 만든다.
    DropsFirst,
    /// 실패하거나 취소하면 앞부분이 남는다.
    KeepsPart,
    /// 실패하거나 취소하면 모두 되돌린다.
    UndoesAll,
}

/// 도구가 끝난 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolOutcome {
    /// 다 했다.
    Done,
    /// 끝까지 갔지만 실패한 문장을 건너뛰었다.
    SkippedErrors,
    /// 실패했다.
    Failed,
}

/// DB의 기본 도구로 백업하고 복원하는 방법. 그런 도구가 있는 드라이버만 구현한다.
pub trait BackupTools: Send + Sync {
    /// 한 번에 백업하고 복원하는 가장 큰 것.
    fn unit(&self) -> BackupUnit;

    /// 만들 수 있는 파일 형식. 첫째가 처음 고른 값이다.
    fn formats(&self) -> &'static [BackupFormat];

    /// `task`를 할 프로그램의 이름(확장자 없이). 이름이 여럿이면 어느 것이든 된다.
    fn programs(&self, task: ToolTask) -> &'static [&'static str];

    /// 프로그램이 흔히 설치되는 폴더. `/`로 나누고, 한 마디에 `*`를 하나까지 쓴다. 맨 앞의 `%이름%`은 환경 변수다.
    fn folders(&self) -> &'static [&'static str];

    /// 프로그램에 `--version`을 주어 받은 글에서 읽은 버전. 다른 프로그램이면 없다.
    fn version(&self, output: &str) -> Option<ProductVersion>;

    /// 파일 앞부분으로 알아낸 형식. 복원할 수 없는 파일이면 없다.
    fn format_of(&self, head: &[u8]) -> Option<BackupFormat>;

    /// 고를 수 있는 선택 항목과 처음 값.
    fn options(&self, task: ToolTask, scope: &BackupScope) -> &'static [(BackupOption, bool)];

    /// 시작하기 전에 알릴 것.
    fn cautions(&self, job: &ToolJob) -> Vec<BackupCaution>;

    /// `tool` 버전의 프로그램으로 `job`을 하는 명령.
    ///
    /// # Errors
    ///
    /// 연결 설정을 도구에 그대로 넘길 수 없으면 [`ToolRefusal`]. 인증서 확인을 약하게 하고 넘기지 않는다.
    fn command(
        &self,
        endpoint: ToolEndpoint<'_>,
        job: &ToolJob,
        tool: ProductVersion,
    ) -> Result<ToolCommand, ToolRefusal>;

    /// 도구가 표준 오류에 쓴 줄이 실패한 문장 하나를 알리는지.
    fn is_failure(&self, line: &str) -> bool;

    /// 도구의 결과. `succeeded`는 종료 코드가 0인지, `failures`는 실패한 문장의 수, `last`는 도구가 표준 오류에 마지막으로
    /// 쓴 줄이다.
    fn outcome(&self, job: &ToolJob, succeeded: bool, failures: u64, last: &str) -> ToolOutcome;
}

/// 도구가 서버에 맞는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolFit {
    /// 주 버전이 같다.
    Same,
    /// 도구가 더 새 버전이다.
    Newer,
    /// 도구가 옛 버전이다.
    Older,
    /// 다른 제품의 도구다(`MySQL` 서버에 `MariaDB`의 도구 등).
    OtherProduct,
}

/// `tool`이 `server`에 맞는지. 서버의 버전을 모르면 맞는 것으로 본다.
#[must_use]
pub fn tool_fit(tool: ProductVersion, server: Option<ProductVersion>) -> ToolFit {
    let Some(server) = server else {
        return ToolFit::Same;
    };
    if tool.product != server.product {
        return ToolFit::OtherProduct;
    }
    match tool.major.cmp(&server.major) {
        Ordering::Equal => ToolFit::Same,
        Ordering::Greater => ToolFit::Newer,
        Ordering::Less => ToolFit::Older,
    }
}

/// `tools` 가운데 `server`에 가장 맞는 것의 번호. 똑같이 맞으면 앞의 것이다.
///
/// 주 버전이 같은 것, 그보다 새 것 가운데 가장 가까운 것, 옛 것 가운데 가장 새 것, 다른 제품의 가장 새 것 순서다. 새 도구가
/// 만든 파일에는 옛 서버가 모르는 설정이 들 수 있고, 옛 도구는 새 서버를 거절하기도 한다.
#[must_use]
pub fn best_tool(tools: &[ProductVersion], server: Option<ProductVersion>) -> Option<usize> {
    let number =
        |version: ProductVersion| u32::from(version.major) << 16 | u32::from(version.minor);
    let newest = |tool: ProductVersion| u32::MAX - number(tool);
    let rank = |tool: ProductVersion| {
        let Some(server) = server else {
            return (0, newest(tool));
        };
        match tool_fit(tool, Some(server)) {
            ToolFit::Same if tool.minor >= server.minor => (0, number(tool)),
            ToolFit::Same => (1, newest(tool)),
            ToolFit::Newer => (2, number(tool)),
            ToolFit::Older => (3, newest(tool)),
            ToolFit::OtherProduct => (4, newest(tool)),
        }
    };
    tools
        .iter()
        .enumerate()
        .min_by_key(|(_, tool)| rank(**tool))
        .map(|(index, _)| index)
}

/// `text`의 앞에 있는 `주.부` 버전. 부 버전이 없으면 0이다(`18beta1` 등).
#[must_use]
pub fn leading_version(text: &str) -> Option<(u16, u16)> {
    let digits = |text: &str| {
        let end = text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len());
        text[..end].parse::<u16>().ok().map(|number| (number, end))
    };
    let (major, end) = digits(text)?;
    let minor = text[end..]
        .strip_prefix('.')
        .and_then(digits)
        .map_or(0, |(minor, _)| minor);
    Some((major, minor))
}

/// 파일 앞부분이 글인지. `NUL`이 있으면(UTF-16, 이진 파일) 도구가 읽지 못한다.
#[must_use]
pub fn looks_like_text(head: &[u8]) -> bool {
    /// gzip 파일의 첫 두 바이트.
    const GZIP: [u8; 2] = [0x1f, 0x8b];
    !head.is_empty() && !head.starts_with(&GZIP) && !head.contains(&0)
}

#[cfg(test)]
mod tests {
    use super::{ProductVersion, ToolFit, best_tool, leading_version, looks_like_text, tool_fit};

    fn pg(major: u16, minor: u16) -> ProductVersion {
        ProductVersion {
            product: "PostgreSQL",
            major,
            minor,
        }
    }

    fn maria(major: u16, minor: u16) -> ProductVersion {
        ProductVersion {
            product: "MariaDB",
            major,
            minor,
        }
    }

    fn mysql(major: u16, minor: u16) -> ProductVersion {
        ProductVersion {
            product: "MySQL",
            major,
            minor,
        }
    }

    #[test]
    fn same_major_comes_before_newer_and_older() {
        let tools = [pg(18, 4), pg(15, 1), pg(16, 2), pg(17, 0)];
        assert_eq!(best_tool(&tools, Some(pg(16, 9))), Some(2));
        assert_eq!(
            best_tool(&tools, Some(pg(14, 0))),
            Some(1),
            "가장 가까운 새 버전"
        );
        assert_eq!(best_tool(&tools, Some(pg(19, 0))), Some(0), "가장 새 버전");
        assert_eq!(best_tool(&tools, None), Some(0));
        assert_eq!(best_tool(&[], Some(pg(16, 0))), None);
    }

    #[test]
    fn closest_minor_of_the_same_major_wins() {
        let tools = [mysql(8, 4), mysql(8, 0)];
        assert_eq!(best_tool(&tools, Some(mysql(8, 0))), Some(1));
        assert_eq!(best_tool(&tools, Some(mysql(8, 1))), Some(0));
        assert_eq!(best_tool(&tools, Some(mysql(8, 9))), Some(0));
    }

    #[test]
    fn tools_of_the_server_product_come_first() {
        let tools = [mysql(9, 7), maria(10, 6), maria(10, 6)];
        assert_eq!(best_tool(&tools, Some(maria(11, 8))), Some(1));
        assert_eq!(best_tool(&tools, Some(mysql(8, 0))), Some(0));
        assert_eq!(best_tool(&tools[..1], Some(maria(11, 8))), Some(0));
    }

    #[test]
    fn fit_tells_how_the_versions_differ() {
        let fit = |tool| tool_fit(tool, Some(pg(16, 9)));
        assert_eq!(fit(pg(16, 1)), ToolFit::Same);
        assert_eq!(fit(pg(18, 0)), ToolFit::Newer);
        assert_eq!(fit(pg(15, 9)), ToolFit::Older);
        assert_eq!(fit(maria(16, 9)), ToolFit::OtherProduct);
        assert_eq!(tool_fit(pg(9, 6), None), ToolFit::Same);
    }

    #[test]
    fn versions_are_read_from_the_front() {
        assert_eq!(leading_version("18.4"), Some((18, 4)));
        assert_eq!(leading_version("17.6 (Debian 17.6-1)"), Some((17, 6)));
        assert_eq!(leading_version("18beta1"), Some((18, 0)));
        assert_eq!(leading_version("8.4.13 for Linux"), Some((8, 4)));
        assert_eq!(leading_version("v18"), None);
        assert_eq!(leading_version("99999999.1"), None);
    }

    #[test]
    fn text_has_no_nul_and_is_not_compressed() {
        assert!(looks_like_text(
            "-- 백업\nCREATE TABLE t (id int);".as_bytes()
        ));
        assert!(!looks_like_text(b"\xff\xfe-\0-\0"), "UTF-16");
        assert!(!looks_like_text(b"\x1f\x8b\x08"), "gzip");
        assert!(!looks_like_text(b""));
    }

    #[test]
    fn version_shows_the_product() {
        assert_eq!(pg(18, 4).to_string(), "PostgreSQL 18.4");
    }
}
