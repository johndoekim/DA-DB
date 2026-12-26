//! 실행 기록(#64): 실행하면 문장마다 설정 폴더의 기록 파일에 남는다. 기록 창에서 찾아 에디터에 넣는다.

use std::path::Path;
use std::time::Duration;

use dadb_config::{ConnectionId, HistoryEntry, HistoryResult, HistorySettings};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    click, connected, editor_focused, editor_text, exists, let_settle, press, request_close,
    run_sql, settle, shown, start_sleep, type_sql, window_closed,
};
use crate::history_view::{HistoryView, MASKED_SQL_NOTE};
use crate::main_view::MainView;

/// 기록 파일에 `count`개가 남을 때까지 기다린다(`dadb-io` 스레드가 덧붙인다).
pub(super) fn wait_history(cx: &mut TestAppContext, dir: &Path, count: usize) -> Vec<HistoryEntry> {
    settle(cx, |_| {
        dadb_config::read_history(dir).is_ok_and(|entries| entries.len() >= count)
    });
    dadb_config::read_history(dir).unwrap()
}

/// 실행한 문장이 결과와 함께 남는다. 연결 이름과 id, 첫 응답까지의 시간이 붙는다.
#[gpui_kit::test]
fn runs_are_recorded(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);

    run_sql(cx, handle, &view, "fake update");
    run_sql(cx, handle, &view, "select fake rows 3");

    let entries = wait_history(cx, fixture.dir.path(), 2);
    assert_eq!(
        entries
            .iter()
            .map(|entry| (entry.sql.as_str(), entry.result.clone()))
            .collect::<Vec<_>>(),
        [
            ("fake update", HistoryResult::Command { rows: Some(3) }),
            (
                "select fake rows 3",
                HistoryResult::Rows {
                    rows: 3,
                    more: false
                }
            ),
        ]
    );
    let first = &entries[0];
    assert_eq!(first.connection, "로컬 PG");
    assert!(matches!(first.connection_id, Some(ConnectionId(_))));
    assert!(first.elapsed_ms.is_some());
    assert!(first.at_ms > 0);
}

/// 여러 문장을 실행하면 실행된 문장마다 남는다.
#[gpui_kit::test]
fn script_records_each_statement(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    type_sql(cx, handle, &view, "fake update;\nselect fake rows 2;");

    press(cx, handle, "ctrl-a");
    press(cx, handle, "ctrl-enter");

    let entries = wait_history(cx, fixture.dir.path(), 2);
    assert_eq!(entries[0].sql, "fake update");
    assert_eq!(entries[0].result, HistoryResult::Command { rows: None });
    assert_eq!(entries[1].sql, "select fake rows 2");
}

/// 비밀번호 낱말이 있는 문장은 값을 가려 남긴다.
#[gpui_kit::test]
fn password_values_are_masked(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);

    run_sql(cx, handle, &view, "alter role app password 's3cr3t'");

    let entries = wait_history(cx, fixture.dir.path(), 1);
    assert_eq!(entries[0].sql, "alter role app password '***'");
    let text = std::fs::read_to_string(
        fixture
            .dir
            .path()
            .join(dadb_config::HISTORY_DIR)
            .join(dadb_config::HISTORY_FILE),
    )
    .unwrap();
    assert!(!text.contains("s3cr3t"), "{text}");
}

/// 끊어서 버린 세션의 실행 중인 문장은 취소로 남는다.
#[gpui_kit::test]
fn disconnect_records_running_statement(cx: &mut TestAppContext) {
    let (handle, view, state, fixture) = connected(cx);
    start_sleep(cx, handle, &view, &state);

    click(cx, handle, "conn-disconnect");

    let entries = wait_history(cx, fixture.dir.path(), 1);
    assert_eq!(entries[0].sql, "select fake sleep");
    assert_eq!(entries[0].result, HistoryResult::Cancelled { rows: 0 });
}

/// 기록을 껐으면 남기지 않는다.
#[gpui_kit::test]
fn disabled_history_records_nothing(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    dadb_config::write_history_settings(fixture.dir.path(), HistorySettings { enabled: false })
        .unwrap();

    run_sql(cx, handle, &view, "fake update");
    // 기록 창은 덧붙이기 뒤에 같은 스레드에서 읽는다. 다 읽었으면 덧붙이기도 끝났다.
    let history = open_history(cx, handle, &view);

    assert_eq!(cx.update(|cx| history.read(cx).enabled()), Some(false));
    assert_eq!(shown_sql(cx, &history), Vec::<String>::new());
    assert_eq!(
        dadb_config::read_history(fixture.dir.path()).unwrap(),
        Vec::<HistoryEntry>::new()
    );
}

/// 창을 닫으면 열린 결과는 받은 만큼으로 남는다(최종 검토). 바로 닫지 않고 기록을 쓴 뒤 닫는다.
#[gpui_kit::test]
fn closing_window_records_open_result(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    run_sql(cx, handle, &view, "select fake rows 2500");
    drop(view);

    assert!(!request_close(cx, handle));
    settle(cx, window_closed);

    let entries = dadb_config::read_history(fixture.dir.path()).unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|entry| (entry.sql.as_str(), entry.result.clone()))
            .collect::<Vec<_>>(),
        [(
            "select fake rows 2500",
            HistoryResult::Rows {
                rows: 1000,
                more: true
            }
        )]
    );
}

/// 커밋 단추도 남는다. 커밋 앞에 받아서 버린 열린 결과는 커밋이 끊지 않고 받은 만큼으로 남는다(최종 검토).
#[gpui_kit::test]
fn commit_button_and_drained_result_are_recorded(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    run_sql(cx, handle, &view, "select fake rows 3000");

    click(cx, handle, "tx-commit");

    let entries = wait_history(cx, fixture.dir.path(), 3);
    let results: Vec<_> = entries
        .iter()
        .map(|entry| (entry.sql.as_str(), entry.result.clone()))
        .collect();
    assert!(
        results.contains(&(
            "select fake rows 3000",
            HistoryResult::Rows {
                rows: 1000,
                more: true
            }
        )),
        "{results:?}"
    );
    assert!(
        results.contains(&("COMMIT", HistoryResult::Command { rows: None })),
        "{results:?}"
    );
}

/// 실패한 트랜잭션의 커밋은 롤백으로 남는다(최종 검토).
#[gpui_kit::test]
fn commit_of_failed_transaction_is_recorded_as_rolled_back(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    run_sql(cx, handle, &view, "fake error");

    press(cx, handle, "ctrl-shift-c");

    let entries = wait_history(cx, fixture.dir.path(), 3);
    assert_eq!(entries[2].sql, "COMMIT");
    assert_eq!(entries[2].result, HistoryResult::CommitRolledBack);
}

/// 열린 기록 창의 본문. 닫혔으면 없다.
fn history_view(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<Entity<HistoryView>> {
    cx.update(|cx| {
        view.read(cx)
            .history_view
            .as_ref()
            .and_then(|(view, _)| view.upgrade())
    })
}

/// 단축키로 기록 창을 열고 다 읽을 때까지 기다린다.
fn open_history(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> Entity<HistoryView> {
    press(cx, handle, "ctrl-shift-h");
    settle(cx, |cx| {
        history_view(cx, view)
            .is_some_and(|history| cx.update(|cx| history.read(cx).enabled().is_some()))
    });
    history_view(cx, view).unwrap()
}

fn shown_sql(cx: &mut TestAppContext, history: &Entity<HistoryView>) -> Vec<String> {
    cx.update(|cx| history.read(cx).shown_sql())
}

/// 기록 창은 최근 것부터 보이고, 글과 연결로 거른다.
#[gpui_kit::test]
fn window_lists_recent_first_and_filters(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    run_sql(cx, handle, &view, "fake update");
    run_sql(cx, handle, &view, "select fake rows 3");
    wait_history(cx, fixture.dir.path(), 2);

    let history = open_history(cx, handle, &view);

    assert_eq!(
        shown_sql(cx, &history),
        ["select fake rows 3", "fake update"]
    );
    let status = shown(cx, handle, "history-status").unwrap_or_default();
    assert!(status.starts_with("2개 중 2개"), "{status}");
    assert_eq!(
        shown(cx, handle, ("history-sql", 0usize)).as_deref(),
        Some("select fake rows 3")
    );
    cx.update_window(handle, |_, window, cx| {
        history.update(cx, |history, cx| history.search("UPDATE", window, cx));
    })
    .unwrap();
    assert_eq!(shown_sql(cx, &history), ["fake update"]);
    cx.update_window(handle, |_, window, cx| {
        history.update(cx, |history, cx| history.search("", window, cx));
    })
    .unwrap();
    cx.update(|cx| {
        history.update(cx, |history, cx| {
            history.choose_connection(Some("다른 PG"), cx);
        });
    });
    assert_eq!(shown_sql(cx, &history), Vec::<String>::new());
}

/// 고른 기록을 에디터에 넣고 창을 닫는다. 실행하지 않는다. 단추로 열었어도 닫힌 뒤 에디터에 포커스가 있어 바로
/// Ctrl+Enter로 실행할 수 있다(5단계 화면 확인에서 찾음).
#[gpui_kit::test]
fn insert_puts_sql_into_editor(cx: &mut TestAppContext) {
    let (handle, view, state, fixture) = connected(cx);
    run_sql(cx, handle, &view, "fake update");
    run_sql(cx, handle, &view, "select fake rows 3");
    wait_history(cx, fixture.dir.path(), 2);
    let executed_before = state.executed.lock().unwrap().len();
    click(cx, handle, "history-open");
    settle(cx, |cx| {
        history_view(cx, &view)
            .is_some_and(|history| cx.update(|cx| history.read(cx).enabled().is_some()))
    });

    click(cx, handle, ("history-row", 1usize));
    click(cx, handle, "history-insert");
    let_settle(cx);
    // 대화상자는 닫는 애니메이션 뒤에 포커스를 돌려준다.
    cx.executor().advance_clock(Duration::from_secs(1));
    let_settle(cx);

    assert!(editor_text(cx, &view).contains("fake update"));
    assert!(!exists(cx, handle, "history-status"));
    assert_eq!(state.executed.lock().unwrap().len(), executed_before);
    assert!(editor_focused(cx, handle, &view));
}

/// 창을 열고 바로, 또는 행을 누른 뒤 친 Enter는 고른 기록을 넣는다(#129에서 GPUI Kit의 Enter 동작이 바뀌었다).
#[gpui_kit::test]
fn enter_inserts_selected_sql(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    run_sql(cx, handle, &view, "fake update");
    run_sql(cx, handle, &view, "select fake rows 3");
    wait_history(cx, fixture.dir.path(), 2);
    type_sql(cx, handle, &view, "-- ");

    open_history(cx, handle, &view);
    press(cx, handle, "enter");
    let_settle(cx);
    assert!(editor_text(cx, &view).contains("select fake rows 3"));
    assert!(!exists(cx, handle, "history-status"));

    open_history(cx, handle, &view);
    click(cx, handle, ("history-row", 1usize));
    press(cx, handle, "enter");
    let_settle(cx);
    assert!(editor_text(cx, &view).contains("fake update"));
    assert!(!exists(cx, handle, "history-status"));
}

/// 가린 값이 든 문장은 고르면 미리 보기 아래에, 넣으면 알림 줄에 고치라고 보인다(최종 검토).
#[gpui_kit::test]
fn masked_sql_is_flagged_when_inserted(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    run_sql(cx, handle, &view, "alter role app password 's3cr3t'");
    wait_history(cx, fixture.dir.path(), 1);
    open_history(cx, handle, &view);

    assert_eq!(
        shown(cx, handle, "history-masked").as_deref(),
        Some(MASKED_SQL_NOTE.get())
    );
    click(cx, handle, "history-insert");
    let_settle(cx);

    assert!(editor_text(cx, &view).contains("alter role app password '***'"));
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some(MASKED_SQL_NOTE.get())
    );
}

/// 기록을 끄면 그 뒤 실행은 남지 않는다. 다시 열어도 꺼져 있다.
#[gpui_kit::test]
fn turning_off_stops_recording(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    run_sql(cx, handle, &view, "fake update");
    wait_history(cx, fixture.dir.path(), 1);
    let history = open_history(cx, handle, &view);

    click(cx, handle, "history-toggle");
    settle(cx, |cx| {
        cx.update(|cx| history.read(cx).enabled()) == Some(false)
    });
    click(cx, handle, "history-close");
    let_settle(cx);
    run_sql(cx, handle, &view, "select fake rows 1");

    let history = open_history(cx, handle, &view);
    assert_eq!(cx.update(|cx| history.read(cx).enabled()), Some(false));
    assert_eq!(shown_sql(cx, &history), ["fake update"]);
}

/// 모두 지우기는 한 번 더 확인한 뒤 지운다.
#[gpui_kit::test]
fn clear_asks_then_removes_all(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    run_sql(cx, handle, &view, "fake update");
    wait_history(cx, fixture.dir.path(), 1);
    let history = open_history(cx, handle, &view);

    click(cx, handle, "history-clear");
    assert!(exists(cx, handle, "history-clear-confirm"));
    click(cx, handle, "history-clear-confirm");
    settle(cx, |cx| {
        cx.update(|cx| history.read(cx).shown_sql().is_empty())
    });

    assert_eq!(
        dadb_config::read_history(fixture.dir.path()).unwrap(),
        Vec::<HistoryEntry>::new()
    );
    assert!(!exists(cx, handle, "history-clear-confirm"));
}

/// 창을 닫으면 읽은 기록을 놓는다(대기 메모리).
#[gpui_kit::test]
fn closing_window_releases_history(cx: &mut TestAppContext) {
    let (handle, view, _state, _fixture) = connected(cx);
    open_history(cx, handle, &view);

    click(cx, handle, "history-close");
    let_settle(cx);
    cx.update(|_| {});

    assert!(history_view(cx, &view).is_none());
}
