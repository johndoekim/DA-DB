//! 저장한 작업 파일(`tasks.toml`, #179).
//!
//! 이름 붙여 두고 다시 실행하는 스크립트, 내보내기, CSV 가져오기, 백업이다. 켤 때는 읽지 않고, 목록을 열거나 작업을 저장할 때
//! 읽는다. 고칠 때는 쓰기 바로 전에 다시 읽어 하나만 바꾼다([`change_tasks`]). 창을 둘 띄워도 다른 창이 저장한 작업이
//! 없어지지 않는다.
//!
//! 비밀번호를 담지 않는다. 연결은 번호로만 가리키고, SQL에 비밀번호가 있는지는 앱이 저장하기 전에 본다
//! (`dadb_core::mask_secrets`).
//!
//! 호환 규칙은 설정 파일과 같다. 칸을 더하면 [`TASKS_VERSION`]을 올린다. 더 높은 버전, 모르는 칸이나 값, 깨진 파일, 읽지 못한
//! 파일은 쓰지 않고 덮지 않는다.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use dadb_core::{
    BackupContent, BackupFormat, BackupOption, BackupScope, CsvEncoding, CsvSeparator, EmptyFields,
    ExportFormat, FileEncoding, FirstLine, tr_format,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::profile::{ConnectionId, unique_nanos};
use crate::settings::SettingsProblem;
use crate::workspace::replace_file;

/// 저장한 작업 파일 이름(설정 폴더 바로 아래).
pub const TASKS_FILE: &str = "tasks.toml";
/// 이 빌드가 쓰는 작업 파일 형식 버전.
pub const TASKS_VERSION: u32 = 1;

/// 저장한 작업의 번호. 이름을 바꿔도 바뀌지 않는다. 파일에는 10진 문자열로 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TaskId(pub u64);

impl TaskId {
    /// `now`의 epoch 나노초로 만든다.
    #[must_use]
    pub fn new(now: SystemTime) -> Self {
        Self(unique_nanos(&[], now))
    }
}

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for TaskId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TaskId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse::<u64>().map(Self).map_err(|_| {
            serde::de::Error::custom(tr_format!(
                "id는 10진 숫자 문자열이어야 합니다: {text:?}",
                "An id must be a string of decimal digits: {text:?}"
            ))
        })
    }
}

/// 저장한 작업 하나.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTask {
    /// 번호
    pub id: TaskId,
    /// 이름
    pub name: String,
    /// 실행할 연결
    pub place: TaskPlace,
    /// 할 일
    pub job: TaskJob,
}

/// 작업을 실행할 연결.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TaskPlace {
    /// 저장된 연결
    pub connection: ConnectionId,
    /// 저장할 때의 연결 이름. 연결이 지워졌을 때만 보인다.
    pub name: String,
    /// 연결 설정과 다른 DB면 그 이름(#161)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
}

/// 작업이 할 일.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TaskJob {
    /// SQL을 실행한다.
    Script(ScriptTask),
    /// 문장의 결과를 파일로 내보낸다.
    Export(ExportTask),
    /// CSV 파일을 테이블에 넣는다.
    ImportCsv(ImportTask),
    /// 백업한다.
    Backup(BackupTask),
}

/// 실행할 스크립트.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptTask {
    /// 실행할 SQL. 문장이 여럿일 수 있다.
    pub sql: String,
}

/// 내보낼 것.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExportTask {
    /// 결과를 낼 문장
    pub sql: String,
    /// 파일 형식
    #[serde(with = "ExportFormatText")]
    pub format: ExportFormat,
    /// CSV 구분자
    #[serde(with = "CsvSeparatorText")]
    pub separator: CsvSeparator,
    /// CSV 인코딩
    #[serde(with = "CsvEncodingText")]
    pub encoding: CsvEncoding,
    /// SQL `INSERT`의 테이블 이름
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub table: String,
    /// 만들 파일
    pub output: OutputFile,
}

/// 넣을 CSV 파일과 넣을 곳.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImportTask {
    /// 읽을 파일
    pub file: PathBuf,
    /// 넣을 테이블의 스키마
    pub schema: String,
    /// 넣을 테이블
    pub relation: String,
    /// 파일의 인코딩
    #[serde(with = "FileEncodingText")]
    pub encoding: FileEncoding,
    /// 칸의 구분자
    #[serde(with = "CsvSeparatorText")]
    pub separator: CsvSeparator,
    /// 첫 줄이 머리글인지
    #[serde(with = "FirstLineText")]
    pub first_line: FirstLine,
    /// 빈 칸을 무엇으로 넣을지
    #[serde(with = "EmptyFieldsText")]
    pub empty: EmptyFields,
    /// NULL로 읽을 글
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub null_text: String,
    /// 값을 넣을 열과 이은 칸
    #[serde(default)]
    pub fields: Vec<SavedField>,
}

/// 테이블의 열에 이은 파일의 칸.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedField {
    /// 테이블의 열
    pub column: String,
    /// 파일의 칸(0부터)
    pub field: usize,
    /// 그 칸의 머리글. 파일에 머리글이 없으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
}

/// 백업할 것.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BackupTask {
    /// 파일의 형식
    #[serde(with = "BackupFormatText")]
    pub format: BackupFormat,
    /// 담을 것
    #[serde(with = "BackupContentText")]
    pub content: BackupContent,
    /// 켠 선택
    #[serde(default)]
    pub options: Vec<SavedOption>,
    /// 대상
    #[serde(with = "BackupScopeText")]
    pub scope: BackupScope,
    /// 만들 파일
    pub output: OutputFile,
}

/// 켠 선택 하나. 파일에는 이름만 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct SavedOption(#[serde(with = "BackupOptionText")] pub BackupOption);

/// 다시 실행할 때마다 만들 파일.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutputFile {
    /// 폴더
    pub folder: PathBuf,
    /// 확장자를 뺀 이름
    pub name: String,
    /// 이름을 짓는 방법
    pub naming: FileNaming,
}

/// 파일 이름을 짓는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileNaming {
    /// 이름 뒤에 날짜와 시각을 붙여 늘 새 파일을 만든다.
    #[default]
    Dated,
    /// 같은 파일에 덮어쓴다.
    Same,
}

impl FileNaming {
    /// 고르는 창의 순서.
    pub const ALL: [Self; 2] = [Self::Dated, Self::Same];
}

impl OutputFile {
    /// 만들 파일의 경로. `stamp`는 실행한 때의 날짜와 시각이다.
    #[must_use]
    pub fn path(&self, stamp: impl fmt::Display, extension: &str) -> PathBuf {
        let name = &self.name;
        self.folder.join(match self.naming {
            FileNaming::Dated => format!("{name}_{stamp}.{extension}"),
            FileNaming::Same => format!("{name}.{extension}"),
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "ExportFormat", rename_all = "kebab-case")]
enum ExportFormatText {
    Csv,
    Json,
    Sql,
    Xlsx,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "CsvSeparator", rename_all = "kebab-case")]
enum CsvSeparatorText {
    Comma,
    Semicolon,
    Tab,
    Pipe,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "CsvEncoding")]
enum CsvEncodingText {
    #[serde(rename = "utf-8-bom")]
    Utf8Bom,
    #[serde(rename = "utf-8")]
    Utf8,
    #[serde(rename = "cp949")]
    Cp949,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "FileEncoding")]
enum FileEncodingText {
    #[serde(rename = "utf-8")]
    Utf8,
    #[serde(rename = "cp949")]
    Cp949,
    #[serde(rename = "utf-16-le")]
    Utf16Le,
    #[serde(rename = "utf-16-be")]
    Utf16Be,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "FirstLine", rename_all = "kebab-case")]
enum FirstLineText {
    Header,
    Data,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "EmptyFields", rename_all = "kebab-case")]
enum EmptyFieldsText {
    NullUnlessQuoted,
    Null,
    Text,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "BackupFormat", rename_all = "kebab-case")]
enum BackupFormatText {
    Archive,
    Sql,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "BackupContent", rename_all = "kebab-case")]
enum BackupContentText {
    All,
    Structure,
    Data,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "BackupOption", rename_all = "kebab-case")]
enum BackupOptionText {
    DropFirst,
    NoOwnership,
    Programs,
    SkipErrors,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "BackupScope", rename_all = "kebab-case", deny_unknown_fields)]
enum BackupScopeText {
    Database,
    Schema(String),
    Relation { schema: String, name: String },
}

/// 읽은 작업들.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoadedTasks {
    /// 저장한 순서의 작업. 문제가 있으면 비었다.
    pub tasks: Vec<SavedTask>,
    /// 파일을 쓰지 않는 이유. 없으면 이 빌드가 고쳐 써도 된다.
    pub problem: Option<SettingsProblem>,
}

/// 작업 파일을 고치는 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskChange {
    /// 번호가 같은 작업을 바꾸고, 없으면 끝에 더한다.
    Put(Box<SavedTask>),
    /// 지운다. 없으면 그대로 둔다.
    Remove(TaskId),
}

/// 작업 파일을 고치지 못한 이유.
#[derive(Debug, Error)]
pub enum TasksError {
    /// 이 빌드가 고쳐 쓰면 안 되는 파일이다.
    #[error("the tasks file is kept as it is: {0:?}")]
    Kept(SettingsProblem),
    /// 쓰지 못했다.
    #[error(transparent)]
    Write(#[from] io::Error),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TasksFileIn {
    #[serde(rename = "version")]
    _version: u32,
    #[serde(default)]
    tasks: Vec<SavedTask>,
}

#[derive(Serialize)]
struct TasksFileOut<'a> {
    version: u32,
    tasks: &'a [SavedTask],
}

fn parse_tasks(text: &str) -> Result<Vec<SavedTask>, SettingsProblem> {
    let table: toml::Table = toml::from_str(text).map_err(|_| SettingsProblem::Invalid)?;
    match table.get("version") {
        Some(toml::Value::Integer(found)) if *found > i64::from(TASKS_VERSION) => {
            return Err(SettingsProblem::NewerVersion { found: *found });
        }
        Some(toml::Value::Integer(found)) if *found >= 1 => {}
        _ => return Err(SettingsProblem::Invalid),
    }
    toml::from_str::<TasksFileIn>(text)
        .map(|file| file.tasks)
        .map_err(|_| SettingsProblem::Invalid)
}

/// `config_dir`의 작업 파일을 읽는다. 없으면 빈 목록이다.
#[must_use]
pub fn read_tasks(config_dir: &Path) -> LoadedTasks {
    let read = match fs::read_to_string(config_dir.join(TASKS_FILE)) {
        Ok(text) => parse_tasks(&text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => Err(SettingsProblem::Unreadable),
    };
    match read {
        Ok(tasks) => LoadedTasks {
            tasks,
            problem: None,
        },
        Err(problem) => LoadedTasks {
            tasks: Vec::new(),
            problem: Some(problem),
        },
    }
}

/// `config_dir`의 작업 파일을 다시 읽어 `change`만 고쳐 쓰고(임시 파일에 쓰고 이름 바꾸기), 고친 목록을 준다.
///
/// # Errors
///
/// 이 빌드가 쓰면 안 되는 파일이거나 쓰지 못하면 그 이유다. 파일은 그대로다.
pub fn change_tasks(config_dir: &Path, change: TaskChange) -> Result<Vec<SavedTask>, TasksError> {
    let LoadedTasks { mut tasks, problem } = read_tasks(config_dir);
    if let Some(problem) = problem {
        return Err(TasksError::Kept(problem));
    }
    match change {
        TaskChange::Put(task) => match tasks.iter_mut().find(|known| known.id == task.id) {
            Some(known) => *known = *task,
            None => tasks.push(*task),
        },
        TaskChange::Remove(id) => tasks.retain(|task| task.id != id),
    }
    fs::create_dir_all(config_dir)?;
    let text = toml::to_string(&TasksFileOut {
        version: TASKS_VERSION,
        tasks: &tasks,
    })
    .map_err(io::Error::other)?;
    replace_file(&config_dir.join(TASKS_FILE), text.as_bytes())?;
    Ok(tasks)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use dadb_core::{
        BackupContent, BackupFormat, BackupOption, BackupScope, CsvEncoding, CsvSeparator,
        EmptyFields, ExportFormat, FileEncoding, FirstLine,
    };

    use super::{
        BackupTask, ExportTask, FileNaming, ImportTask, LoadedTasks, OutputFile, SavedField,
        SavedOption, SavedTask, ScriptTask, TASKS_FILE, TaskChange, TaskId, TaskJob, TaskPlace,
        TasksError, change_tasks, read_tasks,
    };
    use crate::profile::ConnectionId;
    use crate::settings::SettingsProblem;

    fn task(id: u64, database: Option<&str>, job: TaskJob) -> SavedTask {
        SavedTask {
            id: TaskId(id),
            name: format!("작업 \"{id}\""),
            place: TaskPlace {
                connection: ConnectionId(u64::MAX),
                name: "운영 PG".into(),
                database: database.map(str::to_owned),
            },
            job,
        }
    }

    fn script(id: u64, sql: &str) -> SavedTask {
        task(id, None, TaskJob::Script(ScriptTask { sql: sql.into() }))
    }

    fn output(naming: FileNaming) -> OutputFile {
        OutputFile {
            folder: PathBuf::from(r"D:\내보내기\월말"),
            name: "주문".into(),
            naming,
        }
    }

    fn backup(id: u64, scope: BackupScope, options: &[BackupOption]) -> SavedTask {
        let job = TaskJob::Backup(BackupTask {
            format: BackupFormat::Archive,
            content: BackupContent::Structure,
            options: options.iter().copied().map(SavedOption).collect(),
            scope,
            output: output(FileNaming::Same),
        });
        task(id, None, job)
    }

    /// 종류마다 하나씩, 줄바꿈과 따옴표가 든 글을 넣는다.
    fn every_kind() -> Vec<SavedTask> {
        let export = TaskJob::Export(ExportTask {
            sql: "SELECT *\nFROM \"주문\"\r\nWHERE a = '''\"\"\"\\n\t'".into(),
            format: ExportFormat::Csv,
            separator: CsvSeparator::Pipe,
            encoding: CsvEncoding::Utf8Bom,
            table: "public.orders".into(),
            output: output(FileNaming::Dated),
        });
        let import = TaskJob::ImportCsv(ImportTask {
            file: PathBuf::from("/data/주문.csv"),
            schema: "public".into(),
            relation: "Orders 1".into(),
            encoding: FileEncoding::Utf16Le,
            separator: CsvSeparator::Tab,
            first_line: FirstLine::Header,
            empty: EmptyFields::NullUnlessQuoted,
            null_text: "\\N".into(),
            fields: vec![
                SavedField {
                    column: "id".into(),
                    field: 2,
                    header: Some("번호".into()),
                },
                SavedField {
                    column: "name".into(),
                    field: 0,
                    header: None,
                },
            ],
        });
        let relation = BackupScope::Relation {
            schema: "s".into(),
            name: "t".into(),
        };
        vec![
            script(1, "SELECT 1;\n\nSELECT 2;\n"),
            task(2, Some("shop"), export),
            task(3, None, import),
            backup(4, BackupScope::Database, &[]),
            backup(
                5,
                BackupScope::Schema("app".into()),
                &[BackupOption::DropFirst, BackupOption::NoOwnership],
            ),
            backup(6, relation, &[BackupOption::Programs]),
        ]
    }

    fn put(dir: &Path, task: SavedTask) -> Vec<SavedTask> {
        change_tasks(dir, TaskChange::Put(Box::new(task))).unwrap()
    }

    #[test]
    fn every_kind_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_tasks(dir.path()), LoadedTasks::default());
        for task in every_kind() {
            put(dir.path(), task);
        }
        let loaded = read_tasks(dir.path());
        assert_eq!(loaded.problem, None);
        assert_eq!(loaded.tasks, every_kind());
    }

    /// 고칠 때마다 다시 읽으므로 다른 창이 저장한 작업이 남는다.
    #[test]
    fn changes_touch_one_task() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), script(1, "SELECT 1"));
        put(dir.path(), script(2, "SELECT 2"));
        let tasks = put(dir.path(), script(1, "SELECT 10"));
        assert_eq!(tasks, [script(1, "SELECT 10"), script(2, "SELECT 2")]);
        let tasks = change_tasks(dir.path(), TaskChange::Remove(TaskId(1))).unwrap();
        assert_eq!(tasks, [script(2, "SELECT 2")]);
        let tasks = change_tasks(dir.path(), TaskChange::Remove(TaskId(9))).unwrap();
        assert_eq!(tasks, [script(2, "SELECT 2")]);
        assert_eq!(read_tasks(dir.path()).tasks, tasks);
    }

    #[test]
    fn unknown_files_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TASKS_FILE);
        put(dir.path(), script(1, "SELECT 1"));
        let written = fs::read_to_string(&path).unwrap();
        let cases = [
            (
                written.replace("version = 1", "version = 2"),
                SettingsProblem::NewerVersion { found: 2 },
            ),
            (
                written.replace("kind = \"script\"", "kind = \"later\""),
                SettingsProblem::Invalid,
            ),
            (
                written.replace("sql = ", "extra = 1\nsql = "),
                SettingsProblem::Invalid,
            ),
            ("version = ".to_owned(), SettingsProblem::Invalid),
            ("[[tasks]]\n".to_owned(), SettingsProblem::Invalid),
        ];
        for (text, problem) in cases {
            assert_ne!(text, written);
            fs::write(&path, &text).unwrap();
            let loaded = read_tasks(dir.path());
            assert_eq!(loaded.tasks, [], "{text}");
            assert_eq!(loaded.problem, Some(problem), "{text}");
            let change = TaskChange::Put(Box::new(script(3, "SELECT 3")));
            let refused = change_tasks(dir.path(), change).unwrap_err();
            assert!(matches!(refused, TasksError::Kept(kept) if kept == problem));
            assert_eq!(fs::read_to_string(&path).unwrap(), text, "덮지 않는다");
        }
    }

    #[test]
    fn output_paths_follow_the_naming() {
        let folder = PathBuf::from(r"D:\내보내기\월말");
        let dated = output(FileNaming::Dated).path("20261227_090000", "csv");
        assert_eq!(dated, folder.join("주문_20261227_090000.csv"));
        let same = output(FileNaming::Same).path("20261227_090000", "csv");
        assert_eq!(same, folder.join("주문.csv"));
    }
}
