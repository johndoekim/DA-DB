//! 연결 목록 파일(`connections.toml`) 읽기와 쓰기.
//!
//! 호환 규칙: 칸을 더할 때마다 [`FORMAT_VERSION`]을 올린다. 이 앱보다 높은 버전이나 모르는 칸이 있는
//! 파일은 읽지 않는다. 옛 빌드가 모르는 칸(예: 읽기 전용 표시)을 무시하고 연결하거나, 다시 저장하며
//! 그 칸을 지우는 일을 막으려는 것이다.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::profile::ConnectionProfile;

/// 연결 목록 파일 이름.
pub const CONNECTIONS_FILE: &str = "connections.toml";
/// 이 빌드가 쓰는 파일 형식 버전.
pub const FORMAT_VERSION: u32 = 1;

/// OS 설정 폴더 아래 이 앱의 폴더 이름.
const APP_DIR: &str = "DA-DB";
/// 파일 첫 줄. 손으로 여는 사람에게 비밀번호가 여기 없다는 것을 알린다.
const NOTICE: &str = "# DA-DB 연결 목록. 비밀번호는 이 파일에 없고 OS 키체인에 있다.";

/// 연결 목록을 읽지 못했다. 이 에러가 난 파일은 덮어쓰지 않는다.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// 파일을 읽지 못했다.
    #[error("파일을 읽지 못했다: {0}")]
    Io(#[source] io::Error),
    /// TOML 문법이 틀렸다.
    #[error("TOML 문법 오류: {0}")]
    Syntax(String),
    /// 이 앱보다 새 버전의 앱이 쓴 파일이다.
    #[error("더 새 버전의 앱이 쓴 파일이다(version {found})")]
    NewerVersion {
        /// 파일의 `version`.
        found: i64,
    },
    /// 문법은 맞지만 형식이 다르다(버전 없음, 모르는 칸, 겹치는 id 등).
    #[error("형식이 맞지 않는다: {0}")]
    Format(String),
}

/// 연결 목록을 저장하지 못했다. 이전 파일은 그대로 남는다.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// 파일을 쓰지 못했다.
    #[error("파일을 쓰지 못했다: {0}")]
    Io(#[source] io::Error),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectionsFile {
    #[expect(
        dead_code,
        reason = "버전은 구조체로 읽기 전에 따로 확인한다. 모르는 칸 검사를 위해 칸만 둔다"
    )]
    version: u32,
    #[serde(default)]
    connections: Vec<ConnectionProfile>,
}

#[derive(Serialize)]
struct ConnectionsFileRef<'a> {
    version: u32,
    connections: &'a [ConnectionProfile],
}

/// OS 설정 폴더 아래 이 앱의 폴더. Windows에서는 `%APPDATA%\DA-DB`다.
#[must_use]
pub fn default_config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join(APP_DIR))
}

/// 연결 목록 파일 내용을 읽는다.
///
/// # Errors
///
/// 문법 오류, 버전이 없거나 이 앱보다 높음, 모르는 칸, 겹치는 id이면 [`LoadError`].
pub fn parse_connections(text: &str) -> Result<Vec<ConnectionProfile>, LoadError> {
    // 오류 문구는 화면에 그대로 보인다. `Display`는 틀린 줄의 원문을 함께 보여 주므로, 사용자가 칸에
    // 직접 쓴 비밀번호가 나올 수 있다. 원문 없이 설명과 줄 번호만 쓴다.
    let table: toml::Table = toml::from_str(text).map_err(|err: toml::de::Error| {
        let line = err
            .span()
            .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1);
        LoadError::Syntax(match line {
            Some(line) => format!("{}번째 줄: {}", line, err.message().trim()),
            None => err.message().trim().to_owned(),
        })
    })?;
    match table.get("version") {
        None => return Err(LoadError::Format("version이 없다".into())),
        Some(toml::Value::Integer(found)) if *found > i64::from(FORMAT_VERSION) => {
            return Err(LoadError::NewerVersion { found: *found });
        }
        Some(toml::Value::Integer(found)) if *found < 1 => {
            return Err(LoadError::Format(format!("version은 1 이상이다: {found}")));
        }
        Some(toml::Value::Integer(_)) => {}
        Some(_) => return Err(LoadError::Format("version은 정수다".into())),
    }
    check_password_fields(&table)?;
    let file: ConnectionsFile = toml::Value::Table(table)
        .try_into()
        .map_err(|err: toml::de::Error| LoadError::Format(err.to_string()))?;
    let mut seen = HashSet::new();
    if let Some(profile) = file.connections.iter().find(|p| !seen.insert(p.id)) {
        return Err(LoadError::Format(format!(
            "id {}가 두 번 나온다",
            profile.id
        )));
    }
    Ok(file.connections)
}

/// `password` 칸은 저장 방식(`"keychain"`, `"ask"`)만 받는다. 다른 값이면 그 값을 담지 않은 문구로
/// 거른다. 사용자가 비밀번호를 직접 써 넣은 경우 serde 오류("unknown variant `…`")가 그 값을 화면에
/// 보이기 때문이다.
fn check_password_fields(table: &toml::Table) -> Result<(), LoadError> {
    let Some(toml::Value::Array(connections)) = table.get("connections") else {
        return Ok(());
    };
    for (index, connection) in connections.iter().enumerate() {
        let password = connection.as_table().and_then(|c| c.get("password"));
        let valid = match password {
            None => true,
            Some(toml::Value::String(value)) => value == "keychain" || value == "ask",
            Some(_) => false,
        };
        if !valid {
            return Err(LoadError::Format(format!(
                "{}번째 연결의 password는 \"keychain\" 또는 \"ask\"만 쓴다. 비밀번호 자체는 이 파일에 두지 않는다",
                index + 1
            )));
        }
    }
    Ok(())
}

/// 연결 목록을 파일 내용으로 만든다.
///
/// # Panics
///
/// 패닉하지 않는다. 프로필은 문자열, 정수, 열거형만 담아 TOML로 바꾸는 일이 실패하지 않는다.
#[must_use]
pub fn render_connections(profiles: &[ConnectionProfile]) -> String {
    let body = toml::to_string(&ConnectionsFileRef {
        version: FORMAT_VERSION,
        connections: profiles,
    })
    .expect("연결 목록은 문자열, 정수, 열거형만 담아 늘 TOML로 바꿀 수 있다");
    format!("{NOTICE}\n{body}")
}

/// `dir`의 연결 목록을 읽는다. 파일이 없으면 빈 목록이다.
///
/// # Errors
///
/// 파일을 읽지 못하거나 [`parse_connections`]가 실패하면 [`LoadError`].
pub fn load_connections(dir: &Path) -> Result<Vec<ConnectionProfile>, LoadError> {
    match fs::read_to_string(dir.join(CONNECTIONS_FILE)) {
        Ok(text) => parse_connections(&text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(LoadError::Io(err)),
    }
}

/// `dir`에 연결 목록을 저장한다. 폴더가 없으면 만든다.
///
/// 같은 폴더의 임시 파일에 다 쓴 뒤 이름을 바꾼다. 쓰다가 실패하거나 앱이 죽어도 이전 파일이 남는다.
///
/// # Errors
///
/// 폴더를 만들거나 파일을 쓰거나 이름을 바꾸지 못하면 [`SaveError`].
pub fn save_connections(dir: &Path, profiles: &[ConnectionProfile]) -> Result<(), SaveError> {
    fs::create_dir_all(dir).map_err(SaveError::Io)?;
    let temp = temp_path(dir);
    let result = write_synced(&temp, render_connections(profiles).as_bytes())
        .and_then(|()| fs::rename(&temp, dir.join(CONNECTIONS_FILE)));
    if result.is_err() {
        // 남은 임시 파일만 치운다. 실패해도 원래 에러를 알린다.
        let _ = fs::remove_file(&temp);
    }
    result.map_err(SaveError::Io)
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// 저장할 때 먼저 쓰는 임시 파일. 앱을 둘 띄워도 겹치지 않게 프로세스 id를 붙인다.
pub(crate) fn temp_path(dir: &Path) -> PathBuf {
    dir.join(format!("{CONNECTIONS_FILE}.{}.tmp", std::process::id()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        CONNECTIONS_FILE, LoadError, load_connections, parse_connections, render_connections,
        save_connections, temp_path,
    };
    use crate::profile::{ConnectionId, ConnectionProfile, PasswordStorage};

    fn profile(id: u64, name: &str, password: PasswordStorage) -> ConnectionProfile {
        ConnectionProfile {
            id: ConnectionId(id),
            name: name.into(),
            driver: "postgres".into(),
            host: "localhost".into(),
            port: 5432,
            user: "postgres".into(),
            database: "postgres".into(),
            password,
        }
    }

    fn two_profiles() -> Vec<ConnectionProfile> {
        vec![
            profile(
                1_764_000_000_000_000_001,
                r#"운영 "PG" \ 1"#,
                PasswordStorage::Keychain,
            ),
            profile(2, "스테이징", PasswordStorage::Ask),
        ]
    }

    const ONE_PROFILE: &str = r#"version = 1

[[connections]]
id = "7"
name = "로컬 PG"
driver = "postgres"
host = "localhost"
port = 5432
user = "postgres"
database = "postgres"
password = "keychain"
"#;

    #[test]
    fn round_trip_keeps_every_field() {
        let profiles = two_profiles();

        let parsed = parse_connections(&render_connections(&profiles)).unwrap();

        assert_eq!(parsed, profiles);
    }

    #[test]
    fn rendered_file_starts_with_notice_and_version() {
        let text = render_connections(&two_profiles());

        assert_eq!(
            text.lines().next(),
            Some("# DA-DB 연결 목록. 비밀번호는 이 파일에 없고 OS 키체인에 있다.")
        );
        assert!(text.contains("version = 1"), "{text}");
        assert!(text.contains(r#"password = "keychain""#), "{text}");
        assert!(text.contains(r#"password = "ask""#), "{text}");
        assert!(text.contains(r#"id = "1764000000000000001""#), "{text}");
    }

    #[test]
    fn hand_written_file_is_read() {
        let parsed = parse_connections(ONE_PROFILE).unwrap();

        assert_eq!(
            parsed,
            vec![profile(7, "로컬 PG", PasswordStorage::Keychain)]
        );
    }

    #[test]
    fn missing_file_is_empty_list() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(load_connections(dir.path()).unwrap(), vec![]);
    }

    #[test]
    fn newer_version_is_refused() {
        let err = parse_connections("version = 2\n").unwrap_err();

        assert!(
            matches!(err, LoadError::NewerVersion { found: 2 }),
            "{err:?}"
        );
    }

    #[test]
    fn unknown_field_is_refused() {
        let text = format!("{ONE_PROFILE}read_only = true\n");

        let err = parse_connections(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
    }

    #[test]
    fn unknown_top_level_field_is_refused() {
        let text = format!("theme = \"dark\"\n{ONE_PROFILE}");

        let err = parse_connections(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
    }

    #[test]
    fn missing_or_bad_version_is_refused() {
        for text in [
            "",
            "[[connections]]\n",
            "version = \"1\"\n",
            "version = 0\n",
        ] {
            let err = parse_connections(text).unwrap_err();
            assert!(matches!(err, LoadError::Format(_)), "{text:?}: {err:?}");
        }
    }

    #[test]
    fn syntax_error_is_refused() {
        let err = parse_connections("version = 1\n[[connections]\n").unwrap_err();

        assert!(matches!(err, LoadError::Syntax(_)), "{err:?}");
    }

    #[test]
    fn duplicate_ids_are_refused() {
        let text = format!(
            "{ONE_PROFILE}{}",
            ONE_PROFILE.trim_start_matches("version = 1\n")
        );

        let err = parse_connections(&text).unwrap_err();

        assert!(matches!(err, LoadError::Format(_)), "{err:?}");
        assert!(err.to_string().contains('7'), "{err}");
    }

    #[test]
    fn save_then_load_returns_same() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("DA-DB");
        let profiles = two_profiles();

        save_connections(&dir, &profiles).unwrap();

        assert_eq!(load_connections(&dir).unwrap(), profiles);
        assert!(dir.join(CONNECTIONS_FILE).is_file());
        assert!(!temp_path(&dir).exists());
    }

    #[test]
    fn save_failure_keeps_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let first = vec![profile(1, "처음", PasswordStorage::Keychain)];
        save_connections(dir.path(), &first).unwrap();
        // 임시 파일 자리에 폴더가 있으면 임시 파일을 쓸 수 없다.
        fs::create_dir(temp_path(dir.path())).unwrap();

        let result = save_connections(dir.path(), &two_profiles());

        assert!(result.is_err());
        assert_eq!(load_connections(dir.path()).unwrap(), first);
    }

    /// 사용자가 `password` 칸에 비밀번호를 직접 쓰면 그 값이 오류 문구에 나오지 않는다. 오류 문구는
    /// 패널에 그대로 보인다.
    #[test]
    fn password_written_in_file_is_not_echoed_in_errors() {
        let cases = [
            ("s3cr3t-in-file", r#"password = "s3cr3t-in-file""#),
            ("98765432", "password = 98765432"),
            ("s3cr3t-bare", "password = s3cr3t-bare"),
            (
                "s3cr3t-in-table",
                r#"password = { value = "s3cr3t-in-table" }"#,
            ),
        ];
        for (secret, line) in cases {
            let text = ONE_PROFILE.replace(r#"password = "keychain""#, line);

            let err = parse_connections(&text).unwrap_err();

            let shown = format!("{err} {err:?}");
            assert!(!shown.contains(secret), "{line}: {shown}");
        }
    }

    /// 측정 스크립트의 예시 연결 파일이 지금 형식으로 읽힌다. 형식 버전을 올리면 이 파일도 고친다.
    #[test]
    fn measurement_fixture_is_readable() {
        let text = include_str!("../../../scripts/fixtures/measure_connections.toml");

        let profiles = parse_connections(text).unwrap();

        assert_eq!(profiles.len(), 10);
        assert!(
            profiles
                .iter()
                .all(|profile| profile.password == PasswordStorage::Ask)
        );
    }

    #[test]
    fn load_error_names_the_problem() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CONNECTIONS_FILE), "version = 9\n").unwrap();

        let err = load_connections(dir.path()).unwrap_err();

        assert!(err.to_string().contains('9'), "{err}");
    }
}
