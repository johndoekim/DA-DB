//! 여러 연결 동시 사용(#62): 탭마다 연결, 연결마다의 실행, 끊기, 고른 탭을 따르는 표시, 창 닫기. P1 남은 일:
//! 연결 요청은 연결마다(18-13), 늦은 묻는 창(18-14), 결과 메모리 상한(22-10).

use std::sync::atomic::Ordering;

use dadb_config::{ConnectionId, PasswordStorage, ProfileTarget, SecretChange, SecretChanges};
use dadb_core::TransactionStatus;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};

use super::{
    Fixture, add_marked_connection, answer_prompt, button_label, click, connect_item, connected,
    connected_name, connection_status, double_click, executed, exists, hold_io, let_settle,
    open_form, open_main_view, open_with, press, profiles, query_state, request_close, row_count,
    run_sql, save_profile, scroll_live_to, settle, shown, start_sleep, start_write_sleep,
    status_line, store_state, type_and_run, type_sql, wait_connected, wait_gone, wait_prompt,
    wait_ready, wait_saved, wait_shown, window_closed,
};
use crate::connection_panel::ConnectionStatus;
use crate::connection_store::StoreState;
use crate::fake_driver::FakeState;
use crate::fake_result::FAKE_ROWS;
use crate::live::LiveKey;
use crate::main_view::{MainView, PROMPT_BLOCKED_TEXT, Probes};
use crate::query_state::{CHUNK_ROWS, QueryState};
use crate::result_budget::{BUDGET_HELD_TEXT, ResultBudget};
use crate::session::RunId;

/// `로컬 PG`(목록 0)에 연결한 첫 탭과, `원격 PG`(목록 1)에 연결한 둘째 탭. 둘째 탭이 골라져 있다.
pub(super) fn two_connections(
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
pub(super) fn click_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("editor-tabs").click(index, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// `index`번째 탭의 결과 상태.
pub(super) fn tab_state(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    index: usize,
) -> QueryState {
    cx.update(|cx| {
        let workspace = view.read(cx).workspace.read(cx);
        let key = workspace.tab_views()[index].key;
        workspace.results_of(key).unwrap().read(cx).state(cx)
    })
}

/// `index`번째 탭이 쓰는 연결.
pub(super) fn tab_connection(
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
pub(super) fn status_of(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    key: LiveKey,
) -> Option<ConnectionStatus> {
    cx.update(|cx| view.read(cx).panel.read(cx).status_of(key).cloned())
}

/// 목록 `index`번째 저장된 연결의 키.
pub(super) fn saved(cx: &mut TestAppContext, view: &Entity<MainView>, index: usize) -> LiveKey {
    LiveKey::Saved(profiles(cx, view)[index].id)
}

/// 에디터 위 줄의 연결 선택 상자를 열고 `item`번째(0은 "연결 없음")를 고른다.
pub(super) fn choose_connection(cx: &mut TestAppContext, handle: AnyWindowHandle, item: usize) {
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
    assert_eq!(
        query_state(cx, &view),
        QueryState::NotConnected { connection: None }
    );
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

/// 목록 `index`번째 연결의 이름과 DB를 바꾼다.
fn rename(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    index: usize,
    name: &str,
    database: &str,
) {
    let mut profile = profiles(cx, view)[index].clone();
    name.clone_into(&mut profile.name);
    if let ProfileTarget::Network(network) = &mut profile.target {
        database.clone_into(&mut network.database);
    }
    let store = cx.update(|cx| view.read(cx).store.clone());
    store.update(cx, |store, cx| {
        store.upsert(profile, SecretChanges::password(SecretChange::Keep), cx);
    });
    wait_saved(cx, view);
}

/// 이름이 같은 연결은 선택 상자와 창 닫기 확인에서 대상으로 가른다. 이름이 겹치지 않으면 이름만 보인다(#124).
#[gpui_kit::test]
fn same_named_connections_show_their_targets(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some("로컬 PG")
    );
    rename(cx, &view, 1, "로컬 PG", "archive");
    let first = format!("로컬 PG ({})", profiles(cx, &view)[0].target());
    let second = format!("로컬 PG ({})", profiles(cx, &view)[1].target());
    assert_ne!(first, second);

    // 열린 연결이 하나여도 목록에 같은 이름이 있으면 어느 것인지 알 수 없다.
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some(first.as_str())
    );
    run_sql(cx, handle, &view, "begin");
    press(cx, handle, "ctrl-t");
    double_click(cx, handle, 1);
    settle(cx, |cx| {
        button_label(cx, handle, "tab-connection").as_deref() == Some(second.as_str())
    });
    wait_connected(cx, &view);
    run_sql(cx, handle, &view, "begin");

    assert!(!request_close(cx, handle));
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        shown(cx, handle, ("losing-connection", 0usize)),
        Some(first)
    );
    assert_eq!(
        shown(cx, handle, ("losing-connection", 1usize)),
        Some(second)
    );
}

/// 붙인 대상이 길어도(파일 경로) 선택 상자가 정한 폭 안에서 글을 줄이고, 창이 좁으면 더 줄어든다. 그래서 오른쪽
/// 단추들이 창 밖으로 밀리지 않는다(#124). 연결을 마쳐 커밋 단추 셋까지 보일 때가 가장 좁다.
#[gpui_kit::test]
fn long_target_keeps_buttons_in_window(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    let long = "analytics_".repeat(30);
    rename(cx, &view, 1, "로컬 PG", &long);
    press(cx, handle, "ctrl-t");
    double_click(cx, handle, 1);
    settle(cx, |cx| {
        button_label(cx, handle, "tab-connection").is_some_and(|label| label.contains(&long))
    });
    wait_connected(cx, &view);

    for (width, narrowest) in [(1280., 200.), (1000., 100.)] {
        cx.simulate_window_resize(handle, size(px(width), px(700.)));
        let (settings, connection, commit) = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                (
                    window.find("settings-open").bounds(),
                    window.find("tab-connection").bounds(),
                    window.find("commit-mode").bounds(),
                )
            })
            .unwrap();
        assert!(settings.right() <= px(width), "{width}: {settings:?}");
        assert!(connection.right() <= commit.left(), "{width}: {commit:?}");
        let selector = connection.size.width;
        assert!(
            selector > px(narrowest) && selector <= px(320.),
            "{width}: {connection:?}"
        );
    }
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
        Some("이전 연결(로컬 PG)의 실행을 취소했습니다")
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

/// 한 연결의 끊기는 그 연결의 요청만 버린다. 다른 연결의 키체인 읽기를 기다리는 동안 끊어도 그 연결은
/// 연결된다(18-13).
#[gpui_kit::test]
fn pending_request_survives_other_disconnect(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    let local = saved(cx, &view, 0);
    let release = hold_io(cx, &view);
    double_click(cx, handle, 1);
    let_settle(cx);

    cx.update_window(handle, |_, window, cx| {
        window.click(("conn-item", 0usize), cx);
        window.click("conn-disconnect", cx);
    })
    .unwrap();
    settle(cx, |cx| status_of(cx, &view, local).is_none());
    release.send(()).unwrap();

    settle(cx, |cx| {
        connected_name(cx, &view).as_deref() == Some("원격 PG")
    });
}

/// 키체인 읽기가 끝난 사이 다른 대화상자가 떴으면 그 위에 비밀번호 묻기 창을 띄우지 않는다. 그 연결을
/// 실패로 두고 다시 연결하라고 보인다(18-14).
#[gpui_kit::test]
fn late_prompt_does_not_open_over_another_dialog(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    // 키체인에 비밀번호가 없어 읽은 뒤 묻는다.
    save_profile(cx, &view, "키체인 PG", PasswordStorage::Keychain, None);
    let release = hold_io(cx, &view);
    double_click(cx, handle, 0);
    let_settle(cx);
    open_form(cx, handle, &view, "conn-new");
    release.send(()).unwrap();

    settle(cx, |cx| {
        connection_status(cx, &view)
            == ConnectionStatus::Failed {
                message: PROMPT_BLOCKED_TEXT.get().to_owned(),
            }
    });
    assert!(!exists(cx, handle, "conn-prompt-connect"));
    assert!(exists(cx, handle, "conn-form-save"));
    assert_eq!(state.connects.load(Ordering::SeqCst), 0);
}

/// 결과 메모리 한도에 닿으면 다음 묶음을 요청하지 않고 알린다. 한도 아래로 내려가면 다음 요청에서 이어 받는다.
/// 다시 실행하면 앞 결과의 몫을, 탭을 닫으면 그 탭의 몫을 셈에서 뺀다(22-10).
#[gpui_kit::test]
fn result_budget_holds_back_next_chunk(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    let budget = cx.update(ResultBudget::global);
    budget.set_limit(1);
    run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));
    let first = budget.used();
    assert!(first > 0);

    scroll_live_to(cx, handle, &view, 600);
    let_settle(cx);
    assert_eq!(row_count(cx, &view), CHUNK_ROWS);
    let status = status_line(cx, handle).unwrap_or_default();
    assert!(status.ends_with(BUDGET_HELD_TEXT.get()), "{status}");

    budget.set_limit(usize::MAX);
    scroll_live_to(cx, handle, &view, 700);
    settle(cx, |cx| row_count(cx, &view) == 2 * CHUNK_ROWS);
    assert!(budget.used() > first);
    let status = status_line(cx, handle).unwrap_or_default();
    assert!(!status.contains(BUDGET_HELD_TEXT.get()), "{status}");

    // 열린 결과(`fake …`는 쓰기로 분류된다)를 닫아 다시 실행이 확인 없이 가게 한다. 받은 행은 남는다.
    click(cx, handle, "cancel-query");
    settle(cx, |cx| !query_state(cx, &view).can_cancel());
    run_sql(cx, handle, &view, "fake rows 5");
    let five = budget.used();
    assert!(0 < five && five < first, "{five} / {first}");

    press(cx, handle, "ctrl-t");
    run_sql(cx, handle, &view, "fake rows 5");
    assert_eq!(budget.used(), 2 * five);
    press(cx, handle, "ctrl-w");
    wait_shown(cx, handle, "unsaved-discard");
    click(cx, handle, "unsaved-discard");
    settle(cx, |_| budget.used() == five);
}

/// 위험한 SQL 확인 창이 떠 있는 동안 같은 연결을 다시 맺었으면 확인한 SQL을 보내지 않는다(연결 번호,
/// `generation`). 창에 보인 것은 앞 세션이었다(CLAUDE.md 7절).
#[gpui_kit::test]
fn confirmed_sql_is_not_sent_after_same_connection_reconnected(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    let local = profiles(cx, &view)[0].id;
    type_and_run(cx, handle, &view, "DELETE FROM orders");
    wait_shown(cx, handle, "risk-run");
    let before = state.connects.load(Ordering::SeqCst);

    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| {
            let tab = view.workspace.read(cx).active_key();
            view.connect_saved_now(LiveKey::Saved(local), tab, window, cx);
        });
    })
    .unwrap();
    settle(cx, |cx| {
        state.connects.load(Ordering::SeqCst) > before
            && connected_name(cx, &view).as_deref() == Some("로컬 PG")
    });
    click(cx, handle, "risk-run");
    wait_gone(cx, handle, "risk-run");
    let_settle(cx);

    assert!(
        !executed(&state)
            .iter()
            .any(|sql| sql == "DELETE FROM orders"),
        "{:?}",
        executed(&state)
    );
}

/// 키체인 읽기만 기다리는 연결(행 없음)을 지우면 그 요청도 버린다. 지운 연결로 나중에 연결되지 않는다(18-13).
#[gpui_kit::test]
fn deleting_connection_drops_its_pending_request(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let id = save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    let release = hold_io(cx, &view);
    double_click(cx, handle, 0);
    let_settle(cx);

    view.update(cx, |view, cx| view.delete_saved(id, cx));
    release.send(()).unwrap();
    let_settle(cx);

    assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    assert_eq!(status_of(cx, &view, LiveKey::Saved(id)), None);
    assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
}

/// 열린 연결을 다시 연결하려는데 묻는 창을 띄울 수 없으면(다른 대화상자) 세션은 그대로 두고 탭의 알림 줄에
/// 남긴다(18-14).
#[gpui_kit::test]
fn blocked_prompt_on_open_connection_keeps_session(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    // 키체인에 비밀번호가 없어 연결할 때마다 묻는다.
    save_profile(cx, &view, "키체인 PG", PasswordStorage::Keychain, None);
    double_click(cx, handle, 0);
    wait_prompt(cx, handle);
    answer_prompt(cx, handle, &view, "pw");
    settle(cx, |cx| {
        connected_name(cx, &view).as_deref() == Some("키체인 PG")
    });
    let before = state.connects.load(Ordering::SeqCst);

    let release = hold_io(cx, &view);
    cx.update_window(handle, |_, window, cx| {
        window.click(("conn-item", 0usize), cx);
        window.click("conn-connect", cx);
    })
    .unwrap();
    let_settle(cx);
    open_form(cx, handle, &view, "conn-new");
    release.send(()).unwrap();

    settle(cx, |cx| {
        shown(cx, handle, "result-notice").as_deref() == Some(PROMPT_BLOCKED_TEXT.get())
    });
    assert_eq!(connected_name(cx, &view).as_deref(), Some("키체인 PG"));
    assert!(!exists(cx, handle, "conn-prompt-connect"));
    assert_eq!(state.connects.load(Ordering::SeqCst), before);
}

/// 마지막 탭을 닫으면 남는 빈 탭이 닫은 탭의 연결을 쓴다.
#[gpui_kit::test]
fn last_tab_replacement_keeps_connection(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    let local = saved(cx, &view, 0);

    press(cx, handle, "ctrl-w");

    assert_eq!(tab_connection(cx, &view, 0), Some(local));
    assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
}

/// 실행 중인 쓰기를 든 탭을 다른 탭이 쓰는 열린 연결로 붙일 때도(다시 연결하지 않음) 먼저 묻는다.
#[gpui_kit::test]
fn attaching_tab_with_running_write_asks(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = two_connections(cx);
    start_write_sleep(cx, handle, &view, &state);
    let before = state.connects.load(Ordering::SeqCst);

    double_click(cx, handle, 0);
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        button_label(cx, handle, "losing-confirm").as_deref(),
        Some("취소하고 연결")
    );
    click(cx, handle, "losing-keep");
    wait_gone(cx, handle, "losing-keep");

    assert_eq!(connected_name(cx, &view).as_deref(), Some("원격 PG"));
    assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
    assert_eq!(state.connects.load(Ordering::SeqCst), before);
}

/// 창을 닫고 같은 설정 폴더로 다시 연다. 돌려주는 상태는 새 실행의 가짜 드라이버 것이다.
pub(super) fn reopen(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: Entity<MainView>,
    fixture: &Fixture,
) -> (AnyWindowHandle, Entity<MainView>, std::sync::Arc<FakeState>) {
    wait_workspace_saved(cx, &view);
    // 테스트가 쥔 핸들도 놓아야 작업 공간 잠금이 풀린다.
    drop(view);
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    open_with(cx, fixture, Probes::default())
}

/// 작업 공간에 쓸 것이 남지 않을 때까지 기다린다.
fn wait_workspace_saved(cx: &mut TestAppContext, view: &Entity<MainView>) {
    settle(cx, |cx| {
        cx.update(|cx| !view.read(cx).workspace.read(cx).has_unsaved())
    });
}

/// 작업 공간 파일에 남은 탭마다의 연결.
fn stored_connections(fixture: &Fixture) -> Vec<Option<ConnectionId>> {
    dadb_config::load_workspace(fixture.dir.path())
        .unwrap()
        .unwrap()
        .tabs
        .into_iter()
        .map(|tab| tab.tab.connection)
        .collect()
}

/// 다시 열면 탭마다 쓰던 연결을 가리키고, 서버에는 연결하지 않는다(#123).
#[gpui_kit::test]
fn reopened_tabs_point_at_connections_without_connecting(cx: &mut TestAppContext) {
    let (handle, view, _, fixture) = two_connections(cx);
    let (local, remote) = (saved(cx, &view, 0), saved(cx, &view, 1));

    let (handle, view, state) = reopen(cx, handle, view, &fixture);
    wait_ready(cx, &view);

    assert_eq!(tab_connection(cx, &view, 0), Some(local));
    assert_eq!(tab_connection(cx, &view, 1), Some(remote));
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some("원격 PG (연결 안 됨)")
    );
    click_tab(cx, handle, 0);
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some("로컬 PG (연결 안 됨)")
    );

    type_and_run(cx, handle, &view, "fake rows 1");
    let_settle(cx);
    assert_eq!(
        status_line(cx, handle).as_deref(),
        Some("\"로컬 PG\"에 연결되어 있지 않습니다. 먼저 연결하세요")
    );
    assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
    assert_eq!(state.connects.load(Ordering::SeqCst), 0);
}

/// 다시 연 탭의 선택 상자에서 연결하면, 같은 연결을 가리키던 다른 탭도 그 연결로 바로 실행한다.
#[gpui_kit::test]
fn connecting_one_reopened_tab_serves_the_others(cx: &mut TestAppContext) {
    let (handle, view, _, fixture) = connected(cx);
    press(cx, handle, "ctrl-t");

    let (handle, view, state) = reopen(cx, handle, view, &fixture);
    wait_ready(cx, &view);
    type_and_run(cx, handle, &view, "fake rows 1");
    let_settle(cx);
    assert!(matches!(
        query_state(cx, &view),
        QueryState::NotConnected { .. }
    ));

    // 연결 없음, "로컬 PG"에 연결
    choose_connection(cx, handle, 1);
    wait_connected(cx, &view);

    // 연결하지 않았다는 안내가 남지 않는다.
    assert_eq!(query_state(cx, &view), QueryState::Idle);
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some("로컬 PG")
    );
    let connects = state.connects.load(Ordering::SeqCst);
    click_tab(cx, handle, 0);
    run_sql(cx, handle, &view, "fake rows 3");
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 3 });
    assert_eq!(state.connects.load(Ordering::SeqCst), connects);
}

/// 끊은 연결은 다시 열어도 되살리지 않는다. 다른 탭의 연결은 그대로다.
#[gpui_kit::test]
fn disconnected_connection_is_not_restored(cx: &mut TestAppContext) {
    let (handle, view, _, fixture) = two_connections(cx);
    let (local, remote) = (saved(cx, &view, 0), saved(cx, &view, 1));
    click(cx, handle, ("conn-item", 0usize));
    click(cx, handle, "conn-disconnect");
    settle(cx, |cx| status_of(cx, &view, local).is_none());

    let (_, view, _) = reopen(cx, handle, view, &fixture);

    assert_eq!(tab_connection(cx, &view, 0), None);
    assert_eq!(tab_connection(cx, &view, 1), Some(remote));
}

/// 다시 연 뒤 연결하지 않은 채 지운 연결은 그 연결을 가리키던 탭에서도 없어진다.
#[gpui_kit::test]
fn deleting_closed_connection_frees_its_tabs(cx: &mut TestAppContext) {
    let (handle, view, _, fixture) = two_connections(cx);
    let (handle, view, _) = reopen(cx, handle, view, &fixture);
    wait_ready(cx, &view);
    let local = saved(cx, &view, 0);

    click(cx, handle, ("conn-item", 1usize));
    click(cx, handle, "conn-delete");
    wait_shown(cx, handle, "conn-delete-confirm");
    click(cx, handle, "conn-delete-confirm");
    wait_saved(cx, &view);
    wait_workspace_saved(cx, &view);

    assert_eq!(tab_connection(cx, &view, 1), None);
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some("연결 없음")
    );
    assert_eq!(stored_connections(&fixture), [local.saved(), None]);
}

/// 연결 목록을 읽지 못한 실행에서는 이름을 알 수 없어 `연결 없음`으로 보인다. 작업 공간을 저장해도 가리키던 연결은
/// 남아, 목록을 고친 뒤 다시 열면 되살아난다.
#[gpui_kit::test]
fn unreadable_connection_list_keeps_tab_connections(cx: &mut TestAppContext) {
    let (handle, view, _, fixture) = two_connections(cx);
    let ids = [saved(cx, &view, 0).saved(), saved(cx, &view, 1).saved()];
    wait_workspace_saved(cx, &view);
    let path = fixture.dir.path().join(dadb_config::CONNECTIONS_FILE);
    let list = fixture.file();
    std::fs::write(&path, "이건 TOML이 아니다").unwrap();

    let (handle, view, _) = reopen(cx, handle, view, &fixture);
    settle(cx, |cx| {
        matches!(store_state(cx, &view), StoreState::Unreadable { .. })
    });
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some("연결 없음")
    );
    type_and_run(cx, handle, &view, "fake rows 1");
    let_settle(cx);
    assert_eq!(
        query_state(cx, &view),
        QueryState::NotConnected { connection: None }
    );
    // 탭을 더하면 바로 저장한다. 새 탭은 고른 탭이 가리키는 연결을 이어받는다.
    type_sql(cx, handle, &view, "SELECT 1;");
    press(cx, handle, "ctrl-t");
    wait_workspace_saved(cx, &view);
    assert_eq!(stored_connections(&fixture), [ids[0], ids[1], ids[1]]);

    std::fs::write(&path, list).unwrap();
    let (handle, view, _) = reopen(cx, handle, view, &fixture);
    wait_ready(cx, &view);
    assert_eq!(
        button_label(cx, handle, "tab-connection").as_deref(),
        Some("원격 PG (연결 안 됨)")
    );
}
