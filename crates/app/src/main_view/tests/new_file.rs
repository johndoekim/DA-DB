//! SQLite 폼의 `새 파일…`(#85): 저장 창, 드라이버의 파일 만들기, 경로 칸과 결과 줄.

use std::path::Path;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::{
    click, disabled, exists, fill, open_form, open_three, set_driver, settle, shown, wait_ready,
};
use crate::connection_dialog::{ConnectionForm, FormField};

/// 세 드라이버 가운데 파일 드라이버(`가짜 파일`)의 자리.
const FILE_DRIVER: usize = 2;

/// 새 연결 대화상자를 열고 파일 드라이버를 고른다.
fn file_form(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<ConnectionForm>, super::Fixture) {
    let (handle, view, fx) = open_three(cx);
    wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");
    set_driver(cx, handle, &form, FILE_DRIVER);
    (handle, form, fx)
}

/// `새 파일…`을 누르고 저장 창에서 `path`를 고른다(`None`은 취소).
fn new_file(cx: &mut TestAppContext, handle: AnyWindowHandle, path: Option<&Path>) {
    click(cx, handle, "conn-form-new-file");
    assert!(cx.did_prompt_for_new_path());
    let path = path.map(Path::to_path_buf);
    cx.simulate_new_path_selection(move |_| path);
    cx.run_until_parked();
}

fn path_text(cx: &mut TestAppContext, form: &Entity<ConnectionForm>) -> String {
    cx.update(|cx| form.read(cx).field_text(FormField::Path, cx))
}

/// 저장 창에서 고른 경로에 드라이버가 파일을 만들고, 경로 칸에 넣고, 만든 경로를 알린다.
#[gpui_kit::test]
fn new_sqlite_file_fills_path(cx: &mut TestAppContext) {
    let (handle, form, _fx) = file_form(cx);
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("새 DB.sqlite");

    new_file(cx, handle, Some(&path));
    settle(cx, |cx| exists(cx, handle, "conn-form-file-note"));

    assert!(path.is_file());
    assert_eq!(path_text(cx, &form), path.display().to_string());
    assert_eq!(
        shown(cx, handle, "conn-form-file-note"),
        Some(format!("빈 DB 파일을 만들었습니다: {}", path.display()))
    );
    assert!(!disabled(cx, handle, "conn-form-new-file"));
}

/// 이미 있는 파일을 고르면(OS 창에서 바꾸기를 눌러도) 만들지 않고 알린다. 파일 내용과 경로 칸은 그대로다.
#[gpui_kit::test]
fn new_sqlite_file_refuses_existing(cx: &mut TestAppContext) {
    let (handle, form, _fx) = file_form(cx);
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("있는 DB.sqlite");
    std::fs::write(&path, "지우면 안 되는 DB").unwrap();
    let typed = files.path().join("쓰던 DB.sqlite").display().to_string();
    fill(cx, handle, &form, &[(FormField::Path, typed.as_str())]);

    new_file(cx, handle, Some(&path));
    settle(cx, |cx| exists(cx, handle, "conn-form-file-note"));

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "지우면 안 되는 DB");
    assert_eq!(path_text(cx, &form), typed);
    assert_eq!(
        shown(cx, handle, "conn-form-file-note").as_deref(),
        Some("이미 있는 파일이라 만들지 않았습니다. 그 파일을 쓰려면 찾아보기로 선택하세요")
    );
}

/// 저장 창을 취소하면 아무것도 바뀌지 않고 버튼을 다시 누를 수 있다.
#[gpui_kit::test]
fn new_sqlite_file_cancel_changes_nothing(cx: &mut TestAppContext) {
    let (handle, form, _fx) = file_form(cx);

    new_file(cx, handle, None);
    settle(cx, |cx| !disabled(cx, handle, "conn-form-new-file"));

    assert_eq!(path_text(cx, &form), "");
    assert!(!exists(cx, handle, "conn-form-file-note"));
}
