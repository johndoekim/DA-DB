//! 수동 커밋(#63): 연결 프로필의 커밋 방식, 열린 결과 닫기 규칙(트랜잭션 안의 결과는 취소하지 않고 받아서 버림).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_config::{PasswordStorage, SecretChange, SecretChanges};
use dadb_core::CommitMode;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::{
    Fixture, click, connect_with, connected, open_main_view, press, profiles, query_state, run_sql,
    save_profile, settle, shown, wait_saved,
};
use crate::connection_panel::ConnectionStatus;
use crate::fake_driver::FakeState;
use crate::main_view::MainView;
use crate::query_state::{QUEUED_TEXT, QueryState};

/// 수동 커밋으로 저장한 `로컬 PG`에 연결한다.
fn connected_manual(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    save_profile(cx, &view, "로컬 PG", PasswordStorage::Keychain, None);
    let mut profile = profiles(cx, &view)[0].clone();
    profile.commit = CommitMode::Manual;
    let store = cx.update(|cx| view.read(cx).store.clone());
    store.update(cx, |store, cx| {
        store.upsert(profile, SecretChanges::password(SecretChange::Keep), cx);
    });
    wait_saved(cx, &view);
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
    run_sql(cx, handle, &view, "select fake rows 3000");
    assert!(matches!(
        query_state(cx, &view),
        QueryState::Streaming { more: true, .. }
    ));

    run_sql(cx, handle, &view, "select fake rows 10");

    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some(QUEUED_TEXT)
    );
    assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    assert_eq!(state.read_rows.load(Ordering::SeqCst), 3_010);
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
