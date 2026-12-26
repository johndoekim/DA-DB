//! 연결을 바꿀 때의 결과 패널(#36): 탭이 새 연결을 쓰기 시작하면(그 연결을 다시 맺거나, 탭이 다른 연결로
//! 옮김, #62) 그 탭의 이전 결과를 비우고, 끊은 실행은 알림 줄에 남긴다. 연결 끊김의 에러와 연결하지 않고 끝난
//! 길(비밀번호 묻기 취소, 잃는 작업 확인에서 돌아가기)은 결과를 그대로 둔다. 탭이 떠난 연결은 열린 채다.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_config::{PasswordStorage, SecretKind};
use dadb_core::Password;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    add_marked_connection, choose_path, click, click_export, connect_item, connect_with, connected,
    connected_name, connection_status, csv_ids, deliver_end, double_click, exists, export_to, ids,
    open_main_view, query_state, row_count, run_all_statements, run_sql, save_profile, settle,
    shown, start_write_sleep, status_line, tab_bar_shown, tab_labels, type_sql, wait_executing,
    wait_gone, wait_prompt, wait_shown, wait_state,
};
use crate::connection_panel::ConnectionStatus;
use crate::export::has_part;
use crate::fake_driver::FakeState;
use crate::live::LiveKey;
use crate::main_view::{ConnectRequest, MainView};
use crate::query_state::QueryState;

/// 결과가 없을 때의 상태 줄.
const IDLE_TEXT: &str = "결과 없음";

/// 이슈의 예: 읽기 전용 연결에서 거절된 문구가 읽기·쓰기 연결로 바꾼 뒤에 남지 않는다.
#[gpui_kit::test]
fn read_only_rejection_is_cleared_by_switch(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    add_marked_connection(cx, handle, &view, "가 읽기 전용", false, true);
    add_marked_connection(cx, handle, &view, "나 읽기 쓰기", false, false);
    connect_item(cx, handle, &view, &state, 0);
    run_sql(cx, handle, &view, "delete from t");
    let rejected = status_line(cx, handle).unwrap_or_default();
    assert!(rejected.starts_with("오류: "), "{rejected}");

    let status = connect_item(cx, handle, &view, &state, 1);

    assert!(
        matches!(status, ConnectionStatus::Connected { ref name, .. } if name == "나 읽기 쓰기"),
        "{status:?}"
    );
    assert_eq!(status_line(cx, handle).as_deref(), Some(IDLE_TEXT));
    assert!(!exists(cx, handle, "result-notice"));
}

#[gpui_kit::test]
fn switch_drops_rows_and_tabs(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    run_all_statements(cx, handle, &view, "fake rows 10; fake rows 5");
    assert_eq!(tab_labels(cx, &view).len(), 2);

    connect_item(cx, handle, &view, &state, 1);

    assert_eq!(connected_name(cx, &view).as_deref(), Some("원격 PG"));
    assert_eq!(tab_labels(cx, &view), Vec::<String>::new());
    assert!(!tab_bar_shown(cx, handle));
    assert_eq!(row_count(cx, &view), 0);
    assert_eq!(query_state(cx, &view), QueryState::Idle);
    assert_eq!(status_line(cx, handle).as_deref(), Some(IDLE_TEXT));
}

/// 연결을 시작할 때 비우므로, 연결에 실패해도 이전 연결의 결과가 "연결 실패" 옆에 남지 않는다.
#[gpui_kit::test]
fn failed_connect_also_clears(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    save_profile(
        cx,
        &view,
        "원격 PG",
        PasswordStorage::Keychain,
        Some("wrong pw"),
    );
    run_sql(cx, handle, &view, "fake rows 10");

    let status = connect_item(cx, handle, &view, &state, 1);

    assert!(
        matches!(status, ConnectionStatus::Failed { .. }),
        "{status:?}"
    );
    assert_eq!(row_count(cx, &view), 0);
    assert_eq!(status_line(cx, handle).as_deref(), Some(IDLE_TEXT));
}

/// 연결을 고쳐(읽기 전용 풀기 등) 다시 연결해도 이전 세션의 결과를 남기지 않는다.
#[gpui_kit::test]
fn reconnecting_same_connection_clears(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    connect_with(cx, handle, &view, &state, "pw");

    assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
    assert_eq!(row_count(cx, &view), 0);
    assert_eq!(status_line(cx, handle).as_deref(), Some(IDLE_TEXT));
}

/// 연결이 끊긴 에러는 그 연결의 일이라 남는다. 다시 연결하면 그때 비운다.
#[gpui_kit::test]
fn lost_connection_keeps_error_until_next_connect(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake lost");
    settle(cx, |cx| {
        connection_status(cx, &view) == ConnectionStatus::Disconnected
    });
    assert_eq!(
        status_line(cx, handle).as_deref(),
        Some("오류: 연결이 끊겼습니다. 다시 연결하세요")
    );

    connect_with(cx, handle, &view, &state, "pw");

    assert_eq!(status_line(cx, handle).as_deref(), Some(IDLE_TEXT));
}

/// 비밀번호 묻기를 취소하면 연결하지 않으므로 결과가 그대로다.
#[gpui_kit::test]
fn cancelled_prompt_keeps_results(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);
    run_sql(cx, handle, &view, "fake rows 10");

    double_click(cx, handle, 1);
    wait_prompt(cx, handle);
    click(cx, handle, "conn-prompt-cancel");
    wait_gone(cx, handle, "conn-prompt-cancel");

    assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    assert_eq!(row_count(cx, &view), 10);
}

/// 잃는 작업 확인에서 돌아가면 연결하지 않으므로 실행 중인 쓰기가 그대로다.
#[gpui_kit::test]
fn kept_running_write_keeps_results(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    start_write_sleep(cx, handle, &view, &state);

    double_click(cx, handle, 1);
    wait_shown(cx, handle, "losing-keep");
    click(cx, handle, "losing-keep");
    wait_gone(cx, handle, "losing-keep");

    assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
    assert!(!exists(cx, handle, "result-notice"));
}

/// `로컬 PG`에서 세 문장 가운데 둘째(읽기 잠자기)를 실행하다 연결을 바꿨을 때의 알림.
pub(super) const SCRIPT_CUT_TEXT: &str =
    "이전 연결(로컬 PG)의 실행을 문장 2/3에서 취소했습니다(앞 1개는 실행됨)";

/// 세 문장을 모두 실행하고 둘째 문장(읽기 잠자기)을 실행하는 중이 될 때까지 돌린다.
pub(super) fn run_script_until_second(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    state: &FakeState,
) {
    type_sql(
        cx,
        handle,
        view,
        "fake update; select fake sleep; fake update",
    );
    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-a", cx);
        window.press("ctrl-enter", cx);
    })
    .unwrap();
    wait_executing(state, "select fake sleep");
    // 화면이 둘째 문장의 시작을 받아야 지금 문장이 읽기로 보인다. 첫 문장(`fake …`는 쓰기로 분류된다)으로
    // 보이면 잃는 작업 확인이 뜬다.
    settle(cx, |cx| {
        status_line(cx, handle).is_some_and(|status| status.starts_with("문장 2/3 "))
    });
}

/// 여러 문장 실행을 끊으면 몇 번째 문장에서 멈췄는지 이전 연결 이름과 함께 남긴다. 앞 문장은 이미 실행됐다.
#[gpui_kit::test]
fn switch_mid_script_reports_progress(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    run_script_until_second(cx, handle, &view, &state);

    connect_item(cx, handle, &view, &state, 1);

    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some(SCRIPT_CUT_TEXT)
    );
    assert_eq!(query_state(cx, &view), QueryState::Idle);
    settle(cx, |_| state.cancels.load(Ordering::SeqCst) > 0);
    assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
}

/// 연결에 실패한 뒤 열려 있는 처음 연결로 탭을 되돌려도 앞서 남긴 알림이 남는다. 탭을 붙일 때(#62) 결과 패널은
/// 이미 비어 있어 비울 것이 없다.
#[gpui_kit::test]
fn retry_after_failed_connect_keeps_notice(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    save_profile(
        cx,
        &view,
        "원격 PG",
        PasswordStorage::Keychain,
        Some("wrong pw"),
    );
    run_script_until_second(cx, handle, &view, &state);
    let failed = connect_item(cx, handle, &view, &state, 1);
    assert!(
        matches!(failed, ConnectionStatus::Failed { .. }),
        "{failed:?}"
    );
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some(SCRIPT_CUT_TEXT)
    );

    // `로컬 PG`는 열린 채라 다시 연결하지 않고 탭만 그 연결을 쓴다(#62).
    let before = state.connects.load(Ordering::SeqCst);
    cx.update_window(handle, |_, window, cx| {
        window.click(("conn-item", 0usize), cx);
        window.click("conn-connect", cx);
    })
    .unwrap();
    settle(cx, |cx| {
        connected_name(cx, &view).as_deref() == Some("로컬 PG")
    });

    assert_eq!(state.connects.load(Ordering::SeqCst), before);
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some(SCRIPT_CUT_TEXT)
    );
    assert_eq!(status_line(cx, handle).as_deref(), Some(IDLE_TEXT));
}

/// 저장 창이 떠 있는 동안 연결을 바꾸면 이전 결과를 내보내지 않는다.
#[gpui_kit::test]
fn save_dialog_open_during_switch_skips_export(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    run_sql(cx, handle, &view, "fake rows 10");
    click_export(cx, handle);

    connect_item(cx, handle, &view, &state, 1);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.csv");
    choose_path(cx, &path);

    assert!(!path.exists());
    assert!(!has_part(&path));
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("결과가 바뀌어 CSV로 내보내지 않았습니다")
    );
}

/// 목록의 첫 연결(`로컬 PG`, 비밀번호 `pw`)로 연결을 바로 시작한다. 키체인 읽기를 기다리지 않아, 시작하는
/// 순간의 상태를 테스트가 정할 수 있다.
fn start_connect_now(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| {
            let profile = view.store.read(cx).profiles()[0].clone();
            let driver = Arc::clone(&view.drivers[0]);
            let secrets = vec![(SecretKind::Password, Password::new("pw"))];
            let request =
                ConnectRequest::saved(LiveKey::Saved(profile.id), &profile, driver, secrets);
            view.start_connect(request, window, cx);
        });
    })
    .unwrap();
}

/// 결과를 끝까지 받고 파일을 끝내는 중에 연결을 바꾸면 파일은 끝까지 써진다(쓰는 작업이 끝 명령을 먼저
/// 받았다. 다시 실행할 때와 같다). 취소했다고 알리지 않고, 파일이 끝나면 그것을 알린다(36-1). 키체인 읽기를
/// 기다리는 동안 파일이 끝나지 않게 연결을 바로 시작한다.
#[gpui_kit::test]
fn switch_while_export_finishes_keeps_file(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake held rows 2000");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.csv");
    export_to(cx, handle, &path);
    wait_state(cx, &view, |state| {
        matches!(state, QueryState::Exporting { written: 1_000, .. })
    });
    deliver_end(cx, handle, &view);
    assert!(has_part(&path));

    start_connect_now(cx, handle, &view);
    settle(cx, |cx| {
        connected_name(cx, &view).as_deref() == Some("로컬 PG")
    });

    assert_eq!(csv_ids(&path), ids(1..=1_000));
    assert!(!has_part(&path));
    assert_eq!(
        shown(cx, handle, "result-notice").as_deref(),
        Some("앞 결과를 CSV로 1,000행 내보냈습니다")
    );
    assert_eq!(query_state(cx, &view), QueryState::Idle);
}
