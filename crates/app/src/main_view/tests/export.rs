//! 내보내기 창(#83): `내보내기`를 누르면 형식과 선택지를 고르는 창이 뜨고, `저장 위치 고르기…`를 누르면 저장 창이
//! 뜬다. 고른 것은 다음 창의 처음 값이다. SQL `INSERT`는 결과를 낸 연결의 방언으로 쓰고, 관계 하나를 읽은 문장이면
//! 그 이름이 테이블 이름의 처음 값이다.

use std::path::Path;
use std::sync::atomic::Ordering;

use dadb_config::PasswordStorage;
use dadb_core::CsvSeparator;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Context, Entity, TestAppContext, Window};

use super::{
    choose_path, click, click_export_save, connect_item, connected, exists, open_export,
    run_all_statements, run_sql, save_profile, settle, shown, wait_notice,
};
use crate::export::{CsvEncoding, ExportFormat};
use crate::export_dialog::ExportForm;
use crate::main_view::MainView;

/// 떠 있는 내보내기 창의 내용.
fn form(cx: &mut TestAppContext, view: &Entity<MainView>) -> Entity<ExportForm> {
    cx.update(|cx| view.read(cx).results(cx).read(cx).export_form())
        .expect("내보내기 창이 떠 있다")
}

/// 떠 있는 내보내기 창에서 고른다.
fn edit_form(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    edit: impl FnOnce(&mut ExportForm, &mut Window, &mut Context<ExportForm>),
) {
    let form = form(cx, view);
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| edit(form, window, cx));
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
}

/// 탭 줄에서 `ix`번째 탭을 고른다.
fn select_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, ix: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("result-tabs").click(ix, cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
}

/// `path`가 생길 때까지 기다린다(같은 알림이 이미 떠 있어 알림으로 끝을 알 수 없을 때).
fn wait_file(cx: &mut TestAppContext, path: &Path) {
    settle(cx, |_| path.exists());
}

#[gpui_kit::test]
fn export_dialog_writes_chosen_format(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("rows.json");

    open_export(cx, handle);
    assert!(exists(cx, handle, "export-separator"), "처음 값은 CSV다");
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_format(ExportFormat::Json, window, cx);
    });
    assert!(
        !exists(cx, handle, "export-separator"),
        "CSV 선택지는 JSON에 없다"
    );
    click_export_save(cx, handle);
    assert!(!exists(cx, handle, "export-save"), "창을 닫는다");
    choose_path(cx, &path);

    assert_eq!(wait_notice(cx, handle), "JSON으로 10행을 내보냈다");
    let text = std::fs::read_to_string(&path).expect("파일이 있다");
    let rows: serde_json::Value = serde_json::from_str(&text).expect("JSON으로 읽힌다");
    let rows = rows.as_array().expect("배열이다");
    assert_eq!(rows.len(), 10);
    assert_eq!(rows[0]["id"], 1);
    assert_eq!(rows[9]["id"], 10);
    assert_eq!(rows[0]["name_en"], "user1");
}

#[gpui_kit::test]
fn csv_options_apply_and_are_remembered(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("rows.csv");

    open_export(cx, handle);
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_separator(CsvSeparator::Semicolon, window, cx);
        form.choose_encoding(CsvEncoding::Cp949, window, cx);
    });
    click_export_save(cx, handle);
    choose_path(cx, &path);

    assert_eq!(wait_notice(cx, handle), "CSV로 3행을 내보냈다");
    let bytes = std::fs::read(&path).expect("파일이 있다");
    assert!(!bytes.starts_with(b"\xEF\xBB\xBF"), "CP949에는 BOM이 없다");
    let (text, _, had_errors) = encoding_rs::EUC_KR.decode(&bytes);
    assert!(!had_errors, "CP949로 읽힌다");
    let lines: Vec<&str> = text.split("\r\n").collect();
    assert!(lines[0].starts_with("id;name_ko;name_en;"), "{}", lines[0]);
    assert!(lines[1].starts_with("1;"), "{}", lines[1]);
    let name = lines[1].split(';').nth(1).unwrap_or_default();
    assert!(!name.is_ascii() && !name.contains('?'), "한글 이름: {name}");

    open_export(cx, handle);
    let shown_form = form(cx, &view);
    let choice = cx.update(|cx| shown_form.read(cx).choice(cx));
    assert_eq!(
        (choice.format, choice.separator, choice.encoding),
        (
            ExportFormat::Csv,
            CsvSeparator::Semicolon,
            CsvEncoding::Cp949
        ),
        "지난번에 고른 것이 처음 값이다"
    );
    click(cx, handle, "export-cancel");
    cx.run_until_parked();
    assert!(!exists(cx, handle, "export-save"));
}

#[gpui_kit::test]
fn sql_insert_uses_guessed_table(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "select * from fake_items limit 3");
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("rows.sql");

    open_export(cx, handle);
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_format(ExportFormat::Sql, window, cx);
    });
    let shown_form = form(cx, &view);
    assert_eq!(
        cx.update(|cx| shown_form.read(cx).table_text(cx)),
        "fake_items"
    );
    assert!(
        shown(cx, handle, "export-help").is_some_and(|text| text.contains("PostgreSQL 문법")),
        "{:?}",
        shown(cx, handle, "export-help")
    );

    // 빈 이름이면 누를 수 없다.
    edit_form(cx, handle, &view, |form, window, cx| {
        form.set_table("  ", window, cx);
    });
    assert!(!cx.update(|cx| shown_form.read(cx).can_save(cx)));
    click_export_save(cx, handle);
    assert!(exists(cx, handle, "export-save"), "창이 그대로 떠 있다");

    edit_form(cx, handle, &view, |form, window, cx| {
        form.set_table("copy_t", window, cx);
    });
    click_export_save(cx, handle);
    choose_path(cx, &path);

    assert_eq!(wait_notice(cx, handle), "SQL INSERT로 3행을 내보냈다");
    // 메모 값에 줄바꿈이 있어 문장 하나가 여러 줄일 수 있다.
    let text = std::fs::read_to_string(&path).expect("파일이 있다");
    let statements: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("INSERT INTO "))
        .collect();
    assert_eq!(statements.len(), 3, "{text}");
    assert!(
        statements[0].starts_with("INSERT INTO copy_t (id, name_ko, name_en, email, is_active,"),
        "{}",
        statements[0]
    );
    assert!(
        statements[0].contains(") VALUES (1, '"),
        "{}",
        statements[0]
    );
    assert!(text.ends_with(");\n"), "{text}");

    // 관계를 추정할 수 없는 문장이면 지난번 이름이 처음 값이다.
    run_sql(cx, handle, &view, "fake rows 2");
    open_export(cx, handle);
    let shown_form = form(cx, &view);
    let (format, table) = cx.update(|cx| {
        let form = shown_form.read(cx);
        (form.choice(cx).format, form.table_text(cx))
    });
    assert_eq!((format, table.as_str()), (ExportFormat::Sql, "copy_t"));
}

#[gpui_kit::test]
fn xlsx_export_notes_cut_cells(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake big");
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("big.xlsx");

    open_export(cx, handle);
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_format(ExportFormat::Xlsx, window, cx);
    });
    click_export_save(cx, handle);
    choose_path(cx, &path);

    assert_eq!(
        wait_notice(cx, handle),
        "XLSX로 1행을 내보냈다 · 32,767자를 넘는 칸 3개를 잘랐다"
    );
    let bytes = std::fs::read(&path).expect("파일이 있다");
    assert!(bytes.starts_with(b"PK\x03\x04"), "ZIP 파일이다");
}

#[gpui_kit::test]
fn pinned_tab_exports_with_its_dialect(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    save_profile(
        cx,
        &view,
        "원격 MySQL",
        PasswordStorage::Keychain,
        Some("pw"),
    );
    run_sql(cx, handle, &view, "fake rows 2");
    click(cx, handle, "pin-tab");
    cx.run_until_parked();
    state.mysql_dialect.store(true, Ordering::SeqCst);
    connect_item(cx, handle, &view, &state, 1);
    run_sql(cx, handle, &view, "fake rows 2");
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let (live, pinned) = (dir.path().join("live.sql"), dir.path().join("pinned.sql"));

    open_export(cx, handle);
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_format(ExportFormat::Sql, window, cx);
        form.set_table("t", window, cx);
    });
    assert!(
        shown(cx, handle, "export-help").is_some_and(|text| text.contains("MySQL·MariaDB 문법"))
    );
    click_export_save(cx, handle);
    choose_path(cx, &live);
    wait_file(cx, &live);

    select_tab(cx, handle, 0);
    open_export(cx, handle);
    assert!(
        shown(cx, handle, "export-help").is_some_and(|text| text.contains("PostgreSQL 문법")),
        "고정 탭은 고정할 때의 방언이다"
    );
    click_export_save(cx, handle);
    choose_path(cx, &pinned);
    wait_file(cx, &pinned);

    // 바이트열(avatar)은 PostgreSQL이 `'\x…'`, MySQL이 `X'…'`다.
    let live = std::fs::read_to_string(&live).expect("파일이 있다");
    let pinned = std::fs::read_to_string(&pinned).expect("파일이 있다");
    assert!(live.contains(", X'") && !live.contains("'\\x"), "{live}");
    assert!(
        pinned.contains("'\\x") && !pinned.contains(", X'"),
        "{pinned}"
    );
}

#[gpui_kit::test]
fn earlier_tab_guesses_its_own_table(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_all_statements(
        cx,
        handle,
        &view,
        "select * from fake_items limit 2; fake rows 3",
    );

    select_tab(cx, handle, 0);
    open_export(cx, handle);
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_format(ExportFormat::Sql, window, cx);
    });
    let shown_form = form(cx, &view);
    assert_eq!(
        cx.update(|cx| shown_form.read(cx).table_text(cx)),
        "fake_items"
    );
    click(cx, handle, "export-cancel");
    cx.run_until_parked();

    // 취소하면 고른 것을 기억하지 않고, 추정할 수 없는 문장이면 테이블 이름이 비어 있다.
    select_tab(cx, handle, 1);
    open_export(cx, handle);
    let shown_form = form(cx, &view);
    let (format, table) = cx.update(|cx| {
        let form = shown_form.read(cx);
        (form.choice(cx).format, form.table_text(cx))
    });
    assert_eq!((format, table.as_str()), (ExportFormat::Csv, ""));
}

#[gpui_kit::test]
fn result_changed_while_export_dialog_open_skips_export(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    open_export(cx, handle);

    run_sql(cx, handle, &view, "fake rows 3");
    click_export_save(cx, handle);

    assert!(!exists(cx, handle, "export-save"));
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("결과가 바뀌어 CSV로 내보내지 않았다")
    );
}
