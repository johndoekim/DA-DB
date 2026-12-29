//! 단축키 바꾸기(#188): 설정 창의 `단축키`에서 바꾼 키를 저장하면 바로 새 키로 돈다. 옛 키로는 돌지 않는다.

use dadb_config::read_settings;
use dadb_core::with_language;
use gpui_kit::{AnyWindowHandle, TestAppContext};

use super::settings::open_with_settings;
use super::{
    click, connected, disabled, edit_sql, exists, let_settle, press, settle, shown, type_keys,
};
use crate::settings::AppSettings;
use crate::shortcuts::{Command, SPECS};

/// 설정 창에서 명령이 놓인 번호.
fn row(command: Command) -> usize {
    SPECS
        .iter()
        .position(|spec| spec.command == command)
        .unwrap()
}

fn open_shortcuts(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "settings-open");
    cx.run_until_parked();
    click(cx, handle, "settings-section-shortcuts");
    cx.run_until_parked();
}

/// 찾는 칸에 `text`를 넣어 줄을 좁힌다. 목록이 길어 가려진 줄은 누를 수 없다.
fn find(cx: &mut TestAppContext, handle: AnyWindowHandle, text: &str) {
    click(cx, handle, "settings-shortcut-search");
    press(cx, handle, "ctrl-a");
    type_keys(cx, handle, text);
}

fn change(cx: &mut TestAppContext, handle: AnyWindowHandle, command: Command, key: &str) {
    find(cx, handle, command.spec().label.get());
    click(cx, handle, ("settings-shortcut-change", row(command)));
    cx.run_until_parked();
    press(cx, handle, key);
}

fn keys(cx: &mut TestAppContext, handle: AnyWindowHandle, command: Command) -> Option<String> {
    shown(cx, handle, ("settings-shortcut-keys", row(command)))
}

fn note(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    shown(cx, handle, "settings-shortcut-note")
}

fn save(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "settings-save");
    settle(cx, |cx| !exists(cx, handle, "settings-save"));
}

fn choose(cx: &mut TestAppContext, id: &str, keys: &[&str]) {
    cx.update(|cx| {
        let mut settings = AppSettings::get(cx).settings;
        let keys = keys.iter().map(|key| (*key).to_owned()).collect();
        settings.shortcuts.insert(id.to_owned(), keys);
        AppSettings::set(settings, cx);
    });
    cx.run_until_parked();
}

/// 바꾼 키는 저장하면 파일에 남고 바로 쓴다. 옛 키로는 돌지 않는다. 기본값으로 되돌리면 파일에서 사라진다. 취소하면
/// 그대로다.
#[gpui_kit::test]
fn a_changed_key_is_saved_and_used(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_with_settings(cx, "version = 7\n");
    open_shortcuts(cx, handle);
    change(cx, handle, Command::Settings, "f9");
    assert_eq!(keys(cx, handle, Command::Settings).as_deref(), Some("F9"));
    assert_eq!(note(cx, handle), None);
    save(cx, handle);
    let saved = read_settings(fx.dir.path()).settings.shortcuts;
    assert_eq!(saved.get("window.settings"), Some(&vec!["f9".to_owned()]));
    assert_eq!(saved.len(), 1, "바꾼 명령만 적는다");

    edit_sql(cx, handle, &view, "", 0);
    press(cx, handle, "ctrl-,");
    assert!(!exists(cx, handle, "settings-save"), "옛 키");
    press(cx, handle, "f9");
    assert!(exists(cx, handle, "settings-save"), "새 키");

    click(cx, handle, "settings-section-shortcuts");
    cx.run_until_parked();
    find(cx, handle, "F9");
    click(
        cx,
        handle,
        ("settings-shortcut-reset", row(Command::Settings)),
    );
    save(cx, handle);
    assert!(read_settings(fx.dir.path()).settings.shortcuts.is_empty());
    press(cx, handle, "ctrl-,");
    assert!(exists(cx, handle, "settings-save"), "기본 키로 돌아왔다");

    // 저장하지 않고 닫으면 고른 키를 쓰지 않는다.
    click(cx, handle, "settings-section-shortcuts");
    cx.run_until_parked();
    change(cx, handle, Command::Settings, "f9");
    click(cx, handle, "settings-cancel");
    cx.run_until_parked();
    assert!(read_settings(fx.dir.path()).settings.shortcuts.is_empty());
    press(cx, handle, "f9");
    assert!(!exists(cx, handle, "settings-save"), "저장하지 않은 키");
    press(cx, handle, "ctrl-,");
    assert!(exists(cx, handle, "settings-save"), "키는 그대로다");
}

/// 키를 기다리는 동안 누른 키는 앱의 다른 일을 하지 않는다. 받지 않는 키면 까닭을 알리고 계속 기다린다. Esc는
/// 기다리기만 그만두고 설정 창은 그대로 둔다.
#[gpui_kit::test]
fn waiting_takes_every_key(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = open_with_settings(cx, "version = 7\n");
    open_shortcuts(cx, handle);
    change(cx, handle, Command::RunAll, "a");
    assert_eq!(
        keys(cx, handle, Command::RunAll).as_deref(),
        Some("키를 누르세요")
    );
    assert!(note(cx, handle).unwrap().starts_with("글자를 넣거나"));
    press(cx, handle, "shift-space");
    assert!(note(cx, handle).unwrap().starts_with("한글 입력기"));
    press(cx, handle, "ctrl-z");
    assert!(note(cx, handle).unwrap().contains("바꿀 수 없습니다"));

    press(cx, handle, "escape");
    assert!(exists(cx, handle, "settings-save"), "설정 창은 그대로다");
    assert_eq!(keys(cx, handle, Command::RunAll).as_deref(), Some("Alt+X"));
    assert_eq!(note(cx, handle), None, "까닭도 치운다");
    press(cx, handle, "escape");
    assert!(!exists(cx, handle, "settings-save"), "이제 창을 닫는다");
}

/// 다른 명령이 쓰던 키를 고르면 그 명령에서 빼고 알린다. 창 전체와 안쪽이 겹치면 둘 다 두고 어느 쪽이 먼저인지 알린다.
#[gpui_kit::test]
fn overlaps_are_told(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = open_with_settings(cx, "version = 7\n");
    open_shortcuts(cx, handle);
    change(cx, handle, Command::RunAll, "ctrl-o");
    assert_eq!(keys(cx, handle, Command::RunAll).as_deref(), Some("Ctrl+O"));
    assert_eq!(
        note(cx, handle).as_deref(),
        Some("'SQL 파일 열기'에 쓰던 키라 그 명령에서는 뺐습니다")
    );
    find(cx, handle, "SQL 파일 열기");
    assert_eq!(keys(cx, handle, Command::OpenFile).as_deref(), Some("없음"));
    assert!(disabled(
        cx,
        handle,
        ("settings-shortcut-clear", row(Command::OpenFile))
    ));

    // 기본값으로 되돌리면 이번에는 `전체 실행`에서 뺀다.
    click(
        cx,
        handle,
        ("settings-shortcut-reset", row(Command::OpenFile)),
    );
    cx.run_until_parked();
    assert_eq!(
        note(cx, handle).as_deref(),
        Some("'전체 실행'에 쓰던 키라 그 명령에서는 뺐습니다")
    );
    find(cx, handle, "전체 실행");
    assert_eq!(keys(cx, handle, Command::RunAll).as_deref(), Some("없음"));

    change(cx, handle, Command::RunAll, "f2");
    assert_eq!(
        note(cx, handle).as_deref(),
        Some("결과 표에서는 '셀 편집'이 먼저 실행됩니다")
    );
    click(cx, handle, "settings-shortcut-reset-all");
    cx.run_until_parked();
    assert_eq!(keys(cx, handle, Command::RunAll).as_deref(), Some("Alt+X"));
    assert!(disabled(cx, handle, "settings-shortcut-reset-all"));
}

/// 이름과 키로 찾는다. 맞는 것이 없으면 그렇게 알린다.
#[gpui_kit::test]
fn search_narrows_by_name_and_key(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = open_with_settings(cx, "version = 7\n");
    open_shortcuts(cx, handle);
    find(cx, handle, "롤백");
    assert!(keys(cx, handle, Command::Rollback).is_some());
    assert!(keys(cx, handle, Command::Commit).is_none());
    find(cx, handle, "alt+x");
    assert!(keys(cx, handle, Command::RunAll).is_some());
    assert!(keys(cx, handle, Command::Rollback).is_none());
    find(cx, handle, "zzz");
    assert_eq!(
        shown(cx, handle, "settings-shortcut-none").as_deref(),
        Some("맞는 명령이 없습니다")
    );
}

/// 실행 키를 바꾸면 에디터에서 새 키로 실행하고 Ctrl+Enter로는 실행하지 않는다. 안내 글의 키도 바뀐다.
#[gpui_kit::test]
fn the_run_key_changes_in_the_editor(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    choose(cx, "sql.run", &["f5"]);
    assert_eq!(
        shown(cx, handle, "result-empty").as_deref(),
        Some("SQL을 쓰고 실행하면 결과가 여기에 나옵니다(F5)")
    );
    edit_sql(cx, handle, &view, "fake rows 3", 3);
    press(cx, handle, "ctrl-enter");
    let_settle(cx);
    assert!(exists(cx, handle, "result-empty"), "실행하지 않았다");
    press(cx, handle, "f5");
    settle(cx, |cx| !exists(cx, handle, "result-empty"));
}

/// 영어 화면에서도 명령과 묶음의 이름이 보인다.
#[gpui_kit::test]
fn names_are_translated(_cx: &mut TestAppContext) {
    with_language(dadb_core::Language::English, || {
        assert_eq!(Command::RunAll.spec().label.get(), "Run all");
        assert!(SPECS.iter().all(|spec| spec.label.get().is_ascii()));
    });
}
