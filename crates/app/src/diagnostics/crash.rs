//! 크래시 기록. 패닉이 나면 파일 하나를 남기고, 다음 실행이 그 파일을 찾아 알린다.
//!
//! 패닉이 난 스레드가 바로 쓴다. 화면을 그리는 스레드의 패닉이면 앱이 곧 끝나 다른 스레드에 맡길 수 없다. 처리하는 동안
//! 다시 패닉하면 앱이 바로 죽으므로, 여기서는 잠금을 기다리지 않고 실패를 모두 무시한다.
//!
//! 새 기록의 이름은 `crash-{시각}-{프로세스}.new.txt`다. 다음 실행이 `.new`를 떼며, 뗀 쪽만 알린다. 앱 둘이 함께 떠도 한
//! 번만 알린다.

use std::backtrace::Backtrace;
use std::cell::Cell;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::panic::{self, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Days, Local, NaiveDateTime};

use super::event::{Event, PanicThread};
use super::log_file::{format_line, format_time};
use super::os_version::OsVersion;
use super::redact::panic_text;
use super::{log_dir, recent_events, record};
use crate::build_info;

/// 남겨 두는 기록의 수. 한 번 실행에서 쓰는 수의 한도이기도 하다.
const MAX_RECORDS: usize = 10;
/// 기록을 남겨 두는 날.
const KEEP_DAYS: Days = Days::new(30);
/// 같은 스레드에서 이 안에 다시 난 패닉은 앞 패닉의 뒤끝으로 보고 남기지 않는다. Windows의 창 콜백에서 난 패닉은 콜백 밖으로
/// 나갈 수 없어 둘째 패닉이 뒤따른다.
const SAME_PANIC: Duration = Duration::from_secs(5);

const PREFIX: &str = "crash-";
const NEW_SUFFIX: &str = ".new.txt";
const SEEN_SUFFIX: &str = ".txt";
/// 이름에 든 시각의 형식. 밀리초까지 17자리와 `-`다.
const NAME_TIME: &str = "%Y%m%d-%H%M%S%3f";

/// 이번 실행에서 남긴 기록의 수.
static WRITTEN: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// 이 스레드가 마지막으로 기록을 마친 때.
    static LAST_RECORDED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// 패닉이 나면 `config_dir`이 찾은 설정 폴더에 기록을 남기게 한다. 원래 처리기(표준 에러에 알리기)도 이어 부른다.
pub fn install_hook(config_dir: fn() -> Option<PathBuf>) {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        write_record(info, config_dir);
        previous(info);
    }));
}

fn write_record(info: &PanicHookInfo<'_>, config_dir: fn() -> Option<PathBuf>) {
    let follows = LAST_RECORDED
        .try_with(Cell::get)
        .ok()
        .flatten()
        .is_some_and(|last| last.elapsed() < SAME_PANIC);
    if follows || WRITTEN.fetch_add(1, Ordering::Relaxed) >= MAX_RECORDS {
        return;
    }
    let stack = Backtrace::force_capture();
    let at = SystemTime::now();
    let thread = thread::current();
    let kind = match thread.name() {
        Some("main") => PanicThread::Ui,
        _ => PanicThread::Other,
    };
    record(Event::Panicked { thread: kind });
    let report = CrashReport {
        at,
        thread_name: thread.name().unwrap_or("이름 없음"),
        thread: kind,
        place: info
            .location()
            .map_or_else(|| "모름".to_owned(), ToString::to_string),
        message: panic_text(info.payload()),
        recent: recent_events(),
    };
    if let Some(dir) = config_dir() {
        // 남기지 못해도 할 수 있는 일이 없다.
        let _ = report.write(&log_dir(&dir), &stack);
    }
    let _ = LAST_RECORDED.try_with(|last| last.set(Some(Instant::now())));
}

/// 기록 하나에 남길 것.
struct CrashReport<'a> {
    at: SystemTime,
    thread_name: &'a str,
    thread: PanicThread,
    /// 소스의 자리(파일, 줄, 칸).
    place: String,
    /// 값을 뺀 메시지.
    message: String,
    /// 바로 앞의 로그. 다른 스레드가 쓰는 중이어서 읽지 못했으면 없다.
    recent: Option<Vec<(SystemTime, Event)>>,
}

impl CrashReport<'_> {
    fn write(&self, dir: &Path, stack: &Backtrace) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut file = File::create_new(dir.join(new_name(self.at, process::id())))?;
        file.write_all(self.head().as_bytes())?;
        // 스택에서 함수의 이름을 찾는 일이 멈추거나 죽어도 앞부분은 남게 나눠 쓴다.
        file.write_all(stack_text(stack).as_bytes())
    }

    fn head(&self) -> String {
        let thread = match self.thread {
            PanicThread::Ui => "화면을 그리는 스레드라 앱이 끝났다",
            PanicThread::Other => "화면을 그리는 스레드가 아니라 앱은 계속 돌았을 수 있다",
        };
        let mut text = format!(
            "DA-DB 오류 기록\n\
             이 파일에는 비밀번호, SQL, 결과 값, 연결의 이름과 주소가 들어 있지 않다.\n\n\
             시각: {}\n\
             버전: {} ({})\n\
             OS: {}\n\
             스레드: {} ({thread})\n\
             자리: {}\n\
             내용: {}\n\n\
             바로 앞의 로그\n",
            format_time(self.at),
            build_info::VERSION,
            build_info::build_label(),
            OsVersion::current(),
            self.thread_name,
            self.place,
            self.message,
        );
        match &self.recent {
            Some(events) => text.extend(events.iter().map(|(at, event)| format_line(*at, *event))),
            None => text.push_str("(읽지 못했다)\n"),
        }
        text
    }
}

/// 호출 스택. 배포한 실행 파일에는 함수 이름이 없어 주소만 나온다. 실행 파일이 놓인 주소를 함께 적어, 개발자가 심볼 파일로
/// 이름을 찾게 한다.
fn stack_text(stack: &Backtrace) -> String {
    let mut text = String::from("\n호출 스택");
    if let Some(base) = image_base() {
        // `String`에 쓰는 일은 실패하지 않는다.
        let _ = write!(text, " (실행 파일의 주소 {base:#x})");
    }
    let _ = writeln!(text, "\n{stack:#}");
    text
}

/// 실행 파일이 메모리에 놓인 주소.
#[cfg(windows)]
fn image_base() -> Option<usize> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::core::PCWSTR;

    // SAFETY: 이름이 비면 실행 파일 자신의 핸들을 준다. 참조 수를 바꾸지 않아 돌려줄 것이 없다.
    let module = unsafe { GetModuleHandleW(PCWSTR::null()) }.ok()?;
    Some(module.0.addr())
}

/// 다른 OS의 실행 파일에는 함수 이름이 남아 있어 쓰지 않는다.
#[cfg(not(windows))]
fn image_base() -> Option<usize> {
    None
}

fn new_name(at: SystemTime, process: u32) -> String {
    let at: DateTime<Local> = at.into();
    format!("{PREFIX}{}-{process}{NEW_SUFFIX}", at.format(NAME_TIME))
}

/// 폴더에 있는 기록 하나. 이름이 우리 형식인 파일만이다.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Found {
    at: NaiveDateTime,
    name: String,
}

impl Found {
    /// `suffix`로 끝나는 기록의 이름에서 시각을 읽는다.
    fn parse(name: &str, suffix: &str) -> Option<Self> {
        let (at, process) = name
            .strip_prefix(PREFIX)?
            .strip_suffix(suffix)?
            .rsplit_once('-')?;
        if process.is_empty() || !process.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        Some(Self {
            at: NaiveDateTime::parse_from_str(at, NAME_TIME).ok()?,
            name: name.to_owned(),
        })
    }
}

/// `suffix`로 끝나는 기록을 오래된 것부터.
fn list(dir: &Path, suffix: &str) -> Vec<Found> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<Found> = entries
        .filter_map(|entry| Found::parse(entry.ok()?.file_name().to_str()?, suffix))
        .collect();
    found.sort_unstable();
    found
}

/// 앞 실행이 남긴 새 기록을 거둔다. 이름에서 `.new`를 떼고, 뗀 것 가운데 가장 새것의 경로를 돌려준다. 이어 오래되거나 넘치는
/// 기록을 지운다. 파일을 다루므로 화면을 그리는 스레드에서 부르지 않는다.
pub fn take_new_records(config_dir: &Path, now: SystemTime) -> Option<PathBuf> {
    let dir = log_dir(config_dir);
    let mut newest = None;
    for found in list(&dir, NEW_SUFFIX) {
        let Some(stem) = found.name.strip_suffix(NEW_SUFFIX) else {
            continue;
        };
        let seen = dir.join(format!("{stem}{SEEN_SUFFIX}"));
        // 다른 앱이 먼저 뗐으면 실패한다. 그쪽이 알린다.
        if fs::rename(dir.join(&found.name), &seen).is_ok() {
            newest = Some(seen);
        }
    }
    remove_old(&dir, now);
    newest.filter(|path| path.exists())
}

/// [`KEEP_DAYS`]가 지났거나 [`MAX_RECORDS`]를 넘는 오래된 기록을 지운다.
fn remove_old(dir: &Path, now: SystemTime) {
    let now: DateTime<Local> = now.into();
    let oldest = now.naive_local().checked_sub_days(KEEP_DAYS);
    for (at, found) in list(dir, SEEN_SUFFIX).iter().rev().enumerate() {
        if at >= MAX_RECORDS || oldest.is_some_and(|oldest| found.at < oldest) {
            // 지우지 못하면 다음 실행에서 다시 지운다.
            let _ = fs::remove_file(dir.join(&found.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, SystemTime};
    use std::{env, fs, panic, thread};

    use super::{MAX_RECORDS, NEW_SUFFIX, SEEN_SUFFIX, list, new_name, take_new_records};
    use crate::diagnostics::{self, Event, log_dir};

    const DAY: Duration = Duration::from_hours(24);
    /// 패닉을 낼 자식 프로세스에 설정 폴더를 넘긴다.
    const CHILD_DIR_ENV: &str = "DADB_CRASH_TEST_DIR";

    fn child_dir() -> Option<PathBuf> {
        env::var_os(CHILD_DIR_ENV).map(PathBuf::from)
    }

    /// 패닉 처리기는 프로세스에 하나라 다른 테스트와 섞이지 않게 자식 프로세스에서 건다. 아래 테스트가 띄운다. 그냥 돌리면
    /// 아무 일도 하지 않는다.
    #[test]
    fn child_panics() {
        if child_dir().is_none() {
            return;
        }
        diagnostics::install(child_dir);
        diagnostics::record(Event::WindowFailed);
        let slice = || {
            let secret = String::from("가나다라");
            std::hint::black_box(&secret[std::hint::black_box(1)..]);
        };
        // 화면을 그리는 스레드(이름이 `main`)에서 두 번 이어 난 패닉은 하나다.
        let ui = thread::Builder::new().name("main".into()).spawn(move || {
            assert!(panic::catch_unwind(slice).is_err());
            assert!(panic::catch_unwind(slice).is_err());
        });
        assert!(ui.unwrap().join().is_ok());
        let other = thread::Builder::new().name("dadb-test".into()).spawn(slice);
        assert!(other.unwrap().join().is_err());
    }

    /// 실제 패닉이 스레드마다 기록 하나를 남긴다. 값은 들어가지 않는다.
    #[test]
    fn panic_leaves_one_record_per_thread() {
        let dir = tempfile::tempdir().unwrap();
        let output = Command::new(env::current_exe().unwrap())
            .args(["--exact", "diagnostics::crash::tests::child_panics"])
            .env(CHILD_DIR_ENV, dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");

        let logs = log_dir(dir.path());
        let texts: Vec<String> = list(&logs, NEW_SUFFIX)
            .iter()
            .map(|found| fs::read_to_string(logs.join(&found.name)).unwrap())
            .collect();
        assert_eq!(texts.len(), 2, "{texts:#?}");
        for text in &texts {
            assert!(
                !text.contains("가나다라") && !text.contains("'가'"),
                "{text}"
            );
            assert!(
                text.contains("내용: start byte index 1 is not a char boundary (값이"),
                "{text}"
            );
            assert!(text.contains("crash.rs:"), "{text}");
            assert!(text.contains(" window failed\n"), "{text}");
            assert!(text.contains("\n호출 스택"), "{text}");
        }
        assert!(texts[0].contains("스레드: main (화면을 그리는 스레드라 앱이 끝났다)"));
        assert!(texts[1].contains("스레드: dadb-test (화면을 그리는 스레드가 아니라"));
    }

    fn put(config_dir: &Path, name: &str) {
        let logs = log_dir(config_dir);
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join(name), "기록").unwrap();
    }

    /// 폴더에 있는 파일의 이름. `.tmp`는 뺀다. 앱은 여기에 `.tmp`를 만들지 않는데, 파일을 지우면 그 옆에 `….TXT.tmp`를
    /// 잠깐 만드는 프로그램이 있는 PC가 있다(#116).
    fn names(config_dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(log_dir(config_dir))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_none_or(|extension| extension != "tmp"))
            .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        names.sort_unstable();
        names
    }

    /// 새 기록은 한 번만 알린다. 앱 둘이 함께 떠도 이름을 바꾼 쪽만 받는다.
    #[test]
    fn new_record_is_taken_once() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        put(dir.path(), &new_name(now - DAY, 7));
        put(dir.path(), &new_name(now, 7));

        let taken = take_new_records(dir.path(), now).unwrap();
        let newest = new_name(now, 7).replace(NEW_SUFFIX, SEEN_SUFFIX);
        assert_eq!(taken, log_dir(dir.path()).join(newest));
        assert_eq!(take_new_records(dir.path(), now), None);
        assert_eq!(names(dir.path()).len(), 2);
    }

    /// 30일이 지났거나 10개를 넘으면 오래된 것부터 지운다. 우리 이름이 아닌 파일은 두고, 폴더가 없으면 할 일이 없다.
    #[test]
    fn old_records_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        assert_eq!(take_new_records(dir.path(), now), None);
        put(dir.path(), "dadb.log");
        put(dir.path(), "crash-메모.txt");
        put(dir.path(), &new_name(now - 31 * DAY, 7));
        assert_eq!(take_new_records(dir.path(), now), None);
        assert_eq!(names(dir.path()), ["crash-메모.txt", "dadb.log"]);

        for age in 0..15 {
            put(dir.path(), &new_name(now - age * DAY, 7));
        }
        assert!(take_new_records(dir.path(), now).is_some());

        let left = list(&log_dir(dir.path()), SEEN_SUFFIX);
        assert_eq!(left.len(), MAX_RECORDS);
        let oldest = new_name(now - 9 * DAY, 7).replace(NEW_SUFFIX, SEEN_SUFFIX);
        assert_eq!(left[0].name, oldest);
        assert_eq!(names(dir.path()).len(), MAX_RECORDS + 2);
    }
}
