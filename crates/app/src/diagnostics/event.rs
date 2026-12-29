//! 로그에 남길 수 있는 사건과 그 한 줄 글.

use std::fmt;
use std::time::Duration;

use log::Level;

use super::error_kind::ErrorKind;
use super::os_version::OsVersion;
use crate::build_info;

/// 로그에 남기는 사건. 칸에는 숫자, 종류, 코드에 적힌 글(`&'static str`)만 둔다. 실행 중에 얻은 글(SQL, 값, 이름, 경로,
/// 서버가 준 글)을 담는 칸은 만들지 않는다. `Copy`를 지키면 `String`이 들어올 수 없다.
///
/// 글은 화면의 언어와 상관없이 영어 `이름=값` 꼴이다. 개발자가 읽고 찾는 파일이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// 앱이 시작했다.
    Started {
        version: &'static str,
        /// 배포 빌드를 만든 커밋. 개발 빌드에는 없다.
        commit: Option<&'static str>,
        os: OsVersion,
    },
    /// 앱을 정상으로 끝낸다. 이 줄 없이 다음 `Started`가 오면 비정상으로 끝난 것이다.
    Stopped,
    /// 창을 열지 못했다.
    WindowFailed,
    /// 연결을 맺기 시작했다. `connection`은 이번 실행에서 몇 번째로 맺은 연결인지다(이름과 주소는 남기지 않는다).
    Connecting {
        connection: u64,
        /// 드라이버의 id. 코드에 적힌 글이다.
        driver: &'static str,
        via: Via,
    },
    Connected {
        connection: u64,
        elapsed: Duration,
    },
    ConnectFailed {
        connection: u64,
        elapsed: Duration,
        error: ErrorKind,
    },
    /// 열렸거나 맺는 중이던 연결을 버렸다(끊기, 다시 연결, 끊김).
    Disconnected {
        connection: u64,
    },
    /// 실행의 첫 문장을 보낸다.
    RunStarted {
        run: u64,
        connection: u64,
        statements: usize,
    },
    RunEnded {
        run: u64,
        end: RunEnd,
        /// 받은 행 수.
        rows: u64,
        /// 첫 문장을 보낸 때부터 마지막 문장의 첫 응답까지.
        elapsed: Option<Duration>,
    },
    RunFailed {
        run: u64,
        /// 몇 번째 문장에서 실패했는지(1부터).
        statement: usize,
        error: ErrorKind,
    },
    /// 파일이나 키체인에 저장하지 못했다. 경로는 남기지 않는다.
    SaveFailed {
        file: SavedFile,
        error: ErrorKind,
    },
    /// 패닉이 났다. 자세한 것은 크래시 기록에 있다.
    Panicked {
        thread: PanicThread,
    },
    /// 라이브러리가 경고나 에러를 남겼다. 글에는 경로나 서버 응답이 섞여 자리만 남긴다.
    Library {
        level: Level,
        module: &'static str,
        line: u32,
    },
    /// 백업 도구가 끝났다(#171). `result`는 `done`, `partial`, `failed`, `cancelled` 가운데 하나다. 도구의 글에는
    /// 테이블 이름과 값이 섞여 남기지 않는다.
    ToolEnded {
        task: &'static str,
        result: &'static str,
        elapsed: Duration,
    },
    /// 새 버전을 확인했다. 결과는 `newer`, `latest`, `failed` 가운데 하나다.
    UpdateChecked {
        outcome: &'static str,
    },
    /// 줄이 차서 사건을 버렸다.
    Dropped {
        count: u64,
    },
}

/// DB에 닿는 길.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Direct,
    Proxy,
    SshTunnel,
}

/// 실행이 끝난 모양.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    /// 결과를 끝까지 받았다.
    Rows,
    /// 다 받지 않고 닫았다.
    Partial,
    /// 오래 쉬어 닫았다.
    IdleClosed,
    /// 열이 없는 문장이 끝났다.
    Command,
    Commit,
    Rollback,
    CommitRolledBack,
    CommitLeftOpen,
    /// 셀 편집을 저장했다.
    EditsSaved,
    /// 파일을 가져왔거나 다른 DB의 행을 넣었다(#169, #170).
    FileImported,
    /// 구조를 바꿨다(#172).
    Altered,
    /// 다른 DB로 넘길 행을 다 읽었거나, 받는 쪽이 먼저 끝나 그만뒀다(#170).
    ReadOut,
}

/// 저장하는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedFile {
    Connections,
    Keychain,
    Workspace,
    Layout,
    Settings,
    History,
    /// 사용자가 고른 SQL 파일.
    SqlFile,
}

impl RunEnd {
    fn name(self) -> &'static str {
        match self {
            Self::Rows => "rows",
            Self::Partial => "partial",
            Self::IdleClosed => "idle-closed",
            Self::Command => "command",
            Self::Commit => "commit",
            Self::Rollback => "rollback",
            Self::CommitRolledBack => "commit-rolled-back",
            Self::CommitLeftOpen => "commit-left-open",
            Self::EditsSaved => "edits-saved",
            Self::FileImported => "file-imported",
            Self::ReadOut => "read-out",
            Self::Altered => "altered",
        }
    }
}

impl SavedFile {
    fn name(self) -> &'static str {
        match self {
            Self::Connections => "connections",
            Self::Keychain => "keychain",
            Self::Workspace => "workspace",
            Self::Layout => "layout",
            Self::Settings => "settings",
            Self::History => "history",
            Self::SqlFile => "sql-file",
        }
    }
}

/// 패닉이 난 스레드.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanicThread {
    /// 화면을 그리는 스레드. 앱이 끝난다.
    Ui,
    /// 그 밖의 스레드. 앱은 보통 계속 돈다.
    Other,
}

impl Event {
    /// 이 앱과 OS의 버전을 넣은 [`Event::Started`].
    pub fn started() -> Self {
        Self::Started {
            version: build_info::VERSION,
            commit: build_info::COMMIT,
            os: OsVersion::current(),
        }
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Started {
                version,
                commit,
                os,
            } => {
                let commit = commit.unwrap_or("dev");
                write!(f, "app started version={version} commit={commit} os={os}")
            }
            Self::ToolEnded {
                task,
                result,
                elapsed,
            } => {
                let ms = elapsed.as_millis();
                write!(f, "tool ended task={task} result={result} ms={ms}")
            }
            Self::UpdateChecked { outcome } => write!(f, "update checked result={outcome}"),
            Self::Stopped => f.write_str("app stopped"),
            Self::WindowFailed => f.write_str("window failed"),
            Self::Connecting {
                connection,
                driver,
                via,
            } => {
                let via = match via {
                    Via::Direct => "direct",
                    Via::Proxy => "proxy",
                    Via::SshTunnel => "ssh",
                };
                write!(
                    f,
                    "connecting connection={connection} driver={driver} via={via}"
                )
            }
            Self::Connected {
                connection,
                elapsed,
            } => {
                let ms = elapsed.as_millis();
                write!(f, "connected connection={connection} ms={ms}")
            }
            Self::ConnectFailed {
                connection,
                elapsed,
                error,
            } => {
                let ms = elapsed.as_millis();
                write!(f, "connect failed connection={connection} ms={ms} {error}")
            }
            Self::Disconnected { connection } => write!(f, "disconnected connection={connection}"),
            Self::RunStarted {
                run,
                connection,
                statements,
            } => write!(
                f,
                "run started run={run} connection={connection} statements={statements}"
            ),
            Self::RunEnded {
                run,
                end,
                rows,
                elapsed,
            } => {
                write!(f, "run ended run={run} end={} rows={rows}", end.name())?;
                match elapsed {
                    Some(elapsed) => write!(f, " ms={}", elapsed.as_millis()),
                    None => Ok(()),
                }
            }
            Self::RunFailed {
                run,
                statement,
                error,
            } => write!(f, "run failed run={run} statement={statement} {error}"),
            Self::SaveFailed { file, error } => {
                write!(f, "save failed file={} {error}", file.name())
            }
            Self::Panicked { thread } => {
                let thread = match thread {
                    PanicThread::Ui => "ui",
                    PanicThread::Other => "other",
                };
                write!(f, "panic thread={thread}")
            }
            Self::Library {
                level,
                module,
                line,
            } => {
                let level = match level {
                    Level::Error => "error",
                    _ => "warning",
                };
                write!(f, "library {level} at={module}:{line}")
            }
            Self::Dropped { count } => write!(f, "dropped count={count}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use log::Level;

    use super::Event;

    #[test]
    fn events_read_as_one_line() {
        let started = Event::started().to_string();
        assert!(
            started.starts_with(concat!(
                "app started version=",
                env!("CARGO_PKG_VERSION"),
                " commit=dev os="
            )),
            "{started}"
        );
        assert!(!started.contains('\n'));
        assert_eq!(
            Event::Library {
                level: Level::Warn,
                module: "gpui::window",
                line: 12
            }
            .to_string(),
            "library warning at=gpui::window:12"
        );
        assert_eq!(Event::Dropped { count: 3 }.to_string(), "dropped count=3");
        assert_eq!(
            Event::ToolEnded {
                task: "backup",
                result: "done",
                elapsed: Duration::from_millis(1200),
            }
            .to_string(),
            "tool ended task=backup result=done ms=1200"
        );
    }
}
