//! 설정(#84): 앱이 뜰 때 읽은 설정 파일로 저절로 띄우기와 하나면 바로 넣기가 바뀐다. 이 빌드가 쓰면 안 되는 파일이면
//! 기본값으로 동작한다. 설정 창(`설정` 단추, Ctrl+,)에서 바꾸고 저장하면 파일과 자동완성이 바뀐다.

use dadb_config::{
    LanguageSetting, SETTINGS_FILE, SETTINGS_VERSION, SettingsProblem, read_settings,
};
use dadb_core::KeywordCaseMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    Fixture, click, disabled, edit_sql, editor_text, exists, has, let_settle, menu, open_with,
    press, settle, shown, type_keys,
};
use crate::main_view::{MainView, Probes, SETTINGS_KEY};
use crate::settings::{AppSettings, SettingsFile};
use crate::settings_dialog::SettingsForm;

/// 이 빌드보다 한 단계 새 설정 파일의 버전.
const NEWER: i64 = SETTINGS_VERSION as i64 + 1;

/// 더 새 앱이 쓴 설정 파일. `rest`는 버전 줄 뒤의 글이다.
fn newer_settings(rest: &str) -> String {
    format!("version = {NEWER}\n{rest}")
}

/// 설정 폴더에 `settings.toml`을 `text`로 둔 채 창을 열고, 설정을 읽을 때까지 기다린다.
pub(super) fn open_with_settings(
    cx: &mut TestAppContext,
    text: &str,
) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fixture = Fixture::new();
    std::fs::write(fixture.dir.path().join(SETTINGS_FILE), text).unwrap();
    let (handle, view, _) = open_with(cx, &fixture, Probes::default());
    settle(cx, |cx| {
        cx.update(|cx| AppSettings::get(cx).file != SettingsFile::Unread)
    });
    (handle, view, fixture)
}

/// 저절로 띄우기를 끄면 글자를 쳐도 메뉴가 열리지 않는다. Ctrl+Space로 연 메뉴는 이어 치는 글자로 좁혀지고, 닫은
/// 뒤에는 다시 글자로 열리지 않는다.
#[gpui_kit::test]
fn auto_popup_off_opens_only_on_request(cx: &mut TestAppContext) {
    let (handle, view, _fx) =
        open_with_settings(cx, "version = 1\n\n[completion]\nauto_popup = false\n");
    assert!(!cx.update(|cx| AppSettings::completion(cx).auto_popup));
    edit_sql(cx, handle, &view, "", 0);

    type_keys(cx, handle, "s");
    let_settle(cx);
    assert_eq!(menu(cx, &view), [] as [String; 0], "글자로는 열리지 않는다");

    press(cx, handle, "ctrl-space");
    settle(cx, |cx| has(&menu(cx, &view), "select"));
    assert!(has(&menu(cx, &view), "set"));

    type_keys(cx, handle, "e");
    type_keys(cx, handle, "l");
    settle(cx, |cx| {
        let shown = menu(cx, &view);
        has(&shown, "select") && !has(&shown, "set")
    });

    press(cx, handle, "escape");
    assert_eq!(menu(cx, &view), [] as [String; 0]);
    type_keys(cx, handle, "e");
    let_settle(cx);
    assert_eq!(
        menu(cx, &view),
        [] as [String; 0],
        "닫은 메뉴는 글자로 다시 열리지 않는다"
    );
    assert_eq!(editor_text(cx, &view), "sele");
}

/// 저절로 띄우기를 끈 채 Ctrl+Space로 연 메뉴는, 글자로 요청한 메뉴가 열리기 전에 다음 글자를 쳐도 이어 간다. GPUI
/// Kit은 편집마다 요청한 메뉴 작업을 버리므로, 그사이 에디터가 적는 "닫힘"으로 다음 글자가 메뉴를 놓치면 안 된다.
#[gpui_kit::test]
fn requested_menu_survives_fast_typing(cx: &mut TestAppContext) {
    let (handle, view, _fx) =
        open_with_settings(cx, "version = 1\n\n[completion]\nauto_popup = false\n");
    edit_sql(cx, handle, &view, "s", 1);
    press(cx, handle, "ctrl-space");
    settle(cx, |cx| has(&menu(cx, &view), "select"));

    // 글자마다 따로 고치되 그사이 실행기를 돌리지 않는다. 첫 글자가 요청한 메뉴 작업은 돌기 전에 버려진다.
    for key in ["e", "l"] {
        cx.update_window(handle, |_, window, cx| window.input(key, cx))
            .unwrap();
    }
    settle(cx, |cx| {
        let shown = menu(cx, &view);
        has(&shown, "select") && !has(&shown, "set")
    });
}

/// 하나면 바로 넣기를 끄면 Ctrl+Space는 후보가 하나여도 메뉴를 띄운다.
#[gpui_kit::test]
fn single_insert_off_shows_menu(cx: &mut TestAppContext) {
    let (handle, view, _fx) =
        open_with_settings(cx, "version = 1\n\n[completion]\nsingle_insert = false\n");
    edit_sql(cx, handle, &view, "selec", 5);

    press(cx, handle, "ctrl-space");
    settle(cx, |cx| menu(cx, &view) == ["select"]);
    assert_eq!(editor_text(cx, &view), "selec");
}

/// 설정 파일이 없을 때(기본값) Ctrl+Space는 하나뿐인 후보를 바로 넣는다. 위 테스트와 같은 글이다.
#[gpui_kit::test]
fn single_insert_by_default(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_with_settings(cx, "version = 1\n");
    assert_eq!(
        cx.update(|cx| AppSettings::get(cx).file),
        SettingsFile::Writable
    );
    edit_sql(cx, handle, &view, "selec", 5);

    press(cx, handle, "ctrl-space");
    settle(cx, |cx| editor_text(cx, &view) == "select ");
    assert_eq!(menu(cx, &view), [] as [String; 0]);
}

/// 더 높은 버전의 설정 파일은 읽지 않고 기본값으로 동작한다(글자로 메뉴가 열린다). 파일은 그대로 둔다.
#[gpui_kit::test]
fn newer_settings_file_keeps_defaults(cx: &mut TestAppContext) {
    let text = newer_settings("\n[completion]\nauto_popup = false\n");
    let (handle, view, fx) = open_with_settings(cx, &text);
    assert_eq!(
        cx.update(|cx| AppSettings::get(cx).file),
        SettingsFile::Kept(SettingsProblem::NewerVersion { found: NEWER })
    );
    edit_sql(cx, handle, &view, "", 0);

    type_keys(cx, handle, "s");
    settle(cx, |cx| has(&menu(cx, &view), "select"));
    assert_eq!(
        std::fs::read_to_string(fx.dir.path().join(SETTINGS_FILE)).unwrap(),
        text
    );
}

// ---- 설정 창

/// 떠 있는 설정 창의 내용.
fn form(cx: &mut TestAppContext, view: &Entity<MainView>) -> Entity<SettingsForm> {
    cx.update(|cx| {
        view.read(cx)
            .settings_form
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade)
    })
    .expect("설정 창이 떠 있다")
}

/// `설정` 단추로 창을 열고 `자동완성`을 고른다.
fn open_dialog(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "settings-open");
    cx.run_until_parked();
    assert!(exists(cx, handle, "settings-save"), "설정 창이 뜬다");
    click(cx, handle, "settings-section-completion");
    cx.run_until_parked();
}

/// [저장]을 누르고 창이 닫힐 때까지 기다린다.
fn save_and_wait(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "settings-save");
    settle(cx, |cx| !exists(cx, handle, "settings-save"));
}

/// 단추와 단축키로 창을 열고, [취소]로 닫는다. 창 안에서는 단축키가 다시 열지 않는다.
#[gpui_kit::test]
fn settings_dialog_opens_by_button_and_key(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_with_settings(cx, "version = 1\n");
    open_dialog(cx, handle);
    assert!(exists(cx, handle, "settings-section-completion"));
    assert!(!exists(cx, handle, "settings-file-notice"));
    click(cx, handle, "settings-cancel");
    cx.run_until_parked();
    assert!(!exists(cx, handle, "settings-save"));

    edit_sql(cx, handle, &view, "", 0);
    press(cx, handle, SETTINGS_KEY.0);
    assert!(exists(cx, handle, "settings-save"), "단축키로 뜬다");
    let opened = form(cx, &view).entity_id();
    press(cx, handle, SETTINGS_KEY.0);
    assert_eq!(
        form(cx, &view).entity_id(),
        opened,
        "떠 있는 창을 다시 열지 않는다"
    );
    assert!(exists(cx, handle, "settings-save"));
}

/// 바꾸고 저장하면 파일에 쓰고, 열린 에디터의 자동완성이 바로 바뀐다.
#[gpui_kit::test]
fn saved_settings_change_file_and_completion(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_with_settings(cx, "version = 1\n");
    open_dialog(cx, handle);
    click(cx, handle, "settings-auto-popup");
    click(cx, handle, "settings-table-alias");
    let form = form(cx, &view);
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| {
            form.choose_keyword_case(KeywordCaseMode::Upper, window, cx);
        });
    })
    .unwrap();
    save_and_wait(cx, handle);

    let saved = read_settings(fx.dir.path());
    assert_eq!(saved.problem, None);
    let completion = saved.settings.completion;
    assert!(!completion.auto_popup);
    assert!(!completion.table_alias);
    assert_eq!(completion.keyword_case, KeywordCaseMode::Upper);
    assert!(completion.single_insert && completion.space_after && completion.functions);
    assert_eq!(cx.update(|cx| AppSettings::completion(cx)), completion);

    edit_sql(cx, handle, &view, "", 0);
    type_keys(cx, handle, "s");
    let_settle(cx);
    assert_eq!(menu(cx, &view), [] as [String; 0], "저절로 띄우지 않는다");
    press(cx, handle, "ctrl-space");
    settle(cx, |cx| has(&menu(cx, &view), "SELECT"));
}

/// 언어를 고르고 저장하면 파일에 쓴다. 창을 열면 `일반`에서 지금 고른 언어를 보인다.
#[gpui_kit::test]
fn saved_language_is_written(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_with_settings(cx, "version = 4\n[ui]\nlanguage = \"ko\"\n");
    click(cx, handle, "settings-open");
    cx.run_until_parked();
    assert!(
        exists(cx, handle, "settings-language"),
        "`일반`이 먼저 보인다"
    );
    let form = form(cx, &view);
    assert_eq!(
        form.read_with(cx, |form, _| form.settings().language),
        LanguageSetting::Korean
    );
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| {
            form.choose_language(LanguageSetting::English, window, cx);
        });
    })
    .unwrap();
    save_and_wait(cx, handle);

    let saved = read_settings(fx.dir.path());
    assert_eq!(saved.problem, None);
    assert_eq!(saved.settings.language, LanguageSetting::English);
}

/// [취소]는 고친 것을 버린다. 파일도 만들지 않는다.
#[gpui_kit::test]
fn cancel_keeps_settings(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fixture = Fixture::new();
    let (handle, view, _) = open_with(cx, &fixture, Probes::default());
    settle(cx, |cx| {
        cx.update(|cx| AppSettings::get(cx).file == SettingsFile::Writable)
    });
    let before = cx.update(|cx| AppSettings::get(cx));

    open_dialog(cx, handle);
    click(cx, handle, "settings-auto-popup");
    assert!(!form(cx, &view).read_with(cx, |form, _| form.settings().completion.auto_popup));
    click(cx, handle, "settings-cancel");
    let_settle(cx);

    assert_eq!(cx.update(|cx| AppSettings::get(cx)), before);
    assert!(!fixture.dir.path().join(SETTINGS_FILE).exists());
    open_dialog(cx, handle);
    assert!(
        form(cx, &view).read_with(cx, |form, _| form.settings().completion.auto_popup),
        "다시 열면 지금 설정이다"
    );
}

/// 이 빌드가 쓰면 안 되는 파일이면 창이 그렇다고 알리고, 저장한 설정은 이번 실행에만 쓰고 파일은 두는 것을 확인한다.
#[gpui_kit::test]
fn kept_file_is_announced_and_not_written(cx: &mut TestAppContext) {
    let text = newer_settings("\n[completion]\nauto_popup = true\n");
    let (handle, view, fx) = open_with_settings(cx, &text);
    open_dialog(cx, handle);
    let notice = shown(cx, handle, "settings-file-notice").expect("안내가 보인다");
    assert!(notice.contains(&format!("새 형식({NEWER})")), "{notice}");
    assert!(notice.contains("이번 실행에만"), "{notice}");

    click(cx, handle, "settings-auto-popup");
    save_and_wait(cx, handle);
    assert!(!cx.update(|cx| AppSettings::completion(cx).auto_popup));
    assert_eq!(
        std::fs::read_to_string(fx.dir.path().join(SETTINGS_FILE)).unwrap(),
        text
    );
    edit_sql(cx, handle, &view, "", 0);
    type_keys(cx, handle, "s");
    let_settle(cx);
    assert_eq!(menu(cx, &view), [] as [String; 0]);
}

/// 시작할 때 깨져 있던 파일을 실행 중에 고쳐도, 그 실행의 [저장]은 고친 파일을 기본값에서 나온 설정으로 덮지
/// 않는다(#118).
#[gpui_kit::test]
fn repaired_file_is_not_overwritten_in_same_run(cx: &mut TestAppContext) {
    let (handle, _view, fx) = open_with_settings(cx, "version = 1\n[completion\n");
    assert_eq!(
        cx.update(|cx| AppSettings::get(cx).file),
        SettingsFile::Kept(SettingsProblem::Invalid)
    );
    let path = fx.dir.path().join(SETTINGS_FILE);
    let repaired = "version = 1\n\n[completion]\nspace_after = false\n";
    std::fs::write(&path, repaired).unwrap();

    open_dialog(cx, handle);
    assert!(exists(cx, handle, "settings-file-notice"));
    click(cx, handle, "settings-auto-popup");
    save_and_wait(cx, handle);

    assert!(!cx.update(|cx| AppSettings::completion(cx).auto_popup));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), repaired);
}

/// 창을 연 뒤 더 새 앱이 설정 파일을 쓰면, [저장]은 파일을 두고 창에 그 사실을 알린다. 설정은 이번 실행에 쓴다.
/// 다시 [저장]하면 닫는다.
#[gpui_kit::test]
fn file_kept_while_open_is_announced(cx: &mut TestAppContext) {
    let (handle, _view, fx) = open_with_settings(cx, "version = 1\n");
    open_dialog(cx, handle);
    assert!(!exists(cx, handle, "settings-file-notice"));
    let newer = newer_settings("");
    let path = fx.dir.path().join(SETTINGS_FILE);
    std::fs::write(&path, &newer).unwrap();

    click(cx, handle, "settings-auto-popup");
    click(cx, handle, "settings-save");
    settle(cx, |cx| exists(cx, handle, "settings-file-notice"));
    let notice = shown(cx, handle, "settings-file-notice").expect("안내가 보인다");
    assert!(notice.contains(&format!("새 형식({NEWER})")), "{notice}");
    assert!(exists(cx, handle, "settings-save"), "창은 열려 있다");
    assert!(!cx.update(|cx| AppSettings::completion(cx).auto_popup));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);

    save_and_wait(cx, handle);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
}

/// 파일에 쓰지 못하면 창에 알리고 열어 둔다. 설정은 이번 실행에 쓴다. 다시 [저장]하면 쓴다.
#[gpui_kit::test]
fn failed_write_is_shown_and_can_retry(cx: &mut TestAppContext) {
    let (handle, _view, fx) = open_with_settings(cx, "version = 1\n");
    // 바꿔 쓰기의 임시 파일 자리에 폴더를 두어 쓰기가 실패하게 한다.
    let blocker = fx
        .dir
        .path()
        .join(format!("{SETTINGS_FILE}.{}.tmp", std::process::id()));
    std::fs::create_dir(&blocker).unwrap();

    open_dialog(cx, handle);
    click(cx, handle, "settings-space-after");
    click(cx, handle, "settings-save");
    settle(cx, |cx| exists(cx, handle, "settings-error"));
    let error = shown(cx, handle, "settings-error").expect("까닭이 보인다");
    assert!(error.starts_with("설정 파일에 쓰지 못했습니다"), "{error}");
    assert!(exists(cx, handle, "settings-save"), "창은 열려 있다");
    assert!(!cx.update(|cx| AppSettings::completion(cx).space_after));
    assert!(
        read_settings(fx.dir.path()).settings.completion.space_after,
        "파일은 그대로다"
    );

    std::fs::remove_dir(&blocker).unwrap();
    save_and_wait(cx, handle);
    assert!(!read_settings(fx.dir.path()).settings.completion.space_after);
}

// ---- SQL 템플릿(#178)

/// 설정 창의 `SQL 템플릿`을 연다.
fn open_snippets(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "settings-open");
    cx.run_until_parked();
    click(cx, handle, "settings-section-snippets");
    cx.run_until_parked();
}

/// 입력란 하나를 눌러 모두 고르고 `text`를 친다.
fn fill_field(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str, text: &str) {
    click(cx, handle, id);
    press(cx, handle, SELECT_ALL);
    type_keys(cx, handle, text);
}

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

/// 추가한 템플릿은 저장하면 파일에 남고, 열린 에디터에서 바로 쓴다. 기본값으로 되돌리면 파일에서 사라진다.
#[gpui_kit::test]
fn an_added_snippet_is_saved_and_used(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_with_settings(cx, "version = 5\n");
    open_snippets(cx, handle);
    click(cx, handle, "settings-snippet-add");
    cx.run_until_parked();
    assert!(disabled(cx, handle, "settings-save"));
    assert_eq!(
        shown(cx, handle, "settings-snippet-problem").as_deref(),
        Some("템플릿 이름을 입력하세요")
    );
    // 추가하면 이름 칸에 커서가 있다.
    type_keys(cx, handle, "zz");
    fill_field(cx, handle, "settings-snippet-about", "mine");
    fill_field(cx, handle, "settings-snippet-body", "VALUES (${a});");
    assert!(!exists(cx, handle, "settings-snippet-problem"));
    save_and_wait(cx, handle);

    let saved = read_settings(fx.dir.path()).settings.snippets;
    let saved = saved.expect("바꾼 목록을 적는다");
    assert_eq!(saved.len(), dadb_core::builtin_snippets().len() + 1);
    let added = saved.last().expect("끝에 추가한다");
    assert_eq!(
        [&*added.name, &*added.about, &*added.body],
        ["zz", "mine", "VALUES (${a});"]
    );

    edit_sql(cx, handle, &view, "", 0);
    type_keys(cx, handle, "zz");
    settle(cx, |cx| menu(cx, &view) == ["zz"]);
    press(cx, handle, "enter");
    assert_eq!(editor_text(cx, &view), "VALUES (a);");

    open_snippets(cx, handle);
    click(cx, handle, "settings-snippet-reset");
    save_and_wait(cx, handle);
    assert_eq!(read_settings(fx.dir.path()).settings.snippets, None);
}

/// 목록이 길어 끝이 가려 있어도, 추가하면 새 줄이 다 보인다.
#[gpui_kit::test]
fn an_added_snippet_is_scrolled_into_view(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = open_with_settings(cx, "version = 5\n");
    open_snippets(cx, handle);
    for _ in 0..3 {
        click(cx, handle, "settings-snippet-add");
        cx.run_until_parked();
        type_keys(cx, handle, "zz");
    }
    let last = dadb_core::builtin_snippets().len() + 2;
    let (view_box, row) = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            (
                window.find("settings-snippets").bounds(),
                window.find(("settings-snippet", last)).bounds(),
            )
        })
        .unwrap();
    assert!(
        view_box.top() <= row.top() && row.bottom() <= view_box.bottom(),
        "{view_box:?} {row:?}"
    );
}

/// 저장할 수 없는 이름이면 다른 묶음에서도 이유가 보이고 저장이 막힌다. 그 템플릿을 지우면 풀린다.
#[gpui_kit::test]
fn a_taken_name_blocks_saving(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_with_settings(cx, "version = 5\n");
    open_snippets(cx, handle);
    click(cx, handle, "settings-snippet-add");
    cx.run_until_parked();
    type_keys(cx, handle, "SF");
    click(cx, handle, "settings-section-completion");
    cx.run_until_parked();
    assert_eq!(
        shown(cx, handle, "settings-snippet-problem").as_deref(),
        Some("이름이 같은 템플릿이 있습니다: SF")
    );
    assert!(disabled(cx, handle, "settings-save"));

    click(cx, handle, "settings-section-snippets");
    cx.run_until_parked();
    click(cx, handle, "settings-snippet-remove");
    cx.run_until_parked();
    assert!(!disabled(cx, handle, "settings-save"));
    assert_eq!(
        form(cx, &view).read_with(cx, |form, _| form.settings().snippets),
        None,
        "처음 목록과 같다"
    );
}

/// 모두 지워 저장하면 자동완성에 나오지 않는다.
#[gpui_kit::test]
fn every_snippet_can_be_deleted(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_with_settings(cx, "version = 5\n");
    open_snippets(cx, handle);
    for _ in dadb_core::builtin_snippets() {
        click(cx, handle, "settings-snippet-remove");
        cx.run_until_parked();
    }
    assert!(disabled(cx, handle, "settings-snippet-remove"));
    save_and_wait(cx, handle);

    assert_eq!(
        read_settings(fx.dir.path()).settings.snippets,
        Some(Vec::new())
    );
    edit_sql(cx, handle, &view, "", 0);
    type_keys(cx, handle, "wq");
    let_settle(cx);
    assert_eq!(menu(cx, &view), [] as [String; 0]);
}
