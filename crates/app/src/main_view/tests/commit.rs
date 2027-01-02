//! 수동 커밋(#63): 연결 프로필의 커밋 방식, 열린 결과 닫기 규칙(트랜잭션 안의 결과는 취소하지 않고 받아서 버림),
//! 커밋 방식 단추와 커밋·롤백 버튼·단축키, 취소로 롤백된 트랜잭션 알림(28-1), 받아서 버리는 쓰기의 잃는 작업(22-1).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_config::{PasswordStorage, SecretChange, SecretChanges};
use dadb_core::{AccessMode, CommitMode};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::{
    Fixture, button_label, click, connect_with, connected, disabled, executed, exists,
    open_main_view, press, press_connect, profiles, query_state, run_sql, save_profile, settle,
    shown, start_sleep, start_write_sleep, type_and_run, type_sql, wait_executing, wait_saved,
    wait_shown,
};
use crate::connection_panel::ConnectionStatus;
use crate::fake_driver::FakeState;
use crate::main_view::MainView;
use crate::query_state::{
    CANCEL_ROLLED_BACK_TEXT, COMMIT_ROLLED_BACK_TEXT, QUEUED_TEXT, QueryState,
};

/// 수동 커밋으로 저장한 `로컬 PG`에 연결한다.
fn connected_manual(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    connected_saved(cx, CommitMode::Manual, AccessMode::ReadWrite)
}

/// `로컬 PG`를 `commit`, `access`로 저장한다.
pub(super) fn save_with(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    commit: CommitMode,
    access: AccessMode,
) {
    save_profile(cx, view, "로컬 PG", PasswordStorage::Keychain, None);
    let mut profile = profiles(cx, view)[0].clone();
    profile.commit = commit;
    profile.access = access;
    let store = cx.update(|cx| view.read(cx).store.clone());
    store.update(cx, |store, cx| {
        store.upsert(profile, SecretChanges::password(SecretChange::Keep), cx);
    });
    wait_saved(cx, view);
}

/// `commit`, `access`로 저장한 `로컬 PG`에 연결한다.
fn connected_saved(
    cx: &mut TestAppContext,
    commit: CommitMode,
    access: AccessMode,
) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    save_with(cx, &view, commit, access);
    let status = connect_with(cx, handle, &view, &state, "pw");
    assert!(
        matches!(status, ConnectionStatus::Connected { .. }),
        "{status:?}"
    );
    (handle, view, state, fixture)
}

fn log(state: &FakeState) -> Vec<String> {
    state.log.lock().unwrap().clone()
}

/// 수동 커밋으로 저장한 연결은 트랜잭션 밖의 첫 문장 앞에서 트랜잭션을 연다. 자동 커밋 연결은 열지 않는다.
#[gpui_kit::test]
fn manual_profile_opens_transaction_before_first_statement(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected_manual(cx);

    run_sql(cx, handle, &view, "fake update");

    let log = log(&state);
    let begin = log.iter().position(|e| e == "begin");
    let update = log.iter().position(|e| e == "execute:fake update");
    assert!(
        matches!((begin, update), (Some(begin), Some(update)) if begin < update),
        "{log:?}"
    );
    let status = shown(cx, handle, "conn-status").unwrap_or_default();
    assert!(status.ends_with(" · 트랜잭션 안"), "{status}");
}

#[gpui_kit::test]
fn auto_profile_does_not_open_transaction(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);

    run_sql(cx, handle, &view, "fake update");

    assert!(
        !log(&state).iter().any(|e| e == "begin"),
        "{:?}",
        log(&state)
    );
    let status = shown(cx, handle, "conn-status").unwrap_or_default();
    assert!(!status.contains("트랜잭션"), "{status}");
}

/// 트랜잭션 안에서 다시 실행하면 열린 결과를 취소하지 않고(PostgreSQL은 취소하면 트랜잭션이 실패한다) 남은 행을
/// 받아서 버린 뒤 실행하고, 알림 줄에 까닭을 보인다(54-1).
#[gpui_kit::test]
fn rerun_in_transaction_drains_open_result(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    // 남은 묶음을 붙잡아, 다음 실행이 닿을 때 아직 버리는 중이게 한다. 다 버린 뒤에 닿으면 기다린 일이 없어 알리지 않는다.
    run_sql(cx, handle, &view, "select fake held rows 2000");
    assert!(matches!(
        query_state(cx, &view),
        QueryState::Streaming { more: true, .. }
    ));

    super::type_and_run(cx, handle, &view, "select fake rows 10");
    settle(cx, |cx| {
        notice(cx, handle).as_deref() == Some(QUEUED_TEXT.get())
    });
    state.release.notify_one();
    settle(cx, |cx| {
        matches!(query_state(cx, &view), QueryState::Done { .. })
    });

    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some(QUEUED_TEXT.get())
    );
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    assert_eq!(state.read_rows.load(Ordering::SeqCst), 2_010);
    let status = shown(cx, handle, "conn-status").unwrap_or_default();
    assert!(status.ends_with(" · 트랜잭션 안"), "{status}");
}

/// 트랜잭션 밖의 읽기는 지금처럼 취소하고 닫는다. 받아서 버리지 않는다.
#[gpui_kit::test]
fn rerun_outside_transaction_cancels_open_read(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "select fake rows 3000");

    run_sql(cx, handle, &view, "select fake rows 10");

    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    assert!(shown(cx, handle, "result-notice").is_none());
    assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
}

/// 트랜잭션 안의 열린 결과가 있는 탭을 닫아도 취소하지 않는다. 트랜잭션은 그대로다.
#[gpui_kit::test]
fn closing_tab_keeps_transaction(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    press(cx, handle, "ctrl-t");
    run_sql(cx, handle, &view, "select fake rows 3000");

    press(cx, handle, "ctrl-w");
    // 글이 있는 탭이라 저장할지 묻는다.
    click(cx, handle, "unsaved-discard");

    settle(cx, |_| state.read_rows.load(Ordering::SeqCst) == 3_000);
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    let status = shown(cx, handle, "conn-status").unwrap_or_default();
    assert!(status.ends_with(" · 트랜잭션 안"), "{status}");
}

fn notice(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    shown(cx, handle, "result-notice")
}

fn conn_status(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    shown(cx, handle, "conn-status").unwrap_or_default()
}

/// 아래 상태 줄이 수동 커밋을 알린다. 단추도 수동 커밋이다.
#[gpui_kit::test]
fn manual_commit_shows_in_status_and_button(cx: &mut TestAppContext) {
    let (handle, _view, _state, _fx) = connected_manual(cx);

    assert_eq!(conn_status(cx, handle), "연결됨: 로컬 PG · TLS · 수동 커밋");
    assert_eq!(
        button_label(cx, handle, "commit-mode").as_deref(),
        Some("수동 커밋")
    );
}

/// 트랜잭션 밖에서는 커밋 방식만 바꿀 수 있고, 트랜잭션 안에서는 커밋·롤백만 할 수 있다. 자동 커밋에서 끝낼 것이 없으면
/// 커밋·롤백이 보이지 않는다(#146).
#[gpui_kit::test]
fn buttons_follow_transaction(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    assert_eq!(
        button_label(cx, handle, "commit-mode").as_deref(),
        Some("자동 커밋")
    );
    assert!(!disabled(cx, handle, "commit-mode"));
    assert!(!exists(cx, handle, "tx-commit"));
    assert!(!exists(cx, handle, "tx-rollback"));

    run_sql(cx, handle, &view, "begin");

    assert!(disabled(cx, handle, "commit-mode"));
    assert!(!disabled(cx, handle, "tx-commit"));
    assert!(!disabled(cx, handle, "tx-rollback"));
}

/// 연결이 없는 탭에는 트랜잭션 단추가 없다.
#[gpui_kit::test]
fn no_buttons_without_connection(cx: &mut TestAppContext) {
    let (handle, _view, _state, _fx) = open_main_view(cx);

    assert!(button_label(cx, handle, "commit-mode").is_none());
    assert!(button_label(cx, handle, "tx-commit").is_none());
}

/// 커밋 버튼은 트랜잭션을 커밋하고 알림 줄에 알린다. 커밋한 뒤에는 단추가 다시 트랜잭션 밖 상태가 된다.
#[gpui_kit::test]
fn commit_button_commits(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected_manual(cx);
    run_sql(cx, handle, &view, "fake update");

    click(cx, handle, "tx-commit");
    settle(cx, |cx| notice(cx, handle).is_some());

    assert_eq!(notice(cx, handle).as_deref(), Some("커밋했습니다"));
    assert_eq!(executed(&state), ["fake update", "COMMIT"]);
    assert_eq!(conn_status(cx, handle), "연결됨: 로컬 PG · TLS · 수동 커밋");
    assert!(disabled(cx, handle, "tx-commit"));
    assert!(!disabled(cx, handle, "commit-mode"));
}

/// 롤백 단축키는 트랜잭션을 롤백하고 알린다.
#[gpui_kit::test]
fn rollback_shortcut_rolls_back(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected_manual(cx);
    run_sql(cx, handle, &view, "fake update");

    press(cx, handle, "ctrl-shift-r");
    settle(cx, |cx| notice(cx, handle).is_some());

    assert_eq!(notice(cx, handle).as_deref(), Some("롤백했습니다"));
    assert_eq!(executed(&state), ["fake update", "ROLLBACK"]);
    assert!(!conn_status(cx, handle).contains("트랜잭션"));
}

/// 실패한 트랜잭션의 커밋은 롤백으로 끝났다고 알린다(커밋됐다고 보지 않게).
#[gpui_kit::test]
fn commit_shortcut_of_failed_transaction_tells_rollback(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    run_sql(cx, handle, &view, "fake error");

    press(cx, handle, "ctrl-shift-c");
    settle(cx, |cx| notice(cx, handle).is_some());

    assert_eq!(
        notice(cx, handle).as_deref(),
        Some(COMMIT_ROLLED_BACK_TEXT.get())
    );
    assert!(!conn_status(cx, handle).contains("트랜잭션"));
}

/// 트랜잭션이 없으면 단축키는 아무것도 보내지 않는다.
#[gpui_kit::test]
fn shortcut_without_transaction_does_nothing(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");

    press(cx, handle, "ctrl-shift-c");
    press(cx, handle, "ctrl-shift-r");

    assert_eq!(executed(&state), ["fake rows 3"]);
    assert!(notice(cx, handle).is_none());
}

/// 커밋 방식 단추는 연결 중에 커밋 방식을 바꾼다. 바꾼 뒤의 첫 문장이 트랜잭션을 연다.
#[gpui_kit::test]
fn mode_button_switches_to_manual(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);

    click(cx, handle, "commit-mode");
    settle(cx, |cx| notice(cx, handle).is_some());

    assert!(log(&state).iter().any(|e| e == "commit-mode:Manual"));
    assert_eq!(
        button_label(cx, handle, "commit-mode").as_deref(),
        Some("수동 커밋")
    );
    assert!(conn_status(cx, handle).ends_with(" · 수동 커밋"));
    let text = notice(cx, handle).unwrap_or_default();
    assert!(text.starts_with("수동 커밋으로 바꿨습니다"), "{text}");
    run_sql(cx, handle, &view, "fake update");
    assert!(conn_status(cx, handle).ends_with(" · 수동 커밋 · 트랜잭션 안"));
}

/// 트랜잭션이 열려 있으면 자동 커밋으로 바꿀 수 없다(MySQL 서버는 바꾸면서 커밋해 버린다).
#[gpui_kit::test]
fn mode_button_is_off_in_transaction(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected_manual(cx);
    run_sql(cx, handle, &view, "fake update");

    assert!(disabled(cx, handle, "commit-mode"));
    click(cx, handle, "commit-mode");
    cx.run_until_parked();

    assert!(!log(&state).iter().any(|e| e.starts_with("commit-mode:")));
    assert!(conn_status(cx, handle).contains("트랜잭션 안"));
}

/// 커밋 앞의 열린 결과(PostgreSQL 트랜잭션 안의 읽기)는 취소하지 않고 받아서 버린 뒤 커밋한다.
#[gpui_kit::test]
fn commit_drains_open_result(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    run_sql(cx, handle, &view, "select fake rows 3000");

    click(cx, handle, "tx-commit");
    settle(cx, |cx| notice(cx, handle).is_some());

    assert_eq!(notice(cx, handle).as_deref(), Some("커밋했습니다"));
    assert_eq!(
        query_state(cx, &view),
        QueryState::Closed { received: 1000 }
    );
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    assert_eq!(state.read_rows.load(Ordering::SeqCst), 3_000);
    assert!(!conn_status(cx, handle).contains("트랜잭션"));
}

/// 취소한 쓰기가 트랜잭션 전체를 되돌렸으면(SQLite 엔진) 알린다(28-1). 실패한 트랜잭션으로 남으면(PostgreSQL
/// 서버) 알리지 않는다(상태 줄에 실패한 트랜잭션이 보인다).
#[gpui_kit::test]
fn cancel_that_rolls_back_transaction_is_told(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    state.cancel_rolls_back.store(true, Ordering::SeqCst);
    run_sql(cx, handle, &view, "begin");
    start_write_sleep(cx, handle, &view, &state);

    click(cx, handle, "cancel-query");
    settle(cx, |cx| {
        matches!(query_state(cx, &view), QueryState::Cancelled { .. })
    });

    assert_eq!(
        notice(cx, handle).as_deref(),
        Some(CANCEL_ROLLED_BACK_TEXT.get())
    );
    assert!(!conn_status(cx, handle).contains("트랜잭션"));
}

#[gpui_kit::test]
fn cancel_that_fails_transaction_is_not_told(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    start_write_sleep(cx, handle, &view, &state);

    click(cx, handle, "cancel-query");
    settle(cx, |cx| {
        matches!(query_state(cx, &view), QueryState::Cancelled { .. })
    });

    assert!(notice(cx, handle).is_none());
    assert!(conn_status(cx, handle).contains("실패한 트랜잭션"));
}

/// 서버에 닿지 못한 취소는 알림 줄에 까닭을 보인다. 실행은 그대로라 다시 누르면 취소된다(22-14). 알림은 취소된
/// 뒤에도 남는다.
#[gpui_kit::test]
fn failed_cancel_is_noticed(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    start_sleep(cx, handle, &view, &state);
    state.cancel_fails.store(true, Ordering::SeqCst);

    click(cx, handle, "cancel-query");
    settle(cx, |cx| notice(cx, handle).is_some());

    let text = "취소 요청이 실패했습니다: 가짜 취소 실패";
    assert_eq!(notice(cx, handle).as_deref(), Some(text));
    state.cancel_fails.store(false, Ordering::SeqCst);
    click(cx, handle, "cancel-query");
    settle(cx, |cx| {
        matches!(query_state(cx, &view), QueryState::Cancelled { .. })
    });
    assert_eq!(notice(cx, handle).as_deref(), Some(text));
}

/// 받아서 버리는 중인 쓰기는 연결을 버리면 취소되므로 잃는 작업으로 묻는다(22-1).
#[gpui_kit::test]
fn draining_write_is_losing_work(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake held rows 3000");
    assert!(matches!(
        query_state(cx, &view),
        QueryState::Streaming { more: true, .. }
    ));
    // 쓰기 결과라 취소하지 않고 남은 행을 받아서 버린다. 남은 행은 붙잡혀 있어 버리기가 끝나지 않는다.
    super::type_and_run(cx, handle, &view, "select fake rows 1");
    settle(cx, |cx| {
        notice(cx, handle).as_deref() == Some(QUEUED_TEXT.get())
    });

    press_connect(cx, handle, 0);
    wait_shown(cx, handle, "losing-confirm");

    assert_eq!(
        shown(cx, handle, "running-preview").as_deref(),
        Some("fake held rows 3000")
    );
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    click(cx, handle, "losing-keep");
    settle(cx, |cx| {
        state.release.notify_waiters();
        matches!(query_state(cx, &view), QueryState::Done { .. })
    });
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 1 });
}

/// 읽기 전용 연결은 수동 커밋으로 저장했어도 자동 커밋으로 연결하고 바꿀 수 없다. 조회가 트랜잭션을 열어 잠금을 쥔 채
/// 남지 않는다(최종 검토).
#[gpui_kit::test]
fn read_only_connection_is_auto_commit(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected_saved(cx, CommitMode::Manual, AccessMode::ReadOnly);

    run_sql(cx, handle, &view, "select fake rows 3");

    assert!(
        !log(&state).iter().any(|e| e == "begin"),
        "{:?}",
        log(&state)
    );
    let status = conn_status(cx, handle);
    assert!(!status.contains("수동 커밋"), "{status}");
    assert!(!status.contains("트랜잭션"), "{status}");
    assert_eq!(
        button_label(cx, handle, "commit-mode").as_deref(),
        Some("자동 커밋")
    );
    assert!(disabled(cx, handle, "commit-mode"));
}

/// PostgreSQL 트랜잭션 안에서 실행 중인 읽기를 다시 실행으로 취소하면 트랜잭션이 실패하므로 묻는다. [계속 기다림]이면
/// 취소하지 않는다(최종 검토 C1).
#[gpui_kit::test]
fn rerun_over_running_read_in_transaction_asks(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    start_sleep(cx, handle, &view, &state);

    type_and_run(cx, handle, &view, "select fake rows 1");
    wait_shown(cx, handle, "losing-confirm");

    let line = shown(cx, handle, "losing-transaction").unwrap_or_default();
    assert!(line.contains("롤백"), "{line}");
    click(cx, handle, "losing-keep");
    cx.run_until_parked();
    assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
}

/// 드라이버가 읽기 취소에도 트랜잭션이 남는다고 하면(MySQL·SQLite) 묻지 않고 다시 실행한다.
#[gpui_kit::test]
fn rerun_over_running_read_keeps_transaction_without_asking(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    state.cancel_keeps_transaction.store(true, Ordering::SeqCst);
    let status = connect_with(cx, handle, &view, &state, "pw");
    assert!(matches!(status, ConnectionStatus::Connected { .. }));
    run_sql(cx, handle, &view, "begin");
    start_sleep(cx, handle, &view, &state);

    run_sql(cx, handle, &view, "select fake rows 1");

    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 1 });
    assert!(shown(cx, handle, "losing-confirm").is_none());
}

/// 여러 문장 실행에서 앞 문장이 커밋한 뒤 취소된 문장은 트랜잭션을 되돌리지 않았으므로 알리지 않는다. 문장 앞의 상태를
/// 세션이 싣는다(최종 검토 I4).
#[gpui_kit::test]
fn cancel_after_commit_in_script_is_not_told(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    state.cancel_rolls_back.store(true, Ordering::SeqCst);
    run_sql(cx, handle, &view, "begin");
    type_sql(
        cx,
        handle,
        &view,
        "fake update;\ncommit;\nupdate fake sleep where true;",
    );
    press(cx, handle, "ctrl-a");
    press(cx, handle, "ctrl-enter");
    wait_executing(&state, "update fake sleep where true");

    click(cx, handle, "cancel-query");
    settle(cx, |cx| {
        matches!(query_state(cx, &view), QueryState::Cancelled { .. })
    });

    assert!(notice(cx, handle).is_none(), "{:?}", notice(cx, handle));
}
