//! 앱 설정 파일(`settings.toml`, #84).
//!
//! 묶음마다 표 하나를 둔다(`[completion]`, 형식 2의 `[export]`, 형식 3의 `[update]`, 형식 4의 `[ui]`, 형식 5의
//! `[tool_folders]`, 형식 6의 `[[snippets]]`, 형식 7의 `[shortcuts]`). 묶음을 더하면 표를 더한다. 없는 칸은 기본값이고, 기본값은
//! 설정이 생기기 전의 동작이다.
//!
//! 호환 규칙은 연결 목록과 같다. 칸을 더할 때마다 [`SETTINGS_VERSION`]을 올린다. 더 높은 버전이나 모르는 칸이 있는
//! 파일, 문법이 틀린 파일, 읽지 못한 파일은 기본값으로 쓰고 덮어쓰지 않는다([`LoadedSettings::problem`]). 옛 빌드가
//! 모르는 칸을 지우며 다시 저장하는 일을 막으려는 것이다.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use dadb_core::{CsvEncoding, CsvSeparator, ExportFormat, KeywordCaseMode, Snippet};
use serde::{Deserialize, Serialize};

use crate::workspace::replace_file;

/// 설정 파일 이름(설정 폴더 바로 아래).
pub const SETTINGS_FILE: &str = "settings.toml";
/// 이 빌드가 쓰는 설정 파일 형식 버전.
pub const SETTINGS_VERSION: u32 = 7;

/// 앱 설정.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Settings {
    /// 자동완성
    pub completion: CompletionSettings,
    /// 내보내기 창에서 마지막으로 고른 것(형식 2)
    pub export: ExportSettings,
    /// 새 버전 확인(형식 3)
    pub update: UpdateSettings,
    /// 화면 글의 언어(형식 4)
    pub language: LanguageSetting,
    /// 백업 도구가 있는 폴더 가운데 사용자가 고른 것(형식 5). 드라이버의 이름마다 하나다.
    pub tool_folders: BTreeMap<String, PathBuf>,
    /// SQL 템플릿(형식 6). `None`이면 앱의 기본 템플릿이고 파일에 적지 않는다. 모두 지웠으면 빈 목록이다.
    pub snippets: Option<Vec<Snippet>>,
    /// 사용자가 바꾼 단축키(형식 7). 명령의 이름마다 키 목록이다. 빈 목록은 키를 지운 것이고, 바꾸지 않은 명령은 없다.
    /// 앱이 모르는 이름과 읽을 수 없는 키도 그대로 두었다가 다시 적는다.
    pub shortcuts: BTreeMap<String, Vec<String>>,
}

/// 화면 글의 언어 설정(#152). 앱을 켤 때 읽어 켜져 있는 동안 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LanguageSetting {
    /// OS의 표시 언어를 따른다. 한국어가 아니면 영어다.
    #[default]
    System,
    /// 한국어
    Korean,
    /// 영어
    English,
}

/// 새 버전 확인 설정(#116).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateSettings {
    /// 앱을 켤 때 새 버전이 있는지 확인해 알린다.
    pub check: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { check: true }
    }
}

/// 내보내기 창의 처음 값(#123). 마지막으로 고른 것이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExportSettings {
    /// 파일 형식
    pub format: ExportFormat,
    /// CSV의 칸 나누는 글자
    pub separator: CsvSeparator,
    /// CSV의 인코딩
    pub encoding: CsvEncoding,
}

/// 자동완성 설정. 기본값은 설정이 생기기 전의 동작이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "켜고 끄는 설정 항목이다. 파일에도 true·false로 쓴다"
)]
pub struct CompletionSettings {
    /// 글자를 칠 때 메뉴를 저절로 띄운다. 끄면 Ctrl+Space로만 띄운다.
    pub auto_popup: bool,
    /// Ctrl+Space에서 후보가 하나면 메뉴 없이 바로 넣는다.
    pub single_insert: bool,
    /// 키워드(내장 함수·타입 포함)를 넣을 대소문자
    pub keyword_case: KeywordCaseMode,
    /// `FROM`·`JOIN` 관계를 넣을 때 별칭을 붙인다.
    pub table_alias: bool,
    /// 넣은 이름·키워드 뒤에 공백을 붙인다(커서 뒤가 공백·닫는 글자가 아닐 때).
    pub space_after: bool,
    /// 함수·타입 후보를 낸다. 끄면 함수를 내지 않고 타입 자리는 그 밖 자리로 본다.
    pub functions: bool,
}

impl Default for CompletionSettings {
    fn default() -> Self {
        Self {
            auto_popup: true,
            single_insert: true,
            keyword_case: KeywordCaseMode::Auto,
            table_alias: true,
            space_after: true,
            functions: true,
        }
    }
}

/// 설정 파일을 쓰지 않는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsProblem {
    /// 더 새 버전의 앱이 쓴 파일이다.
    NewerVersion {
        /// 파일의 `version`
        found: i64,
    },
    /// 문법이 틀렸거나 모르는 칸·값이 있다.
    Invalid,
    /// 파일을 읽지 못했다(권한 등).
    Unreadable,
}

/// 읽은 설정.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoadedSettings {
    /// 쓸 설정. 문제가 있으면 기본값이다.
    pub settings: Settings,
    /// 파일을 쓰지 않는 까닭. 없으면 이 빌드가 고쳐 써도 된다.
    pub problem: Option<SettingsProblem>,
}

impl LoadedSettings {
    /// 이 빌드가 파일을 고쳐 써도 되는지.
    #[must_use]
    pub fn writable(&self) -> bool {
        self.problem.is_none()
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SettingsFile {
    version: u32,
    #[serde(default)]
    completion: CompletionFile,
    /// 형식 1에는 없다.
    export: Option<ExportFile>,
    /// 형식 2까지는 없다.
    update: Option<UpdateFile>,
    /// 형식 3까지는 없다.
    ui: Option<UiFile>,
    /// 형식 4까지는 없다.
    tool_folders: Option<BTreeMap<String, PathBuf>>,
    /// 형식 5까지는 없다.
    #[serde(skip_serializing_if = "Option::is_none")]
    snippets: Option<Vec<SnippetFile>>,
    /// 형식 6까지는 없다.
    #[serde(skip_serializing_if = "Option::is_none")]
    shortcuts: Option<BTreeMap<String, Vec<String>>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SnippetFile {
    name: Box<str>,
    #[serde(default)]
    about: Box<str>,
    body: Box<str>,
}

impl From<Snippet> for SnippetFile {
    fn from(snippet: Snippet) -> Self {
        let Snippet { name, about, body } = snippet;
        Self { name, about, body }
    }
}

impl From<SnippetFile> for Snippet {
    fn from(file: SnippetFile) -> Self {
        let SnippetFile { name, about, body } = file;
        Self { name, about, body }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct UiFile {
    language: LanguageFile,
}

#[derive(Default, Deserialize, Serialize)]
enum LanguageFile {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "ko")]
    Korean,
    #[serde(rename = "en")]
    English,
}

impl From<LanguageSetting> for LanguageFile {
    fn from(setting: LanguageSetting) -> Self {
        match setting {
            LanguageSetting::System => Self::System,
            LanguageSetting::Korean => Self::Korean,
            LanguageSetting::English => Self::English,
        }
    }
}

impl From<LanguageFile> for LanguageSetting {
    fn from(file: LanguageFile) -> Self {
        match file {
            LanguageFile::System => Self::System,
            LanguageFile::Korean => Self::Korean,
            LanguageFile::English => Self::English,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct UpdateFile {
    check: bool,
}

impl Default for UpdateFile {
    fn default() -> Self {
        UpdateSettings::default().into()
    }
}

impl From<UpdateSettings> for UpdateFile {
    fn from(settings: UpdateSettings) -> Self {
        Self {
            check: settings.check,
        }
    }
}

impl From<UpdateFile> for UpdateSettings {
    fn from(file: UpdateFile) -> Self {
        Self { check: file.check }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ExportFile {
    format: ExportFormatFile,
    separator: CsvSeparatorFile,
    encoding: CsvEncodingFile,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum ExportFormatFile {
    #[default]
    Csv,
    Json,
    Sql,
    Xlsx,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum CsvSeparatorFile {
    #[default]
    Comma,
    Semicolon,
    Tab,
    Pipe,
}

#[derive(Default, Deserialize, Serialize)]
enum CsvEncodingFile {
    #[default]
    #[serde(rename = "utf-8-bom")]
    Utf8Bom,
    #[serde(rename = "utf-8")]
    Utf8,
    #[serde(rename = "cp949")]
    Cp949,
}

impl From<ExportSettings> for ExportFile {
    fn from(settings: ExportSettings) -> Self {
        Self {
            format: match settings.format {
                ExportFormat::Csv => ExportFormatFile::Csv,
                ExportFormat::Json => ExportFormatFile::Json,
                ExportFormat::Sql => ExportFormatFile::Sql,
                ExportFormat::Xlsx => ExportFormatFile::Xlsx,
            },
            separator: match settings.separator {
                CsvSeparator::Comma => CsvSeparatorFile::Comma,
                CsvSeparator::Semicolon => CsvSeparatorFile::Semicolon,
                CsvSeparator::Tab => CsvSeparatorFile::Tab,
                CsvSeparator::Pipe => CsvSeparatorFile::Pipe,
            },
            encoding: match settings.encoding {
                CsvEncoding::Utf8Bom => CsvEncodingFile::Utf8Bom,
                CsvEncoding::Utf8 => CsvEncodingFile::Utf8,
                CsvEncoding::Cp949 => CsvEncodingFile::Cp949,
            },
        }
    }
}

impl From<ExportFile> for ExportSettings {
    fn from(file: ExportFile) -> Self {
        Self {
            format: match file.format {
                ExportFormatFile::Csv => ExportFormat::Csv,
                ExportFormatFile::Json => ExportFormat::Json,
                ExportFormatFile::Sql => ExportFormat::Sql,
                ExportFormatFile::Xlsx => ExportFormat::Xlsx,
            },
            separator: match file.separator {
                CsvSeparatorFile::Comma => CsvSeparator::Comma,
                CsvSeparatorFile::Semicolon => CsvSeparator::Semicolon,
                CsvSeparatorFile::Tab => CsvSeparator::Tab,
                CsvSeparatorFile::Pipe => CsvSeparator::Pipe,
            },
            encoding: match file.encoding {
                CsvEncodingFile::Utf8Bom => CsvEncoding::Utf8Bom,
                CsvEncodingFile::Utf8 => CsvEncoding::Utf8,
                CsvEncodingFile::Cp949 => CsvEncoding::Cp949,
            },
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "파일의 [completion] 표다. 켜고 끄는 항목을 true·false로 쓴다"
)]
struct CompletionFile {
    auto_popup: bool,
    single_insert: bool,
    keyword_case: KeywordCaseFile,
    table_alias: bool,
    space_after: bool,
    functions: bool,
}

impl Default for CompletionFile {
    fn default() -> Self {
        CompletionSettings::default().into()
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum KeywordCaseFile {
    Auto,
    Upper,
    Lower,
}

impl From<CompletionSettings> for CompletionFile {
    fn from(settings: CompletionSettings) -> Self {
        Self {
            auto_popup: settings.auto_popup,
            single_insert: settings.single_insert,
            keyword_case: match settings.keyword_case {
                KeywordCaseMode::Auto => KeywordCaseFile::Auto,
                KeywordCaseMode::Upper => KeywordCaseFile::Upper,
                KeywordCaseMode::Lower => KeywordCaseFile::Lower,
            },
            table_alias: settings.table_alias,
            space_after: settings.space_after,
            functions: settings.functions,
        }
    }
}

impl From<CompletionFile> for CompletionSettings {
    fn from(file: CompletionFile) -> Self {
        Self {
            auto_popup: file.auto_popup,
            single_insert: file.single_insert,
            keyword_case: match file.keyword_case {
                KeywordCaseFile::Auto => KeywordCaseMode::Auto,
                KeywordCaseFile::Upper => KeywordCaseMode::Upper,
                KeywordCaseFile::Lower => KeywordCaseMode::Lower,
            },
            table_alias: file.table_alias,
            space_after: file.space_after,
            functions: file.functions,
        }
    }
}

/// 설정 파일 글을 읽는다. 버전을 먼저 본다. 더 높은 버전은 모르는 칸이 있어도 그 까닭으로 알린다.
fn parse_settings(text: &str) -> Result<Settings, SettingsProblem> {
    let table: toml::Table = toml::from_str(text).map_err(|_| SettingsProblem::Invalid)?;
    let version = match table.get("version") {
        Some(toml::Value::Integer(found)) if *found > i64::from(SETTINGS_VERSION) => {
            return Err(SettingsProblem::NewerVersion { found: *found });
        }
        Some(toml::Value::Integer(found)) if *found >= 1 => *found,
        _ => return Err(SettingsProblem::Invalid),
    };
    let file: SettingsFile = toml::from_str(text).map_err(|_| SettingsProblem::Invalid)?;
    if (version < 2 && file.export.is_some())
        || (version < 3 && file.update.is_some())
        || (version < 4 && file.ui.is_some())
        || (version < 5 && file.tool_folders.is_some())
        || (version < 6 && file.snippets.is_some())
        || (version < 7 && file.shortcuts.is_some())
    {
        return Err(SettingsProblem::Invalid);
    }
    Ok(Settings {
        completion: file.completion.into(),
        export: file.export.unwrap_or_default().into(),
        update: file.update.unwrap_or_default().into(),
        language: file.ui.unwrap_or_default().language.into(),
        tool_folders: file.tool_folders.unwrap_or_default(),
        snippets: file
            .snippets
            .map(|snippets| snippets.into_iter().map(Snippet::from).collect()),
        shortcuts: file.shortcuts.unwrap_or_default(),
    })
}

/// `config_dir`의 설정 파일을 읽는다. 없으면 기본값이다(고쳐 써도 된다).
#[must_use]
pub fn read_settings(config_dir: &Path) -> LoadedSettings {
    let text = match fs::read_to_string(config_dir.join(SETTINGS_FILE)) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return LoadedSettings::default(),
        Err(_) => {
            return LoadedSettings {
                settings: Settings::default(),
                problem: Some(SettingsProblem::Unreadable),
            };
        }
    };
    match parse_settings(&text) {
        Ok(settings) => LoadedSettings {
            settings,
            problem: None,
        },
        Err(problem) => LoadedSettings {
            settings: Settings::default(),
            problem: Some(problem),
        },
    }
}

/// `config_dir`에 설정 파일을 쓴다(임시 파일에 쓰고 이름 바꾸기). 모든 칸을 쓴다.
///
/// # Errors
///
/// 폴더를 만들거나 파일을 쓰지 못하면 그 에러.
pub fn write_settings(config_dir: &Path, settings: &Settings) -> io::Result<()> {
    fs::create_dir_all(config_dir)?;
    let text = toml::to_string(&SettingsFile {
        version: SETTINGS_VERSION,
        completion: settings.completion.into(),
        export: Some(settings.export.into()),
        update: Some(settings.update.into()),
        ui: Some(UiFile {
            language: settings.language.into(),
        }),
        tool_folders: Some(settings.tool_folders.clone()),
        snippets: settings
            .snippets
            .as_ref()
            .map(|snippets| snippets.iter().cloned().map(SnippetFile::from).collect()),
        shortcuts: (!settings.shortcuts.is_empty()).then(|| settings.shortcuts.clone()),
    })
    .map_err(io::Error::other)?;
    replace_file(&config_dir.join(SETTINGS_FILE), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use dadb_core::{CsvEncoding, CsvSeparator, ExportFormat, KeywordCaseMode, Snippet};

    use super::{
        CompletionSettings, ExportSettings, LanguageSetting, LoadedSettings, SETTINGS_FILE,
        Settings, SettingsProblem, UpdateSettings, read_settings, write_settings,
    };

    fn changed() -> Settings {
        Settings {
            completion: CompletionSettings {
                auto_popup: false,
                single_insert: false,
                keyword_case: KeywordCaseMode::Lower,
                table_alias: false,
                space_after: false,
                functions: false,
            },
            export: ExportSettings {
                format: ExportFormat::Xlsx,
                separator: CsvSeparator::Semicolon,
                encoding: CsvEncoding::Cp949,
            },
            update: UpdateSettings { check: false },
            language: LanguageSetting::English,
            tool_folders: [
                ("mysql".to_owned(), PathBuf::from(r"D:\도구\MySQL 8.4\bin")),
                ("postgres".to_owned(), PathBuf::from("/opt/pg/bin")),
            ]
            .into(),
            snippets: Some(vec![
                snippet("sf", "모든 열", "SELECT *\nFROM ${테이블};"),
                snippet("quote", "", "SELECT '''\"\"\"\\n\t'"),
            ]),
            shortcuts: [
                ("sql.run".to_owned(), vec!["ctrl-r".to_owned()]),
                ("tab.close".to_owned(), Vec::new()),
            ]
            .into(),
        }
    }

    fn snippet(name: &str, about: &str, body: &str) -> Snippet {
        Snippet {
            name: name.into(),
            about: about.into(),
            body: body.into(),
        }
    }

    #[test]
    fn missing_file_gives_writable_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = read_settings(dir.path());
        assert_eq!(loaded, LoadedSettings::default());
        assert!(loaded.writable());
        let defaults = loaded.settings.completion;
        assert!(defaults.auto_popup && defaults.single_insert);
        assert!(defaults.table_alias && defaults.space_after && defaults.functions);
        assert_eq!(defaults.keyword_case, KeywordCaseMode::Auto);
    }

    #[test]
    fn written_settings_read_back() {
        let dir = tempfile::tempdir().unwrap();
        write_settings(dir.path(), &changed()).unwrap();
        let loaded = read_settings(dir.path());
        assert_eq!(loaded.settings, changed());
        assert!(loaded.writable());
        let text = fs::read_to_string(dir.path().join(SETTINGS_FILE)).unwrap();
        assert!(text.starts_with("version = 7\n"), "{text}");
        assert!(text.contains("keyword_case = \"lower\""), "{text}");

        write_settings(dir.path(), &Settings::default()).unwrap();
        assert_eq!(read_settings(dir.path()).settings, Settings::default());
    }

    /// 없는 칸과 없는 표는 기본값이다.
    #[test]
    fn missing_fields_take_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        fs::write(&path, "version = 1\n").unwrap();
        assert_eq!(read_settings(dir.path()), LoadedSettings::default());

        fs::write(
            &path,
            "version = 1\n[completion]\nauto_popup = false\nkeyword_case = \"upper\"\n",
        )
        .unwrap();
        let loaded = read_settings(dir.path());
        assert!(loaded.writable());
        assert_eq!(
            loaded.settings.completion,
            CompletionSettings {
                auto_popup: false,
                keyword_case: KeywordCaseMode::Upper,
                ..CompletionSettings::default()
            }
        );
    }

    /// 고를 수 있는 값은 모두 파일을 오가도 그대로다.
    #[test]
    fn every_export_choice_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let formats = ExportFormat::ALL.map(|format| ExportSettings {
            format,
            ..ExportSettings::default()
        });
        let separators = CsvSeparator::ALL.map(|separator| ExportSettings {
            separator,
            ..ExportSettings::default()
        });
        let encodings = CsvEncoding::ALL.map(|encoding| ExportSettings {
            encoding,
            ..ExportSettings::default()
        });
        for export in formats.into_iter().chain(separators).chain(encodings) {
            let settings = Settings {
                export,
                ..Settings::default()
            };
            write_settings(dir.path(), &settings).unwrap();
            assert_eq!(read_settings(dir.path()).settings, settings);
        }
    }

    /// 언어는 모두 파일을 오가도 그대로고, 형식 3 파일은 OS를 따른다.
    #[test]
    fn language_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        for (language, written) in [
            (LanguageSetting::System, "system"),
            (LanguageSetting::Korean, "ko"),
            (LanguageSetting::English, "en"),
        ] {
            let settings = Settings {
                language,
                ..Settings::default()
            };
            write_settings(dir.path(), &settings).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            assert!(
                text.contains(&format!("language = \"{written}\"")),
                "{text}"
            );
            assert_eq!(read_settings(dir.path()).settings, settings);
        }

        fs::write(&path, "version = 3\n[update]\ncheck = false\n").unwrap();
        let loaded = read_settings(dir.path());
        assert!(loaded.writable());
        assert!(!loaded.settings.update.check);
        assert_eq!(loaded.settings.language, LanguageSetting::System);
    }

    /// 고치지 않은 템플릿은 적지 않고, 모두 지운 것은 다시 읽어도 빈 목록이다.
    #[test]
    fn default_snippets_are_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        write_settings(dir.path(), &Settings::default()).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("snippets"), "{text}");

        let none = Settings {
            snippets: Some(Vec::new()),
            ..Settings::default()
        };
        write_settings(dir.path(), &none).unwrap();
        assert_eq!(read_settings(dir.path()).settings, none);

        // 손으로 쓴 파일. 설명은 없어도 된다.
        fs::write(
            &path,
            "version = 6\n[[snippets]]\nname = \"a\"\nbody = \"b\"\n",
        )
        .unwrap();
        assert_eq!(
            read_settings(dir.path()).settings.snippets,
            Some(vec![snippet("a", "", "b")])
        );
        fs::write(&path, "version = 5\n[tool_folders]\nmysql = \"/opt\"\n").unwrap();
        let old = read_settings(dir.path());
        assert!(old.writable());
        assert_eq!(old.settings.snippets, None);
    }

    /// 바꾸지 않았으면 적지 않는다. 이 빌드가 모르는 이름과 키도 다시 적을 때 남는다. 형식 6은 앞의 값을 지킨다.
    #[test]
    fn shortcuts_keep_what_this_build_does_not_know() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        write_settings(dir.path(), &Settings::default()).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("shortcuts"), "{text}");

        fs::write(
            &path,
            "version = 7\n[shortcuts]\n\"later.thing\" = [\"hyper-q\"]\n\"tab.close\" = []\n",
        )
        .unwrap();
        let loaded = read_settings(dir.path());
        assert!(loaded.writable());
        write_settings(dir.path(), &loaded.settings).unwrap();
        let again = read_settings(dir.path()).settings;
        assert_eq!(again.shortcuts["later.thing"], ["hyper-q"]);
        assert_eq!(again.shortcuts["tab.close"].len(), 0);

        fs::write(&path, "version = 6\n[ui]\nlanguage = \"en\"\n").unwrap();
        let old = read_settings(dir.path());
        assert!(old.writable());
        assert_eq!(old.settings.language, LanguageSetting::English);
        assert_eq!(old.settings.shortcuts.len(), 0);
    }

    /// 형식 4는 앞의 값을 지키고 백업 도구의 폴더는 비어 있다.
    #[test]
    fn version_4_file_keeps_values() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(SETTINGS_FILE),
            "version = 4\n[ui]\nlanguage = \"en\"\n",
        )
        .unwrap();

        let loaded = read_settings(dir.path());

        assert!(loaded.writable());
        assert_eq!(loaded.settings.language, LanguageSetting::English);
        assert_eq!(loaded.settings.tool_folders.len(), 0);
    }

    /// 형식 2는 앞의 값을 지키고 새 버전 확인은 처음 값(켬)이다.
    #[test]
    fn version_2_file_keeps_values() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(SETTINGS_FILE),
            "version = 2\n[completion]\nauto_popup = false\n[export]\nformat = \"json\"\n",
        )
        .unwrap();

        let loaded = read_settings(dir.path());

        assert!(loaded.writable());
        assert!(!loaded.settings.completion.auto_popup);
        assert_eq!(loaded.settings.export.format, ExportFormat::Json);
        assert!(loaded.settings.update.check);
    }

    /// 형식 1은 자동완성 값을 지키고 내보내기는 처음 값이다.
    #[test]
    fn version_1_file_keeps_completion() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(SETTINGS_FILE),
            "version = 1\n[completion]\nauto_popup = false\n",
        )
        .unwrap();

        let loaded = read_settings(dir.path());

        assert!(loaded.writable());
        assert!(!loaded.settings.completion.auto_popup);
        assert_eq!(loaded.settings.export, ExportSettings::default());
    }

    /// 더 높은 버전, 모르는 칸·값, 틀린 문법, 버전 없음은 기본값으로 쓰고 덮어쓰지 않는다.
    #[test]
    fn unknown_files_are_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        let cases = [
            (
                "version = 8\n[completion]\nauto_popup = false\nnew_thing = 1\n",
                SettingsProblem::NewerVersion { found: 8 },
            ),
            (
                "version = 5\n[[snippets]]\nname = \"a\"\nbody = \"b\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 6\n[[snippets]]\nname = \"a\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 6\n[shortcuts]\n\"sql.run\" = [\"ctrl-r\"]\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 7\n[shortcuts]\n\"sql.run\" = \"ctrl-r\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 1\n[export]\nformat = \"csv\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 2\n[export]\nformat = \"pdf\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 2\n[update]\ncheck = true\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 3\n[update]\ncheck = \"no\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 3\n[ui]\nlanguage = \"en\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 4\n[ui]\nlanguage = \"fr\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 4\n[tool_folders]\nmysql = \"/opt/mysql\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 5\n[tool_folders]\nmysql = 1\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 1\n[completion]\nauto_popup = false\nnew_thing = 1\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 1\n[theme]\ndark = true\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 1\n[completion]\nkeyword_case = \"title\"\n",
                SettingsProblem::Invalid,
            ),
            (
                "version = 1\n[completion]\nauto_popup = \"no\"\n",
                SettingsProblem::Invalid,
            ),
            ("version = 1\n[completion\n", SettingsProblem::Invalid),
            (
                "[completion]\nauto_popup = false\n",
                SettingsProblem::Invalid,
            ),
            ("version = 0\n", SettingsProblem::Invalid),
        ];
        for (text, problem) in cases {
            fs::write(&path, text).unwrap();
            let loaded = read_settings(dir.path());
            assert_eq!(loaded.problem, Some(problem), "{text}");
            assert!(!loaded.writable(), "{text}");
            assert_eq!(loaded.settings, Settings::default(), "{text}");
        }
    }

    /// 읽지 못한 파일(여기서는 같은 이름의 폴더)도 기본값으로 쓰고 덮어쓰지 않는다.
    #[test]
    fn unreadable_file_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(SETTINGS_FILE)).unwrap();
        let loaded = read_settings(dir.path());
        assert_eq!(loaded.problem, Some(SettingsProblem::Unreadable));
        assert_eq!(loaded.settings, Settings::default());
    }
}
