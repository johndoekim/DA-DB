//! 트리에서 테이블 데이터 바로 열기(#154): 여는 길 셋, 탭 이름과 연결, 다시 열 때의 탭, 실행 전 확인, 다시 연 앱.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::multi::{click_tab, reopen, saved, tab_connection, tab_state, two_connections};
use super::{
    Fixture, click, connected, connected_name, editor_focused, editor_text, executed, exists,
    expand_public, let_settle, menu_named, press, query_state, settle, shown, tree_node,
    type_and_run, type_sql, wait_executing, wait_ready,
};
use crate::connection_panel::PanelEvent;
use crate::fake_driver::FakeState;
use crate::main_view::MainView;
use crate::query_state::{CHUNK_ROWS, QueryState};

const ORDERS_SQL: &str = "SELECT * FROM public.orders;";
/// 서버에 간 글. 문장 끝의 `;`는 보내지 않는다.
const ORDERS_SENT: &str = "SELECT * FROM public.orders";

fn labels(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    cx.update(|cx| {
        let workspace = view.read(cx).workspace.read(cx);
        workspace
            .tab_views()
            .into_iter()
            .map(|tab| tab.label)
            .collect()
    })
}

/// 연결하고 `public`을 펼쳤다. 테이블은 `rows`행이다. 첫 탭에는 쓰던 글이 있다. `orders`의 번호를 함께 준다.
fn opened(
    cx: &mut TestAppContext,
    rows: usize,
) -> (
    AnyWindowHandle,
    Entity<MainView>,
    Arc<FakeState>,
    Fixture,
    u32,
) {
    let (handle, view, state, fixture) = connected(cx);
    state.table_rows.store(rows, Ordering::SeqCst);
    type_sql(cx, handle, &view, "SELECT 1");
    expand_public(cx, handle, &view);
    let orders = tree_node(cx, &view, &["public", "orders"]);
    (handle, view, state, fixture, orders)
}

fn double_click_node(cx: &mut TestAppContext, handle: AnyWindowHandle, id: u32) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.double_click(("tree-node", id as usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn wait_done(cx: &mut TestAppContext, view: &Entity<MainView>, rows: usize) {
    settle(cx, |cx| query_state(cx, view) == QueryState::Done { rows });
}

/// 두 번 누르면 새 탭에서 실행한다. 쓰던 탭의 글은 그대로고, 새 탭은 그 연결을 쓰며 이름이 테이블이다.
#[gpui_kit::test]
fn double_click_opens_data_in_new_tab(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, orders) = opened(cx, 3);

    double_click_node(cx, handle, orders);
    wait_done(cx, &view, 3);

    assert_eq!(executed(&state), [ORDERS_SENT]);
    assert_eq!(editor_text(cx, &view), ORDERS_SQL);
    assert_eq!(labels(cx, &view), ["새 SQL 1", "orders"]);
    assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
    assert!(editor_focused(cx, handle, &view));

    click_tab(cx, handle, 0);
    assert_eq!(editor_text(cx, &view), "SELECT 1");
    assert_eq!(query_state(cx, &view), QueryState::Idle);
}

/// Enter와 메뉴도 같은 일을 한다.
#[gpui_kit::test]
fn enter_and_menu_open_data(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, orders) = opened(cx, 3);
    let users = tree_node(cx, &view, &["public", "users"]);

    click(cx, handle, ("tree-node", orders as usize));
    press(cx, handle, "enter");
    wait_done(cx, &view, 3);
    menu_named(cx, handle, ("tree-node", users as usize), "데이터 보기");
    settle(cx, |_| executed(&state).len() == 2);
    wait_done(cx, &view, 3);

    assert_eq!(
        executed(&state),
        [ORDERS_SENT, "SELECT * FROM public.users"]
    );
    assert_eq!(labels(cx, &view), ["새 SQL 1", "orders", "users"]);
}

/// 커서가 문장 끝의 `;` 앞에 있어 바로 조건을 이어 쓴다.
#[gpui_kit::test]
fn typing_continues_the_statement(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx, orders) = opened(cx, 3);
    double_click_node(cx, handle, orders);
    wait_done(cx, &view, 3);

    cx.update_window(handle, |_, window, cx| window.input(" WHERE id = 1", cx))
        .unwrap();

    assert_eq!(
        editor_text(cx, &view),
        "SELECT * FROM public.orders WHERE id = 1;"
    );
}

/// 큰 테이블은 첫 묶음만 받고 이어 받을 수 있게 둔다.
#[gpui_kit::test]
fn large_table_is_read_in_chunks(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx, orders) = opened(cx, 100_000);

    double_click_node(cx, handle, orders);
    settle(cx, |cx| {
        matches!(
            query_state(cx, &view),
            QueryState::Streaming {
                fetching: false,
                ..
            }
        )
    });

    assert!(matches!(
        query_state(cx, &view),
        QueryState::Streaming {
            received: CHUNK_ROWS,
            more: true,
            ..
        }
    ));
}

/// 다시 열면 이미 연 탭을 고르고 다시 실행하지 않는다. 문장을 고친 탭은 그대로 두고 새로 연다.
#[gpui_kit::test]
fn opening_again_selects_the_open_tab(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, orders) = opened(cx, 3);
    double_click_node(cx, handle, orders);
    wait_done(cx, &view, 3);
    click_tab(cx, handle, 0);

    double_click_node(cx, handle, orders);
    let_settle(cx);
    assert_eq!(labels(cx, &view), ["새 SQL 1", "orders"]);
    assert_eq!(editor_text(cx, &view), ORDERS_SQL);
    assert_eq!(executed(&state), [ORDERS_SENT]);

    type_sql(cx, handle, &view, "SELECT 2;");
    double_click_node(cx, handle, orders);
    wait_done(cx, &view, 3);
    assert_eq!(labels(cx, &view), ["새 SQL 1", "orders", "orders"]);
    click_tab(cx, handle, 1);
    assert_eq!(editor_text(cx, &view), "SELECT 2;");
}

/// 앞 실행이 행 없이 끝난 탭은 다시 열 때 다시 실행한다.
#[gpui_kit::test]
fn tab_without_result_runs_again(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, orders) = opened(cx, 3);
    type_and_run(cx, handle, &view, "select fake sleep");
    wait_executing(&state, "select fake sleep");

    // 다른 탭이 실행 중이면 그 실행은 그대로고 새 탭에 까닭이 보인다.
    double_click_node(cx, handle, orders);
    let_settle(cx);
    assert_eq!(query_state(cx, &view), QueryState::Idle);
    let notice = shown(cx, handle, "result-notice").unwrap_or_default();
    assert!(notice.contains("새 SQL 1 탭이 실행 중"), "{notice}");
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    assert_eq!(executed(&state), ["select fake sleep"]);

    click_tab(cx, handle, 0);
    click(cx, handle, "cancel-query");
    settle(cx, |cx| {
        matches!(query_state(cx, &view), QueryState::Cancelled { .. })
    });
    double_click_node(cx, handle, orders);
    wait_done(cx, &view, 3);
    assert_eq!(labels(cx, &view), ["새 SQL 1", "orders"]);
    assert_eq!(executed(&state), ["select fake sleep", ORDERS_SENT]);
}

/// 데이터는 트리의 연결로 연다. 고른 탭이 다른 연결을 써도 같다. 다른 연결의 같은 이름 테이블은 새 탭이다.
#[gpui_kit::test]
fn data_uses_the_connection_of_the_tree(cx: &mut TestAppContext) {
    let (_handle, view, state, _fx) = two_connections(cx);
    state.table_rows.store(3, Ordering::SeqCst);
    let (local, remote) = (saved(cx, &view, 0), saved(cx, &view, 1));
    let open = |cx: &mut TestAppContext, live| {
        cx.update(|cx| {
            let panel = view.read(cx).panel.clone();
            panel.update(cx, |_, cx| {
                cx.emit(PanelEvent::OpenData {
                    live,
                    name: "orders".into(),
                    sql: ORDERS_SQL.into(),
                });
            });
        });
        cx.run_until_parked();
    };

    open(cx, local);
    wait_done(cx, &view, 3);
    open(cx, remote);
    wait_done(cx, &view, 3);
    open(cx, local);

    assert_eq!(
        labels(cx, &view),
        ["새 SQL 1", "새 SQL 2", "orders", "orders"]
    );
    assert_eq!(tab_connection(cx, &view, 2), Some(local));
    assert_eq!(tab_connection(cx, &view, 3), Some(remote));
    assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
}

/// 고치지 않은 테이블 탭은 묻지 않고 닫고, 고친 탭은 묻는다.
#[gpui_kit::test]
fn closing_untouched_table_tab_does_not_ask(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx, orders) = opened(cx, 3);
    double_click_node(cx, handle, orders);
    wait_done(cx, &view, 3);
    press(cx, handle, "ctrl-w");
    let_settle(cx);
    assert_eq!(labels(cx, &view), ["새 SQL 1"]);

    double_click_node(cx, handle, orders);
    wait_done(cx, &view, 3);
    type_sql(cx, handle, &view, "SELECT 2;");
    press(cx, handle, "ctrl-w");
    assert!(exists(cx, handle, "unsaved-discard"));
    assert_eq!(labels(cx, &view), ["새 SQL 1", "orders"]);
}

/// 앱을 다시 열어도 테이블 이름이 남는다. 스스로 연결하거나 실행하지 않고, 연결한 뒤 다시 열면 그 탭에서 실행한다.
#[gpui_kit::test]
fn table_tab_survives_restart(cx: &mut TestAppContext) {
    let (handle, view, _state, fixture, orders) = opened(cx, 3);
    double_click_node(cx, handle, orders);
    wait_done(cx, &view, 3);

    let (handle, view, state) = reopen(cx, handle, view, &fixture);
    wait_ready(cx, &view);
    state.table_rows.store(5, Ordering::SeqCst);
    assert_eq!(labels(cx, &view), ["새 SQL 1", "orders"]);
    assert_eq!(state.connects.load(Ordering::SeqCst), 0);

    super::double_click(cx, handle, 0);
    settle(cx, |cx| {
        connected_name(cx, &view).as_deref() == Some("로컬 PG")
    });
    assert_eq!(executed(&state), Vec::<String>::new());
    expand_public(cx, handle, &view);
    let orders = tree_node(cx, &view, &["public", "orders"]);
    double_click_node(cx, handle, orders);
    wait_done(cx, &view, 5);

    assert_eq!(labels(cx, &view), ["새 SQL 1", "orders"]);
    assert_eq!(tab_state(cx, &view, 1), QueryState::Done { rows: 5 });
}

/// 더 받을 행이 남은 탭을 다시 열어도 그 결과를 닫거나 다시 실행하지 않는다.
#[gpui_kit::test]
fn opening_again_keeps_streaming_result(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, orders) = opened(cx, 3_000);
    double_click_node(cx, handle, orders);
    settle(cx, |cx| {
        matches!(
            query_state(cx, &view),
            QueryState::Streaming {
                fetching: false,
                ..
            }
        )
    });
    let before = query_state(cx, &view);

    double_click_node(cx, handle, orders);
    let_settle(cx);

    assert_eq!(query_state(cx, &view), before);
    assert_eq!(executed(&state), [ORDERS_SENT]);
}
