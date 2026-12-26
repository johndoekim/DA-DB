//! SQL 보존과 되살리기(#50): 작업 공간 파일, 에디터 잠금, 입력이 멈출 때 저장, 닫을 때 저장.

use std::path::Path;
use std::sync::mpsc::channel;

use dadb_config::{SavedTab, SavedWorkspace, TabId, WORKSPACE_DIR, WORKSPACE_FILE};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    Fixture, editor_text, let_settle, open_unsettled, open_with, press, request_close, settle,
    shown, type_sql, window_closed,
};
use crate::main_view::{MainView, Probes, takes_typing};
use crate::sql_workspace::{FLUSH_WAIT, SAVE_DELAY};

/// 작업 공간에 탭 하나를 써 둔다.
fn write_workspace(dir: &Path, file: Option<&Path>, modified: bool, cursor: usize, text: &str) {
    let workspace = SavedWorkspace {
        tabs: vec![SavedTab {
            id: TabId(1),
            file: file.map(Path::to_owned),
            modified,
            cursor,
            number: None,
            connection: None,
            database: None,
            file_time: None,
            file_len: None,
            table: None,
        }],
        active: None,
    };
    dadb_config::save_workspace(dir, &workspace, &[(TabId(1), text)], &[]).unwrap();
}

/// 작업 공간에 보존된 첫 탭의 글. 작업 공간이 없으면 `None`.
fn saved_text(fixture: &Fixture) -> Option<String> {
    dadb_config::load_workspace(fixture.dir.path())
        .unwrap()
        .and_then(|workspace| workspace.tabs.into_iter().next())
        .map(|tab| tab.text)
}

pub(super) fn open_fixture(
    cx: &mut TestAppContext,
    fixture: &Fixture,
) -> (AnyWindowHandle, Entity<MainView>) {
    let (handle, view, _) = open_with(cx, fixture, Probes::default());
    (handle, view)
}

pub(super) fn prepare(cx: &mut TestAppContext) -> Fixture {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    Fixture::new()
}

fn notice(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    shown(cx, handle, "editor-notice")
}

fn is_locked(cx: &mut TestAppContext, view: &Entity<MainView>) -> bool {
    cx.update(|cx| view.read(cx).editor(cx).read(cx).is_locked())
}

/// 저장 지연이 지나게 한다.
fn pass_save_delay(cx: &mut TestAppContext) {
    cx.executor().advance_clock(SAVE_DELAY);
}

#[gpui_kit::test]
fn restores_saved_text_and_cursor(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    write_workspace(fixture.dir.path(), None, false, 10, "SELECT 1;\nSELECT 2;");

    let (handle, view) = open_fixture(cx, &fixture);

    assert_eq!(editor_text(cx, &view), "SELECT 1;\nSELECT 2;");
    let (cursor, focused) = cx
        .update_window(handle, |_, window, cx| {
            let editor = view.read(cx).editor(cx).read(cx);
            (editor.cursor(cx), editor.is_focused(window, cx))
        })
        .unwrap();
    assert_eq!(cursor, (1, 0));
    assert!(focused);
}

#[gpui_kit::test]
fn editor_is_locked_until_restored(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    write_workspace(fixture.dir.path(), None, false, 0, "SELECT 1;");

    let (_, view) = open_unsettled(cx, &fixture);

    assert!(is_locked(cx, &view));
    settle(cx, |cx| !is_locked(cx, &view));
    assert_eq!(editor_text(cx, &view), "SELECT 1;");
}

/// 콜드 스타트 측정의 준비 시각은 이 조건이 처음 맞는 프레임이다.
#[gpui_kit::test]
fn startup_is_ready_when_the_restored_editor_has_focus(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    write_workspace(fixture.dir.path(), None, false, 0, "SELECT 1;");
    let (handle, view) = open_unsettled(cx, &fixture);
    let ready = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| {
            let view = view.read(cx);
            (
                view.editor(cx).read(cx).is_focused(window, cx),
                takes_typing(view.workspace.read(cx), window, cx),
            )
        })
        .unwrap()
    };

    cx.update_window(handle, |_, window, cx| {
        let editor = view.read(cx).editor(cx).clone();
        editor.update(cx, |editor, cx| editor.focus(window, cx));
    })
    .unwrap();
    assert_eq!(
        ready(cx),
        (true, false),
        "되살리기 전에는 포커스가 있어도 잠겨 있다"
    );
    settle(cx, |cx| !is_locked(cx, &view));
    assert_eq!(ready(cx), (true, true));
    // 다음 프레임에 화면이 포커스를 에디터로 되돌리므로 그 전에 본다.
    let ready_without_focus = cx
        .update_window(handle, |_, window, cx| {
            window.blur(cx);
            takes_typing(view.read(cx).workspace.read(cx), window, cx)
        })
        .unwrap();
    assert!(!ready_without_focus);
}

#[gpui_kit::test]
fn undo_after_restore_keeps_text(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    write_workspace(fixture.dir.path(), None, false, 0, "SELECT 1;");
    let (handle, view) = open_fixture(cx, &fixture);

    press(cx, handle, "ctrl-z");

    assert_eq!(editor_text(cx, &view), "SELECT 1;");
}

#[gpui_kit::test]
fn restore_reads_clean_file_from_disk(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let file = fixture.dir.path().join("a.sql");
    std::fs::write(&file, "SELECT 'disk';\n").unwrap();
    write_workspace(fixture.dir.path(), Some(&file), false, 0, "SELECT 'stale';");

    let (_, view) = open_fixture(cx, &fixture);

    assert_eq!(editor_text(cx, &view), "SELECT 'disk';\n");
}

/// 파일을 다시 읽느라 잠갔다 푼 에디터에서도 그 뒤에 친 글은 Ctrl+Z로 되돌아간다(#129).
#[gpui_kit::test]
fn undo_after_reading_file_keeps_file_text(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let file = fixture.dir.path().join("a.sql");
    std::fs::write(&file, "SELECT 'disk';").unwrap();
    write_workspace(fixture.dir.path(), Some(&file), false, 0, "SELECT 'stale';");
    let (handle, view) = open_fixture(cx, &fixture);

    press(cx, handle, "x");
    assert_ne!(editor_text(cx, &view), "SELECT 'disk';");
    for _ in 0..3 {
        press(cx, handle, "ctrl-z");
    }

    assert_eq!(editor_text(cx, &view), "SELECT 'disk';");
}

#[gpui_kit::test]
fn saves_after_typing_stops(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);

    type_sql(cx, handle, &view, "SELECT 'typed';");
    pass_save_delay(cx);

    settle(cx, |_| {
        saved_text(&fixture).as_deref() == Some("SELECT 'typed';")
    });
}

#[gpui_kit::test]
fn does_not_save_while_typing(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);

    type_sql(cx, handle, &view, "SELECT 1;");
    cx.executor().advance_clock(SAVE_DELAY / 2);
    let_settle(cx);
    type_sql(cx, handle, &view, "SELECT 2;");
    cx.executor().advance_clock(SAVE_DELAY / 2);
    let_settle(cx);
    assert_eq!(saved_text(&fixture), None);

    pass_save_delay(cx);
    settle(cx, |_| saved_text(&fixture).as_deref() == Some("SELECT 2;"));
}

#[gpui_kit::test]
fn unreadable_workspace_is_not_overwritten(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let dir = fixture.dir.path().join(WORKSPACE_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(WORKSPACE_FILE), "version = = 1").unwrap();
    let (handle, view) = open_fixture(cx, &fixture);

    let shown = notice(cx, handle).unwrap_or_default();
    assert!(shown.contains("이전 SQL 목록을 읽지 못했습니다"), "{shown}");
    type_sql(cx, handle, &view, "SELECT 1;");
    pass_save_delay(cx);
    let_settle(cx);

    assert_eq!(
        std::fs::read_to_string(dir.join(WORKSPACE_FILE)).unwrap(),
        "version = = 1"
    );
}

#[gpui_kit::test]
fn second_instance_does_not_persist(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let _other = dadb_config::lock_workspace(fixture.dir.path()).unwrap();
    let (handle, view) = open_fixture(cx, &fixture);

    let shown = notice(cx, handle).unwrap_or_default();
    assert!(
        shown.contains("다른 DA-DB 창이 SQL 보존을 쓰고 있습니다"),
        "{shown}"
    );
    type_sql(cx, handle, &view, "SELECT 1;");
    pass_save_delay(cx);
    let_settle(cx);

    assert_eq!(saved_text(&fixture), None);
}

#[gpui_kit::test]
fn closing_saves_pending_text(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    type_sql(cx, handle, &view, "SELECT 'last';");

    assert!(!request_close(cx, handle));

    settle(cx, |cx| {
        window_closed(cx) && saved_text(&fixture).as_deref() == Some("SELECT 'last';")
    });
}

#[gpui_kit::test]
fn startup_has_no_notice(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, _view) = open_fixture(cx, &fixture);

    assert_eq!(notice(cx, handle), None);
}

/// 작업 공간 저장이 막혀도(설정 폴더가 응답하지 않는 등) 창 닫기가 끝없이 기다리지 않는다.
#[gpui_kit::test]
fn closing_does_not_wait_forever_for_blocked_save(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);
    let io = cx
        .update(|cx| view.read(cx).workspace.read(cx).worker())
        .unwrap();
    let (release, held) = channel::<()>();
    drop(io.run(move || {
        held.recv().ok();
    }));
    type_sql(cx, handle, &view, "SELECT 'stuck';");

    assert!(!request_close(cx, handle));
    cx.executor().advance_clock(FLUSH_WAIT);

    settle(cx, window_closed);
    release.send(()).unwrap();
}
