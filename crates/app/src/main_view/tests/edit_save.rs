//! 셀 편집 2(#71) 4단계: 저장. 변경 줄의 [저장]이나 Ctrl+S는 저장할 SQL을 확인 창에 보이고, 창의 [저장]을 눌러야
//! 보낸다. 저장은 한 트랜잭션(이미 열린 트랜잭션 안이면 저장점)으로 하고 문장마다 한 행만 바뀌어야 한다. 저장하지 않은
//! 변경은 버리기 전에 묻는다.

use std::path::Path;
use std::sync::atomic::Ordering;

use dadb_config::{HistoryEntry, HistoryResult};
use dadb_core::QueryError;
use gpui_kit::component::table::{ColumnSort, TableSelection};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::confirm_keys::assert_keys_keep_dialog;
use super::edit::{
    ID, ITEMS, NAME_EN, cell_edited, connect_items, dispatch, edit, edit_count, items, row_deleted,
    select_cell, selection,
};
use super::{
    ConnectionStatus, add_marked_connection, button_label, click, connect_item, connection_status,
    disabled, executed, exists, live_cell, open_main_view, press, press_connect, query_state,
    request_close, row_count, run_sql, set_catalog, settle, shown, start_write_sleep, type_and_run,
    wait_gone, wait_notice, wait_shown, window_closed,
};
use crate::confirm_dialog::SAVE_SQL_LABEL;
use crate::fake_driver::{FakeCatalog, FakeState, FakeWrite, reads_current_item};
use crate::main_view::MainView;
use crate::query_state::{
    EDIT_KEY_CLASH_TEXT, EDIT_SAVED_ROLLED_BACK_TEXT, EDIT_SAVING_TEXT, QueryState,
};
use crate::result_panel::SaveEdits;

/// `fake_items` 첫 행(id 1)의 `name_en`을 `renamed`로 바꾸는 저장 문장.
const UPDATE_FIRST: &str = "UPDATE public.fake_items SET name_en = 'renamed' WHERE id = 1";
/// `fake_items` 셋째 행(id 3)을 지우는 저장 문장.
const DELETE_THIRD: &str = "DELETE FROM public.fake_items WHERE id = 3";

/// 변경 줄의 [저장]을 눌러 확인 창을 띄운다.
pub(super) fn open_save(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "edit-save");
    wait_shown(cx, handle, "save-run");
}

/// 고른 탭의 결과 패널이 답을 기다리는 저장이 있는지.
fn saving(cx: &mut TestAppContext, view: &Entity<MainView>) -> bool {
    cx.update(|cx| view.read(cx).results(cx).read(cx).saving_run(cx).is_some())
}

/// 확인 창의 [저장]을 누르고 저장의 답이 올 때까지 돌린다.
pub(super) fn confirm_save(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) {
    click(cx, handle, "save-run");
    wait_gone(cx, handle, "save-run");
    settle(cx, |cx| !saving(cx, view));
}

/// 확인 창의 SQL 칸에 보이는 글.
fn shown_sql(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find_by_label(SAVE_SQL_LABEL.get())
            .and_then(|editor| editor.value().map(str::to_owned))
    })
    .unwrap()
}

/// `before`번째 뒤에 실행한 문장들. 저장하기 전에 지금 값을 읽는 `SELECT`(#121)는 뺀다(`edit_conflict`가 본다).
pub(super) fn executed_since(state: &FakeState, before: usize) -> Vec<String> {
    executed(state)
        .split_off(before)
        .into_iter()
        .filter(|sql| !(sql.starts_with("SELECT ") && reads_current_item(sql, state.sql_dialect())))
        .collect()
}

/// 연결 이름 `로컬 PG`(가짜 카탈로그에 `fake_items`)의 저장 문구.
fn heading(count: usize) -> String {
    format!("로컬 PG에 변경 {count}건을 저장합니다")
}

/// 기록 파일에 `count`개가 남을 때까지 기다린다.
fn wait_history(cx: &mut TestAppContext, dir: &Path, count: usize) -> Vec<HistoryEntry> {
    settle(cx, |_| {
        dadb_config::read_history(dir).is_ok_and(|entries| entries.len() >= count)
    });
    dadb_config::read_history(dir).unwrap()
}

/// 탭 줄의 `index`번째 탭을 누른다.
fn click_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("editor-tabs").click(index, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn save_shows_sql_and_runs_only_on_confirm(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    select_cell(cx, handle, &view, 2, ID);
    press(cx, handle, "delete");
    assert_eq!(edit_count(cx, &view), 2);
    let before = executed(&state).len();

    open_save(cx, handle);

    assert_eq!(shown(cx, handle, "save-heading"), Some(heading(2)));
    assert_eq!(
        shown_sql(cx, handle),
        Some(format!("{UPDATE_FIRST};\n{DELETE_THIRD};"))
    );
    assert!(!exists(cx, handle, "save-tag"));
    assert!(!exists(cx, handle, "save-closes-open"));
    assert_eq!(
        shown(cx, handle, "save-transaction").as_deref(),
        Some("한 트랜잭션으로 저장하고 커밋합니다. 한 문장이라도 실패하면 모두 되돌립니다")
    );
    assert_eq!(executed_since(&state, before), Vec::<String>::new());

    confirm_save(cx, handle, &view);

    assert_eq!(
        executed_since(&state, before),
        ["BEGIN", UPDATE_FIRST, DELETE_THIRD, "COMMIT"]
    );
    assert_eq!(wait_notice(cx, handle), "변경 2건을 저장했습니다");
    assert_eq!(edit_count(cx, &view), 0);
    assert!(!exists(cx, handle, "edit-count"));
    // 고친 값이 받은 값이 되고 지운 행은 빠진다.
    assert_eq!(row_count(cx, &view), 4);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("renamed"));
    assert!(!cell_edited(cx, &view, 0, NAME_EN));
    assert_eq!(live_cell(cx, &view, 2, ID).as_deref(), Some("4"));
    assert!(!row_deleted(cx, &view, 2));
}

#[gpui_kit::test]
fn enter_does_not_confirm_save(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    let before = executed(&state).len();
    open_save(cx, handle);

    press(cx, handle, "enter");
    assert!(exists(cx, handle, "save-run"));
    assert_keys_keep_dialog(cx, handle, &["save-cancel", "save-run"]);

    click(cx, handle, "save-cancel");
    wait_gone(cx, handle, "save-run");
    assert_eq!(executed_since(&state, before), Vec::<String>::new());
    assert_eq!(edit_count(cx, &view), 1);
}

#[gpui_kit::test]
fn ctrl_s_saves_edits_before_sql_file(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    // 변경이 없으면 Ctrl+S는 SQL 파일을 저장한다(이름 없는 탭이라 경로를 묻는다).
    select_cell(cx, handle, &view, 0, NAME_EN);
    press(cx, handle, "ctrl-s");
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();

    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    press(cx, handle, "ctrl-s");

    wait_shown(cx, handle, "save-run");
    assert_eq!(shown(cx, handle, "save-heading"), Some(heading(1)));
    assert!(!cx.did_prompt_for_new_path());
}

#[gpui_kit::test]
fn ctrl_s_applies_open_editor_first(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);
    press(cx, handle, "f2");
    settle(cx, |cx| {
        cx.update(|cx| view.read(cx).results(cx).read(cx).editing_cell(cx))
            .is_some()
    });
    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-a", cx);
        window.input("typed", cx);
    })
    .unwrap();

    dispatch(cx, handle, &SaveEdits);

    wait_shown(cx, handle, "save-run");
    assert_eq!(edit_count(cx, &view), 1);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("typed"));
}

#[gpui_kit::test]
fn production_save_shows_tag(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    set_catalog(&state, catalog);
    add_marked_connection(cx, handle, &view, "운영 PG", true, false);
    connect_item(cx, handle, &view, &state, 0);
    run_sql(cx, handle, &view, ITEMS);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");

    open_save(cx, handle);

    assert!(exists(cx, handle, "save-tag"));
    assert_eq!(
        shown(cx, handle, "save-heading").as_deref(),
        Some("운영 PG에 변경 1건을 저장합니다")
    );
}

#[gpui_kit::test]
fn failed_save_keeps_edits(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Rows(Some(0)));
    let before = executed(&state).len();
    open_save(cx, handle);

    confirm_save(cx, handle, &view);

    assert_eq!(
        executed_since(&state, before),
        ["BEGIN", UPDATE_FIRST, "ROLLBACK"]
    );
    assert_eq!(
        wait_notice(cx, handle),
        "1번째 문장이 0개 행을 바꿨습니다(1개여야 합니다). 그 행이 바뀌었거나 삭제됐을 수 \
         있습니다. 저장하지 않고 되돌렸습니다"
    );
    assert_eq!(edit_count(cx, &view), 1);
    assert!(cell_edited(cx, &view, 0, NAME_EN));
    assert_eq!(row_count(cx, &view), 5);
}

#[gpui_kit::test]
fn saved_delete_keeps_order_and_clears_selection(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    // 내림차순: 보이는 차례는 id 5, 4, 3, 2, 1이다.
    cx.update(|cx| {
        let table = view.read(cx).results(cx).read(cx).shown_table().clone();
        table.update(cx, |table, _| {
            table.delegate_mut().apply_sort(ID, ColumnSort::Descending);
        });
    });
    select_cell(cx, handle, &view, 1, ID);
    press(cx, handle, "delete");
    settle(cx, |cx| row_deleted(cx, &view, 1));
    open_save(cx, handle);

    confirm_save(cx, handle, &view);

    assert_eq!(wait_notice(cx, handle), "변경 1건을 저장했습니다");
    let ids: Vec<Option<String>> = (0..4).map(|row| live_cell(cx, &view, row, ID)).collect();
    assert_eq!(ids, ["5", "3", "2", "1"].map(|id| Some(id.to_owned())));
    assert_eq!(selection(cx, &view), TableSelection::None);
}

#[gpui_kit::test]
fn manual_commit_save_stays_in_transaction(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connect_items(cx);
    click(cx, handle, "commit-mode");
    settle(cx, |cx| {
        button_label(cx, handle, "commit-mode").as_deref() == Some("수동 커밋")
    });
    run_sql(cx, handle, &view, ITEMS);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    let before = executed(&state).len();
    open_save(cx, handle);
    assert_eq!(
        shown(cx, handle, "save-transaction").as_deref(),
        Some("저장한 변경은 커밋하거나 롤백할 때까지 트랜잭션에 남습니다")
    );

    confirm_save(cx, handle, &view);

    // 수동 커밋은 첫 문장 앞에서 트랜잭션을 열었으므로 저장점 안에서 저장한다.
    assert_eq!(
        executed_since(&state, before),
        [
            "SAVEPOINT dadb_edit",
            UPDATE_FIRST,
            "RELEASE SAVEPOINT dadb_edit"
        ]
    );
    assert_eq!(
        wait_notice(cx, handle),
        "변경 1건을 저장했습니다. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다"
    );
    let status = shown(cx, handle, "conn-status").unwrap_or_default();
    assert!(status.ends_with(" · 트랜잭션 안"), "{status}");
    assert!(!disabled(cx, handle, "tx-commit"));

    // 커밋하면 그대로다.
    click(cx, handle, "tx-commit");
    settle(cx, |cx| {
        shown(cx, handle, "result-notice").as_deref() == Some("커밋했습니다")
    });

    // 다시 저장한 뒤 롤백하면 표의 값이 DB와 다를 수 있다고 알린다.
    edit(cx, handle, &view, (1, NAME_EN), "again");
    open_save(cx, handle);
    confirm_save(cx, handle, &view);
    click(cx, handle, "tx-rollback");
    settle(cx, |cx| {
        shown(cx, handle, "result-notice").as_deref() == Some(EDIT_SAVED_ROLLED_BACK_TEXT.get())
    });
}

#[gpui_kit::test]
fn save_in_open_transaction_uses_savepoint(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connect_items(cx);
    run_sql(cx, handle, &view, "begin");
    run_sql(cx, handle, &view, ITEMS);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    let before = executed(&state).len();
    open_save(cx, handle);
    assert_eq!(
        shown(cx, handle, "save-transaction").as_deref(),
        Some("저장한 변경은 커밋하거나 롤백할 때까지 트랜잭션에 남습니다")
    );

    confirm_save(cx, handle, &view);

    assert_eq!(
        executed_since(&state, before),
        [
            "SAVEPOINT dadb_edit",
            UPDATE_FIRST,
            "RELEASE SAVEPOINT dadb_edit"
        ]
    );
}

#[gpui_kit::test]
fn save_closes_open_result_first(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connect_items(cx);
    run_sql(cx, handle, &view, "select * from fake_items limit 1100");
    assert!(query_state(cx, &view).can_cancel());
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    open_save(cx, handle);
    assert!(exists(cx, handle, "save-closes-open"));

    confirm_save(cx, handle, &view);

    assert!(matches!(query_state(cx, &view), QueryState::Closed { .. }));
    assert_eq!(wait_notice(cx, handle), "변경 1건을 저장했습니다");
}

#[gpui_kit::test]
fn cancel_button_cancels_running_save(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    open_save(cx, handle);
    click(cx, handle, "save-run");
    wait_shown(cx, handle, "edit-save-cancel");
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("변경 1건을 저장하는 중…")
    );
    assert!(!exists(cx, handle, "edit-save"));
    assert_eq!(shown(cx, handle, "edit-count").as_deref(), Some("변경 1건"));

    // 저장하는 동안에는 고치지 못하고, 같은 탭에서 실행하지 않고, 커밋 방식을 바꾸지 못한다.
    select_cell(cx, handle, &view, 1, NAME_EN);
    press(cx, handle, "f2");
    assert_eq!(wait_notice(cx, handle), EDIT_SAVING_TEXT.get());
    type_and_run(cx, handle, &view, ITEMS);
    cx.run_until_parked();
    assert!(!exists(cx, handle, "losing-confirm"));
    assert_eq!(wait_notice(cx, handle), EDIT_SAVING_TEXT.get());
    assert!(disabled(cx, handle, "commit-mode"));

    click(cx, handle, "edit-save-cancel");
    settle(cx, |cx| !saving(cx, &view));

    assert_eq!(
        wait_notice(cx, handle),
        "저장을 취소했습니다. 저장하지 않고 되돌렸습니다"
    );
    assert_eq!(
        executed(&state).last().map(String::as_str),
        Some("ROLLBACK")
    );
    assert_eq!(edit_count(cx, &view), 1);
    assert!(exists(cx, handle, "edit-save"));
    assert!(!disabled(cx, handle, "commit-mode"));
}

/// 저장의 취소 요청이 실패하면 알림 줄에 더한다(#75 최종 검토). 저장은 그대로 진행 중이라 다시 취소할 수 있다.
#[gpui_kit::test]
fn failed_save_cancel_is_noticed(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    open_save(cx, handle);
    click(cx, handle, "save-run");
    wait_shown(cx, handle, "edit-save-cancel");
    state.cancel_fails.store(true, Ordering::SeqCst);

    click(cx, handle, "edit-save-cancel");
    let text = "저장을 취소하는 중… · 취소 요청이 실패했습니다: 가짜 취소 실패";
    settle(cx, |cx| {
        shown(cx, handle, "result-notice").as_deref() == Some(text)
    });
    assert!(saving(cx, &view));

    state.cancel_fails.store(false, Ordering::SeqCst);
    click(cx, handle, "edit-save-cancel");
    settle(cx, |cx| !saving(cx, &view));
    assert_eq!(
        wait_notice(cx, handle),
        "저장을 취소했습니다. 저장하지 않고 되돌렸습니다"
    );
}

#[gpui_kit::test]
fn closing_tab_during_save_cancels_it(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    open_save(cx, handle);
    click(cx, handle, "save-run");
    wait_shown(cx, handle, "edit-save-cancel");

    // 에디터의 SQL은 파일에 저장하지 않았으므로 먼저 묻는다.
    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-discard");
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("취소하고 탭 닫기")
    );
    assert!(exists(cx, handle, "running-preview"));
    assert_eq!(
        shown(cx, handle, "losing-edits").as_deref(),
        Some("저장하지 않은 셀 변경 1건을 버립니다")
    );
    click(cx, handle, "losing-confirm");
    settle(cx, |_| {
        executed(&state).last().map(String::as_str) == Some("ROLLBACK")
    });

    // 남은 탭은 그 연결로 바로 실행한다(저장은 끝났다).
    run_sql(cx, handle, &view, ITEMS);
    assert_eq!(row_count(cx, &view), 5);
}

#[gpui_kit::test]
fn save_is_recorded_in_history(cx: &mut TestAppContext) {
    let (handle, view, _, fixture) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    select_cell(cx, handle, &view, 2, ID);
    press(cx, handle, "delete");
    open_save(cx, handle);

    confirm_save(cx, handle, &view);

    let entries = wait_history(cx, fixture.dir.path(), 2);
    let saved = entries.last().unwrap();
    assert_eq!(saved.sql, format!("{UPDATE_FIRST};\n{DELETE_THIRD};"));
    assert_eq!(saved.result, HistoryResult::Command { rows: Some(2) });
    assert_eq!(saved.connection, "로컬 PG");
}

#[gpui_kit::test]
fn pending_edits_ask_before_rerun(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");

    type_and_run(cx, handle, &view, ITEMS);
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("버리고 실행")
    );
    assert_eq!(
        shown(cx, handle, "losing-edits").as_deref(),
        Some("저장하지 않은 셀 변경 1건을 버립니다")
    );
    assert!(!exists(cx, handle, "running-preview"));
    click(cx, handle, "losing-keep");
    wait_gone(cx, handle, "losing-keep");
    assert_eq!(edit_count(cx, &view), 1);

    type_and_run(cx, handle, &view, ITEMS);
    wait_shown(cx, handle, "losing-confirm");
    click(cx, handle, "losing-confirm");
    settle(cx, |cx| {
        edit_count(cx, &view) == 0 && matches!(query_state(cx, &view), QueryState::Done { .. })
    });
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("user1"));
}

#[gpui_kit::test]
fn pending_edits_ask_before_closing_tab(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");

    // 에디터의 SQL은 파일에 저장하지 않았으므로 먼저 묻는다.
    press(cx, handle, "ctrl-w");
    click(cx, handle, "unsaved-discard");
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("버리고 탭 닫기")
    );
    click(cx, handle, "losing-keep");
    wait_gone(cx, handle, "losing-keep");
    assert_eq!(edit_count(cx, &view), 1);
}

#[gpui_kit::test]
fn pending_edits_ask_before_disconnect(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");

    cx.update_window(handle, |_, window, cx| {
        window.click(("conn-item", 0usize), cx);
        window.click("conn-disconnect", cx);
    })
    .unwrap();
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("버리고 끊기")
    );
    click(cx, handle, "losing-confirm");
    settle(cx, |cx| edit_count(cx, &view) == 0);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("user1"));
}

#[gpui_kit::test]
fn pending_edits_ask_before_closing_window(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");

    assert!(!request_close(cx, handle));
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("버리고 닫기")
    );
    click(cx, handle, "losing-confirm");
    settle(cx, window_closed);
}

#[gpui_kit::test]
fn edits_kept_after_connection_loss_still_ask(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Fail(QueryError::ConnectionLost("끊겼다".into())));
    open_save(cx, handle);

    confirm_save(cx, handle, &view);

    // 저장하다 연결이 끊기면 세션을 버린다. 변경은 남아 다시 연결해 저장할 수 있다.
    assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
    assert!(wait_notice(cx, handle).starts_with("1번째 문장이 실패했습니다: "));
    assert_eq!(edit_count(cx, &view), 1);
    assert!(!request_close(cx, handle));
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("버리고 닫기")
    );
}

#[gpui_kit::test]
fn other_tab_waits_for_save(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    open_save(cx, handle);
    click(cx, handle, "save-run");
    wait_shown(cx, handle, "edit-save-cancel");

    // 새 탭은 같은 연결을 쓴다. 저장이 끝날 때까지 실행하지 않는다.
    press(cx, handle, "ctrl-t");
    type_and_run(cx, handle, &view, "select fake rows 2");
    assert_eq!(
        wait_notice(cx, handle),
        "새 SQL 1 탭이 실행 중이라 실행하지 않았습니다. 그 탭의 실행이 끝나거나 취소된 뒤 \
         실행하세요(탭끼리 연결 하나를 나눠 씁니다)"
    );
}

#[gpui_kit::test]
fn save_waits_for_other_tab_run(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    press(cx, handle, "ctrl-t");
    start_write_sleep(cx, handle, &view, &state);
    click_tab(cx, handle, 0);
    let before = executed(&state).len();

    click(cx, handle, "edit-save");

    assert_eq!(
        wait_notice(cx, handle),
        "새 SQL 2 탭이 실행 중이라 저장하지 않았습니다. 그 탭의 실행이 끝나거나 취소된 뒤 \
         저장하세요(탭끼리 연결 하나를 나눠 씁니다)"
    );
    assert!(!exists(cx, handle, "save-run"));
    assert_eq!(executed_since(&state, before), Vec::<String>::new());
}

#[gpui_kit::test]
fn closing_window_during_save_cancels_it(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    open_save(cx, handle);
    click(cx, handle, "save-run");
    wait_shown(cx, handle, "edit-save-cancel");

    // 저장하는 동안에는 저장용 트랜잭션이 열려 있어 롤백으로 묻는다.
    assert!(!request_close(cx, handle));
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("롤백하고 닫기")
    );
    click(cx, handle, "losing-confirm");

    settle(cx, window_closed);
    assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
}

#[gpui_kit::test]
fn reconnect_during_save_frees_connection(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    open_save(cx, handle);
    click(cx, handle, "save-run");
    wait_shown(cx, handle, "edit-save-cancel");
    let before = state.connects.load(Ordering::SeqCst);

    press_connect(cx, handle, 0);
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("롤백하고 연결")
    );
    assert_eq!(
        shown(cx, handle, "losing-edits").as_deref(),
        Some("저장하지 않은 셀 변경 1건을 버립니다")
    );
    click(cx, handle, "losing-confirm");
    settle(cx, |cx| {
        state.connects.load(Ordering::SeqCst) > before
            && matches!(
                connection_status(cx, &view),
                ConnectionStatus::Connected { .. }
            )
    });

    // 새 연결은 바쁘지 않다. 다시 고쳐 바로 저장한다.
    assert!(!disabled(cx, handle, "commit-mode"));
    run_sql(cx, handle, &view, ITEMS);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    open_save(cx, handle);
    confirm_save(cx, handle, &view);
    assert_eq!(wait_notice(cx, handle), "변경 1건을 저장했습니다");
}

/// 키를 함께 저장할 다른 행의 키로 바꾸면 저장하지 않는다(#71 최종 검토). 그 행이 그사이 지워졌으면 그 행의
/// `DELETE`가 키를 바꾼 행을 지운다.
#[gpui_kit::test]
fn key_moved_onto_other_touched_row_is_refused(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    select_cell(cx, handle, &view, 2, ID);
    press(cx, handle, "delete");
    // 고칠 대상을 확인하는 사이에 다른 칸을 고치면 지우기를 잊는다.
    settle(cx, |cx| row_deleted(cx, &view, 2));
    edit(cx, handle, &view, (0, ID), "3");
    assert_eq!(edit_count(cx, &view), 2);
    let before = executed(&state).len();

    click(cx, handle, "edit-save");

    assert_eq!(wait_notice(cx, handle), EDIT_KEY_CLASH_TEXT.get());
    assert!(!exists(cx, handle, "save-run"));
    assert_eq!(executed_since(&state, before), Vec::<String>::new());
    assert_eq!(edit_count(cx, &view), 2);
}
