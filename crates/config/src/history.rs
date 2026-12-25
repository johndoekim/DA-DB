//! 실행 기록 파일(`history/history.jsonl`)과 기록 설정(`history/settings.toml`, #64).
//!
//! 기록은 실행한 문장마다 JSON 한 줄이다. 덧붙이기만 해서 파일 전체를 다시 쓰지 않고, 앱이 쓰는 도중 죽어도 앞
//! 줄은 남는다. 줄마다 형식 버전(`v`)을 둔다. 이 빌드보다 높은 버전, 모르는 칸, 깨진 줄은 그 줄만 건너뛴다. 연결
//! 목록과 달리 파일 전체를 거절하지 않는 것은 기록이 잃어도 되는 값이고, 옛 빌드가 새 줄 때문에 기록 전체를 못 보면
//! 안 되기 때문이다.
//!
//! 보존 한도는 [`MAX_HISTORY_ENTRIES`]개 또는 [`MAX_HISTORY_BYTES`]다. 넘으면 최근 [`KEEP_HISTORY_ENTRIES`]개로 줄여
//! 다시 쓴다(임시 파일에 쓰고 이름 바꾸기). 앱을 둘 띄워 함께 기록하면 줄 단위로 섞이고, 줄이는 동안 다른 앱이
//! 덧붙인 줄은 잃을 수 있다.
//!
//! 글은 앱이 비밀값을 가린 뒤에 넘긴다(`dadb_core::mask_secrets`). 이 모듈은 받은 글을 그대로 쓴다.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use dadb_core::tr_format;
use serde::{Deserialize, Serialize};

use crate::ConnectionId;
use crate::file::write_synced;

/// 설정 폴더 아래 기록 폴더 이름.
pub const HISTORY_DIR: &str = "history";
/// 기록 파일 이름.
pub const HISTORY_FILE: &str = "history.jsonl";
/// 기록 설정 파일 이름.
pub const HISTORY_SETTINGS_FILE: &str = "settings.toml";
/// 이 빌드가 쓰는 기록 줄의 형식 버전.
pub const HISTORY_VERSION: u32 = 1;
/// 이 빌드가 쓰는 기록 설정의 형식 버전.
pub const HISTORY_SETTINGS_VERSION: u32 = 1;
/// 기록을 이보다 많이 두지 않는다.
pub const MAX_HISTORY_ENTRIES: usize = 10_000;
/// 기록 파일을 이보다 크게 두지 않는다.
pub const MAX_HISTORY_BYTES: u64 = 10 * 1024 * 1024;
/// 한도를 넘으면 최근 이만큼만 남긴다. 덧붙일 때마다 다시 쓰지 않게 한도보다 작게 둔다.
pub const KEEP_HISTORY_ENTRIES: usize = 8_000;
/// 문장 하나의 글은 이만큼(바이트)까지 남긴다. 큰 SQL 파일을 실행해도 기록이 한 번에 차지 않게 한다.
pub const MAX_SQL_BYTES: usize = 64 * 1024;
/// 실패 문구는 이만큼(글자)까지 남긴다.
pub const MAX_ERROR_CHARS: usize = 500;

/// 기록 하나: 실행한 문장 하나와 그 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// 문장을 보낸 시각(유닉스 밀리초).
    pub at_ms: i64,
    /// 연결 이름(그때의 이름).
    pub connection: String,
    /// 저장된 연결의 id. 측정 모드 연결은 없다.
    pub connection_id: Option<ConnectionId>,
    /// 문장 글. 비밀값은 가렸다.
    pub sql: String,
    /// 글이 [`MAX_SQL_BYTES`]를 넘어 앞부분만 남겼다.
    pub truncated: bool,
    /// 문장의 결과.
    pub result: HistoryResult,
    /// 실행 시간(밀리초): 실행의 첫 문장을 보낸 때부터 이 문장의 첫 응답(또는 실패, 멈춤)까지다. 실행이 끝난
    /// 문장(마지막 문장, 실패하거나 롤백으로 끝나 실행이 멈춘 문장)에만 있다. 여러 문장 실행이면 앞 문장들의 시간도
    /// 든다.
    pub elapsed_ms: Option<u64>,
}

/// 문장의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryResult {
    /// 열 없는 문장이 끝났다.
    Command {
        /// 영향받은 행 수. 모르면 `None`이다.
        rows: Option<u64>,
    },
    /// 커밋 문장(커밋 단추 포함)을 보냈지만 서버가 트랜잭션을 롤백했다(실패한 트랜잭션, #53). 커밋됐다고 보지 않게
    /// 따로 남긴다(최종 검토).
    CommitRolledBack,
    /// 열 있는 결과.
    Rows {
        /// 받은 행 수.
        rows: u64,
        /// 받지 않은 행이 남았다(닫았거나 앞 문장이라 첫 묶음만 받았다).
        more: bool,
    },
    /// 실패했다.
    Failed {
        /// 실패 문구. 앞 [`MAX_ERROR_CHARS`]자다.
        message: String,
    },
    /// 취소됐다.
    Cancelled {
        /// 그때까지 받은 행 수.
        rows: u64,
    },
}

impl HistoryEntry {
    /// 문장 글을 [`MAX_SQL_BYTES`]까지로 자른다(글자 경계). 잘랐으면 `true`다.
    #[must_use]
    pub fn clip_sql(sql: &str) -> (String, bool) {
        if sql.len() <= MAX_SQL_BYTES {
            return (sql.to_owned(), false);
        }
        let mut end = MAX_SQL_BYTES;
        while !sql.is_char_boundary(end) {
            end -= 1;
        }
        (sql[..end].to_owned(), true)
    }

    /// 실패 문구를 [`MAX_ERROR_CHARS`]자까지로 자른다.
    #[must_use]
    pub fn clip_error(message: &str) -> String {
        message.chars().take(MAX_ERROR_CHARS).collect()
    }
}

/// 파일의 한 줄.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    v: u32,
    at: i64,
    connection: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    sql: String,
    #[serde(default, skip_serializing_if = "is_false")]
    truncated: bool,
    result: ResultKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rows: Option<u64>,
    #[serde(default, skip_serializing_if = "is_false")]
    more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ms: Option<u64>,
}

/// 줄의 형식 버전만 먼저 읽는다. 더 높은 버전은 칸을 맞춰 보지 않고 건너뛴다.
#[derive(Deserialize)]
struct Version {
    v: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ResultKind {
    Command,
    #[serde(rename = "rolledback")]
    RolledBack,
    Rows,
    Failed,
    Cancelled,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde의 skip_serializing_if는 참조를 넘긴다"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

impl From<&HistoryEntry> for Line {
    fn from(entry: &HistoryEntry) -> Self {
        let (result, rows, more, error) = match &entry.result {
            HistoryResult::Command { rows } => (ResultKind::Command, *rows, false, None),
            HistoryResult::CommitRolledBack => (ResultKind::RolledBack, None, false, None),
            HistoryResult::Rows { rows, more } => (ResultKind::Rows, Some(*rows), *more, None),
            HistoryResult::Failed { message } => {
                (ResultKind::Failed, None, false, Some(message.clone()))
            }
            HistoryResult::Cancelled { rows } => (ResultKind::Cancelled, Some(*rows), false, None),
        };
        Self {
            v: HISTORY_VERSION,
            at: entry.at_ms,
            connection: entry.connection.clone(),
            id: entry.connection_id.map(|id| id.0.to_string()),
            sql: entry.sql.clone(),
            truncated: entry.truncated,
            result,
            rows,
            more,
            error,
            ms: entry.elapsed_ms,
        }
    }
}

impl Line {
    /// 기록으로 바꾼다. 칸이 결과 종류와 맞지 않으면(손으로 고친 줄) `None`이다.
    fn into_entry(self) -> Option<HistoryEntry> {
        let result = match (self.result, self.rows, self.error) {
            (ResultKind::Command, rows, None) => HistoryResult::Command { rows },
            (ResultKind::RolledBack, None, None) => HistoryResult::CommitRolledBack,
            (ResultKind::Rows, Some(rows), None) => HistoryResult::Rows {
                rows,
                more: self.more,
            },
            (ResultKind::Failed, None, Some(message)) => HistoryResult::Failed { message },
            (ResultKind::Cancelled, Some(rows), None) => HistoryResult::Cancelled { rows },
            _ => return None,
        };
        let connection_id = match self.id {
            Some(id) => Some(ConnectionId(id.parse().ok()?)),
            None => None,
        };
        Some(HistoryEntry {
            at_ms: self.at,
            connection: self.connection,
            connection_id,
            sql: self.sql,
            truncated: self.truncated,
            result,
            elapsed_ms: self.ms,
        })
    }
}

/// 한 줄을 읽는다. 깨진 줄, 더 높은 버전, 모르는 칸은 `None`이다.
fn parse_line(line: &str) -> Option<HistoryEntry> {
    let version: Version = serde_json::from_str(line).ok()?;
    if version.v > HISTORY_VERSION {
        return None;
    }
    serde_json::from_str::<Line>(line).ok()?.into_entry()
}

fn render_lines(entries: &[HistoryEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in entries {
        // 문자열과 정수만 든 값이라 직렬화는 실패하지 않는다.
        if serde_json::to_writer(&mut out, &Line::from(entry)).is_ok() {
            out.push(b'\n');
        }
    }
    out
}

fn history_path(config_dir: &Path) -> PathBuf {
    config_dir.join(HISTORY_DIR).join(HISTORY_FILE)
}

/// 기록 파일의 기록을 파일 순서(오래된 것부터)로 읽는다. 파일이 없으면 비었다. 읽을 수 없는 줄은 건너뛴다.
///
/// # Errors
///
/// 파일을 열거나 읽지 못하면 에러다.
pub fn read_history(config_dir: &Path) -> io::Result<Vec<HistoryEntry>> {
    let file = match File::open(history_path(config_dir)) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut entries = Vec::new();
    for line in BufReader::new(file).split(b'\n') {
        let line = line?;
        // UTF-8이 아닌 줄(손상)도 건너뛴다.
        if let Some(entry) = std::str::from_utf8(&line).ok().and_then(parse_line) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

/// 기록을 덧붙이는 쪽. 앱 하나가 `dadb-io` 스레드에서 하나 든다. 처음 덧붙일 때 파일의 줄 수를 한 번 세고, 그 뒤로는
/// 덧붙인 만큼 더한다. 한도를 넘으면 줄인다.
#[derive(Debug)]
pub struct HistoryLog {
    config_dir: PathBuf,
    /// 파일의 줄 수(깨진 줄 포함). 아직 세지 않았으면 `None`이다.
    lines: Option<usize>,
    /// 줄이기에 실패한 뒤 다시 줄여 볼 줄 수. 실패할 때마다 덧붙일 때마다 줄이지 않게 한다.
    retry_trim_at: Option<usize>,
}

/// 줄이기에 실패하면 이만큼 더 덧붙인 뒤 다시 줄여 본다.
const TRIM_RETRY_LINES: usize = 1_000;

impl HistoryLog {
    /// `config_dir`(설정 폴더) 아래 기록 파일을 쓰는 쪽을 만든다. 파일은 처음 덧붙일 때 연다.
    #[must_use]
    pub fn new(config_dir: PathBuf) -> Self {
        Self {
            config_dir,
            lines: None,
            retry_trim_at: None,
        }
    }

    /// 기록을 덧붙인다. 한도를 넘으면 최근 [`KEEP_HISTORY_ENTRIES`]개로 줄인다.
    ///
    /// # Errors
    ///
    /// 폴더나 파일을 만들거나 쓰지 못하면 에러다.
    pub fn append(&mut self, entries: &[HistoryEntry]) -> io::Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let path = history_path(&self.config_dir);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let (lines, ends_cleanly) = if let Some(lines) = self.lines {
            (lines, true)
        } else {
            let counted = count_lines(&path)?;
            // 센 값은 쓰기가 실패해도 남겨 다음 덧붙이기가 파일을 다시 세지 않게 한다.
            self.lines = Some(counted.lines);
            (counted.lines, counted.ends_with_newline)
        };
        let mut bytes = render_lines(entries);
        if !ends_cleanly {
            // 앞서 쓰다 죽어 끊긴 마지막 줄에 이 줄이 붙어 함께 깨지지 않게 줄을 바꾸고 쓴다.
            bytes.insert(0, b'\n');
        }
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        // 한 번에 써서 다른 앱의 줄과 줄 가운데에서 섞이지 않게 한다.
        file.write_all(&bytes)?;
        let size = file.metadata()?.len();
        drop(file);
        let lines = lines + entries.len();
        self.lines = Some(lines);
        let over = lines > MAX_HISTORY_ENTRIES || size > MAX_HISTORY_BYTES;
        if over && self.retry_trim_at.is_none_or(|at| lines >= at) {
            if let Err(err) = self.trim() {
                self.retry_trim_at = Some(lines + TRIM_RETRY_LINES);
                return Err(err);
            }
            self.retry_trim_at = None;
        }
        Ok(())
    }

    /// 최근 [`KEEP_HISTORY_ENTRIES`]줄만 남겨 다시 쓴다. 크기 한도도 넘지 않게 오래된 줄을 더 뺀다. 줄을 해석하지 않고
    /// 그대로 옮겨, 이 빌드가 모르는 줄(더 새 앱이 쓴 줄)도 남긴다(최종 검토).
    fn trim(&mut self) -> io::Result<()> {
        let path = history_path(&self.config_dir);
        let content = fs::read(&path)?;
        let lines: Vec<&[u8]> = content
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .collect();
        let mut keep = lines.len().saturating_sub(KEEP_HISTORY_ENTRIES);
        let size = |from: usize| {
            lines[from..]
                .iter()
                .map(|line| line.len() + 1)
                .sum::<usize>()
        };
        // 큰 글이 많으면 개수로 줄여도 크기를 넘을 수 있다. 크기가 한도의 8할 아래가 될 때까지 더 뺀다.
        while size(keep) as u64 > MAX_HISTORY_BYTES / 10 * 8 && keep < lines.len() {
            keep += (lines.len() - keep).div_ceil(10);
        }
        let mut bytes = Vec::with_capacity(size(keep));
        for line in &lines[keep..] {
            bytes.extend_from_slice(line);
            bytes.push(b'\n');
        }
        let temp = path.with_extension(format!("jsonl.{}.tmp", std::process::id()));
        write_synced(&temp, &bytes)?;
        fs::rename(&temp, &path)?;
        self.lines = Some(lines.len() - keep);
        Ok(())
    }

    /// 기록을 모두 지운다.
    ///
    /// # Errors
    ///
    /// 파일을 지우지 못하면 에러다(없으면 지운 것으로 본다).
    pub fn clear(&mut self) -> io::Result<()> {
        match fs::remove_file(history_path(&self.config_dir)) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        self.lines = Some(0);
        Ok(())
    }
}

/// 센 줄.
struct Counted {
    /// 줄 수(마지막 끊긴 줄 포함).
    lines: usize,
    /// 파일이 비었거나 줄바꿈으로 끝난다.
    ends_with_newline: bool,
}

/// 파일의 줄 수와 끝. 없으면 0줄이다.
fn count_lines(path: &Path) -> io::Result<Counted> {
    match File::open(path) {
        Ok(file) => {
            let mut count = 0;
            let mut ends_with_newline = true;
            for line in BufReader::new(file).split(b'\n') {
                line?;
                count += 1;
            }
            // `split`은 마지막 줄바꿈 뒤를 따로 내지 않는다. 끝 바이트를 따로 본다.
            let size = fs::metadata(path)?.len();
            if size > 0 {
                let mut file = File::open(path)?;
                let mut last = [0u8; 1];
                file.seek(SeekFrom::End(-1))?;
                file.read_exact(&mut last)?;
                ends_with_newline = last[0] == b'\n';
            }
            Ok(Counted {
                lines: count,
                ends_with_newline,
            })
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Counted {
            lines: 0,
            ends_with_newline: true,
        }),
        Err(err) => Err(err),
    }
}

/// 기록 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistorySettings {
    /// 실행을 기록한다. 끄면 그 뒤로 남기지 않는다(남은 기록은 그대로).
    pub enabled: bool,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsFile {
    version: u32,
    enabled: bool,
}

/// 읽은 기록 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadedHistorySettings {
    /// 읽은 설정. 읽지 못했으면 기본값이다.
    pub settings: HistorySettings,
    /// 이 빌드가 고쳐 써도 되는 파일인지. 더 높은 버전이나 읽지 못한 파일은 덮어쓰지 않는다.
    pub writable: bool,
}

/// 기록 설정을 읽는다. 없으면 기본값(켜짐)이다.
///
/// 끄기는 개인정보를 지키려는 설정이라 실패하면 꺼진 쪽으로 둔다(최종 검토). 읽지 못한 파일은 꺼짐으로 보고 고쳐
/// 쓰지 않는다. 더 높은 버전은 `enabled` 칸만 읽고(없으면 꺼짐) 고쳐 쓰지 않는다.
#[must_use]
pub fn read_history_settings(config_dir: &Path) -> LoadedHistorySettings {
    let path = config_dir.join(HISTORY_DIR).join(HISTORY_SETTINGS_FILE);
    let off = LoadedHistorySettings {
        settings: HistorySettings { enabled: false },
        writable: false,
    };
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return LoadedHistorySettings {
                settings: HistorySettings::default(),
                writable: true,
            };
        }
        Err(_) => return off,
    };
    if let Ok(file) = toml::from_str::<SettingsFile>(&text)
        && file.version <= HISTORY_SETTINGS_VERSION
    {
        return LoadedHistorySettings {
            settings: HistorySettings {
                enabled: file.enabled,
            },
            writable: true,
        };
    }
    // 더 새 앱이 쓴 파일(칸이 늘었을 수 있다)에서는 `enabled`만 읽는다.
    let enabled = toml::from_str::<toml::Table>(&text)
        .ok()
        .filter(|table| {
            table
                .get("version")
                .and_then(toml::Value::as_integer)
                .is_some_and(|version| version > i64::from(HISTORY_SETTINGS_VERSION))
        })
        .and_then(|table| table.get("enabled").and_then(toml::Value::as_bool))
        .unwrap_or(false);
    LoadedHistorySettings {
        settings: HistorySettings { enabled },
        writable: false,
    }
}

/// 기록 설정을 쓴다(임시 파일에 쓰고 이름 바꾸기).
///
/// # Errors
///
/// 폴더나 파일을 만들거나 쓰지 못하면 에러다.
pub fn write_history_settings(config_dir: &Path, settings: HistorySettings) -> io::Result<()> {
    let dir = config_dir.join(HISTORY_DIR);
    fs::create_dir_all(&dir)?;
    let text = toml::to_string(&SettingsFile {
        version: HISTORY_SETTINGS_VERSION,
        enabled: settings.enabled,
    })
    .map_err(io::Error::other)?;
    let path = dir.join(HISTORY_SETTINGS_FILE);
    let temp = dir.join(format!(
        "{HISTORY_SETTINGS_FILE}.{}.tmp",
        std::process::id()
    ));
    write_synced(
        &temp,
        tr_format!(
            "# DA-DB 실행 기록 설정\n{text}",
            "# DA-DB history settings\n{text}"
        )
        .as_bytes(),
    )?;
    fs::rename(&temp, &path)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        HISTORY_DIR, HISTORY_FILE, HISTORY_SETTINGS_FILE, HistoryEntry, HistoryLog, HistoryResult,
        HistorySettings, KEEP_HISTORY_ENTRIES, MAX_HISTORY_ENTRIES, MAX_SQL_BYTES, read_history,
        read_history_settings, write_history_settings,
    };
    use crate::ConnectionId;

    fn entry(n: i64, result: HistoryResult) -> HistoryEntry {
        HistoryEntry {
            at_ms: 1_765_000_000_000 + n,
            connection: "로컬 PG".into(),
            connection_id: Some(ConnectionId(42)),
            sql: format!("SELECT {n}"),
            truncated: false,
            result,
            elapsed_ms: Some(7),
        }
    }

    fn rows(n: i64) -> HistoryEntry {
        entry(
            n,
            HistoryResult::Rows {
                rows: 1,
                more: false,
            },
        )
    }

    #[test]
    fn append_then_read_keeps_order_and_fields() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = HistoryLog::new(dir.path().to_path_buf());
        let written = vec![
            entry(1, HistoryResult::Command { rows: Some(3) }),
            entry(2, HistoryResult::Command { rows: None }),
            entry(
                3,
                HistoryResult::Rows {
                    rows: 1000,
                    more: true,
                },
            ),
            entry(
                4,
                HistoryResult::Failed {
                    message: "구문 오류".into(),
                },
            ),
            HistoryEntry {
                connection_id: None,
                truncated: true,
                elapsed_ms: None,
                ..entry(5, HistoryResult::Cancelled { rows: 0 })
            },
            entry(6, HistoryResult::CommitRolledBack),
        ];

        log.append(&written[..2]).unwrap();
        log.append(&written[2..]).unwrap();

        assert_eq!(read_history(dir.path()).unwrap(), written);
    }

    #[test]
    fn missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_history(dir.path()).unwrap(),
            Vec::<HistoryEntry>::new()
        );
    }

    /// 깨진 줄, 더 높은 버전, 모르는 칸, 결과와 맞지 않는 칸은 그 줄만 건너뛴다.
    #[test]
    fn unreadable_lines_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = HistoryLog::new(dir.path().to_path_buf());
        log.append(&[rows(1)]).unwrap();
        let path = dir.path().join(HISTORY_DIR).join(HISTORY_FILE);
        let mut text = fs::read_to_string(&path).unwrap();
        text.push_str("{\"v\":1,\"at\":2,\"connection\":\"a\",\"sql\":\"x\",\"res\n");
        text.push_str(
            "{\"v\":2,\"at\":2,\"connection\":\"a\",\"sql\":\"x\",\"result\":\"command\"}\n",
        );
        text.push_str(
            "{\"v\":1,\"at\":2,\"connection\":\"a\",\"sql\":\"x\",\"result\":\"command\",\"new\":1}\n",
        );
        text.push_str(
            "{\"v\":1,\"at\":2,\"connection\":\"a\",\"sql\":\"x\",\"result\":\"rows\"}\n",
        );
        fs::write(&path, text).unwrap();
        log.append(&[rows(2)]).unwrap();

        assert_eq!(read_history(dir.path()).unwrap(), vec![rows(1), rows(2)]);
    }

    /// 한도를 넘으면 최근 것만 남긴다.
    #[test]
    fn trims_to_recent_entries() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = HistoryLog::new(dir.path().to_path_buf());
        let all: Vec<HistoryEntry> = (0..=i64::try_from(MAX_HISTORY_ENTRIES).unwrap())
            .map(rows)
            .collect();

        log.append(&all).unwrap();

        let kept = read_history(dir.path()).unwrap();
        assert_eq!(kept.len(), KEEP_HISTORY_ENTRIES);
        assert_eq!(kept.last(), all.last());
        // 센 줄 수를 이어 쓴다. 한도 밑이면 다시 줄이지 않는다.
        log.append(&[rows(-1)]).unwrap();
        assert_eq!(
            read_history(dir.path()).unwrap().len(),
            KEEP_HISTORY_ENTRIES + 1
        );
    }

    /// 큰 글이 많아 크기 한도를 넘어도 줄인다.
    #[test]
    fn trims_by_size() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = HistoryLog::new(dir.path().to_path_buf());
        let big = "x".repeat(MAX_SQL_BYTES);
        let all: Vec<HistoryEntry> = (0..200)
            .map(|n| HistoryEntry {
                sql: big.clone(),
                ..rows(n)
            })
            .collect();

        log.append(&all).unwrap();

        let size = fs::metadata(dir.path().join(HISTORY_DIR).join(HISTORY_FILE))
            .unwrap()
            .len();
        assert!(size <= super::MAX_HISTORY_BYTES, "{size}");
        assert_eq!(
            read_history(dir.path()).unwrap().last().map(|e| e.at_ms),
            all.last().map(|e| e.at_ms)
        );
    }

    #[test]
    fn clip_sql_cuts_at_char_boundary() {
        assert_eq!(
            HistoryEntry::clip_sql("SELECT 1"),
            ("SELECT 1".into(), false)
        );
        let long = "가".repeat(MAX_SQL_BYTES);
        let (clipped, truncated) = HistoryEntry::clip_sql(&long);
        assert!(truncated);
        assert!(clipped.len() <= MAX_SQL_BYTES);
        assert!(clipped.chars().all(|c| c == '가'));
        assert_eq!(
            HistoryEntry::clip_error(&"에".repeat(600)).chars().count(),
            500
        );
    }

    #[test]
    fn clear_removes_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = HistoryLog::new(dir.path().to_path_buf());
        log.append(&[rows(1)]).unwrap();

        log.clear().unwrap();
        log.clear().unwrap();

        assert_eq!(
            read_history(dir.path()).unwrap(),
            Vec::<HistoryEntry>::new()
        );
        log.append(&[rows(2)]).unwrap();
        assert_eq!(read_history(dir.path()).unwrap(), vec![rows(2)]);
    }

    #[test]
    fn settings_default_to_enabled_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = read_history_settings(dir.path());
        assert!(loaded.settings.enabled);
        assert!(loaded.writable);

        write_history_settings(dir.path(), HistorySettings { enabled: false }).unwrap();

        let loaded = read_history_settings(dir.path());
        assert!(!loaded.settings.enabled);
        assert!(loaded.writable);
    }

    /// 읽지 못한 설정은 꺼짐으로 보고(실패하면 꺼진 쪽), 더 높은 버전은 `enabled`만 읽는다. 둘 다 고쳐 쓰지 않는다.
    #[test]
    fn newer_or_broken_settings_are_read_only_and_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_DIR);
        fs::create_dir_all(&path).unwrap();
        for (text, enabled) in [
            ("version = 2\nenabled = true\nnew = 1\n", true),
            ("version = 2\nenabled = false\n", false),
            ("version = 2\n", false),
            ("enabled = ", false),
        ] {
            fs::write(path.join(HISTORY_SETTINGS_FILE), text).unwrap();
            let loaded = read_history_settings(dir.path());
            assert_eq!(loaded.settings.enabled, enabled, "{text}");
            assert!(!loaded.writable, "{text}");
        }
    }

    /// 줄이기는 이 빌드가 모르는 줄(더 새 앱이 쓴 줄)도 그대로 옮긴다.
    #[test]
    fn trim_keeps_unknown_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_DIR).join(HISTORY_FILE);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let newer = "{\"v\":2,\"at\":1,\"connection\":\"a\",\"sql\":\"x\",\"result\":\"command\"}";
        let mut text = String::new();
        for _ in 0..KEEP_HISTORY_ENTRIES {
            text.push_str(newer);
            text.push('\n');
        }
        fs::write(&path, text).unwrap();
        let mut log = HistoryLog::new(dir.path().to_path_buf());
        let all: Vec<HistoryEntry> = (0..i64::try_from(MAX_HISTORY_ENTRIES).unwrap())
            .map(rows)
            .collect();

        log.append(&all[..10]).unwrap();
        log.append(&all[10..]).unwrap();

        let kept = fs::read_to_string(&path).unwrap();
        assert_eq!(kept.lines().count(), KEEP_HISTORY_ENTRIES);
        assert_eq!(
            read_history(dir.path()).unwrap().len(),
            KEEP_HISTORY_ENTRIES
        );
    }

    /// 쓰다 죽어 끊긴 마지막 줄 뒤에 덧붙여도 새 줄은 깨지지 않는다.
    #[test]
    fn append_after_truncated_line_keeps_new_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_DIR).join(HISTORY_FILE);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{\"v\":1,\"at\":1,\"conn").unwrap();
        let mut log = HistoryLog::new(dir.path().to_path_buf());

        log.append(&[rows(2)]).unwrap();

        assert_eq!(read_history(dir.path()).unwrap(), vec![rows(2)]);
    }
}
