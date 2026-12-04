//! 사용자가 고른 SQL 파일 읽기와 쓰기.
//!
//! 에디터에는 줄바꿈을 LF로 맞춘 글을 넣고, 파일의 줄바꿈(CRLF/LF)과 BOM은 [`FileFormat`]으로 기억했다가
//! 저장할 때 되돌린다. 그래서 열고 저장하기만 하면 파일 바이트가 바뀌지 않는다. UTF-8만 연다.
//! 이 함수들은 막힐 수 있으므로 `dadb-io` 스레드에서 부른다.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "#50 3단계에서 파일 열기·저장이 쓴다")
)]

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::Path;

const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// 열 수 있는 가장 큰 파일. 에디터에 넣고 한 번 그리는 데 300 ms 이하인 크기로 정했다(#50 1단계, release
/// 헤드리스 `large_sql_set_value_time`: 5 MB 215 ms, 10 MB 471 ms).
#[cfg_attr(test, expect(dead_code, reason = "#50 3단계의 파일 열기가 쓴다"))]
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
            Self::TooLarge { bytes, limit } => {
                write!(f, "파일이 너무 크다({bytes} > {limit} 바이트)")
            }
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
    let (text, line_ending) = if text.contains("\r\n") {
        (text.replace("\r\n", "\n"), LineEnding::Crlf)
    } else {
        (text.to_owned(), LineEnding::Lf)
    };
    Ok(SqlText {
        text,
        format: FileFormat { line_ending, bom },
    })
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

/// `path`에 글을 쓴다. 같은 폴더의 임시 파일(`{이름}.{pid}.tmp`)에 다 쓴 뒤 이름을 바꾸므로, 쓰다가
/// 실패하거나 앱이 죽어도 이전 파일이 남는다.
pub fn write_sql_file(path: &Path, text: &str, format: FileFormat) -> io::Result<()> {
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let temp = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    let result = write_synced(&temp, &encode(text, format)).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        // 남은 임시 파일만 치운다. 실패해도 원래 에러를 알린다.
        let _ = fs::remove_file(&temp);
    }
    result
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
}
