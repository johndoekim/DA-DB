//! 라이브러리가 `log`로 남기는 경고와 에러를 받는다. 글은 만들지도 않고 자리만 [`Event::Library`]로 넘긴다.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

use log::{Level, LevelFilter, Log, Metadata, Record};

use super::{Event, record};

/// 같은 자리의 경고를 남기는 횟수. 프레임마다 되풀이되는 경고가 로그를 채우지 않게 한다.
const PER_SITE_LIMIT: u32 = 10;

/// 자리(모듈과 줄)마다 남긴 횟수.
type Sites = HashMap<(&'static str, u32), u32>;

static LIBRARY_LOG: LibraryLog = LibraryLog;
static SITES: LazyLock<Mutex<Sites>> = LazyLock::new(Mutex::default);

struct LibraryLog;

impl Log for LibraryLog {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Warn
    }

    fn log(&self, entry: &Record<'_>) {
        if !self.enabled(entry.metadata()) {
            return;
        }
        let event = site_event(entry);
        let Event::Library { module, line, .. } = event else {
            return;
        };
        let mut sites = SITES.lock().unwrap_or_else(PoisonError::into_inner);
        if first_times(&mut sites, module, line) {
            record(event);
        }
    }

    fn flush(&self) {}
}

/// 자리만 남긴 사건. 글(`entry.args()`)은 보지 않는다.
fn site_event(entry: &Record<'_>) -> Event {
    Event::Library {
        level: entry.level(),
        module: entry.module_path_static().unwrap_or("unknown"),
        line: entry.line().unwrap_or_default(),
    }
}

/// 이 자리를 아직 [`PER_SITE_LIMIT`]번 남기지 않았는지. 센다.
fn first_times(sites: &mut Sites, module: &'static str, line: u32) -> bool {
    let count = sites.entry((module, line)).or_default();
    *count = count.saturating_add(1);
    *count <= PER_SITE_LIMIT
}

/// 받기 시작한다. 다른 로거가 이미 있으면 그대로 둔다.
pub fn install() {
    if log::set_logger(&LIBRARY_LOG).is_ok() {
        log::set_max_level(LevelFilter::Warn);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use log::{Level, Record};

    use super::{PER_SITE_LIMIT, first_times, site_event};

    /// 글에 든 경로나 값은 남지 않는다.
    #[test]
    fn message_is_dropped() {
        let event = site_event(
            &Record::builder()
                .level(Level::Error)
                .module_path_static(Some("gpui::platform"))
                .line(Some(853))
                .args(format_args!("Revealing path C:\\Users\\hong\\secret.sql"))
                .build(),
        );
        assert_eq!(event.to_string(), "library error at=gpui::platform:853");
    }

    /// 실행 중에 만든 모듈 이름은 고정 글이 아니라 남기지 않는다.
    #[test]
    fn runtime_module_name_is_not_kept() {
        let module = String::from("secret");
        let event = site_event(
            &Record::builder()
                .level(Level::Warn)
                .module_path(Some(&module))
                .args(format_args!("x"))
                .build(),
        );
        assert_eq!(event.to_string(), "library warning at=unknown:0");
    }

    #[test]
    fn repeated_site_is_limited() {
        let mut sites = HashMap::new();
        let kept = (0..100).filter(|_| first_times(&mut sites, "a", 1)).count();
        assert_eq!(kept, PER_SITE_LIMIT as usize);
        assert!(first_times(&mut sites, "a", 2));
    }
}
