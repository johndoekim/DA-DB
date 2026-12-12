//! 설정 파일이 자동완성에 쓰인다(#84): 앱이 뜰 때 읽은 설정으로 저절로 띄우기와 하나면 바로 넣기가 바뀐다. 이
//! 빌드가 쓰면 안 되는 파일이면 기본값으로 동작한다.

use dadb_config::{SETTINGS_FILE, SettingsProblem};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::{
    Fixture, edit_sql, editor_text, has, let_settle, menu, open_with, press, settle, type_keys,
};
use crate::main_view::MainView;
use crate::main_view::Probes;
use crate::settings::{AppSettings, SettingsFile};

/// 설정 폴더에 `settings.toml`을 `text`로 둔 채 창을 열고, 설정을 읽을 때까지 기다린다.
fn open_with_settings(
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
    let text = "version = 2\n\n[completion]\nauto_popup = false\n";
    let (handle, view, fx) = open_with_settings(cx, text);
    assert_eq!(
        cx.update(|cx| AppSettings::get(cx).file),
        SettingsFile::Kept(SettingsProblem::NewerVersion { found: 2 })
    );
    edit_sql(cx, handle, &view, "", 0);

    type_keys(cx, handle, "s");
    settle(cx, |cx| has(&menu(cx, &view), "select"));
    assert_eq!(
        std::fs::read_to_string(fx.dir.path().join(SETTINGS_FILE)).unwrap(),
        text
    );
}
