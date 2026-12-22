//! 로그에 남길 수 있는 사건과 그 한 줄 글.

use std::fmt;

use log::Level;

use super::os_version::OsVersion;

/// 로그에 남기는 사건. 칸에는 숫자, 종류, 코드에 적힌 글(`&'static str`)만 둔다. 실행 중에 얻은 글(SQL, 값, 이름, 경로,
/// 서버가 준 글)을 담는 칸은 만들지 않는다. `Copy`를 지키면 `String`이 들어올 수 없다.
///
/// 글은 화면의 언어와 상관없이 영어 `이름=값` 꼴이다. 개발자가 읽고 찾는 파일이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// 앱이 시작했다.
    Started {
        version: &'static str,
        os: OsVersion,
    },
    /// 앱을 정상으로 끝낸다. 이 줄 없이 다음 `Started`가 오면 비정상으로 끝난 것이다.
    Stopped,
    /// 창을 열지 못했다.
    WindowFailed,
    /// 패닉이 났다. 자세한 것은 크래시 기록에 있다.
    Panicked { thread: PanicThread },
    /// 라이브러리가 경고나 에러를 남겼다. 글에는 경로나 서버 응답이 섞여 자리만 남긴다.
    Library {
        level: Level,
        module: &'static str,
        line: u32,
    },
    /// 줄이 차서 사건을 버렸다.
    Dropped { count: u64 },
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
            version: env!("CARGO_PKG_VERSION"),
            os: OsVersion::current(),
        }
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Started { version, os } => write!(f, "app started version={version} os={os}"),
            Self::Stopped => f.write_str("app stopped"),
            Self::WindowFailed => f.write_str("window failed"),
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
    use log::Level;

    use super::Event;

    #[test]
    fn events_read_as_one_line() {
        let started = Event::started().to_string();
        assert!(
            started.starts_with("app started version=0.1.0 os="),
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
    }
}
