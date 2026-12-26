//! 실행 중에 서버가 보낸 메시지(#155): 결과 표가 없으면 바로, 있으면 `메시지` 탭으로 보인다.

use std::time::Instant;

use dadb_core::{MessageTail, ServerMessage};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::edit::{NAME_EN, edit, items};
use super::edit_save::{confirm_save, open_save};
use super::multi::click_tab;
use super::several_results::select_tab;
use super::{
    CHUNK_ROWS, QueryState, ShownTab, connected, exists, press, query_state, run_all_statements,
    run_sql, settle, shown, shown_tab, status_line, tab_labels, type_and_run,
};
use crate::main_view::MainView;

/// 메시지 탭에 보이는 글.
fn messages(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> Vec<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let results = view.read(cx).results(cx).read(cx);
        results
            .messages_text(cx)
            .map_or_else(Vec::new, |text| text.lines().map(str::to_owned).collect())
    })
    .unwrap()
}

/// 메시지 탭 에디터를 누른다.
fn focus_messages(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    let editor = cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .messages_editor()
            .cloned()
            .expect("메시지를 보이고 있다")
    });
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
}

/// 결과 표가 없는 문장은 빈 표 대신 메시지를 바로 보인다. 끝난 상태는 도구 줄에 그대로 있다.
#[gpui_kit::test]
fn statement_without_rows_shows_its_messages(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    state.say("fake update", ["first", "second"]);

    run_sql(cx, handle, &view, "fake update");

    assert_eq!(tab_labels(cx, &view), ["메시지 (2)"]);
    assert_eq!(
        messages(cx, handle, &view),
        ["NOTICE: first", "NOTICE: second"]
    );
    assert_eq!(
        status_line(cx, handle).as_deref(),
        Some("완료: 영향받은 행 3")
    );
    assert!(!exists(cx, handle, "export-open"));
    assert!(!exists(cx, handle, "filter-open"));

    // 새로 실행하면 앞 실행의 메시지는 없다.
    run_sql(cx, handle, &view, "delete from t where id = 1");
    assert_eq!(tab_labels(cx, &view), Vec::<String>::new());
}

/// 결과 표가 있으면 표를 보이고 메시지는 옆 탭에 둔다. 메시지를 보는 동안 표의 단추와 단축키는 없다.
#[gpui_kit::test]
fn result_stays_in_front_of_messages(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    state.say("fake rows", ["counted"]);

    run_sql(cx, handle, &view, "fake rows 3");

    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
    assert_eq!(tab_labels(cx, &view).last().unwrap(), "메시지 (1)");
    assert!(exists(cx, handle, "export-open"));

    select_tab(cx, handle, 1);
    assert_eq!(messages(cx, handle, &view), ["NOTICE: counted"]);
    for id in ["export-open", "filter-open", "pin-tab"] {
        assert!(!exists(cx, handle, id), "{id}");
    }
    focus_messages(cx, handle, &view);
    press(cx, handle, "ctrl-f");
    press(cx, handle, "ctrl-end");
    assert!(
        !exists(cx, handle, "filter-row"),
        "찾기는 메시지 안에서 한다"
    );

    select_tab(cx, handle, 0);
    assert!(exists(cx, handle, "export-open"));
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 3 });
}

/// 도는 동안에도 보인다. 취소해도 남는다.
#[gpui_kit::test]
fn messages_arrive_while_running(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    state.say("fake sleep", ["step 1"]);

    type_and_run(cx, handle, &view, "fake sleep");
    settle(cx, |cx| tab_labels(cx, &view) == ["메시지 (1)"]);
    assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
    assert_eq!(messages(cx, handle, &view), ["NOTICE: step 1"]);

    cx.update_window(handle, |_, window, cx| window.click("cancel-query", cx))
        .unwrap();
    settle(cx, |cx| {
        matches!(query_state(cx, &view), QueryState::Cancelled { .. })
    });
    assert_eq!(messages(cx, handle, &view), ["NOTICE: step 1"]);
}

/// 여러 문장의 메시지는 실행한 순서로 이어지고, 실패한 문장 앞의 것도 남는다.
#[gpui_kit::test]
fn batch_messages_keep_order(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    state.say("fake update", ["from update"]);
    state.say("fake rows", ["from rows"]);
    state.say("fake error", ["from error"]);

    run_all_statements(
        cx,
        handle,
        &view,
        "fake update; fake rows 2; fake update; fake error",
    );

    assert!(matches!(query_state(cx, &view), QueryState::Failed { .. }));
    let labels = tab_labels(cx, &view);
    assert_eq!(labels.last().unwrap(), "메시지 (4)", "{labels:?}");
    select_tab(cx, handle, labels.len() - 1);
    assert_eq!(
        messages(cx, handle, &view),
        [
            "NOTICE: from update",
            "NOTICE: from rows",
            "NOTICE: from update",
            "NOTICE: from error"
        ]
    );
}

/// 문장이 끝난 뒤 물어야 아는 경고(MySQL)도 그 실행의 메시지다.
#[gpui_kit::test]
fn warnings_follow_the_statement(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    state
        .warnings
        .lock()
        .unwrap()
        .push("Data truncated".to_owned());

    type_and_run(cx, handle, &view, "fake rows 1");
    settle(cx, |cx| tab_labels(cx, &view).len() == 2);

    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
    select_tab(cx, handle, 1);
    assert_eq!(messages(cx, handle, &view), ["Warning: Data truncated"]);
}

/// 메시지가 쏟아지면 마지막 것만 남기고 몇 개를 지웠는지 알린다. 끝이 보인다.
#[gpui_kit::test]
fn flood_keeps_the_last_messages(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    state.say("fake update", (1..=5_000).map(|n| format!("row {n}")));

    run_sql(cx, handle, &view, "fake update");

    assert_eq!(tab_labels(cx, &view), ["메시지 (5,000)"]);
    let shown_messages = messages(cx, handle, &view);
    assert_eq!(shown_messages.len(), 1_000);
    assert_eq!(shown_messages.last().unwrap(), "NOTICE: row 5000");
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("메시지가 많아 앞의 4,000개를 지우고 마지막 1,000개만 남겼습니다")
    );
    let end = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let results = view.read(cx).results(cx).read(cx);
            let editor = results.messages_editor().unwrap().read(cx);
            editor.visible_row_range().unwrap().end
        })
        .unwrap();
    assert!(end >= 1_000, "마지막 줄이 보여야 한다: {end}");
}

/// 메시지는 실행한 SQL 탭의 것이다.
#[gpui_kit::test]
fn messages_belong_to_the_tab_that_ran(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    state.say("fake update", ["mine"]);
    run_sql(cx, handle, &view, "fake update");

    press(cx, handle, "ctrl-n");
    assert_eq!(tab_labels(cx, &view), Vec::<String>::new());
    run_sql(cx, handle, &view, "fake rows 1");
    assert_eq!(tab_labels(cx, &view).len(), 1);

    click_tab(cx, handle, 0);
    assert_eq!(tab_labels(cx, &view), ["메시지 (1)"]);
}

/// 받을 행이 남은 결과를 더 받는 동안의 메시지도 잇는다.
#[gpui_kit::test]
fn open_result_keeps_collecting(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    let sql = format!("fake rows {}", CHUNK_ROWS * 2);
    state.say("fake rows", ["opened"]);

    run_sql(cx, handle, &view, &sql);

    assert!(matches!(
        query_state(cx, &view),
        QueryState::Streaming { .. }
    ));
    assert_eq!(tab_labels(cx, &view).last().unwrap(), "메시지 (1)");
}

/// 셀 편집을 저장할 때 트리거가 보낸 메시지도 그 결과의 탭에 보인다. 보던 표는 그대로다.
#[gpui_kit::test]
fn saving_edits_shows_trigger_messages(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    state.say("UPDATE public.fake_items", ["trigger ran"]);

    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    open_save(cx, handle);
    confirm_save(cx, handle, &view);

    settle(cx, |cx| {
        tab_labels(cx, &view).last().map(String::as_str) == Some("메시지 (1)")
    });
    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
}

/// 기록용 측정: 상한까지 찬 메시지를 에디터에 넣고 그리는 시간. 쏟아지는 동안 0.1초마다 한 번 든다.
#[gpui_kit::test]
#[ignore = "기록용 측정이다"]
fn full_tail_draw_timing(cx: &mut TestAppContext) {
    for length in [20, 250] {
        let (handle, view, state, _fx) = connected(cx);
        let body = "x".repeat(length);
        state.say("fake update", (1..=1_000).map(|n| format!("{n} {body}")));
        run_sql(cx, handle, &view, "fake update");
        let mut times = Vec::new();
        for _ in 0..30 {
            let mut more = MessageTail::default();
            (0..1_000).for_each(|n| {
                more.push(ServerMessage::new(Some("NOTICE"), &format!("{n} {body}")));
            });
            let results = cx.update(|cx| view.read(cx).results(cx).clone());
            let start = Instant::now();
            results.update(cx, |results, cx| results.add_messages(more, cx));
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            times.push(start.elapsed());
        }
        times.sort();
        println!(
            "메시지 1,000개 × {length}자: 중앙값 {:?}, 최대 {:?}",
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}
