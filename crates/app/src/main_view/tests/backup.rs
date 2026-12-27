//! 백업과 복원(#171): 메뉴, 도구와 파일 고르기, 창을 숨긴 동안의 진행, 결과, 취소, 앱 닫기. 도구는 시험 실행 파일이 자신을 돌리는
//! 가짜다([`crate::backup::fake_tool`]).

mod real_tools;
mod saved;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_config::{PasswordStorage, ProfileTarget, SecretChange, SecretChanges, Settings};
use dadb_core::{BackupFormat, SqlDialect};
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};

use super::tree_gaps::menu_texts;
use super::{
    ConnectionStatus, Fixture, add_marked_connection, answer_prompt, calls, click, connect_item,
    connect_with, disabled, exists, expand_public, let_settle, menu_named, open_with_drivers,
    press, profiles, render, request_close, save_profile, settle, shown, tree_node, wait_gone,
    wait_prompt, wait_saved, wait_shown, wait_tree, window_closed,
};
use crate::backup::fake_tool::{ARCHIVE_HEAD, FakeWork, fake_folder, read_text};
use crate::backup_dialog::BackupForm;
use crate::fake_driver::{FakeDriver, FakeState};
use crate::main_view::{MainView, Probes};
use crate::settings::AppSettings;

const BACKUP: &str = "백업…";
const RESTORE: &str = "복원…";
const PLACE: &str = "로컬 PG / postgres";
const CONNECTION: (&str, usize) = ("conn-item", 0);

struct Screen {
    handle: AnyWindowHandle,
    view: Entity<MainView>,
    state: Arc<FakeState>,
    /// 백업 파일을 두는 폴더.
    folder: tempfile::TempDir,
    fixture: Fixture,
}

/// 도구가 있는 드라이버로 창을 연다. `dialect`가 `MySQL`이면 스키마가 백업하는 단위다.
fn open(cx: &mut TestAppContext, dialect: SqlDialect) -> Screen {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let driver = FakeDriver::with_tools();
    let state = Arc::clone(&driver.state);
    *state.tools.dialect.lock().unwrap() = Some(dialect);
    let fixture = Fixture::new();
    let (handle, view) = open_with_drivers(cx, &fixture, Probes::default(), vec![driver]);
    Screen {
        handle,
        view,
        state,
        folder: tempfile::tempdir().unwrap(),
        fixture,
    }
}

/// 가짜 도구가 있는 폴더를 골라 둔 것으로 한다.
fn know_tools(cx: &mut TestAppContext) {
    let settings = Settings {
        tool_folders: [("fake".to_owned(), fake_folder())].into(),
        ..Settings::default()
    };
    cx.update(|cx| AppSettings::set(settings, cx));
}

/// 연결하고, 가짜 도구가 있는 폴더를 앞서 골라 둔 것으로 한다.
fn connected(cx: &mut TestAppContext) -> Screen {
    let screen = open(cx, SqlDialect::Postgres);
    know_tools(cx);
    let status = connect_with(cx, screen.handle, &screen.view, &screen.state, "pw");
    assert!(
        matches!(status, ConnectionStatus::Connected { .. }),
        "{status:?}"
    );
    screen
}

impl Screen {
    fn do_work(&self, work: FakeWork) {
        *self.state.tools.work.lock().unwrap() = work;
    }

    fn shown(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> String {
        shown(cx, self.handle, id).unwrap_or_default()
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        click(cx, self.handle, id);
        cx.run_until_parked();
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    /// 백업 창을 열고 도구를 찾을 때까지 기다린다.
    fn open_backup(&self, cx: &mut TestAppContext) {
        menu_named(cx, self.handle, CONNECTION, BACKUP);
        self.wait_tool(cx);
    }

    fn wait_tool(&self, cx: &mut TestAppContext) {
        wait_shown(cx, self.handle, "backup-tool");
        settle(cx, |cx| self.shown(cx, "backup-tool") != "찾는 중…");
    }

    fn pick_format(&self, cx: &mut TestAppContext, format: BackupFormat) {
        let form = cx.update(|cx| self.view.read(cx).backup_form().unwrap());
        cx.update_window(self.handle, |_, window, cx| {
            // 고르는 동안 창을 빌리지 않는다. 고른 것은 창이 구독으로 받는다.
            let pick = form.update(cx, |form, _| form.format_picker());
            pick(format, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// 저장 위치로 `name`을 골라 백업을 시작한다.
    fn save_to(&self, cx: &mut TestAppContext, name: &str) {
        self.click(cx, "backup-start");
        assert!(cx.did_prompt_for_new_path());
        let path = self.file(name);
        cx.simulate_new_path_selection(move |_| Some(path));
    }

    /// 백업을 시작하고 도구가 쓰기 시작할 때까지 기다린다.
    fn start_hanging(&self, cx: &mut TestAppContext) {
        self.do_work(FakeWork::Hang);
        self.open_backup(cx);
        self.save_to(cx, "shop.dump");
        settle(cx, |cx| {
            self.shown(cx, "backup-last-message") == "fake-tool: waiting"
        });
    }

    /// `bytes`가 든 파일을 골라 복원 창을 연다.
    fn open_restore(&self, cx: &mut TestAppContext, bytes: &[u8]) {
        let path = self.file("가게.dump");
        std::fs::write(&path, bytes).unwrap();
        menu_named(cx, self.handle, CONNECTION, RESTORE);
        answer_file(cx, &path);
        self.wait_tool(cx);
    }

    fn wait_end(&self, cx: &mut TestAppContext) -> String {
        wait_shown(cx, self.handle, "backup-end");
        self.shown(cx, "backup-end")
    }

    /// 폴더에 남은 것의 이름.
    fn left(&self) -> Vec<String> {
        let entries = std::fs::read_dir(self.folder.path()).unwrap();
        entries
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }
}

fn answer_file(cx: &mut TestAppContext, path: &Path) {
    assert!(cx.did_prompt_for_paths());
    let path = path.to_owned();
    cx.simulate_path_prompt_response(move |_| Some(vec![path]));
    cx.run_until_parked();
}

/// 고른 이름의 파일이 생긴다. 고른 것이 도구에 가고, 비밀번호는 화면에 나오지 않는다.
#[gpui_kit::test]
fn backup_makes_the_chosen_file(cx: &mut TestAppContext) {
    let screen = connected(cx);
    screen.open_backup(cx);
    assert_eq!(screen.shown(cx, "backup-place"), PLACE);
    let tool = screen.shown(cx, "backup-tool");
    assert!(tool.starts_with("FakeSQL 18.4 · "), "{tool}");
    assert!(!exists(cx, screen.handle, ("backup-option", 0_usize)));

    screen.save_to(cx, "가게 백업.dump");
    let end = screen.wait_end(cx);
    assert!(
        end.starts_with("가게 백업.dump 파일에 저장했습니다"),
        "{end}"
    );
    let made = std::fs::read_to_string(screen.file("가게 백업.dump")).unwrap();
    assert!(made.contains("format: Archive, content: All"), "{made}");
    assert!(made.contains("scope: Database"), "{made}");
    assert!(made.contains("password 2"), "{made}");
    assert_eq!(screen.left(), ["가게 백업.dump"]);
    assert_eq!(
        screen.shown(cx, ("backup-message", 0_usize)),
        "fake-tool: saving people"
    );

    screen.click(cx, "backup-close");
    wait_gone(cx, screen.handle, "backup-end");
    assert!(!exists(cx, screen.handle, "backup-bar"));
}

/// 도구를 찾지 못하면 시작할 수 없다. 폴더를 고르면 쓰고, 다음에도 쓰게 설정에 남긴다.
#[gpui_kit::test]
fn chosen_tool_folder_is_remembered(cx: &mut TestAppContext) {
    let screen = open(cx, SqlDialect::Postgres);
    connect_with(cx, screen.handle, &screen.view, &screen.state, "pw");
    screen.open_backup(cx);
    let missing = screen.shown(cx, "backup-tool");
    assert!(missing.contains("찾지 못했습니다"), "{missing}");
    assert!(disabled(cx, screen.handle, "backup-start"));

    screen.click(cx, "backup-tool-folder");
    answer_file(cx, screen.folder.path());
    wait_shown(cx, screen.handle, "backup-tool");
    settle(cx, |cx| {
        screen
            .shown(cx, ("transfer-note", 0_usize))
            .contains("고른 폴더에 이 도구가 없습니다")
    });
    assert!(disabled(cx, screen.handle, "backup-start"));

    screen.click(cx, "backup-tool-folder");
    answer_file(cx, &fake_folder());
    settle(cx, |cx| {
        screen.shown(cx, "backup-tool").starts_with("FakeSQL 18.4")
    });
    assert!(!disabled(cx, screen.handle, "backup-start"));
    let settings = screen.fixture.dir.path().join("settings.toml");
    settle(cx, |_| {
        std::fs::read_to_string(&settings).is_ok_and(|text| text.contains("[tool_folders]"))
    });
}

/// 형식마다 고를 수 있는 것이 다르다. 고른 형식과 선택 항목이 도구에 가고, 저장 창은 그 형식의 확장자를 권한다.
#[gpui_kit::test]
fn chosen_format_and_options_reach_the_tool(cx: &mut TestAppContext) {
    let screen = connected(cx);
    screen.open_backup(cx);
    screen.pick_format(cx, BackupFormat::Sql);
    // 처음 값은 `DROP` 넣기만 켜 둔 것이다. 둘을 뒤집는다.
    screen.click(cx, ("backup-option", 0_usize));
    screen.click(cx, ("backup-option", 1_usize));

    screen.click(cx, "backup-start");
    let path = screen.file("shop.sql");
    cx.simulate_new_path_selection(move |_| Some(path));
    let end = screen.wait_end(cx);
    assert!(end.starts_with("shop.sql 파일에 저장했습니다"), "{end}");
    let made = std::fs::read_to_string(screen.file("shop.sql")).unwrap();
    assert!(made.contains("format: Sql, content: All"), "{made}");
    assert!(made.contains("options: [NoOwnership]"), "{made}");
}

/// 숨기면 화면 아래에 진행이 보이고, 메뉴를 다시 누르면 도는 것을 보인다. 취소하면 만들던 파일이 남지 않는다.
#[gpui_kit::test]
fn hidden_backup_goes_on(cx: &mut TestAppContext) {
    let screen = connected(cx);
    screen.start_hanging(cx);

    press(cx, screen.handle, "escape");
    wait_gone(cx, screen.handle, "backup-running");
    let bar = screen.shown(cx, "backup-bar");
    assert!(bar.starts_with(&format!("백업 중 · {PLACE} · ")), "{bar}");
    assert!(!exists(cx, screen.handle, "backup-bar-close"));

    menu_named(cx, screen.handle, CONNECTION, BACKUP);
    wait_shown(cx, screen.handle, "backup-running");
    let busy = screen.shown(cx, "backup-busy");
    assert!(busy.contains("한 번에 하나만"), "{busy}");
    assert!(!exists(cx, screen.handle, "backup-bar"));

    screen.click(cx, "backup-cancel");
    assert_eq!(
        screen.wait_end(cx),
        "취소했습니다. 만들던 파일은 지웠습니다"
    );
    assert_eq!(screen.left(), [] as [String; 0]);
}

/// 숨긴 동안 끝나면 알리고, 닫을 때까지 결과를 화면 아래에 둔다.
#[gpui_kit::test]
fn hidden_backup_tells_when_it_ends(cx: &mut TestAppContext) {
    let screen = connected(cx);
    screen.start_hanging(cx);
    screen.click(cx, "backup-hide");
    wait_shown(cx, screen.handle, "backup-bar");

    let form = cx.update(|cx| screen.view.read(cx).running_backup(cx).unwrap());
    form.update(cx, BackupForm::cancel);
    wait_shown(cx, screen.handle, "backup-ended");
    let ended = format!("{PLACE} · 취소했습니다. 만들던 파일은 지웠습니다");
    assert_eq!(screen.shown(cx, "backup-ended"), ended);
    assert_eq!(screen.shown(cx, "backup-bar"), ended);

    screen.click(cx, "backup-bar-open");
    assert_eq!(
        screen.wait_end(cx),
        "취소했습니다. 만들던 파일은 지웠습니다"
    );
    press(cx, screen.handle, "escape");
    wait_gone(cx, screen.handle, "backup-end");
    assert!(!exists(cx, screen.handle, "backup-bar"));
}

/// 실패하면 도구의 줄을 보이고, 고르던 화면으로 돌아갈 수 있다.
#[gpui_kit::test]
fn failed_backup_shows_what_the_tool_said(cx: &mut TestAppContext) {
    let screen = connected(cx);
    screen.do_work(FakeWork::Fail);
    screen.open_backup(cx);
    screen.save_to(cx, "shop.dump");
    assert_eq!(
        screen.wait_end(cx),
        "백업하지 못했습니다. 만들던 파일은 지웠습니다"
    );
    assert_eq!(
        screen.shown(cx, ("backup-message", 1_usize)),
        "fake-tool: no such table"
    );
    assert_eq!(screen.left(), [] as [String; 0]);

    screen.do_work(FakeWork::Finish);
    screen.click(cx, "backup-again");
    screen.save_to(cx, "shop.dump");
    let end = screen.wait_end(cx);
    assert!(end.starts_with("shop.dump 파일에 저장했습니다"), "{end}");
}

/// 복원은 바뀌는 것을 확인해야 시작한다. 끝나면 트리를 다시 읽는다.
#[gpui_kit::test]
fn restore_needs_consent(cx: &mut TestAppContext) {
    let screen = connected(cx);
    wait_tree(cx, screen.handle, &screen.view);
    let mut bytes = ARCHIVE_HEAD.to_vec();
    bytes.extend((0..=255).cycle().take(200_000));
    screen.open_restore(cx, &bytes);
    assert_eq!(screen.shown(cx, "backup-place"), PLACE);
    assert_eq!(screen.shown(cx, "backup-file"), "가게.dump (195.3 KiB)");
    assert_eq!(
        screen.shown(cx, ("transfer-note", 0_usize)),
        "실패하거나 취소하면 모두 되돌립니다"
    );
    assert!(disabled(cx, screen.handle, "backup-start"));
    press(cx, screen.handle, "enter");
    let_settle(cx);
    assert!(exists(cx, screen.handle, "backup-start"));

    let before = calls(&screen.state, "schemas");
    screen.click(cx, "backup-consent");
    assert!(!disabled(cx, screen.handle, "backup-start"));
    screen.click(cx, "backup-start");
    let end = screen.wait_end(cx);
    assert!(end.starts_with("복원했습니다"), "{end}");
    assert_eq!(
        screen.shown(cx, ("backup-message", 0_usize)),
        read_text(&bytes)
    );
    settle(cx, |_| calls(&screen.state, "schemas") > before);
}

/// 다른 파일을 고르면 다시 확인해야 한다. 건너뛰기를 켜면 되돌리지 않는다고 알리고, 실패한 문장의 수를 보인다.
#[gpui_kit::test]
fn another_file_needs_new_consent(cx: &mut TestAppContext) {
    let screen = connected(cx);
    screen.do_work(FakeWork::TwoFailures);
    screen.open_restore(cx, ARCHIVE_HEAD);
    screen.click(cx, "backup-consent");
    assert!(!disabled(cx, screen.handle, "backup-start"));

    let sql = screen.file("shop.sql");
    std::fs::write(&sql, "-- shop\nSELECT 1;").unwrap();
    screen.click(cx, "backup-pick");
    answer_file(cx, &sql);
    settle(cx, |cx| {
        screen.shown(cx, "backup-file").starts_with("shop.sql")
    });
    screen.wait_tool(cx);
    assert!(disabled(cx, screen.handle, "backup-start"));

    screen.click(cx, ("backup-option", 0_usize));
    assert_eq!(
        screen.shown(cx, ("transfer-note", 0_usize)),
        "실패하거나 취소해도 앞부분은 복원된 채로 남습니다"
    );
    screen.click(cx, "backup-consent");
    screen.click(cx, "backup-start");
    let end = screen.wait_end(cx);
    assert!(end.contains("문장 2개가 실패했습니다"), "{end}");
}

/// 백업 파일이 아니면 창을 열지 않고 알린다.
#[gpui_kit::test]
fn other_files_are_refused(cx: &mut TestAppContext) {
    let screen = connected(cx);
    let path = screen.file("사진.gz");
    std::fs::write(&path, b"\x1f\x8b\x08").unwrap();
    menu_named(cx, screen.handle, CONNECTION, RESTORE);
    answer_file(cx, &path);
    wait_shown(cx, screen.handle, "backup-refused");
    let refused = screen.shown(cx, "backup-refused");
    assert!(refused.contains("복원할 수 없는 파일"), "{refused}");
    assert!(!exists(cx, screen.handle, "backup-place"));
}

/// DB를 백업하는 드라이버는 연결 행에, 스키마를 백업하는 드라이버는 스키마 행에 복원이 있다. 테이블은 백업만 한다.
#[gpui_kit::test]
fn menus_follow_the_backup_unit(cx: &mut TestAppContext) {
    let screen = connected(cx);
    expand_public(cx, screen.handle, &screen.view);
    let has = |cx: &mut TestAppContext, id: ElementId| {
        let texts = menu_texts(cx, screen.handle, id);
        [BACKUP, RESTORE].map(|item| texts.iter().any(|text| text == item))
    };
    let public = tree_node(cx, &screen.view, &["public"]);
    let orders = tree_node(cx, &screen.view, &["public", "orders"]);
    assert_eq!(has(cx, CONNECTION.into()), [true, true]);
    assert_eq!(
        has(cx, ("tree-node", public as usize).into()),
        [true, false]
    );
    assert_eq!(
        has(cx, ("tree-node", orders as usize).into()),
        [true, false]
    );

    let table = ("tree-node", orders as usize);
    menu_named(cx, screen.handle, table, BACKUP);
    screen.wait_tool(cx);
    assert_eq!(
        screen.shown(cx, "backup-place"),
        format!("{PLACE} · public.orders")
    );
}

#[gpui_kit::test]
fn schemas_are_restored_where_they_are_databases(cx: &mut TestAppContext) {
    let screen = open(cx, SqlDialect::MySql);
    know_tools(cx);
    connect_with(cx, screen.handle, &screen.view, &screen.state, "pw");
    expand_public(cx, screen.handle, &screen.view);
    let connection = menu_texts(cx, screen.handle, CONNECTION);
    assert!(
        !connection.iter().any(|text| text == BACKUP),
        "{connection:?}"
    );
    let public = tree_node(cx, &screen.view, &["public"]);
    let schema = menu_texts(cx, screen.handle, ("tree-node", public as usize));
    assert!(schema.iter().any(|text| text == RESTORE), "{schema:?}");

    menu_named(cx, screen.handle, ("tree-node", public as usize), BACKUP);
    screen.wait_tool(cx);
    assert_eq!(screen.shown(cx, "backup-place"), "로컬 PG · public");
}

/// 읽기 전용 연결에는 복원하지 못한다. 운영 연결이면 표시를 보인다.
#[gpui_kit::test]
fn read_only_connection_is_not_restored(cx: &mut TestAppContext) {
    let screen = open(cx, SqlDialect::Postgres);
    know_tools(cx);
    let handle = screen.handle;
    add_marked_connection(cx, handle, &screen.view, "운영", true, true);
    connect_item(cx, handle, &screen.view, &screen.state, 0);
    menu_named(cx, handle, CONNECTION, RESTORE);
    let_settle(cx);
    assert!(!cx.did_prompt_for_paths(), "꺼 둔 항목이다");
    press(cx, handle, "escape");

    screen.open_backup(cx);
    assert!(exists(cx, handle, "backup-production"));
}

/// 저장하지 않은 비밀번호는 다시 묻는다. 앱은 연결한 뒤 비밀번호를 들고 있지 않다.
#[gpui_kit::test]
fn unsaved_password_is_asked_again(cx: &mut TestAppContext) {
    let screen = open(cx, SqlDialect::Postgres);
    know_tools(cx);
    let handle = screen.handle;
    save_profile(cx, &screen.view, "묻기 PG", PasswordStorage::Ask, None);
    click(cx, handle, CONNECTION);
    click(cx, handle, "conn-connect");
    wait_prompt(cx, handle);
    assert!(!exists(cx, handle, "conn-prompt-note"));
    answer_prompt(cx, handle, &screen.view, "pw");
    super::wait_connected(cx, &screen.view);

    menu_named(cx, handle, CONNECTION, BACKUP);
    wait_prompt(cx, handle);
    let note = screen.shown(cx, "conn-prompt-note");
    assert!(note.contains("비밀번호를 다시 입력"), "{note}");
    let connects = screen.state.connects.load(Ordering::SeqCst);
    answer_prompt(cx, handle, &screen.view, "typed");
    screen.wait_tool(cx);
    screen.save_to(cx, "ask.dump");
    screen.wait_end(cx);
    let made = std::fs::read_to_string(screen.file("ask.dump")).unwrap();
    assert!(made.contains("password 5"), "{made}");
    assert_eq!(
        screen.state.connects.load(Ordering::SeqCst),
        connects,
        "앱의 연결은 그대로다"
    );
}

/// 연결한 뒤 다른 서버로 고친 연결이면 트리와 다른 서버를 백업하게 되므로 하지 않는다.
#[gpui_kit::test]
fn changed_connection_must_reconnect(cx: &mut TestAppContext) {
    let screen = connected(cx);
    let mut profile = profiles(cx, &screen.view).remove(0);
    let ProfileTarget::Network(target) = &mut profile.target else {
        panic!("네트워크 연결이다");
    };
    target.host = "other".into();
    let store = cx.update(|cx| screen.view.read(cx).store.clone());
    store.update(cx, |store, cx| {
        store.upsert(profile, SecretChanges::password(SecretChange::Keep), cx);
    });
    wait_saved(cx, &screen.view);

    menu_named(cx, screen.handle, CONNECTION, BACKUP);
    wait_shown(cx, screen.handle, "backup-refused");
    let refused = screen.shown(cx, "backup-refused");
    assert!(refused.contains("연결 설정이 바뀌었습니다"), "{refused}");
    assert!(!exists(cx, screen.handle, "backup-place"));
}

/// 도는 백업이 있으면 앱을 닫기 전에 묻는다. 닫으면 도구를 멈추고 만들던 파일을 지운다.
#[gpui_kit::test]
fn closing_the_app_asks_about_the_backup(cx: &mut TestAppContext) {
    let screen = connected(cx);
    screen.start_hanging(cx);
    screen.click(cx, "backup-hide");
    wait_shown(cx, screen.handle, "backup-bar");

    assert!(!request_close(cx, screen.handle));
    wait_shown(cx, screen.handle, "backup-stop-text");
    screen.click(cx, "backup-stop-cancel");
    wait_gone(cx, screen.handle, "backup-stop-text");
    let_settle(cx);
    assert!(exists(cx, screen.handle, "backup-bar"));

    assert!(!request_close(cx, screen.handle));
    wait_shown(cx, screen.handle, "backup-stop-close");
    click(cx, screen.handle, "backup-stop-close");
    settle(cx, window_closed);
    assert_eq!(screen.left(), [] as [String; 0]);
}

/// 도구가 없는 드라이버에는 메뉴가 없다.
#[gpui_kit::test]
fn drivers_without_tools_have_no_menu(cx: &mut TestAppContext) {
    let (handle, _view, _state, _fx) = super::connected(cx);
    render(cx, handle);
    let texts = menu_texts(cx, handle, CONNECTION);
    assert!(
        !texts.iter().any(|text| text == BACKUP || text == RESTORE),
        "{texts:?}"
    );
}
