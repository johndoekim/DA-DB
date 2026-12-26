//! 백업과 복원 창의 글(#171).

use std::time::Duration;

use dadb_core::{
    BackupCaution, BackupContent, BackupFormat, BackupOption, ProductVersion, ToolFit, ToolTask,
    plural, tr, tr_format,
};

use super::Purpose;
use crate::backup::run::{RunEnd, RunFailure};
use crate::object_panel::bytes_text;
use crate::tunnel::ssh_failure_text;

pub fn title(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Backup => tr!("백업", "Back up"),
        Purpose::Restore => tr!("복원", "Restore"),
    }
}

pub fn format_label(format: BackupFormat) -> &'static str {
    match format {
        BackupFormat::Archive => tr!(
            "압축 파일(복원할 때 고를 수 있는 것이 많음)",
            "Compressed file (more choices when restoring)"
        ),
        BackupFormat::Sql => tr!("SQL 파일", "SQL file"),
    }
}

pub fn content_label(content: BackupContent) -> &'static str {
    match content {
        BackupContent::All => tr!("구조와 데이터", "Structure and data"),
        BackupContent::Structure => tr!("구조만", "Structure only"),
        BackupContent::Data => tr!("데이터만", "Data only"),
    }
}

pub fn option_label(option: BackupOption, purpose: Purpose) -> &'static str {
    match (option, purpose) {
        (BackupOption::DropFirst, Purpose::Backup) => tr!(
            "같은 이름의 테이블을 먼저 지우는 문장 넣기",
            "Add statements that drop existing tables first"
        ),
        (BackupOption::DropFirst, Purpose::Restore) => tr!(
            "같은 이름의 테이블을 지우고 만들기",
            "Drop existing tables before creating them"
        ),
        (BackupOption::NoOwnership, _) => {
            tr!("소유자와 권한 빼기", "Leave out owners and privileges")
        }
        (BackupOption::Programs, _) => tr!(
            "저장 프로시저, 함수, 이벤트 넣기",
            "Include stored procedures, functions and events"
        ),
        (BackupOption::SkipErrors, _) => tr!(
            "실패한 문장을 건너뛰고 계속하기",
            "Skip statements that fail and continue"
        ),
    }
}

pub fn caution_text(caution: BackupCaution, task: ToolTask) -> &'static str {
    match caution {
        BackupCaution::LeavesOutOthers => tr!(
            "여기서 참조하는 다른 스키마나 테이블은 파일에 들어가지 않습니다",
            "Other schemas and tables that this refers to are not included in the file"
        ),
        BackupCaution::RunsLocalCommands => tr!(
            "SQL 파일에 든 명령이 이 PC에서 실행될 수 있습니다. 믿을 수 있는 파일만 복원하세요",
            "Commands in the SQL file can run on this PC. Only restore files you trust"
        ),
        BackupCaution::MayDropTables => tr!(
            "파일에 든 문장을 그대로 실행합니다. 같은 이름의 테이블을 지우거나 다른 DB로 옮겨 가는 문장이 \
             있을 수 있습니다",
            "The statements in the file run as they are. They may drop existing tables or switch \
             to another database"
        ),
        BackupCaution::DropsFirst => tr!(
            "같은 이름의 테이블을 지우고 파일의 것으로 만듭니다. 지운 테이블의 데이터는 사라집니다",
            "Existing tables with the same name are dropped and created from the file. Their data \
             is lost"
        ),
        BackupCaution::KeepsPart => tr!(
            "실패하거나 취소해도 앞부분은 복원된 채로 남습니다",
            "If it fails or is canceled, the part already restored stays"
        ),
        BackupCaution::UndoesAll if restores_sql(task) => tr!(
            "실패하거나 취소하면 모두 되돌립니다. 파일에 COMMIT이 있으면 거기까지는 남습니다",
            "If it fails or is canceled, everything is undone. If the file has a COMMIT, the part \
             before it stays"
        ),
        BackupCaution::UndoesAll => tr!(
            "실패하거나 취소하면 모두 되돌립니다",
            "If it fails or is canceled, everything is undone"
        ),
    }
}

fn restores_sql(task: ToolTask) -> bool {
    matches!(
        task,
        ToolTask::Restore {
            format: BackupFormat::Sql
        }
    )
}

/// 도구의 버전이 서버와 다를 때의 글. 맞으면 없다.
pub fn fit_text(
    fit: ToolFit,
    tool: ProductVersion,
    server: ProductVersion,
    purpose: Purpose,
) -> Option<String> {
    match (fit, purpose) {
        (ToolFit::Same, _) => None,
        (ToolFit::Newer, Purpose::Backup) => Some(tr_format!(
            "도구({tool})가 서버({server})보다 상위 버전입니다. 이 파일은 같은 버전의 서버에 복원되지 않을 \
             수 있습니다",
            "The tool ({tool}) is newer than the server ({server}). This file may not restore on a \
             server of the same version"
        )),
        (ToolFit::Newer, Purpose::Restore) => Some(tr_format!(
            "도구({tool})가 서버({server})보다 상위 버전입니다. 서버가 모르는 설정을 보내 실패할 수 있습니다. \
             실패하면 서버와 같은 버전의 도구를 고르세요",
            "The tool ({tool}) is newer than the server ({server}). It may fail by sending \
             settings the server does not know. If it fails, choose a tool of the same version as \
             the server"
        )),
        (ToolFit::Older, _) => Some(tr_format!(
            "도구({tool})가 서버({server})보다 하위 버전이라 실패할 수 있습니다",
            "The tool ({tool}) is older than the server ({server}) and may fail"
        )),
        (ToolFit::OtherProduct, _) => Some(tr_format!(
            "서버는 {server}인데 도구는 {tool}입니다. 실패하거나 일부가 빠질 수 있습니다",
            "The server is {server} but the tool is {tool}. It may fail or leave something out"
        )),
    }
}

/// 이 PC에서 도구를 찾지 못했다.
pub fn missing_text(programs: &[&str], driver: &str) -> String {
    let programs = programs.join(", ");
    tr_format!(
        "이 PC에서 {driver}의 도구({programs})를 찾지 못했습니다. {driver}의 클라이언트 도구를 설치하거나, \
         설치했으면 그 폴더를 고르세요",
        "The {driver} tool ({programs}) was not found on this PC. Install the {driver} client \
         tools, or choose the folder if they are already installed"
    )
}

pub fn unreadable_text(error: &std::io::Error) -> String {
    tr_format!(
        "파일을 읽지 못했습니다: {error}",
        "Could not read the file: {error}"
    )
}

pub fn unwritable_text(error: &std::io::Error) -> String {
    tr_format!(
        "이 파일에는 저장할 수 없습니다: {error}",
        "Could not write to this file: {error}"
    )
}

/// 고른 파일이 이 DB의 백업이 아니다.
pub fn unsupported_text(driver: &str) -> String {
    tr_format!(
        "복원할 수 없는 파일입니다. {driver}의 백업 파일이나 SQL 파일을 고르세요",
        "This file cannot be restored. Choose a {driver} backup file or an SQL file"
    )
}

/// 도는 동안의 진행.
pub fn progress_text(purpose: Purpose, bytes: u64, size: Option<u64>, elapsed: Duration) -> String {
    let (done, elapsed) = (bytes_text(bytes), clock_text(elapsed));
    match (purpose, size.map(bytes_text)) {
        (Purpose::Restore, Some(size)) => tr_format!(
            "{size} 가운데 {done} 읽음 · {elapsed}",
            "{done} of {size} read · {elapsed}"
        ),
        _ => tr_format!("{done} 저장함 · {elapsed}", "{done} saved · {elapsed}"),
    }
}

/// 지난 시간: `0:07`, `12:34`, `1:02:03`.
pub fn clock_text(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours == 0 {
        format!("{minutes}:{seconds:02}")
    } else {
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}

/// 끝난 결과. `file`은 만든 파일의 이름, `undone`은 끝내지 못한 복원에서 되돌리는 것이다.
pub fn end_text(
    result: &Result<RunEnd, RunFailure>,
    task: ToolTask,
    file: &str,
    undone: Undone,
    elapsed: Duration,
) -> String {
    let elapsed = clock_text(elapsed);
    let restores = matches!(task, ToolTask::Restore { .. });
    match result {
        Ok(RunEnd::Done { .. }) if restores => {
            tr_format!("복원했습니다 ({elapsed})", "Restored ({elapsed})")
        }
        Ok(RunEnd::Done { bytes }) => {
            let size = bytes_text(*bytes);
            tr_format!(
                "{file} 파일에 저장했습니다 ({size}, {elapsed})",
                "Saved to {file} ({size}, {elapsed})"
            )
        }
        Ok(RunEnd::SkippedErrors { failures }) => {
            let statements_en = plural(*failures, "statement", "statements");
            tr_format!(
                "끝까지 실행했지만 문장 {failures}개가 실패했습니다 ({elapsed})",
                "Finished, but {failures} {statements_en} failed ({elapsed})"
            )
        }
        Ok(RunEnd::Cancelled) if restores => match undone {
            Undone::All => tr!(
                "취소했습니다. 끝나기 전이었으면 서버가 모두 되돌립니다",
                "Canceled. If it had not finished yet, the server undoes everything"
            )
            .to_owned(),
            Undone::Nothing => tr!(
                "취소했습니다. 앞부분은 복원된 채로 남습니다",
                "Canceled. The part already restored stays"
            )
            .to_owned(),
        },
        Ok(RunEnd::Cancelled) => tr!(
            "취소했습니다. 만들던 파일은 지웠습니다",
            "Canceled. The unfinished file was deleted"
        )
        .to_owned(),
        Err(failure) => failure_text(failure, task, undone),
    }
}

/// 실패하거나 취소한 복원에서 되돌리는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Undone {
    All,
    Nothing,
}

fn failure_text(failure: &RunFailure, task: ToolTask, undone: Undone) -> String {
    match failure {
        RunFailure::Tunnel(failure) => ssh_failure_text(failure),
        RunFailure::Refused(refusal) => refusal.to_string(),
        RunFailure::File { path, error } => {
            let path = path.display();
            tr_format!(
                "{path}에 접근하지 못했습니다: {error}",
                "Could not access {path}: {error}"
            )
        }
        RunFailure::Start(error) => tr_format!(
            "도구를 시작하지 못했습니다: {error}",
            "Could not start the tool: {error}"
        ),
        RunFailure::Rename { made, error } => {
            let made = made.display();
            tr_format!(
                "백업은 만들었지만 고른 이름으로 바꾸지 못했습니다: {error}. 만든 파일은 {made}에 있습니다",
                "The backup was made but could not be renamed: {error}. The file is at {made}"
            )
        }
        RunFailure::Tool => tool_failure_text(task, undone).to_owned(),
    }
}

fn tool_failure_text(task: ToolTask, undone: Undone) -> &'static str {
    match (task, undone) {
        (ToolTask::Backup { .. }, _) => tr!(
            "백업하지 못했습니다. 만들던 파일은 지웠습니다",
            "Could not back up. The unfinished file was deleted"
        ),
        (ToolTask::Restore { .. }, Undone::Nothing) => tr!(
            "복원하지 못했습니다. 앞부분이 복원되었으면 그대로 남습니다",
            "Could not restore. Anything already restored stays"
        ),
        (
            ToolTask::Restore {
                format: BackupFormat::Archive,
            },
            Undone::All,
        ) => tr!(
            "복원하지 못했습니다. 변경은 모두 되돌려졌습니다",
            "Could not restore. All changes were undone"
        ),
        (
            ToolTask::Restore {
                format: BackupFormat::Sql,
            },
            Undone::All,
        ) => tr!(
            "복원하지 못했습니다. 파일에 COMMIT이 없으면 변경은 모두 되돌려졌습니다",
            "Could not restore. Unless the file has a COMMIT, all changes were undone"
        ),
    }
}

/// 일이 알림 없이 끊겼다.
pub fn lost_text() -> &'static str {
    tr!(
        "작업이 예기치 않게 끝났습니다. 다시 하세요",
        "The task ended unexpectedly. Try again"
    )
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;
    use std::time::Duration;

    use dadb_core::{
        BackupContent, BackupFormat, Language, ProductVersion, ToolFit, ToolTask, with_language,
    };

    use super::{Undone, clock_text, end_text, fit_text, progress_text};
    use crate::backup::run::{RunEnd, RunFailure};
    use crate::backup_dialog::Purpose;

    const BACKUP: ToolTask = ToolTask::Backup {
        format: BackupFormat::Archive,
        content: BackupContent::All,
    };

    fn restore(format: BackupFormat) -> ToolTask {
        ToolTask::Restore { format }
    }

    #[test]
    fn clock_grows_to_hours() {
        let clock = |seconds| clock_text(Duration::from_secs(seconds));
        assert_eq!(clock(7), "0:07");
        assert_eq!(clock(754), "12:34");
        assert_eq!(clock(3723), "1:02:03");
    }

    #[test]
    fn progress_tells_the_size_that_is_known() {
        let elapsed = Duration::from_secs(5);
        let text = |purpose, size| progress_text(purpose, 512, size, elapsed);
        assert_eq!(text(Purpose::Backup, None), "512 B 저장함 · 0:05");
        assert_eq!(
            text(Purpose::Restore, Some(2048)),
            "2.0 KiB 가운데 512 B 읽음 · 0:05"
        );
    }

    #[test]
    fn end_tells_what_stays() {
        let end = |result: Result<RunEnd, RunFailure>, task, undone| {
            end_text(&result, task, "shop.dump", undone, Duration::from_secs(61))
        };
        assert_eq!(
            end(Ok(RunEnd::Done { bytes: 2048 }), BACKUP, Undone::All),
            "shop.dump 파일에 저장했습니다 (2.0 KiB, 1:01)"
        );
        let archive = restore(BackupFormat::Archive);
        assert_eq!(
            end(Ok(RunEnd::Done { bytes: 1 }), archive, Undone::All),
            "복원했습니다 (1:01)"
        );
        assert_eq!(
            end(Err(RunFailure::Tool), archive, Undone::All),
            "복원하지 못했습니다. 변경은 모두 되돌려졌습니다"
        );
        assert_eq!(
            end(Err(RunFailure::Tool), archive, Undone::Nothing),
            "복원하지 못했습니다. 앞부분이 복원되었으면 그대로 남습니다"
        );
        let text = end(
            Err(RunFailure::Tool),
            restore(BackupFormat::Sql),
            Undone::All,
        );
        assert!(text.contains("COMMIT"), "{text}");
        let made = RunFailure::Rename {
            made: PathBuf::from("made"),
            error: io::Error::other("in use"),
        };
        let text = end(Err(made), BACKUP, Undone::All);
        assert!(text.contains("in use") && text.contains("made"), "{text}");
        with_language(Language::English, || {
            let skipped = |failures| {
                end(
                    Ok(RunEnd::SkippedErrors { failures }),
                    archive,
                    Undone::Nothing,
                )
            };
            assert_eq!(skipped(1), "Finished, but 1 statement failed (1:01)");
            assert_eq!(skipped(2), "Finished, but 2 statements failed (1:01)");
        });
    }

    #[test]
    fn only_a_different_version_is_told() {
        let version = |major| ProductVersion {
            product: "PostgreSQL",
            major,
            minor: 0,
        };
        let text = |fit, purpose| fit_text(fit, version(18), version(16), purpose);
        assert_eq!(text(ToolFit::Same, Purpose::Backup), None);
        let newer = text(ToolFit::Newer, Purpose::Restore).unwrap();
        assert!(newer.contains("PostgreSQL 18.0"), "{newer}");
        assert!(newer.contains("PostgreSQL 16.0"), "{newer}");
    }
}
