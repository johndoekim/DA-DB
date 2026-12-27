//! 실행 계획 보기(#163): 키와 메뉴로 묻고, 결과 자리에 단계 표와 서버가 준 결과를 보인다. 서버마다 계획을 읽는 것은 core와
//! 드라이버의 시험이 본다.

use std::sync::atomic::Ordering;

use dadb_config::PasswordStorage;
use dadb_core::SqlDialect;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::history::wait_history;
use super::several_results::select_tab;
use super::toolbar::{menu_items, pick};
use super::{
    QueryState, ShownTab, add_marked_connection, click, connect_item, connect_with, connected,
    edit_sql, executed, exists, open_main_view, press, query_state, run_sql, save_profile, settle,
    shown, shown_tab, start_write_sleep, status_line, tab_labels, type_sql, wait_gone, wait_shown,
};
use crate::fake_driver::FakeState;
use crate::main_view::MainView;

const KEY: &str = "ctrl-shift-e";

/// 드라이버에 계획을 물은 기록.
fn asked(state: &FakeState) -> Vec<String> {
    let log = state.log.lock().unwrap();
    log.iter()
        .filter(|entry| entry.starts_with("explain-"))
        .cloned()
        .collect()
}

/// 에디터의 글을 `sql`로 바꾸고 예상 계획을 연다.
fn open_plan(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>, sql: &str) {
    type_sql(cx, handle, view, sql);
    press(cx, handle, KEY);
    wait_plan(cx, handle, view);
}

fn wait_plan(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    settle(cx, |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let results = view.read(cx).results(cx).read(cx);
            results.plan_view().is_some()
        })
        .unwrap()
    });
}

/// 계획 표의 머리글과 행.
fn plan_rows(cx: &mut TestAppContext, view: &Entity<MainView>) -> (Vec<String>, Vec<Vec<String>>) {
    cx.update(|cx| {
        let results = view.read(cx).results(cx).read(cx);
        let plan = results.plan_view().expect("계획을 보이고 있다");
        plan.read(cx).dump(cx)
    })
}

/// 실행이 끝나 결과 자리의 상태가 정해질 때까지 돌린다.
fn wait_ended(cx: &mut TestAppContext, view: &Entity<MainView>) {
    settle(cx, |cx| {
        let state = query_state(cx, view);
        !matches!(state, QueryState::Idle) && state.active_run().is_none()
    });
    cx.run_until_parked();
}

/// `실행` 단추 옆 메뉴에서 `name`을 고른다.
pub(super) fn pick_run_menu(cx: &mut TestAppContext, handle: AnyWindowHandle, name: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("run-split").click("popup", cx);
    })
    .unwrap();
    let index = menu_items(cx, handle)
        .iter()
        .position(|item| item == name)
        .expect("메뉴에 항목이 있다");
    // 두 번째와 네 번째 항목 뒤에 나누는 선이 있다.
    let lines = usize::from(index > 1) + usize::from(index > 3);
    pick(cx, handle, index + lines);
}

/// 키를 누르면 문장을 실행하지 않고 단계 표를 보인다. 비중이 가장 큰 단계를 골라 두고, 서버가 준 결과는 옆 탭에 있다.
#[gpui_kit::test]
fn key_shows_the_plan_without_running(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);

    open_plan(cx, handle, &view, "select * from orders o join customers c");

    assert_eq!(
        asked(&state),
        ["explain-Estimate:select * from orders o join customers c"]
    );
    assert_eq!(executed(&state), [] as [String; 0]);
    let (headers, rows) = plan_rows(cx, &view);
    assert_eq!(headers, ["단계", "비중", "비용", "예상 행"]);
    assert_eq!(
        rows,
        [
            ["Sort", "10%", "100.00", "1,200"],
            ["Hash Join", "20%", "90.00", "1,200"],
            ["Seq Scan · orders o", "60%", "60.00", "50,000"],
            [
                "Index Scan · customers c (customers_pkey)",
                "10%",
                "10.00",
                "3"
            ],
        ]
    );
    assert_eq!(
        shown(cx, handle, "plan-step").as_deref(),
        Some("Seq Scan · orders o")
    );
    assert_eq!(
        shown(cx, handle, ("plan-detail", 0_usize)).as_deref(),
        Some("(o.amount > 15)")
    );
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("비중: 예상 비용 기준")
    );
    let status = status_line(cx, handle).unwrap_or_default();
    assert!(
        status.starts_with("실행하지 않고 예상한 계획입니다"),
        "{status}"
    );

    // 원래 결과는 옆 탭에 있고, 표의 단추는 그 탭에서만 보인다.
    assert_eq!(tab_labels(cx, &view), ["실행 계획", "원본 계획"]);
    assert!(!exists(cx, handle, "export-open"));
    select_tab(cx, handle, 1);
    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
    assert!(exists(cx, handle, "export-open"));
    assert!(!exists(cx, handle, "plan-step"));
    select_tab(cx, handle, 0);
    assert!(exists(cx, handle, "plan-step"));

    // 보통 실행을 하면 계획은 사라진다.
    run_sql(cx, handle, &view, "select fake rows 3");
    assert_eq!(tab_labels(cx, &view), ["1: select fake rows 3"]);
    assert!(!exists(cx, handle, "plan-step"));
}

/// 메뉴로도 연다. `실제로 실행해 계획 보기`는 잰 계획을 묻는다.
#[gpui_kit::test]
fn run_menu_asks_for_both_plans(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    *state.plan.lock().unwrap() = r#"[{"Plan": {"Node Type": "Limit", "Total Cost": 5.0, "Plan Rows": 10,
        "Actual Rows": 10, "Actual Loops": 1, "Actual Total Time": 8.0, "Plans": [
        {"Node Type": "Seq Scan", "Relation Name": "t", "Alias": "t", "Total Cost": 4.0, "Plan Rows": 100,
         "Actual Rows": 10, "Actual Loops": 1, "Actual Total Time": 6.0}]},
        "Execution Time": 8.5}]"#
        .to_owned();
    type_sql(cx, handle, &view, "select * from t limit 10");

    pick_run_menu(cx, handle, "실행 계획 보기");
    wait_plan(cx, handle, &view);
    pick_run_menu(cx, handle, "실제로 실행해 계획 보기");
    settle(cx, |_| asked(&state).len() == 2);
    wait_plan(cx, handle, &view);

    assert_eq!(
        asked(&state),
        [
            "explain-Estimate:select * from t limit 10",
            "explain-Measure:select * from t limit 10"
        ]
    );
    let (headers, rows) = plan_rows(cx, &view);
    assert_eq!(
        headers,
        [
            "단계",
            "비중",
            "비용",
            "예상 행",
            "실제 행",
            "반복",
            "시간(ms)"
        ]
    );
    assert_eq!(
        rows[1],
        ["Seq Scan · t", "75%", "4.00", "100", "10", "1", "6.000"]
    );
    assert_eq!(
        shown(cx, handle, "tab-status").as_deref(),
        Some("비중: 걸린 시간 기준")
    );
    let status = status_line(cx, handle).unwrap_or_default();
    assert!(
        status.starts_with("문장을 실행해 잰 계획입니다"),
        "{status}"
    );
}

/// 예상 계획은 위험한 문장도 묻지 않고 보인다. 쓰기 문장을 실제로 실행하는 것은 보내지 않고 이유를 알린다.
#[gpui_kit::test]
fn writes_are_only_estimated(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);

    open_plan(cx, handle, &view, "delete from orders");
    assert!(!exists(cx, handle, "risk-run"));
    assert_eq!(asked(&state), ["explain-Estimate:delete from orders"]);

    pick_run_menu(cx, handle, "실제로 실행해 계획 보기");
    let note = shown(cx, handle, "plan-skipped").expect("이유를 알린다");
    assert!(note.starts_with("데이터를 바꿀 수 있는 문장이라"), "{note}");
    assert_eq!(asked(&state).len(), 1);
    assert_eq!(executed(&state), [] as [String; 0]);
}

/// 커서가 있는 문장 하나만 묻는다. 고른 문장이 여럿이거나 계획이 없는 문장이면 보내지 않고 알린다. 보던 결과는 그대로다.
#[gpui_kit::test]
fn one_statement_at_a_time(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    edit_sql(cx, handle, &view, "select 1;\nselect 2;", 12);
    press(cx, handle, KEY);
    wait_plan(cx, handle, &view);
    assert_eq!(asked(&state), ["explain-Estimate:select 2"]);

    press(cx, handle, "ctrl-a");
    press(cx, handle, KEY);
    assert_eq!(
        shown(cx, handle, "plan-skipped").as_deref(),
        Some("실행 계획은 한 문장씩 봅니다. 문장 하나만 선택하세요")
    );
    for (sql, start) in [
        (
            "create table t (a int)",
            "실행 계획이 없는 종류의 문장입니다",
        ),
        ("explain select 1", "이미 실행 계획을 묻는 문장입니다"),
        ("-- x", "실행 계획을 볼 문장이 없습니다"),
    ] {
        type_sql(cx, handle, &view, sql);
        press(cx, handle, KEY);
        settle(cx, |cx| {
            shown(cx, handle, "plan-skipped").is_some_and(|note| note.starts_with(start))
        });
    }

    assert_eq!(asked(&state).len(), 1);
    assert_eq!(tab_labels(cx, &view), ["실행 계획", "원본 계획"]);
}

/// 실제로 실행한 계획을 주지 않는 DB면 그렇다고 알린다.
#[gpui_kit::test]
fn sqlite_cannot_measure(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    state
        .dialect
        .set(SqlDialect::Sqlite)
        .expect("방언을 한 번 정한다");
    connect_with(cx, handle, &view, &state, "pw");
    type_sql(cx, handle, &view, "select 1");

    pick_run_menu(cx, handle, "실제로 실행해 계획 보기");

    let note = shown(cx, handle, "plan-skipped").expect("이유를 알린다");
    assert!(note.starts_with("이 DB는 실제로 실행한 계획을"), "{note}");
    assert_eq!(asked(&state), [] as [String; 0]);
}

/// 연결이 없으면 먼저 연결하라고 알린다.
#[gpui_kit::test]
fn plan_without_connection_says_so(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    type_sql(cx, handle, &view, "select 1");

    press(cx, handle, KEY);

    assert_eq!(status_line(cx, handle).as_deref(), Some("먼저 연결하세요"));
}

/// 오류가 나면 계획 탭이 없고, 커서가 처음 문장의 그 자리로 간다.
#[gpui_kit::test]
fn error_leaves_no_plan_tab(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    open_plan(cx, handle, &view, "select 1");

    type_sql(cx, handle, &view, "select 1;\nselect fake error");
    press(cx, handle, KEY);
    wait_ended(cx, &view);

    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
    assert_eq!(tab_labels(cx, &view), Vec::<String>::new());
    let status = status_line(cx, handle).unwrap_or_default();
    assert!(status.starts_with("오류: syntax error"), "{status}");
    let cursor = cx.update(|cx| view.read(cx).editor(cx).read(cx).cursor(cx));
    assert_eq!(cursor, (1, 7));
}

/// 기다리는 동안 취소할 수 있고, 그 뒤에 계획 탭이 남지 않는다.
#[gpui_kit::test]
fn waiting_plan_can_be_cancelled(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    type_sql(cx, handle, &view, "select fake sleep");
    press(cx, handle, KEY);
    settle(cx, |_| !asked(&state).is_empty());

    click(cx, handle, "cancel-query");
    wait_ended(cx, &view);

    assert!(matches!(
        query_state(cx, &view),
        QueryState::Cancelled { .. }
    ));
    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
    assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
}

/// 쓰기 문장의 예상 계획은 실행이 아니다. 기다리다 다시 실행해도 쓰기를 취소할지 묻지 않는다. 거꾸로 쓰기가 도는 중에
/// 계획을 물으면 그 쓰기를 취소할지 묻는다.
#[gpui_kit::test]
fn only_a_real_write_is_asked_about(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    type_sql(cx, handle, &view, "update fake sleep where true");
    press(cx, handle, KEY);
    settle(cx, |_| !asked(&state).is_empty());

    run_sql(cx, handle, &view, "select fake rows 3");
    assert_eq!(executed(&state), ["select fake rows 3"]);

    start_write_sleep(cx, handle, &view, &state);
    press(cx, handle, KEY);
    wait_shown(cx, handle, "losing-confirm");
    click(cx, handle, "losing-keep");
    wait_gone(cx, handle, "losing-confirm");
    assert_eq!(asked(&state).len(), 1);
}

/// 다른 연결로 바꾸면 앞 연결의 계획이 남지 않는다.
#[gpui_kit::test]
fn switching_connection_clears_the_plan(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    open_plan(cx, handle, &view, "select 1");

    connect_item(cx, handle, &view, &state, 1);

    assert_eq!(tab_labels(cx, &view), Vec::<String>::new());
    assert!(!exists(cx, handle, "plan-step"));
}

/// 읽지 못하는 계획이면 서버가 준 결과를 그대로 보이고 그렇다고 알린다.
#[gpui_kit::test]
fn unreadable_plan_shows_the_server_result(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    "plan in a new format".clone_into(&mut state.plan.lock().unwrap());
    type_sql(cx, handle, &view, "select 1");

    press(cx, handle, KEY);
    wait_ended(cx, &view);
    wait_shown(cx, handle, "result-notice");

    assert_eq!(shown_tab(cx, &view), ShownTab::Live);
    assert_eq!(tab_labels(cx, &view), ["원본 계획"]);
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("실행 계획을 표로 읽지 못해 서버가 준 결과를 그대로 보입니다")
    );
}

/// 계획을 본 것은 실행 기록에 남기지 않는다.
#[gpui_kit::test]
fn plans_are_not_recorded_in_history(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    open_plan(cx, handle, &view, "select 1");

    run_sql(cx, handle, &view, "select fake rows 2");

    let entries = wait_history(cx, fixture.dir.path(), 1);
    let recorded: Vec<&str> = entries.iter().map(|entry| entry.sql.as_str()).collect();
    assert_eq!(recorded, ["select fake rows 2"]);
}

/// 읽기 전용 연결에서도 쓰기 문장의 예상 계획을 본다. 읽기 전용을 푸는 함수가 든 문장은 계획도 묻지 않는다.
#[gpui_kit::test]
fn read_only_connection_estimates_writes(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
    connect_item(cx, handle, &view, &state, 0);
    open_plan(cx, handle, &view, "delete from orders");
    assert_eq!(asked(&state).len(), 1);

    type_sql(
        cx,
        handle,
        &view,
        "select set_config('transaction_read_only', 'off', false)",
    );
    press(cx, handle, KEY);

    settle(cx, |cx| {
        query_state(cx, &view) == QueryState::ReadOnlyBlocked
    });
    assert_eq!(asked(&state).len(), 1);
}
