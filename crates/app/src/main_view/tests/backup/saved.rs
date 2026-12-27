//! 저장한 백업(#179): 고른 것과 만들 파일을 작업으로 저장하고, 실행하면 저장 창 없이 그 파일에 백업한다.

use std::path::Path;

use dadb_config::{
    BackupTask, FileNaming, OutputFile, PasswordStorage, SavedOption, TaskJob, read_tasks,
};
use dadb_core::{BackupContent, BackupFormat, BackupOption, BackupScope, SqlDialect};
use gpui_kit::TestAppContext;

use super::{Screen, answer_file, connected, know_tools, open};
use crate::main_view::tests::tasks::{fill, open_list, put_job};
use crate::main_view::tests::{
    answer_prompt, click, exists, press, save_profile, wait_gone, wait_prompt, wait_shown,
};

fn backup(folder: &Path, naming: FileNaming) -> BackupTask {
    BackupTask {
        format: BackupFormat::Sql,
        content: BackupContent::Structure,
        options: vec![SavedOption(BackupOption::NoOwnership)],
        scope: BackupScope::Schema("public".into()),
        output: OutputFile {
            folder: folder.to_owned(),
            name: "가게".into(),
            naming,
        },
    }
}

fn run(cx: &mut TestAppContext, screen: &Screen) {
    open_list(cx, screen.handle);
    click(cx, screen.handle, ("task-run", 0usize));
}

/// 창에서 고른 것이 그대로 저장된다. 실행하면 그 선택으로 창이 열리고, 시작하면 묻지 않고 정한 폴더에 새 파일을 만든다.
#[gpui_kit::test]
fn a_saved_backup_writes_where_it_was_told(cx: &mut TestAppContext) {
    let screen = connected(cx);
    screen.open_backup(cx);
    screen.pick_format(cx, BackupFormat::Sql);
    screen.click(cx, ("backup-option", 0_usize));
    screen.click(cx, ("backup-option", 1_usize));
    screen.click(cx, "backup-save-task");
    wait_shown(cx, screen.handle, "task-form-save");
    screen.click(cx, "output-pick-folder");
    answer_file(cx, screen.folder.path());
    fill(cx, screen.handle, "output-name", "가게");
    assert_eq!(
        screen.shown(cx, "output-example"),
        "만들 파일: 가게_날짜_시각.sql"
    );
    screen.click(cx, "task-form-save");
    wait_gone(cx, screen.handle, "task-form-save");
    screen.click(cx, "backup-close");
    wait_gone(cx, screen.handle, "backup-tool");
    assert_eq!(screen.left(), [""; 0], "저장만 했다");

    let tasks = read_tasks(screen.fixture.dir.path()).tasks;
    let expected = BackupTask {
        content: BackupContent::All,
        scope: BackupScope::Database,
        ..backup(screen.folder.path(), FileNaming::Dated)
    };
    assert_eq!(tasks[0].job, TaskJob::Backup(expected));

    run(cx, &screen);
    screen.wait_tool(cx);
    let output = screen.file("가게_날짜_시각.sql").display().to_string();
    assert_eq!(screen.shown(cx, "backup-output"), output);
    screen.click(cx, "backup-start");
    let end = screen.wait_end(cx);
    assert!(!cx.did_prompt_for_new_path(), "저장 창을 띄우지 않는다");
    let left = screen.left();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].starts_with("가게_20"), "{left:?}");
    assert!(
        end.starts_with(&format!("{} 파일에 저장했습니다", left[0])),
        "{end}"
    );
    let made = std::fs::read_to_string(screen.file(&left[0])).unwrap();
    assert!(made.contains("format: Sql, content: All"), "{made}");
    assert!(made.contains("options: [NoOwnership]"), "{made}");
    assert!(made.contains("scope: Database"), "{made}");
}

/// 연결되어 있지 않으면 먼저 연결한다. 저장한 스키마만 담고, 덮어쓰기를 골랐으면 있던 파일을 바꾼다.
#[gpui_kit::test]
fn a_saved_backup_connects_first(cx: &mut TestAppContext) {
    let screen = open(cx, SqlDialect::Postgres);
    know_tools(cx);
    save_profile(cx, &screen.view, "묻기 PG", PasswordStorage::Ask, None);
    let task = backup(screen.folder.path(), FileNaming::Same);
    put_job(cx, &screen.view, &screen.fixture, TaskJob::Backup(task));
    std::fs::write(screen.file("가게.sql"), "지난번").unwrap();

    run(cx, &screen);
    wait_prompt(cx, screen.handle);
    answer_prompt(cx, screen.handle, &screen.view, "pw");
    // 앱은 연결한 뒤 비밀번호를 들고 있지 않아 도구에 줄 것을 다시 묻는다.
    wait_prompt(cx, screen.handle);
    answer_prompt(cx, screen.handle, &screen.view, "pw");
    screen.wait_tool(cx);
    assert_eq!(
        screen.shown(cx, "backup-output"),
        screen.file("가게.sql").display().to_string()
    );
    screen.click(cx, "backup-start");
    let end = screen.wait_end(cx);
    assert!(end.starts_with("가게.sql 파일에 저장했습니다"), "{end}");
    let made = std::fs::read_to_string(screen.file("가게.sql")).unwrap();
    assert!(made.contains("content: Structure"), "{made}");
    assert!(made.contains(r#"scope: Schema("public")"#), "{made}");
    assert_eq!(screen.left(), ["가게.sql"]);
}

/// 폴더가 없으면 도구를 돌리지 않고 창에 알린다. 도는 백업이 있으면 새로 열지 않고 그것을 보인다.
#[gpui_kit::test]
fn a_saved_backup_that_cannot_start_is_told(cx: &mut TestAppContext) {
    let screen = connected(cx);
    let task = backup(&screen.file("없는 폴더"), FileNaming::Dated);
    put_job(cx, &screen.view, &screen.fixture, TaskJob::Backup(task));
    run(cx, &screen);
    screen.wait_tool(cx);
    screen.click(cx, "backup-start");
    wait_shown(cx, screen.handle, "transfer-problem");
    let problem = screen.shown(cx, "transfer-problem");
    assert!(
        problem.starts_with("파일을 만들 폴더를 찾을 수 없습니다"),
        "{problem}"
    );
    assert_eq!(screen.left(), [""; 0]);
    screen.click(cx, "backup-close");
    wait_gone(cx, screen.handle, "backup-tool");

    screen.start_hanging(cx);
    press(cx, screen.handle, "escape");
    wait_gone(cx, screen.handle, "backup-running");
    run(cx, &screen);
    wait_shown(cx, screen.handle, "backup-running");
    assert!(exists(cx, screen.handle, "backup-busy"));
    screen.click(cx, "backup-cancel");
    screen.wait_end(cx);
}
