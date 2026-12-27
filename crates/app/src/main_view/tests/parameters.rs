//! 매개변수(#165): `:이름`이나 `?`가 든 SQL을 실행하면 값을 묻고, 넣은 값으로 실행한다. 자리를 찾고 값을 끼우는 규칙은 core의
//! 시험이 본다.

use dadb_core::{FilterOp, ParameterKind, SqlDialect};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Context, Entity, TestAppContext, Window};

use super::history::wait_history;
use super::server_filter::{filter, id, sends};
use super::{
    QueryState, add_marked_connection, click, connect_item, connected, editor_focused, editor_text,
    executed, exists, let_settle, open_main_view, press, query_state, row_count, settle, settled,
    shown, status_line, type_sql, wait_gone, wait_notice, wait_shown,
};
use crate::main_view::MainView;
use crate::parameter_dialog::{MAX_PARAMETERS, ParameterForm};

const RUN: &str = "parameter-run";

/// `sql`을 쳐서 커서가 있는 문장을 실행하고 값을 묻는 창을 기다린다.
fn ask(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>, sql: &str) {
    ask_with(cx, handle, view, sql, "ctrl-enter");
}

/// `sql`을 치고 `key`로 실행해 값을 묻는 창을 기다린다.
fn ask_with(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    sql: &str,
    key: &str,
) {
    type_sql(cx, handle, view, sql);
    press(cx, handle, key);
    wait_shown(cx, handle, RUN);
}

fn edit_form(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    edit: impl FnOnce(&mut ParameterForm, &mut Window, &mut Context<ParameterForm>),
) {
    let form = form(cx, view);
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| edit(form, window, cx));
    })
    .unwrap();
    cx.run_until_parked();
}

fn form(cx: &mut TestAppContext, view: &Entity<MainView>) -> Entity<ParameterForm> {
    cx.update(|cx| view.read(cx).parameters.form.as_ref()?.upgrade())
        .expect("창이 떠 있다")
}

/// 칸을 차례로 채운다.
pub(super) fn fill(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    values: &[(ParameterKind, &str)],
) {
    edit_form(cx, handle, view, |form, window, cx| {
        for (at, (kind, text)) in values.iter().enumerate() {
            form.choose_kind(at, *kind, window, cx);
            form.fill(at, text, window, cx);
        }
    });
}

/// 실행을 누르고 결과가 정해질 때까지 돌린다.
fn run(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    press(cx, handle, "enter");
    wait_gone(cx, handle, RUN);
    settle(cx, |cx| settled(&query_state(cx, view)));
}

/// 줄마다 이름과 칸의 글.
fn fields(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<(String, String)> {
    let form = form(cx, view);
    cx.update(|cx| form.read(cx).shown(cx))
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|&(name, text)| (name.to_owned(), text.to_owned()))
        .collect()
}

/// 칸 아래의 글.
fn note(cx: &mut TestAppContext, handle: AnyWindowHandle, at: usize) -> String {
    shown(cx, handle, ("parameter-sql", at)).unwrap_or_default()
}

#[gpui_kit::test]
fn values_are_asked_and_sent(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);

    ask(cx, handle, &view, "select fake rows :n");
    assert_eq!(fields(cx, &view), pairs(&[(":n", "")]));
    assert_eq!(executed(&state), [""; 0], "아직 보내지 않는다");
    assert_eq!(note(cx, handle, 0), "", "치기 전에는 나무라지 않는다");

    // 빈 칸으로는 실행하지 않는다.
    press(cx, handle, "enter");
    assert_eq!(note(cx, handle, 0), "값을 입력하세요");
    assert!(exists(cx, handle, RUN));

    // 포커스는 첫 칸에 있다.
    press(cx, handle, "3");
    assert_eq!(note(cx, handle, 0), "3");
    run(cx, handle, &view);

    assert_eq!(executed(&state), ["select fake rows 3"]);
    assert_eq!(row_count(cx, &view), 3);
    assert_eq!(editor_text(cx, &view), "select fake rows :n");
}

#[gpui_kit::test]
fn cancel_sends_nothing(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);

    for close in ["escape", "cancel"] {
        ask(cx, handle, &view, "select fake rows :n");
        if close == "cancel" {
            click(cx, handle, "parameter-cancel");
        } else {
            press(cx, handle, close);
        }
        wait_gone(cx, handle, RUN);
        settle(cx, |cx| editor_focused(cx, handle, &view));
    }

    assert_eq!(executed(&state), [""; 0]);
    assert_eq!(query_state(cx, &view), QueryState::Idle);
}

#[gpui_kit::test]
fn sql_without_parameters_runs_at_once(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);

    type_sql(cx, handle, &view, "select fake rows 2 -- :n ?");
    press(cx, handle, "ctrl-enter");
    let_settle(cx);

    assert!(!exists(cx, handle, RUN));
    assert_eq!(executed(&state).len(), 1);
}

/// 방식마다 들어갈 글을 칸 아래에 보이고 그대로 보낸다.
#[gpui_kit::test]
fn each_kind_shows_what_goes_into_the_sql(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);

    ask(cx, handle, &view, "select :a, :b, :c, :d, :a");
    fill(
        cx,
        handle,
        &view,
        &[
            (ParameterKind::Auto, "O'Brien"),
            (ParameterKind::Text, "42"),
            (ParameterKind::Null, "쓰지 않는다"),
            (ParameterKind::Sql, "(1; 2)"),
        ],
    );
    assert_eq!(
        [0, 1, 2].map(|at| note(cx, handle, at)),
        ["'O''Brien'", "'42'", "NULL"]
    );
    assert!(note(cx, handle, 3).starts_with("주석, 세미콜론"));

    // 넣을 수 없는 값이 있으면 실행하지 않는다.
    click(cx, handle, RUN);
    let_settle(cx);
    assert!(exists(cx, handle, RUN));
    assert_eq!(executed(&state), [""; 0]);

    edit_form(cx, handle, &view, |form, window, cx| {
        form.fill(3, "now()", window, cx);
    });
    run(cx, handle, &view);
    assert_eq!(
        executed(&state),
        ["select 'O''Brien', '42', NULL, now(), 'O''Brien'"]
    );
}

/// 번호는 문장마다 따로 묻고, 어느 문장의 것인지 보인다. 이름은 앞에 모아 한 번만 묻는다.
#[gpui_kit::test]
fn numbers_are_grouped_by_statement(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    state.dialect.set(SqlDialect::MySql).unwrap();
    super::connect_with(cx, handle, &view, &state, "pw");

    let sql = "select fake rows ?;\nselect fake rows ? -- 둘째\n+ :more";
    ask_with(cx, handle, &view, sql, "alt-x");
    assert_eq!(
        fields(cx, &view),
        pairs(&[(":more", ""), ("?1", ""), ("?1", "")])
    );
    assert_eq!(
        [0usize, 1, 2].map(|at| shown(cx, handle, ("parameter-statement", at))),
        [
            None,
            Some("select fake rows ?".to_owned()),
            Some("select fake rows ? -- 둘째\n+ :more".to_owned())
        ]
    );
    fill(
        cx,
        handle,
        &view,
        &[
            (ParameterKind::Auto, "9"),
            (ParameterKind::Auto, "1"),
            (ParameterKind::Auto, "2"),
        ],
    );
    run(cx, handle, &view);

    assert_eq!(
        executed(&state),
        ["select fake rows 1", "select fake rows 2 -- 둘째\n+ 9"]
    );
}

/// 확인은 값을 넣은 글로 한다.
#[gpui_kit::test]
fn risky_sql_is_confirmed_with_values(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);

    ask(cx, handle, &view, "drop table :name");
    fill(cx, handle, &view, &[(ParameterKind::Sql, "old_orders")]);
    press(cx, handle, "enter");
    wait_shown(cx, handle, "risk-run");
    assert!(!exists(cx, handle, RUN));
    assert_eq!(executed(&state), [""; 0]);

    click(cx, handle, "risk-run");
    settle(cx, |_| !executed(&state).is_empty());
    assert_eq!(executed(&state), ["drop table old_orders"]);
}

/// 값으로 읽기 전용을 풀 수 없다.
#[gpui_kit::test]
fn read_only_rules_apply_to_values(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    add_marked_connection(cx, handle, &view, "읽기", false, true);
    connect_item(cx, handle, &view, &state, 0);

    ask(cx, handle, &view, "set transaction :mode");
    fill(cx, handle, &view, &[(ParameterKind::Sql, "read write")]);
    press(cx, handle, "enter");
    wait_gone(cx, handle, RUN);

    assert_eq!(query_state(cx, &view), QueryState::ReadOnlyBlocked);
    assert_eq!(executed(&state), [""; 0]);
}

/// 다음에는 앞에 넣은 값이 채워져 있고, 바로 치면 새 값이 된다. 비밀번호 이름은 채우지 않는다.
#[gpui_kit::test]
fn last_values_are_offered_again(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    ask(cx, handle, &view, "select :id, :password");
    fill(
        cx,
        handle,
        &view,
        &[(ParameterKind::Text, "7"), (ParameterKind::Auto, "s3cr3t")],
    );
    run(cx, handle, &view);

    ask(cx, handle, &view, "select fake rows 1 + :id, :password");
    assert_eq!(fields(cx, &view), pairs(&[(":id", "7"), (":password", "")]));
    assert_eq!(note(cx, handle, 0), "'7'", "방식도 남는다");
    press(cx, handle, "8");
    assert_eq!(note(cx, handle, 0), "'8'");
    press(cx, handle, "escape");
    wait_gone(cx, handle, RUN);
    assert_eq!(executed(&state), ["select '7', 's3cr3t'"]);
}

/// 서버는 값을 넣은 글에서 위치를 세지만 커서는 에디터 글의 그 자리로 간다.
#[gpui_kit::test]
fn error_moves_cursor_to_the_editor_text(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    let cursor =
        |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).editor(cx).read(cx).cursor(cx));

    // `fake error end`의 오류는 글의 끝이다.
    ask_with(
        cx,
        handle,
        &view,
        "select fake rows :n;\nfake :w end",
        "alt-x",
    );
    fill(
        cx,
        handle,
        &view,
        &[(ParameterKind::Auto, "20"), (ParameterKind::Sql, "error")],
    );
    run(cx, handle, &view);
    assert_eq!(executed(&state).last().unwrap(), "fake error end");
    assert!(status_line(cx, handle).unwrap().contains("42601"));
    assert_eq!(cursor(cx), (1, 11));

    // `fake error`의 오류는 6번째 글자, 곧 넣은 값의 처음이다.
    ask(cx, handle, &view, "fake :w");
    run(cx, handle, &view);
    assert_eq!(executed(&state).last().unwrap(), "fake error");
    assert_eq!(cursor(cx), (0, 5));
}

/// 결과를 서버에서 다시 거를 때는 묻지 않고 넣은 값을 쓴다. 비밀번호 이름의 값은 기록에 남지 않는다.
#[gpui_kit::test]
fn reruns_keep_the_values_and_records_hide_secrets(cx: &mut TestAppContext) {
    let (handle, view, state, fixture) = connected(cx);
    ask(cx, handle, &view, "select fake rows :password");
    fill(cx, handle, &view, &[(ParameterKind::Auto, "2500")]);
    run(cx, handle, &view);

    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "7")]);
    let sql = sends(cx, handle, &view, &state, "server-view");
    assert_eq!(
        sql,
        "SELECT * FROM (\nselect fake rows 2500\n) AS dadb_result WHERE dadb_result.id <= 7"
    );
    // 걸었던 것을 빼는 실행도 같다.
    sends(cx, handle, &view, &state, ("server-chip-remove", 0usize));
    // 결과를 다 받지 않은 문장은 다음 실행이 닫아야 남는다.
    super::run_sql(cx, handle, &view, "fake update");

    let entries = wait_history(cx, fixture.dir.path(), 4);
    let recorded: Vec<&str> = entries.iter().map(|entry| entry.sql.as_str()).collect();
    assert_eq!(
        recorded,
        [
            "select fake rows :password",
            "select fake rows :password",
            "select fake rows :password",
            "fake update"
        ]
    );
}

/// 다른 값은 넣은 그대로 기록에 남는다.
#[gpui_kit::test]
fn records_show_what_was_sent(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture) = connected(cx);
    ask(cx, handle, &view, "update t set a = :a where id = :id");
    fill(
        cx,
        handle,
        &view,
        &[(ParameterKind::Auto, "가"), (ParameterKind::Auto, "1")],
    );
    run(cx, handle, &view);

    let entries = wait_history(cx, fixture.dir.path(), 1);
    assert_eq!(entries[0].sql, "update t set a = '가' where id = 1");
}

#[gpui_kit::test]
fn plan_asks_for_values(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    ask_with(cx, handle, &view, "select fake rows :n", "ctrl-shift-e");
    let label = cx
        .update_window(handle, |_, window, _| {
            window.try_find(RUN)?.label().map(str::to_owned)
        })
        .unwrap();
    assert_eq!(label.as_deref(), Some("계획 보기"));
    fill(cx, handle, &view, &[(ParameterKind::Auto, "3")]);
    press(cx, handle, "enter");

    let asked = "explain-Estimate:select fake rows 3";
    settle(cx, |_| {
        state.log.lock().unwrap().iter().any(|entry| entry == asked)
    });
    assert_eq!(executed(&state), [""; 0]);
}

#[gpui_kit::test]
fn too_many_parameters_are_refused(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    let names = |count: usize| {
        let names: Vec<String> = (0..count).map(|n| format!(":p{n}")).collect();
        format!("select {}", names.join(", "))
    };

    type_sql(cx, handle, &view, &names(MAX_PARAMETERS + 1));
    press(cx, handle, "ctrl-enter");
    let notice = wait_notice(cx, handle);
    assert!(
        notice.starts_with("매개변수가 101개라 실행하지 않았습니다"),
        "{notice}"
    );
    assert!(!exists(cx, handle, RUN));

    ask(cx, handle, &view, &names(MAX_PARAMETERS));
    assert_eq!(fields(cx, &view).len(), MAX_PARAMETERS);
    assert_eq!(executed(&state), [""; 0]);
}

/// 값을 넣는 동안 연결이 끊기면 보내지 않고 알린다.
#[gpui_kit::test]
fn lost_connection_is_told_after_entering(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    ask(cx, handle, &view, "select fake rows :n");
    fill(cx, handle, &view, &[(ParameterKind::Auto, "3")]);
    view.update(cx, |view, cx| {
        let tab = view.workspace.read(cx).active_key();
        let key = view.workspace.read(cx).connection_of(tab).unwrap();
        view.drop_session(key, cx);
    });
    press(cx, handle, "enter");
    wait_gone(cx, handle, RUN);

    assert!(matches!(
        query_state(cx, &view),
        QueryState::NotConnected { .. }
    ));
    assert_eq!(executed(&state), [""; 0]);
}
