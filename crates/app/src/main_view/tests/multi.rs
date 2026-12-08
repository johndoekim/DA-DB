//! 여러 연결 동시 사용(#62): 탭마다 연결, 연결마다의 실행, 끊기, 고른 탭을 따르는 표시, 창 닫기.

use std::sync::atomic::Ordering;

use dadb_config::PasswordStorage;
use dadb_core::TransactionStatus;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    Fixture, add_marked_connection, button_label, click, connect_item, connected, connected_name,
    connection_status, double_click, exists, let_settle, open_main_view, press, profiles,
    query_state, request_close, run_sql, save_profile, settle, shown, start_sleep,
    start_write_sleep, type_and_run, wait_gone, wait_shown, window_closed,
};
use crate::connection_panel::ConnectionStatus;
use crate::fake_driver::FakeState;
use crate::live::LiveKey;
use crate::main_view::MainView;
use crate::query_state::QueryState;
use crate::session::RunId;

/// `로컬 PG`(목록 0)에 연결한 첫 탭과, `원격 PG`(목록 1)에 연결한 둘째 탭. 둘째 탭이 골라져 있다.
fn two_connections(
    cx: &mut TestAppContext,
) -> (
    AnyWindowHandle,
    Entity<MainView>,
    std::sync::Arc<FakeState>,
    Fixture,
) {
    let (handle, view, state, fixture) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    press(cx, handle, "ctrl-t");
    // 새 탭은 고른 탭의 연결을 이어받는다.
    assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
    double_click(cx, handle, 1);
    settle(cx, |cx| {
        connected_name(cx, &view).as_deref() == Some("원격 PG")
    });
    (handle, view, state, fixture)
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

/// `index`번째 탭의 결과 상태.
fn tab_state(cx: &mut TestAppContext, view: &Entity<MainView>, index: usize) -> QueryState {
    cx.update(|cx| {
        let workspace = view.read(cx).workspace.read(cx);
        let key = workspace.tab_views()[index].key;
        workspace.results_of(key).unwrap().read(cx).state(cx)
    })
}

/// `index`번째 탭이 쓰는 연결.
fn tab_connection(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    index: usize,
) -> Option<LiveKey> {
    cx.update(|cx| {
        let workspace = view.read(cx).workspace.read(cx);
        workspace.connection_of(workspace.tab_views()[index].key)
    })
}

/// `key` 연결의 상태(패널). 열려 있지 않으면 없다.
fn status_of(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    key: LiveKey,
) -> Option<ConnectionStatus> {
    cx.update(|cx| view.read(cx).panel.read(cx).status_of(key).cloned())
}

/// 목록 `index`번째 저장된 연결의 키.
fn saved(cx: &mut TestAppContext, view: &Entity<MainView>, index: usize) -> LiveKey {
    LiveKey::Saved(profiles(cx, view)[index].id)
}

/// 에디터 위 줄의 연결 선택 상자를 열고 `item`번째(0은 "연결 없음")를 고른다.
fn choose_connection(cx: &mut TestAppContext, handle: AnyWindowHandle, item: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("tab-connection", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(item, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn each_tab_runs_on_its_connection(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = two_connections(cx);
    let (local, remote) = (saved(cx, &view, 0), saved(cx, &view, 1));

    run_sql(cx, handle, &view, "fake rows 5");
    click_tab(cx, handle, 0);
    assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
    run_sql(cx, handle, &view, "fake rows 3");

    assert_eq!(tab_state(cx, &view, 0), QueryState::Done { rows: 3 });
    assert_eq!(tab_state(cx, &view, 1), QueryState::Done { rows: 5 });
    assert_eq!(tab_connection(cx, &view, 0), Some(local));
    assert_eq!(tab_connection(cx, &view, 1), Some(remote));
    assert!(matches!(
        status_of(cx, &view, local),
        Some(ConnectionStatus::Connected { .. })
    ));
    assert!(matches!(
        status_of(cx, &view, remote),
        Some(ConnectionStatus::Connected { .. })
    ));
    // 연결 행마다 그 연결을 쓰는 탭 수를 보인다.
    assert_eq!(
        shown(cx, handle, ("conn-tabs", 0usize)).as_deref(),
        Some("탭 1")
    );
    assert_eq!(
        shown(cx, handle, ("conn-tabs", 1usize)).as_deref(),
        Some("탭 1")
    );
}

/// 한 연결이 실행 중이어도 다른 연결의 탭은 따로 돈다. 실행 번호는 연결이 달라도 겹치지 않아, 늦게 온 이벤트가
/// 다른 연결의 탭에 붙지 않는다.
#[gpui_kit::test]
fn connections_run_independently(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = two_connections(cx);
    let remote = saved(cx, &view, 1);
    click_tab(cx, handle, 0);
    start_sleep(cx, handle, &view, &state);
    let QueryState::Running { run: sleeping } = tab_state(cx, &view, 0) else {
        panic!("첫 탭이 실행 중이어야 한다");
    };

    click_tab(cx, handle, 1);
    run_sql(cx, handle, &view, "fake rows 5");

    assert_eq!(tab_state(cx, &view, 1), QueryState::Done { rows: 5 });
    assert!(matches!(
        tab_state(cx, &view, 0),
        QueryState::Running { .. }
    ));
    let remote_run: RunId = cx.update(|cx| {
        view.read(cx)
            .live(remote)
            .and_then(|live| live.last_run.as_ref())
            .map(|last| last.run)
            .unwrap()
    });
    assert_ne!(remote_run, sleeping);

    click_tab(cx, handle, 0);
    click(cx, handle, "cancel-query");
    settle(cx, |cx| {
        matches!(tab_state(cx, &view, 0), QueryState::Cancelled { .. })
    });
    let_settle(cx);
    assert_eq!(tab_state(cx, &view, 1), QueryState::Done { rows: 5 });
    assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
}

/// 끊기는 그 연결만 버린다. 그 연결을 쓰던 탭은 연결이 없고 결과가 실행 중에 머물지 않는다. 다른 연결의 탭은
/// 그대로다.
#[gpui_kit::test]
fn disconnect_frees_only_its_tabs(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = two_connections(cx);
    let (local, remote) = (saved(cx, &view, 0), saved(cx, &view, 1));
    run_sql(cx, handle, &view, "fake rows 5");
    click_tab(cx, handle, 0);
    start_sleep(cx, handle, &view, &state);

    cx.update_window(handle, |_, window, cx| {
        window.click(("conn-item", 0usize), cx);
        window.click("conn-disconnect", cx);
    })
    .unwrap();
    settle(cx, |cx| status_of(cx, &view, local).is_none());

    assert!(!exists(cx, handle, "losing-confirm"));
    assert!(matches!(
        tab_state(cx, &view, 0),
        QueryState::Cancelled { .. }
    ));
    assert_eq!(tab_connection(cx, &view, 0), None);
    assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
    assert_eq!(tab_connection(cx, &view, 1), Some(remote));
    assert_eq!(tab_state(cx, &view, 1), QueryState::Done { rows: 5 });
    assert!(matches!(
        status_of(cx, &view, remote),
        Some(ConnectionStatus::Connected { .. })
    ));
    // 연결이 없는 탭에서 실행하면 먼저 연결하라고 보인다.
    type_and_run(cx, handle, &view, "fake rows 1");
    cx.run_until_parked();
    assert_eq!(query_state(cx, &view), QueryState::NotConnected);
}

/// 실행 중인 쓰기가 있는 연결을 끊으면 먼저 묻는다.
#[gpui_kit::test]
fn disconnect_during_write_asks(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    let local = saved(cx, &view, 0);
    start_write_sleep(cx, handle, &view, &state);

    cx.update_window(handle, |_, window, cx| {
        window.click(("conn-item", 0usize), cx);
        window.click("conn-disconnect", cx);
    })
    .unwrap();
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("취소하고 끊기")
    );
    click(cx, handle, "losing-keep");
    wait_gone(cx, handle, "losing-keep");
    assert!(status_of(cx, &view, local).is_some());

    cx.update_window(handle, |_, window, cx| {
        window.click("conn-disconnect", cx);
    })
    .unwrap();
    wait_shown(cx, handle, "losing-confirm");
    click(cx, handle, "losing-confirm");
    settle(cx, |cx| status_of(cx, &view, local).is_none());
    assert!(!matches!(
        query_state(cx, &view),
        QueryState::Running { .. }
    ));
}

/// 운영 띠와 아래 상태 줄은 고른 탭의 연결을 바로 따른다.
#[gpui_kit::test]
fn production_band_follows_selected_tab(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    add_marked_connection(cx, handle, &view, "운영 RW", true, false);
    add_marked_connection(cx, handle, &view, "로컬", false, false);
    connect_item(cx, handle, &view, &state, 0);
    press(cx, handle, "ctrl-t");
    assert_eq!(
        shown(cx, handle, "prod-band").as_deref(),
        Some("운영 · 운영 RW · 쓰기 가능")
    );

    double_click(cx, handle, 1);
    settle(cx, |cx| {
        connected_name(cx, &view).as_deref() == Some("로컬")
    });
    assert!(!exists(cx, handle, "prod-band"));

    click_tab(cx, handle, 0);
    assert_eq!(
        shown(cx, handle, "prod-band").as_deref(),
        Some("운영 · 운영 RW · 쓰기 가능")
    );
    assert_eq!(connected_name(cx, &view).as_deref(), Some("운영 RW"));

    click_tab(cx, handle, 1);
    assert!(!exists(cx, handle, "prod-band"));
    let status = shown(cx, handle, "conn-status").unwrap_or_default();
    assert!(status.starts_with("연결됨: 로컬"), "{status}");
}

/// 창을 닫을 때 모든 연결의 잃는 작업을 연결 이름과 함께 한 창에서 묻는다.
#[gpui_kit::test]
fn closing_asks_once_for_all_connections(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = two_connections(cx);
    run_sql(cx, handle, &view, "begin");
    click_tab(cx, handle, 0);
    run_sql(cx, handle, &view, "begin");

    assert!(!request_close(cx, handle));
    wait_shown(cx, handle, "losing-confirm");

    assert_eq!(
        shown(cx, handle, ("losing-connection", 0usize)).as_deref(),
        Some("로컬 PG")
    );
    assert_eq!(
        shown(cx, handle, ("losing-connection", 1usize)).as_deref(),
        Some("원격 PG")
    );
    assert!(exists(cx, handle, ("losing-transaction", 0usize)));
    assert!(exists(cx, handle, ("losing-transaction", 1usize)));
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("롤백하고 닫기")
    );
    click(cx, handle, "losing-confirm");
    settle(cx, window_closed);
}

/// 에디터 위 줄의 선택 상자로 탭의 연결을 바꾼다. 다른 연결의 탭과 그 연결은 그대로다.
#[gpui_kit::test]
fn selector_switches_tab_connection(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = two_connections(cx);
    let (local, remote) = (saved(cx, &view, 0), saved(cx, &view, 1));
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some("원격 PG")
    );

    // 연결 없음, 로컬 PG, 원격 PG
    choose_connection(cx, handle, 1);
    assert_eq!(tab_connection(cx, &view, 1), Some(local));
    assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
    assert!(matches!(
        status_of(cx, &view, remote),
        Some(ConnectionStatus::Connected { .. })
    ));
    assert_eq!(
        shown(cx, handle, ("conn-tabs", 0usize)).as_deref(),
        Some("탭 2")
    );
    assert!(!exists(cx, handle, ("conn-tabs", 1usize)));

    choose_connection(cx, handle, 0);
    assert_eq!(tab_connection(cx, &view, 1), None);
    assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some("연결 없음")
    );
}

/// 탭의 연결을 바꾸면 그 탭의 실행(이전 연결)을 취소하고 비운다. 실행 중인 쓰기면 먼저 묻는다.
#[gpui_kit::test]
fn switching_tab_connection_cancels_its_run(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = two_connections(cx);
    click_tab(cx, handle, 0);
    start_write_sleep(cx, handle, &view, &state);

    choose_connection(cx, handle, 2);
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("취소하고 연결")
    );
    click(cx, handle, "losing-confirm");
    settle(cx, |cx| {
        connected_name(cx, &view).as_deref() == Some("원격 PG")
    });

    assert_eq!(query_state(cx, &view), QueryState::Idle);
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("이전 연결(로컬 PG)의 실행을 취소했다")
    );
    settle(cx, |_| state.cancels.load(Ordering::SeqCst) == 1);
    // 로컬 PG의 늦은 이벤트(취소됨)가 새 실행에 붙지 않는다.
    run_sql(cx, handle, &view, "fake rows 4");
    let_settle(cx);
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 4 });
    // 로컬 PG는 열린 채다. 트랜잭션도 남는다(묻지 않았다).
    let local = saved(cx, &view, 0);
    assert!(matches!(
        status_of(cx, &view, local),
        Some(ConnectionStatus::Connected {
            transaction: TransactionStatus::Idle,
            ..
        })
    ));
}
