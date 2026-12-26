//! 내보내기 창(#83): `내보내기`를 누르면 형식과 선택지를 고르는 창이 뜨고, `저장 위치 고르기…`를 누르면 저장 창이
//! 뜬다. 고른 것은 다음 창과 다음 실행의 처음 값이다(#123). SQL `INSERT`는 결과를 낸 연결의 방언으로 쓰고, 관계 하나를 읽은 문장이면
//! 그 이름이 테이블 이름의 처음 값이다.
//!
//! 마지막 문장이 읽기면 범위를 `다시 실행해 모든 행`으로 골라, 문장을 다시 실행해 표에 받지 않고 파일로 쓴다.

use std::path::Path;
use std::sync::atomic::Ordering;

use dadb_config::{ExportSettings, PasswordStorage, Settings, read_settings, write_settings};
use dadb_core::{ColumnKind, CsvSeparator, FilterOp, RowFilter, SqlDialect};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Context, Entity, TestAppContext, Window};

use super::{
    Fixture, Probes, QueryState, choose_path, click, click_export_save, click_sort, connect_item,
    connect_with, connected, csv_ids, executed, exists, has_part, ids, open_export, open_with,
    press, query_state, run_all_statements, run_sql, save_profile, settle, settled, shown,
    status_line, tab_labels, wait_notice, wait_state,
};
use crate::export::{CsvEncoding, ExportFormat};
use crate::export_dialog::{ExportForm, ExportScope};
use crate::fake_driver::FakeState;
use crate::main_view::MainView;
use crate::settings::AppSettings;

/// 읽기 문장이라 다시 실행할 수 있는 가짜 결과(`id`는 행 번호 + 1). 첫 묶음 1,000행만 표에 받는다.
const ROWS: &str = "select fake rows 2500";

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

    assert_eq!(wait_notice(cx, handle), "JSON으로 10행을 내보냈습니다");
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

    assert_eq!(wait_notice(cx, handle), "CSV로 3행을 내보냈습니다");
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

    assert_eq!(wait_notice(cx, handle), "SQL INSERT로 3행을 내보냈습니다");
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
        "XLSX로 1행을 내보냈습니다 · 32,767자를 넘는 셀 3개를 잘랐습니다"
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
    state
        .dialect
        .set(SqlDialect::MySql)
        .expect("방언을 한 번 정한다");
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
        Some("결과가 바뀌어 CSV로 내보내지 않았습니다")
    );
}

/// 내보내기 창을 띄워 범위를 `다시 실행해 모든 행`으로 고르고 `path`에 저장한다.
fn rerun_export_to(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    path: &Path,
) {
    open_export(cx, handle);
    edit_form(cx, handle, view, |form, window, cx| {
        form.choose_scope(ExportScope::Rerun, window, cx);
    });
    click_export_save(cx, handle);
    choose_path(cx, path);
}

/// 다시 실행해 끝까지 내보낼 때까지 돌린다.
fn wait_exported(cx: &mut TestAppContext, view: &Entity<MainView>) {
    wait_state(cx, view, |state| {
        matches!(state, QueryState::Exported { .. })
    });
}

/// 받은 행으로 정렬한 마지막 결과의 `서버에서 정렬`을 누르고 다시 받을 때까지 돌린다(#82).
fn server_sort(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    state: &FakeState,
) {
    let sent = executed(state).len();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("창이 열려 있다");
    click(cx, handle, "server-view");
    settle(cx, |cx| {
        executed(state).len() > sent && settled(&query_state(cx, view))
    });
}

fn wrapped(base: &str, order: &str) -> String {
    format!("SELECT * FROM (\n{base}\n) AS dadb_result ORDER BY {order}")
}

#[gpui_kit::test]
fn rerun_export_writes_all_rows_without_table_rows(cx: &mut TestAppContext) {
    let (handle, view, state, fixture) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("all.csv");

    open_export(cx, handle);
    assert!(
        shown(cx, handle, "export-scope-help").is_some_and(|text| text.contains("이어 받아")),
        "처음 범위는 지금 결과다"
    );
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_scope(ExportScope::Rerun, window, cx);
    });
    assert!(
        shown(cx, handle, "export-scope-help").is_some_and(|text| text.contains("다시 실행해")),
        "{:?}",
        shown(cx, handle, "export-scope-help")
    );
    click_export_save(cx, handle);
    choose_path(cx, &path);
    wait_exported(cx, &view);

    assert_eq!(
        executed(&state).iter().filter(|sql| *sql == ROWS).count(),
        2,
        "다시 실행했다"
    );
    assert_eq!(csv_ids(&path), ids(1..=2_500));
    assert!(!has_part(&path));
    assert_eq!(super::row_count(cx, &view), 0, "표에는 받지 않는다");
    assert_eq!(
        status_line(cx, handle).as_deref(),
        Some("다시 실행해 CSV로 2,500행을 내보냈습니다")
    );
    settle(cx, |_| {
        dadb_config::read_history(fixture.dir.path()).is_ok_and(|entries| entries.len() >= 2)
    });
    let history = dadb_config::read_history(fixture.dir.path()).expect("기록을 읽는다");
    assert_eq!(
        history
            .iter()
            .map(|entry| entry.sql.as_str())
            .collect::<Vec<_>>(),
        [ROWS, ROWS],
        "다시 실행도 실행 기록에 남는다"
    );

    // 범위는 기억하지 않는다. 무거운 문장을 모르고 다시 실행하지 않게 늘 지금 결과로 연다.
    open_export(cx, handle);
    let shown_form = form(cx, &view);
    assert_eq!(
        cx.update(|cx| shown_form.read(cx).choice(cx).scope),
        ExportScope::Result
    );
}

#[gpui_kit::test]
fn rerun_export_is_only_for_read_statements(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    // `fake …`는 실행 전 판별에서 쓰기 문장이다.
    run_sql(cx, handle, &view, "fake rows 10");
    open_export(cx, handle);
    assert!(exists(cx, handle, "export-format"));
    assert!(
        !exists(cx, handle, "export-scope"),
        "쓰기는 다시 실행하지 않는다"
    );
    let shown_form = form(cx, &view);
    assert!(!cx.update(|cx| shown_form.read(cx).has_scope()));
    click(cx, handle, "export-cancel");
    cx.run_until_parked();

    // 앞 문장의 결과는 다시 실행하지 않는다(마지막 문장만 다시 실행한다).
    run_all_statements(cx, handle, &view, "select fake rows 2; select fake rows 3");
    select_tab(cx, handle, 0);
    open_export(cx, handle);
    assert!(!exists(cx, handle, "export-scope"));
    click(cx, handle, "export-cancel");
    cx.run_until_parked();

    select_tab(cx, handle, 1);
    open_export(cx, handle);
    assert!(exists(cx, handle, "export-scope"));
}

#[gpui_kit::test]
fn rerun_export_keeps_filters_and_notes_sort(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    click_sort(cx, handle, 0);
    let filter =
        RowFilter::new(0, FilterOp::Greater, "2490", ColumnKind::Int).expect("수 조건이다");
    cx.update_window(handle, |_, window, cx| {
        let results = view.read(cx).results(cx).clone();
        results.update(cx, |panel, cx| panel.set_filters(vec![filter], cx));
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("matching.csv");

    rerun_export_to(cx, handle, &view, &path);
    wait_exported(cx, &view);

    // 받아 둔 1,000행에는 맞는 행이 없지만 다시 실행해 받은 행에서 거른다. 표의 정렬은 반영하지 않는다.
    assert_eq!(csv_ids(&path), ids(2_491..=2_500));
    assert_eq!(
        status_line(cx, handle).as_deref(),
        Some(
            "다시 실행해 CSV로 10행을 내보냈습니다 · 필터에 맞는 행만 썼습니다 · 정렬은 반영하지 \
             않았습니다"
        )
    );
}

#[gpui_kit::test]
fn rerun_export_cancel_leaves_no_part(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    // 첫 묶음 뒤를 붙잡아 내보내기가 시간과 상관없이 끝나지 않게 하고, 붙잡은 묶음은 취소에 끝나게 한다(#102).
    state.stop_streams_on_cancel.store(true, Ordering::SeqCst);
    run_sql(cx, handle, &view, "select fake held rows 500000");
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("out.csv");

    rerun_export_to(cx, handle, &view, &path);
    wait_state(cx, &view, |state| {
        matches!(state, QueryState::Exporting { .. })
    });
    assert!(has_part(&path), "열 정보가 오면 쓰기 시작한다");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("cancel-query", cx);
    })
    .expect("창이 열려 있다");
    wait_state(cx, &view, |state| {
        matches!(state, QueryState::Cancelled { .. })
    });
    cx.run_until_parked();

    assert!(!path.exists());
    assert!(!has_part(&path));
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("CSV 내보내기를 취소했습니다. 파일은 남기지 않았습니다")
    );
}

#[gpui_kit::test]
fn rerun_export_without_rows_leaves_no_file(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    click_sort(cx, handle, 0);
    server_sort(cx, handle, &view, &state);
    // 다시 실행하면 감싼 글을 서버가 거절한다.
    state.refuse_server_view.store(true, Ordering::SeqCst);
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("out.csv");

    rerun_export_to(cx, handle, &view, &path);

    assert_eq!(
        wait_notice(cx, handle),
        "다시 실행한 결과를 받지 못해 CSV로 내보내지 않았습니다"
    );
    assert!(
        matches!(query_state(cx, &view), QueryState::Failed { .. }),
        "실패는 상태 줄에 보인다"
    );
    assert!(!path.exists());
    assert!(!has_part(&path));
    assert_eq!(super::editor_text(cx, &view), ROWS, "에디터 글은 그대로다");
}

/// 다시 실행한 결과의 열이 고를 때와 다르면(그새 테이블이 바뀜) 열 순서와 거르기가 다른 열에 걸리므로 쓰지 않고,
/// 결과는 표에 받는다.
#[gpui_kit::test]
fn rerun_export_with_changed_columns_fills_table(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    state.rename_columns.store(true, Ordering::SeqCst);
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("changed.csv");

    rerun_export_to(cx, handle, &view, &path);

    assert_eq!(
        wait_notice(cx, handle),
        "다시 실행한 결과의 열이 달라 CSV로 내보내지 않았습니다. 결과는 표에 받습니다"
    );
    settle(cx, |cx| super::row_count(cx, &view) > 0);
    assert!(
        !matches!(
            query_state(cx, &view),
            QueryState::Exporting { .. } | QueryState::Exported { .. }
        ),
        "{:?}",
        query_state(cx, &view)
    );
    assert!(!path.exists());
    assert!(!has_part(&path));
}

#[gpui_kit::test]
fn rerun_export_of_server_sorted_result_reruns_wrapped_sql(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, ROWS);
    click_sort(cx, handle, 0); // 내림차순
    server_sort(cx, handle, &view, &state);
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("sorted.csv");

    rerun_export_to(cx, handle, &view, &path);
    wait_exported(cx, &view);

    assert_eq!(executed(&state).last(), Some(&wrapped(ROWS, "1 DESC")));
    assert_eq!(
        csv_ids(&path),
        ids((1..=2_500).rev()),
        "서버가 정렬한 순서다"
    );
    assert_eq!(
        status_line(cx, handle).as_deref(),
        Some("다시 실행해 CSV로 2,500행을 내보냈습니다")
    );
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("서버에서 정렬했습니다(id 내림차순)")
    );
    assert_eq!(tab_labels(cx, &view), ["1: select fake rows 2500"]);
    assert_eq!(super::row_count(cx, &view), 0);
}

/// SQL `INSERT`의 테이블 이름은 넣은 그대로 쓴다. 한글 이름도 바꾸지 않는다. 칸에 한글을 조합해 넣는 것은 실제 앱에서
/// `check_ime.ps1`의 `테이블 이름` 대상으로 본다.
#[gpui_kit::test]
fn sql_insert_writes_korean_table_name_as_typed(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 1");
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    let path = dir.path().join("rows.sql");

    open_export(cx, handle);
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_format(ExportFormat::Sql, window, cx);
        form.set_table("  사용자_복사  ", window, cx);
    });
    click_export_save(cx, handle);
    choose_path(cx, &path);

    assert_eq!(wait_notice(cx, handle), "SQL INSERT로 1행을 내보냈습니다");
    let text = std::fs::read_to_string(&path).expect("파일이 있다");
    assert!(
        text.starts_with("INSERT INTO 사용자_복사 (id, name_ko,"),
        "앞뒤 공백만 뗀다: {text}"
    );
}

/// 고른 형식, 구분자, 인코딩은 다른 SQL 탭의 창과 설정 파일에도 남는다. 설정 창에서 저장해도 지워지지 않는다(#123).
#[gpui_kit::test]
fn chosen_format_is_kept_in_settings(cx: &mut TestAppContext) {
    let (handle, view, _, fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    let dir = tempfile::tempdir().expect("임시 폴더를 만든다");
    open_export(cx, handle);
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_separator(CsvSeparator::Tab, window, cx);
        form.choose_encoding(CsvEncoding::Utf8, window, cx);
        form.choose_format(ExportFormat::Json, window, cx);
    });
    click_export_save(cx, handle);
    choose_path(cx, &dir.path().join("rows.json"));
    wait_notice(cx, handle);
    let expected = ExportSettings {
        format: ExportFormat::Json,
        separator: CsvSeparator::Tab,
        encoding: CsvEncoding::Utf8,
    };
    settle(cx, |_| {
        read_settings(fx.dir.path()).settings.export == expected
    });

    press(cx, handle, "ctrl-t");
    run_sql(cx, handle, &view, "fake rows 2");
    open_export(cx, handle);
    let shown_form = form(cx, &view);
    let choice = cx.update(|cx| shown_form.read(cx).choice(cx));
    assert_eq!(choice.settings(), expected);
    click(cx, handle, "export-cancel");
    cx.run_until_parked();

    press(cx, handle, "ctrl-,");
    click(cx, handle, "settings-section-completion");
    cx.run_until_parked();
    click(cx, handle, "settings-auto-popup");
    click(cx, handle, "settings-save");
    settle(cx, |_| {
        !read_settings(fx.dir.path()).settings.completion.auto_popup
    });
    assert_eq!(read_settings(fx.dir.path()).settings.export, expected);
}

/// 앞 실행이 고른 것이 창의 처음 값이다. 취소하면 바뀌지 않는다(#123).
#[gpui_kit::test]
fn export_dialog_starts_with_saved_choice(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fx = Fixture::new();
    let saved = Settings {
        export: ExportSettings {
            format: ExportFormat::Xlsx,
            separator: CsvSeparator::Pipe,
            encoding: CsvEncoding::Cp949,
        },
        ..Settings::default()
    };
    write_settings(fx.dir.path(), &saved).expect("설정 파일을 쓴다");
    let (handle, view, state) = open_with(cx, &fx, Probes::default());
    connect_with(cx, handle, &view, &state, "pw");
    run_sql(cx, handle, &view, "fake rows 3");

    open_export(cx, handle);
    let shown_form = form(cx, &view);
    let choice = cx.update(|cx| shown_form.read(cx).choice(cx));
    assert_eq!(choice.settings(), saved.export);
    edit_form(cx, handle, &view, |form, window, cx| {
        form.choose_format(ExportFormat::Json, window, cx);
    });
    click(cx, handle, "export-cancel");
    cx.run_until_parked();

    assert_eq!(cx.update(|cx| AppSettings::export(cx)), saved.export);
    assert_eq!(read_settings(fx.dir.path()).settings, saved);
}
