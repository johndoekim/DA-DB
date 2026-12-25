//! 사용자가 고른 SQL 파일 읽기와 쓰기.
//!
//! 에디터에는 줄바꿈을 LF로 맞춘 글을 넣고, 파일의 줄바꿈(CRLF/LF), BOM, 인코딩은 [`FileFormat`]으로 기억했다가
//! 저장할 때 되돌린다. 그래서 한 가지 줄바꿈만 쓰는 파일은 열고 저장하기만 하면 바이트가 바뀌지 않는다. 줄바꿈이
//! 섞인 파일은 열 때 알린다([`SqlText::mixed`]).
//!
//! 인코딩은 UTF-8, UTF-16(BOM이 있을 때), CP949(Windows 한국어 기본, EUC-KR 확장)를 연다(#81). 판정 순서는 UTF-8
//! BOM, UTF-16 BOM, UTF-8, CP949다. UTF-8로 풀리는 파일(ASCII만 든 파일 포함)은 늘 UTF-8이다. 저장할 때는 연
//! 인코딩으로 쓴다. CP949로 쓸 수 없는 글자가 있으면 쓰지 않는다.
//!
//! 쓸 때는 같은 폴더의 임시 파일에 다 쓴 뒤 바꾼다. Windows에서 있던 파일은 `ReplaceFileW`로 바꿔 그 파일의
//! 접근 권한, 대체 스트림, 특성을 지킨다. 심볼릭 링크는 가리키는 파일을 바꾼다.
//! 이 함수들은 막힐 수 있으므로 사용자 파일 스레드(`dadb-files`)에서 부른다.

use std::borrow::Cow;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use dadb_core::{tr, tr_format};

const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16_LE_BOM: &[u8] = &[0xFF, 0xFE];
const UTF16_BE_BOM: &[u8] = &[0xFE, 0xFF];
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

/// 파일의 글자 인코딩(#81).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    /// UTF-16 리틀 엔디언. 늘 BOM과 함께 쓴다.
    Utf16Le,
    /// UTF-16 빅 엔디언. 늘 BOM과 함께 쓴다.
    Utf16Be,
    /// CP949(windows-949, EUC-KR 확장)
    Cp949,
}

impl Encoding {
    /// 에디터 위 줄과 알림에 보일 이름. UTF-8은 보이지 않는다(`None`).
    pub fn shown(self) -> Option<&'static str> {
        match self {
            Self::Utf8 => None,
            Self::Utf16Le => Some("UTF-16 LE"),
            Self::Utf16Be => Some("UTF-16 BE"),
            Self::Cp949 => Some("CP949"),
        }
    }
}

/// 파일을 다시 쓸 때 지킬 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFormat {
    pub line_ending: LineEnding,
    /// 파일이 UTF-8 BOM으로 시작했다. UTF-16은 늘 BOM을 쓰므로 보지 않는다.
    pub bom: bool,
    pub encoding: Encoding,
}

impl Default for FileFormat {
    fn default() -> Self {
        Self {
            line_ending: LineEnding::platform_default(),
            bom: false,
            encoding: Encoding::Utf8,
        }
    }
}

/// 파일의 수정 시각과 크기(#81). 다른 프로그램이 파일을 바꿨는지 볼 때 비교한다. 수정 시각을 주지 않는 파일
/// 시스템이 있어 크기도 함께 본다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl FileStamp {
    fn of(meta: &fs::Metadata) -> Self {
        Self {
            modified: meta.modified().ok(),
            len: meta.len(),
        }
    }

    /// 이 값을 기억한 뒤 파일이 그대로인지. 기억한 시각이 없으면 크기만 견준다.
    pub fn unchanged(self, now: Self) -> bool {
        self.len == now.len && (self.modified.is_none() || self.modified == now.modified)
    }

    /// 작업 공간 파일에 남길 모양: UNIX 시각부터 센 나노초와 크기(#118). 1970년 앞이거나 `i64`를 넘는(2262년 뒤)
    /// 시각은 남기지 않는다.
    pub fn to_saved(self) -> (Option<i64>, u64) {
        let time = self
            .modified
            .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
            .and_then(|since| i64::try_from(since.as_nanos()).ok());
        (time, self.len)
    }

    /// 작업 공간 파일에 남긴 값([`Self::to_saved`])을 되돌린다. 크기가 없으면 남긴 적이 없다. 손으로 고친 음수 시각은
    /// 없는 것으로 본다.
    pub fn from_saved(time: Option<i64>, len: Option<u64>) -> Option<Self> {
        let modified = time
            .and_then(|time| u64::try_from(time).ok())
            .and_then(|nanos| SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(nanos)));
        Some(Self {
            modified,
            len: len?,
        })
    }
}

/// `path`의 지금 수정 시각과 크기. 막힐 수 있으므로 `dadb-files` 스레드에서 부른다.
pub fn file_stamp(path: &Path) -> io::Result<FileStamp> {
    fs::metadata(path).map(|meta| FileStamp::of(&meta))
}

/// 파일에서 읽은 글(줄바꿈은 LF)과 그 형식.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlText {
    pub text: String,
    pub format: FileFormat,
    /// 읽을 때의 수정 시각과 크기. 바이트에서 바로 푼 글([`decode`])은 없다.
    pub stamp: Option<FileStamp>,
    /// 줄바꿈이 섞여 있거나(CRLF, LF, CR 가운데 둘 이상) CR만 쓴다. 저장하면 한 가지로 바뀐다.
    pub mixed: bool,
}

/// 파일을 열지 못했다. 문구는 화면에 그대로 보인다.
#[derive(Debug)]
pub enum OpenError {
    Io(io::Error),
    /// UTF-8, UTF-16(BOM), CP949로 풀리지 않는다.
    UnknownEncoding,
    /// 폴더다(끌어다 놓기, #81).
    Directory,
    TooLarge {
        bytes: u64,
        limit: u64,
    },
}

/// 글을 파일의 인코딩으로 바꾸지 못했다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// 그 인코딩으로 쓸 수 없는 글자가 있다. 처음 것이다.
    Unmappable { encoding: Encoding, ch: char },
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unmappable { encoding, ch } => write!(
                f,
                "{}",
                tr_format!(
                    "{}로 쓸 수 없는 글자('{ch}')가 있습니다. 다른 이름으로 저장해도 인코딩은 \
                     같습니다. 그 글자를 지우거나 내용을 새 탭에 붙여 넣어 UTF-8로 저장하세요",
                    "The text has a character ('{ch}') that {} cannot store. Save as keeps the \
                     same encoding. Remove the character, or paste the text into a new tab and \
                     save it as UTF-8",
                    encoding.shown().unwrap_or("UTF-8")
                )
            ),
        }
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(
                f,
                "{}",
                tr_format!(
                    "파일을 읽지 못했습니다: {err}",
                    "Could not read the file: {err}"
                )
            ),
            Self::UnknownEncoding => f.write_str(tr!(
                "UTF-8, UTF-16(BOM), CP949 파일만 열 수 있습니다",
                "Only UTF-8, UTF-16 (BOM) and CP949 files can be opened"
            )),
            Self::Directory => {
                f.write_str(tr!("폴더는 열 수 없습니다", "Folders cannot be opened"))
            }
            Self::TooLarge { bytes, limit } => write!(
                f,
                "{}",
                tr_format!(
                    "파일이 너무 큽니다({}). {}까지 열 수 있습니다",
                    "The file is too large ({}). Files up to {} can be opened",
                    megabytes(*bytes),
                    megabytes(*limit)
                )
            ),
        }
    }
}

/// 파일 바이트를 글로 바꾼다. 인코딩을 판정하고(모듈 문서) BOM은 뗀다. `\r\n`이 하나라도 있으면 CRLF 파일로 보고
/// 모두 `\n`으로 바꾼다.
pub fn decode(bytes: &[u8]) -> Result<SqlText, OpenError> {
    let (text, bom, encoding) = decode_text(bytes)?;
    let mixed = mixed_line_endings(&text);
    let (text, line_ending) = if text.contains("\r\n") {
        (text.replace("\r\n", "\n"), LineEnding::Crlf)
    } else {
        (text.into_owned(), LineEnding::Lf)
    };
    Ok(SqlText {
        text,
        format: FileFormat {
            line_ending,
            bom,
            encoding,
        },
        stamp: None,
        mixed,
    })
}

/// 인코딩을 판정해 푼 글, UTF-8 BOM이 있었는지, 인코딩.
fn decode_text(bytes: &[u8]) -> Result<(Cow<'_, str>, bool, Encoding), OpenError> {
    if let Some(rest) = bytes.strip_prefix(BOM) {
        let text = std::str::from_utf8(rest).map_err(|_| OpenError::UnknownEncoding)?;
        return Ok((Cow::Borrowed(text), true, Encoding::Utf8));
    }
    let utf16 = [
        (UTF16_LE_BOM, encoding_rs::UTF_16LE, Encoding::Utf16Le),
        (UTF16_BE_BOM, encoding_rs::UTF_16BE, Encoding::Utf16Be),
    ];
    for (bom, decoder, encoding) in utf16 {
        if let Some(rest) = bytes.strip_prefix(bom) {
            let text = decoder
                .decode_without_bom_handling_and_without_replacement(rest)
                .ok_or(OpenError::UnknownEncoding)?;
            return Ok((text, false, encoding));
        }
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok((Cow::Borrowed(text), false, Encoding::Utf8));
    }
    let text = encoding_rs::EUC_KR
        .decode_without_bom_handling_and_without_replacement(bytes)
        .ok_or(OpenError::UnknownEncoding)?;
    Ok((text, false, Encoding::Cp949))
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

/// 글을 파일 바이트로 바꾼다. 줄마다 `format`의 줄바꿈으로 잇고(글에 붙여 넣은 `\r\n`도 맞춘다) `format`의
/// 인코딩으로 쓴다.
///
/// # Errors
///
/// 그 인코딩으로 쓸 수 없는 글자가 있으면(CP949의 이모지 등) [`EncodeError::Unmappable`]이다.
pub fn encode(text: &str, format: FileFormat) -> Result<Vec<u8>, EncodeError> {
    let separator = match format.line_ending {
        LineEnding::Lf => "\n",
        LineEnding::Crlf => "\r\n",
    };
    let mut joined = String::with_capacity(text.len() + text.len() / 32);
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            joined.push_str(separator);
        }
        joined.push_str(line.strip_suffix('\r').unwrap_or(line));
    }
    let utf16 = |bom: &[u8], unit: fn(u16) -> [u8; 2]| {
        let mut out = Vec::with_capacity(joined.len() * 2 + bom.len());
        out.extend_from_slice(bom);
        out.extend(joined.encode_utf16().flat_map(unit));
        out
    };
    Ok(match format.encoding {
        Encoding::Utf8 if format.bom => [BOM, joined.as_bytes()].concat(),
        Encoding::Utf8 => joined.into_bytes(),
        Encoding::Utf16Le => utf16(UTF16_LE_BOM, u16::to_le_bytes),
        Encoding::Utf16Be => utf16(UTF16_BE_BOM, u16::to_be_bytes),
        Encoding::Cp949 => {
            let (bytes, _, unmappable) = encoding_rs::EUC_KR.encode(&joined);
            if unmappable {
                let ch = joined
                    .chars()
                    .find(|ch| {
                        let mut buffer = [0; 4];
                        encoding_rs::EUC_KR.encode(ch.encode_utf8(&mut buffer)).2
                    })
                    .unwrap_or(char::REPLACEMENT_CHARACTER);
                return Err(EncodeError::Unmappable {
                    encoding: Encoding::Cp949,
                    ch,
                });
            }
            bytes.into_owned()
        }
    })
}

/// `path`의 SQL 파일을 읽는다. `limit` 바이트보다 크면 읽기 전에 거절한다.
pub fn read_sql_file(path: &Path, limit: u64) -> Result<SqlText, OpenError> {
    let meta = fs::metadata(path).map_err(OpenError::Io)?;
    if meta.is_dir() {
        return Err(OpenError::Directory);
    }
    let bytes = meta.len();
    if bytes > limit {
        return Err(OpenError::TooLarge { bytes, limit });
    }
    let mut sql = decode(&fs::read(path).map_err(OpenError::Io)?)?;
    sql.stamp = Some(FileStamp::of(&meta));
    Ok(sql)
}

/// `path`에 글을 쓴다. 같은 폴더의 임시 파일(`{이름}.{pid}.tmp`)에 다 쓴 뒤 바꾸므로, 쓰다가 실패하거나 앱이
/// 죽어도 이전 파일이 남는다. `path`가 심볼릭 링크면 링크는 두고 가리키는 파일을 바꾼다. 쓴 뒤의 수정 시각과
/// 크기를 돌려준다(우리가 쓴 것을 다른 프로그램의 변경으로 보지 않게, #81). 다 쓴 뒤 그 값을 읽지 못해도 저장은
/// 된 것이라 에러가 아니고 값만 없다.
pub fn write_sql_file(
    path: &Path,
    text: &str,
    format: FileFormat,
) -> io::Result<Option<FileStamp>> {
    let target = resolve_link(path)?;
    let name = target
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let temp = target.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    let bytes = encode(text, format)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
    let result = write_synced(&temp, &bytes).and_then(|()| replace_with(&target, &temp));
    // 남은 임시 파일만 치운다. 실패해도 원래 에러를 알린다. 다만 바꾸는 도중에 원래 파일이 없어졌으면(바꾸기가
    // 원래 파일을 치운 뒤 실패) 다 쓴 임시 파일이 남은 유일한 사본이라 지우지 않는다.
    if result.is_err() && target.exists() {
        let _ = fs::remove_file(&temp);
    }
    result.map(|()| file_stamp(&target).ok())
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
    use std::time::{Duration, SystemTime};

    use super::{
        EncodeError, Encoding, FileFormat, FileStamp, LineEnding, OpenError, decode, encode,
        file_stamp, read_sql_file, write_sql_file,
    };

    const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

    /// 작업 공간에 남긴 값은 다음 실행에서 파일의 값과 같다(파일 시스템의 정밀도 그대로).
    #[test]
    fn saved_stamp_matches_the_file_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.sql");
        fs::write(&path, "SELECT 1;").unwrap();
        let stamp = file_stamp(&path).unwrap();

        let (time, len) = stamp.to_saved();

        assert!(time.is_some());
        assert_eq!(FileStamp::from_saved(time, Some(len)), Some(stamp));
        assert_eq!(FileStamp::from_saved(time, None), None);
    }

    /// 정수로 남길 수 없는 시각(1970년 앞, 2262년 뒤)의 파일은 크기만 견준다.
    #[test]
    fn unsavable_time_falls_back_to_length() {
        let day = Duration::from_hours(24);
        for modified in [
            SystemTime::UNIX_EPOCH - day,
            SystemTime::UNIX_EPOCH + day * 365 * 400,
        ] {
            let stamp = FileStamp {
                modified: Some(modified),
                len: 9,
            };

            let (time, len) = stamp.to_saved();
            let saved = FileStamp::from_saved(time, Some(len)).unwrap();

            assert_eq!(time, None);
            assert!(saved.unchanged(stamp));
            assert!(!saved.unchanged(FileStamp { len: 10, ..stamp }));
        }
    }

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

    /// UTF-8이 아니면 CP949로 푼다. CP949로도 풀리지 않으면 거절한다(#81).
    #[test]
    fn cp949_is_detected_and_unknown_is_refused() {
        // CP949의 "가".
        let sql = decode(&[0xB0, 0xA1]).unwrap();
        assert_eq!(sql.text, "가");
        assert_eq!(sql.format.encoding, Encoding::Cp949);
        // CP949에 없는 바이트 줄기.
        assert!(matches!(
            decode(&[0x80, 0xFF, 0xFF]),
            Err(OpenError::UnknownEncoding)
        ));
        // UTF-8 BOM 뒤가 UTF-8이 아니면 거절한다.
        assert!(matches!(
            decode(&[0xEF, 0xBB, 0xBF, 0xB0, 0xA1]),
            Err(OpenError::UnknownEncoding)
        ));
    }

    /// UTF-16 코드 단위를 바이트로 쓰는 함수.
    type Unit = fn(u16) -> [u8; 2];

    /// UTF-16은 BOM으로 판정하고, 같은 인코딩과 BOM으로 되돌린다.
    #[test]
    fn utf16_round_trips() {
        let cases: [(&[u8], Encoding, Unit); 2] = [
            (&[0xFF, 0xFE], Encoding::Utf16Le, u16::to_le_bytes),
            (&[0xFE, 0xFF], Encoding::Utf16Be, u16::to_be_bytes),
        ];
        for (bom, encoding, unit) in cases {
            let text = "SELECT '한글';\r\nSELECT 2;\r\n";
            let bytes: Vec<u8> = bom
                .iter()
                .copied()
                .chain(text.encode_utf16().flat_map(unit))
                .collect();

            let sql = decode(&bytes).unwrap();

            assert_eq!(sql.text, "SELECT '한글';\nSELECT 2;\n");
            assert_eq!(sql.format.encoding, encoding);
            assert_eq!(sql.format.line_ending, LineEnding::Crlf);
            assert_eq!(encode(&sql.text, sql.format).unwrap(), bytes);
        }
    }

    /// UTF-16 BOM 뒤가 홀수 바이트이거나 짝 없는 서로게이트가 있으면 열지 않는다(깨진 글을 열어 저장하지 않게).
    #[test]
    fn broken_utf16_is_refused() {
        let odd = [0xFF, 0xFE, b'S', 0x00, b'E'];
        assert!(matches!(decode(&odd), Err(OpenError::UnknownEncoding)));
        let lone_surrogate = [0xFF, 0xFE, 0x00, 0xD8, b'S', 0x00];
        assert!(matches!(
            decode(&lone_surrogate),
            Err(OpenError::UnknownEncoding)
        ));
    }

    /// CP949 파일은 CP949로 되돌린다. 쓸 수 없는 글자가 있으면 쓰지 않는다.
    #[test]
    fn cp949_round_trips_and_refuses_unmappable() {
        let (bytes, _, _) = encoding_rs::EUC_KR.encode("SELECT '주문' FROM 고객;\r\n");
        let bytes = bytes.into_owned();

        let sql = decode(&bytes).unwrap();

        assert_eq!(sql.text, "SELECT '주문' FROM 고객;\n");
        assert_eq!(encode(&sql.text, sql.format).unwrap(), bytes);
        assert_eq!(
            encode("SELECT '😀';", sql.format),
            Err(EncodeError::Unmappable {
                encoding: Encoding::Cp949,
                ch: '😀'
            })
        );
    }

    /// ASCII만 든 파일은 UTF-8이다.
    #[test]
    fn ascii_is_utf8() {
        assert_eq!(
            decode(b"SELECT 1;").unwrap().format.encoding,
            Encoding::Utf8
        );
    }

    /// 쓸 수 없는 글자가 있으면 파일을 바꾸지 않고 에러다.
    #[test]
    fn unmappable_write_keeps_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("q.sql");
        fs::write(&path, b"old").unwrap();
        let format = FileFormat {
            encoding: Encoding::Cp949,
            ..FileFormat::default()
        };

        let err = write_sql_file(&path, "SELECT '😀';", format).unwrap_err();

        assert!(err.to_string().contains("CP949로 쓸 수 없는 글자"), "{err}");
        assert_eq!(fs::read(&path).unwrap(), b"old");
    }

    #[test]
    fn encode_restores_crlf_and_bom() {
        let bytes = [BOM, "SELECT '가';\r\nSELECT 2;\r\n".as_bytes()].concat();

        let sql = decode(&bytes).unwrap();

        assert_eq!(encode(&sql.text, sql.format).unwrap(), bytes);
    }

    /// 폴더는 열지 않는다(끌어다 놓기, #81).
    #[test]
    fn directory_is_refused() {
        let dir = tempfile::tempdir().unwrap();

        let err = read_sql_file(dir.path(), 100).unwrap_err();

        assert!(matches!(err, OpenError::Directory));
        assert_eq!(err.to_string(), "폴더는 열 수 없습니다");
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
            encoding: Encoding::Utf8,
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

        assert_eq!(text, "파일이 너무 큽니다(12.3 MB). 5 MB까지 열 수 있습니다");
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
