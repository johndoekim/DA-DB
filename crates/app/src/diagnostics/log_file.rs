//! 로그 파일(`dadb.log`)과 그 한도.
//!
//! 파일은 둘이다. `dadb.log`가 [`MAX_BYTES`]를 넘거나 첫 줄이 [`MAX_AGE`]보다 오래되면 `dadb.1.log`로 이름을 바꾸고 새로
//! 쓴다. 그래서 남는 로그는 2 MB, 앱을 쓰는 동안 약 30일 몫을 넘지 않는다.
//!
//! 앱 둘이 같은 파일에 쓸 수 있다. 줄마다 한 번에 덧붙이고, 이름을 바꾸기 전에 다른 앱이 이미 바꿨는지 다시 본다.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Local, NaiveDate};

use super::Event;

/// 지금 쓰는 로그 파일.
pub const LOG_FILE: &str = "dadb.log";
/// 앞에 쓰던 로그 파일.
const OLD_LOG_FILE: &str = "dadb.1.log";
/// 파일 하나의 한도. 줄 하나가 약 100바이트라 1만 줄쯤이다.
const MAX_BYTES: u64 = 1024 * 1024;
/// 파일 하나에 담는 기간. 파일이 둘이라 두 배(30일)까지 남는다.
const MAX_AGE: Duration = Duration::from_hours(15 * 24);

/// 로그 파일에 줄을 덧붙이는 쪽. 쓰지 못한 줄은 버리고, 다음 줄에서 다시 연다.
pub struct LogFile {
    dir: PathBuf,
    file: Option<File>,
    max_bytes: u64,
}

impl LogFile {
    /// `dir`에 쓴다. 첫 줄을 쓸 때 폴더와 파일을 만든다.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            file: None,
            max_bytes: MAX_BYTES,
        }
    }

    /// 사건 하나를 한 줄로 쓴다.
    pub fn write(&mut self, at: SystemTime, event: Event) {
        let line = format_line(at, event);
        if self.append(&line, at).is_err() {
            self.file = None;
        }
    }

    fn append(&mut self, line: &str, now: SystemTime) -> io::Result<()> {
        let mut file = match self.file.take() {
            Some(file) => file,
            None => self.open_fresh(now)?,
        };
        if self.is_full(&file, line)? {
            // 다른 앱이 이미 이름을 바꿨으면 우리가 든 것은 옛 파일이다. 새 파일을 열어 보고, 그래도 찼으면 바꾼다.
            file = self.open()?;
            if self.is_full(&file, line)? {
                drop(file);
                self.rotate()?;
                file = self.open()?;
            }
        }
        file.write_all(line.as_bytes())?;
        self.file = Some(file);
        Ok(())
    }

    fn is_full(&self, file: &File, line: &str) -> io::Result<bool> {
        let length = file.metadata()?.len();
        Ok(length > 0 && length + line.len() as u64 > self.max_bytes)
    }

    /// 이번 실행에서 처음 연다. 오래된 파일을 먼저 치운다.
    fn open_fresh(&self, now: SystemTime) -> io::Result<File> {
        fs::create_dir_all(&self.dir)?;
        let old = self.dir.join(OLD_LOG_FILE);
        if modified_before(&old, now) {
            // 지우지 못해도 다음 이름 바꾸기가 덮는다.
            let _ = fs::remove_file(&old);
        }
        if starts_before(&self.dir.join(LOG_FILE), now) {
            self.rotate()?;
        }
        self.open()
    }

    fn open(&self) -> io::Result<File> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(LOG_FILE))
    }

    fn rotate(&self) -> io::Result<()> {
        fs::rename(self.dir.join(LOG_FILE), self.dir.join(OLD_LOG_FILE))
    }
}

/// `2026-12-23 04:34:47.123 +09:00 app stopped`
pub fn format_line(at: SystemTime, event: Event) -> String {
    format!("{} {event}\n", format_time(at))
}

/// `2026-12-23 04:34:47.123 +09:00`
pub fn format_time(at: SystemTime) -> String {
    let at: DateTime<Local> = at.into();
    at.format("%Y-%m-%d %H:%M:%S%.3f %:z").to_string()
}

/// 파일이 마지막으로 바뀐 지 [`MAX_AGE`]가 지났는지. 없거나 알 수 없으면 아니다.
fn modified_before(path: &Path, now: SystemTime) -> bool {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| now.duration_since(modified).is_ok_and(|age| age > MAX_AGE))
}

/// 첫 줄의 날짜가 [`MAX_AGE`]보다 앞인지. 파일을 만든 시각은 쓰지 않는다. Windows는 이름을 바꾼 바로 뒤 같은 이름으로 만든
/// 파일에 옛 시각을 물려준다.
fn starts_before(path: &Path, now: SystemTime) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut first = Vec::new();
    // 우리 줄은 짧다. 줄바꿈이 없는 큰 파일을 다 읽지 않게 자른다.
    if BufReader::new(io::Read::take(file, 64))
        .read_until(b'\n', &mut first)
        .is_err()
    {
        return false;
    }
    let today: DateTime<Local> = now.into();
    first
        .get(..10)
        .and_then(|date| std::str::from_utf8(date).ok())
        .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
        .and_then(|first_day| {
            (today.date_naive() - first_day)
                .to_std()
                .ok()
                .map(|age| age > MAX_AGE)
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use super::{LOG_FILE, LogFile, MAX_AGE, OLD_LOG_FILE, format_line};
    use crate::diagnostics::Event;

    const DAY: Duration = Duration::from_hours(24);

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap_or_default()
    }

    #[test]
    fn line_starts_with_local_time() {
        let line = format_line(SystemTime::UNIX_EPOCH + 40 * DAY, Event::Stopped);
        assert!(line.starts_with("1970-02-"), "{line}");
        assert!(line.ends_with(" app stopped\n"), "{line}");
    }

    /// 한도를 넘으면 앞 파일로 옮기고 새로 쓴다. 파일은 둘까지다.
    #[test]
    fn full_file_is_rotated() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let line = format_line(now, Event::Stopped).len() as u64;
        let mut log = LogFile::new(dir.path().to_owned());
        log.max_bytes = line * 2;

        for count in 0..5 {
            log.write(now, Event::Dropped { count: 100 + count });
            log.write(now, Event::Stopped);
        }

        let (new, old) = (read(dir.path(), LOG_FILE), read(dir.path(), OLD_LOG_FILE));
        assert!(new.len() as u64 <= log.max_bytes, "{new}");
        assert!(old.len() as u64 <= log.max_bytes, "{old}");
        assert!(new.ends_with("app stopped\n"), "{new}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    /// 앱 둘이 함께 쓴다. 한쪽이 이름을 바꿔도 다른 쪽이 새 파일을 다시 밀어내지 않는다.
    #[test]
    fn second_writer_follows_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let line = format_line(now, Event::Stopped).len() as u64;
        let mut first = LogFile::new(dir.path().to_owned());
        let mut second = LogFile::new(dir.path().to_owned());
        first.max_bytes = line * 2;
        second.max_bytes = line * 2;

        first.write(now, Event::Stopped);
        second.write(now, Event::Stopped);
        // 찼다. 첫째가 이름을 바꾸고 새 파일에 쓴다. 둘째는 옛 파일을 들고 있다.
        first.write(now, Event::Stopped);
        second.write(now, Event::Stopped);

        let count = |name| read(dir.path(), name).lines().count();
        assert_eq!((count(OLD_LOG_FILE), count(LOG_FILE)), (2, 2));
    }

    /// 오래된 줄로 시작하는 파일은 앞 파일로 옮기고, 오래된 앞 파일은 지운다.
    #[test]
    fn old_lines_are_moved_then_removed() {
        let dir = tempfile::tempdir().unwrap();
        let start = SystemTime::now();
        LogFile::new(dir.path().to_owned()).write(start, Event::WindowFailed);

        let later = start + MAX_AGE + 2 * DAY;
        LogFile::new(dir.path().to_owned()).write(later, Event::Stopped);
        assert!(read(dir.path(), OLD_LOG_FILE).contains("window failed"));
        assert!(!read(dir.path(), LOG_FILE).contains("window failed"));

        // 앞 파일이 마지막으로 바뀐 때부터 세므로, 같은 때에 다시 열면 지운다.
        LogFile::new(dir.path().to_owned()).write(later, Event::Stopped);
        assert_eq!(read(dir.path(), OLD_LOG_FILE), "");
        assert_eq!(read(dir.path(), LOG_FILE).lines().count(), 2);
    }

    /// 사람이 고친 파일(날짜로 시작하지 않는 글)에도 이어 쓴다.
    #[test]
    fn unknown_first_line_is_appended() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(LOG_FILE), "메모\n").unwrap();
        LogFile::new(dir.path().to_owned()).write(SystemTime::now(), Event::Stopped);
        assert!(read(dir.path(), LOG_FILE).starts_with("메모\n"));
        assert!(read(dir.path(), LOG_FILE).ends_with("app stopped\n"));
    }
}
