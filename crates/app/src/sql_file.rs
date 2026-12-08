//! 사용자가 고른 SQL 파일 읽기와 쓰기.
//!
//! 에디터에는 줄바꿈을 LF로 맞춘 글을 넣고, 파일의 줄바꿈(CRLF/LF)과 BOM은 [`FileFormat`]으로 기억했다가
//! 저장할 때 되돌린다. 그래서 한 가지 줄바꿈만 쓰는 파일은 열고 저장하기만 하면 바이트가 바뀌지 않는다. 줄바꿈이
//! 섞인 파일은 열 때 알린다([`SqlText::mixed`]). UTF-8만 연다.
//!
//! 쓸 때는 같은 폴더의 임시 파일에 다 쓴 뒤 바꾼다. Windows에서 있던 파일은 `ReplaceFileW`로 바꿔 그 파일의
//! 접근 권한, 대체 스트림, 특성을 지킨다. 심볼릭 링크는 가리키는 파일을 바꾼다.
//! 이 함수들은 막힐 수 있으므로 `dadb-io` 스레드에서 부른다.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
/// 크기 문구의 단위.
const MEGABYTE: f64 = 1024.0 * 1024.0;

/// 열 수 있는 가장 큰 파일. 에디터에 넣고 한 번 그리는 데 300 ms 이하인 크기로 정했다(#50 1단계, release
/// 헤드리스 `large_sql_set_value_time`: 5 MB 215 ms, 10 MB 471 ms).
pub const OPEN_LIMIT_BYTES: u64 = 5 * 1024 * 1024;

/// 파일의 줄바꿈.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
}

impl LineEnding {
    /// 새 파일의 줄바꿈. Windows는 CRLF, 그 밖은 LF다.
    pub const fn platform_default() -> Self {
        if cfg!(windows) { Self::Crlf } else { Self::Lf }
    }
}

/// 파일을 다시 쓸 때 지킬 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFormat {
    pub line_ending: LineEnding,
    /// 파일이 UTF-8 BOM으로 시작했다.
    pub bom: bool,
}

impl Default for FileFormat {
    fn default() -> Self {
        Self {
            line_ending: LineEnding::platform_default(),
            bom: false,
        }
    }
}

/// 파일에서 읽은 글(줄바꿈은 LF)과 그 형식.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlText {
    pub text: String,
    pub format: FileFormat,
    /// 줄바꿈이 섞여 있거나(CRLF, LF, CR 가운데 둘 이상) CR만 쓴다. 저장하면 한 가지로 바뀐다.
    pub mixed: bool,
}

/// 파일을 열지 못했다. 문구는 화면에 그대로 보인다.
#[derive(Debug)]
pub enum OpenError {
    Io(io::Error),
    NotUtf8,
    TooLarge { bytes: u64, limit: u64 },
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "파일을 읽지 못했다: {err}"),
            Self::NotUtf8 => f.write_str("UTF-8 파일만 열 수 있다"),
            Self::TooLarge { bytes, limit } => write!(
                f,
                "파일이 너무 크다({}). {}까지 연다",
                megabytes(*bytes),
                megabytes(*limit)
            ),
        }
    }
}

/// 파일 바이트를 글로 바꾼다. BOM은 떼고, `\r\n`이 하나라도 있으면 CRLF 파일로 보고 모두 `\n`으로 바꾼다.
pub fn decode(bytes: &[u8]) -> Result<SqlText, OpenError> {
    let (bytes, bom) = match bytes.strip_prefix(BOM) {
        Some(rest) => (rest, true),
        None => (bytes, false),
    };
    let text = std::str::from_utf8(bytes).map_err(|_| OpenError::NotUtf8)?;
    let mixed = mixed_line_endings(text);
    let (text, line_ending) = if text.contains("\r\n") {
        (text.replace("\r\n", "\n"), LineEnding::Crlf)
    } else {
        (text.to_owned(), LineEnding::Lf)
    };
    Ok(SqlText {
        text,
        format: FileFormat { line_ending, bom },
        mixed,
    })
}

/// 줄바꿈이 섞였거나(CRLF, LF, CR 가운데 둘 이상) CR만 쓰는지.
fn mixed_line_endings(text: &str) -> bool {
    let bytes = text.as_bytes();
    let (mut crlf, mut lf, mut cr) = (false, false, false);
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => crlf = true,
            b'\r' => cr = true,
            b'\n' if index > 0 && bytes[index - 1] == b'\r' => {}
            b'\n' => lf = true,
            _ => {}
        }
    }
    cr || (crlf && lf)
}

/// 바이트 수를 MB로(소수 첫째 자리까지, .0은 뗀다).
fn megabytes(bytes: u64) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "화면에 보일 MB 값이다. 2^52 바이트를 넘는 파일은 없다"
    )]
    let value = bytes as f64 / MEGABYTE;
    let text = format!("{value:.1}");
    format!("{} MB", text.strip_suffix(".0").unwrap_or(&text))
}

/// 글을 파일 바이트로 바꾼다. 줄마다 `format`의 줄바꿈으로 잇는다(글에 붙여 넣은 `\r\n`도 맞춘다).
pub fn encode(text: &str, format: FileFormat) -> Vec<u8> {
    let separator: &[u8] = match format.line_ending {
        LineEnding::Lf => b"\n",
        LineEnding::Crlf => b"\r\n",
    };
    let mut out = Vec::with_capacity(text.len() + text.len() / 32 + BOM.len());
    if format.bom {
        out.extend_from_slice(BOM);
    }
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.extend_from_slice(separator);
        }
        out.extend_from_slice(line.strip_suffix('\r').unwrap_or(line).as_bytes());
    }
    out
}

/// `path`의 SQL 파일을 읽는다. `limit` 바이트보다 크면 읽기 전에 거절한다.
pub fn read_sql_file(path: &Path, limit: u64) -> Result<SqlText, OpenError> {
    let bytes = fs::metadata(path).map_err(OpenError::Io)?.len();
    if bytes > limit {
        return Err(OpenError::TooLarge { bytes, limit });
    }
    decode(&fs::read(path).map_err(OpenError::Io)?)
}

/// `path`에 글을 쓴다. 같은 폴더의 임시 파일(`{이름}.{pid}.tmp`)에 다 쓴 뒤 바꾸므로, 쓰다가 실패하거나 앱이
/// 죽어도 이전 파일이 남는다. `path`가 심볼릭 링크면 링크는 두고 가리키는 파일을 바꾼다.
pub fn write_sql_file(path: &Path, text: &str, format: FileFormat) -> io::Result<()> {
    let target = resolve_link(path)?;
    let name = target
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let temp = target.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    let result =
        write_synced(&temp, &encode(text, format)).and_then(|()| replace_with(&target, &temp));
    // 남은 임시 파일만 치운다. 실패해도 원래 에러를 알린다. 다만 바꾸는 도중에 원래 파일이 없어졌으면(바꾸기가
    // 원래 파일을 치운 뒤 실패) 다 쓴 임시 파일이 남은 유일한 사본이라 지우지 않는다.
    if result.is_err() && target.exists() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 심볼릭 링크면 가리키는 파일의 경로, 아니면(없는 파일 포함) 그대로다.
fn resolve_link(path: &Path) -> io::Result<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(path),
        Ok(_) => Ok(path.to_owned()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(path.to_owned()),
        Err(err) => Err(err),
    }
}

/// `target`을 다 쓴 `temp`로 바꾼다. Windows에서 `target`이 있으면 `ReplaceFileW`로 바꿔 접근 권한, 대체
/// 스트림, 특성, 만든 시각을 지킨다. 그것이 실패하면(다른 볼륨 등) 이름 바꾸기로 바꾼다.
fn replace_with(target: &Path, temp: &Path) -> io::Result<()> {
    #[cfg(windows)]
    if target.exists() && replace_file_keeping_metadata(target, temp).is_ok() {
        return Ok(());
    }
    fs::rename(temp, target)
}

#[cfg(windows)]
fn replace_file_keeping_metadata(target: &Path, temp: &Path) -> windows::core::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;

    use windows::Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW};
    use windows::core::PCWSTR;

    let wide = |path: &Path| -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let (target, temp) = (wide(target), wide(temp));
    // SAFETY: 두 경로는 위에서 만든 NUL로 끝나는 UTF-16 버퍼이고 호출이 끝날 때까지 산다. 백업 경로는 쓰지 않는다.
    unsafe {
        ReplaceFileW(
            PCWSTR(target.as_ptr()),
            PCWSTR(temp.as_ptr()),
            PCWSTR::null(),
            // 임시 파일은 이미 디스크에 맞춰 썼다(`sync_all`). WRITE_THROUGH 깃발은 문서상 지원하지 않는다.
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{FileFormat, LineEnding, OpenError, decode, encode, read_sql_file, write_sql_file};

    const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

    #[test]
    fn bom_is_removed_and_remembered() {
        let bytes = [BOM, b"SELECT 1;"].concat();

        let sql = decode(&bytes).unwrap();

        assert_eq!(sql.text, "SELECT 1;");
        assert!(sql.format.bom);
    }

    #[test]
    fn crlf_is_normalized_and_remembered() {
        let sql = decode(b"a\r\nb\r\n").unwrap();

        assert_eq!(sql.text, "a\nb\n");
        assert_eq!(sql.format.line_ending, LineEnding::Crlf);
    }

    #[test]
    fn lf_file_stays_lf() {
        let sql = decode(b"a\nb").unwrap();

        assert_eq!(sql.text, "a\nb");
        assert_eq!(sql.format.line_ending, LineEnding::Lf);
        assert!(!sql.format.bom);
    }

    #[test]
    fn invalid_utf8_is_refused() {
        // CP949의 "가".
        assert!(matches!(decode(&[0xB0, 0xA1]), Err(OpenError::NotUtf8)));
    }

    #[test]
    fn encode_restores_crlf_and_bom() {
        let bytes = [BOM, "SELECT '가';\r\nSELECT 2;\r\n".as_bytes()].concat();

        let sql = decode(&bytes).unwrap();

        assert_eq!(encode(&sql.text, sql.format), bytes);
    }

    #[test]
    fn too_large_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.sql");
        fs::write(&path, b"0123456789").unwrap();

        assert!(matches!(
            read_sql_file(&path, 4),
            Err(OpenError::TooLarge {
                bytes: 10,
                limit: 4
            })
        ));
    }

    #[test]
    fn write_replaces_file_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("q.sql");
        fs::write(&path, b"old").unwrap();
        let format = FileFormat {
            line_ending: LineEnding::Lf,
            bom: false,
        };

        write_sql_file(&path, "SELECT 1;\n", format).unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"SELECT 1;\n");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["q.sql"]);
    }

    #[test]
    fn mixed_line_endings_are_detected() {
        assert!(decode(b"a\r\nb\nc").unwrap().mixed);
        assert!(decode(b"a\rb\nc").unwrap().mixed);
        // CR만 쓰는 파일도 저장하면 바뀐다.
        assert!(decode(b"a\rb\r").unwrap().mixed);
        assert!(!decode(b"a\r\nb\r\n").unwrap().mixed);
        assert!(!decode(b"a\nb\n").unwrap().mixed);
        assert!(!decode(b"SELECT 1;").unwrap().mixed);
    }

    #[test]
    fn too_large_text_uses_megabytes() {
        let text = OpenError::TooLarge {
            bytes: 12_900_000,
            limit: 5 * 1024 * 1024,
        }
        .to_string();

        assert_eq!(text, "파일이 너무 크다(12.3 MB). 5 MB까지 연다");
    }

    /// 있던 파일의 대체 스트림과 명시한 접근 권한이 쓴 뒤에도 남는다(Windows `ReplaceFileW`).
    #[cfg(windows)]
    #[test]
    fn write_keeps_streams_and_acl_of_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("q.sql");
        fs::write(&path, b"old").unwrap();
        let stream = dir.path().join("q.sql:note");
        fs::write(&stream, b"kept").unwrap();
        let user = std::env::var("USERNAME").unwrap();
        let grant = std::process::Command::new("icacls")
            .arg(&path)
            .args(["/grant", &format!("{user}:(R)")])
            .output()
            .unwrap();
        assert!(grant.status.success(), "{grant:?}");
        let acl = |path: &std::path::Path| {
            let out = std::process::Command::new("icacls")
                .arg(path)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let before = acl(&path);

        write_sql_file(&path, "SELECT 1;", FileFormat::default()).unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"SELECT 1;");
        assert_eq!(fs::read(&stream).unwrap(), b"kept");
        assert_eq!(acl(&path), before);
    }

    /// 심볼릭 링크에 쓰면 링크는 그대로 두고 가리키는 파일을 바꾼다. 링크를 만들 권한이 없으면 건너뛴다.
    #[test]
    fn write_through_symlink_keeps_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.sql");
        let link = dir.path().join("link.sql");
        fs::write(&real, b"old").unwrap();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&real, &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&real, &link);
        if made.is_err() {
            return;
        }

        write_sql_file(&link, "SELECT 1;", FileFormat::default()).unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read(&real).unwrap(), b"SELECT 1;");
    }

    /// 새 파일(아직 없는 경로)도 쓴다.
    #[test]
    fn write_creates_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.sql");

        write_sql_file(&path, "SELECT 1;", FileFormat::default()).unwrap();

        assert!(fs::read(&path).unwrap().ends_with(b"SELECT 1;"));
    }
}
