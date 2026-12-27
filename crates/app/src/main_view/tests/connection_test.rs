//! 연결 대화상자의 `연결 테스트`(#85): 결과 줄, 쓰는 비밀값, 검증, 호스트 키, 버리기.

use std::sync::atomic::Ordering;

use dadb_config::{KNOWN_HOSTS_FILE, SecretKind};
use dadb_core::{AccessMode, SshFailure};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, WeakEntity};

use super::ssh_form::fill_bastion;
use super::{
    add_connection, button_label, click, disabled, exists, fill, open_form, open_main_view, press,
    profiles, select, settle, shown,
};
use crate::connection_dialog::{ConnectionForm, FormField};
use crate::fake_driver::FakeState;
use crate::fake_tunnel::fake_host_key;
use crate::main_view::MainView;

const RESULT: &str = "conn-form-test-result";
/// 테스트에만 쓰는 비밀번호 칸(#124).
const ASKED: &str = "conn-form-test-password";
const ASKED_SSH: &str = "conn-form-test-ssh-password";

/// 새 연결 대화상자를 열고 이름과 비밀번호를 넣는다.
fn new_form(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    password: &str,
) -> Entity<ConnectionForm> {
    let form = open_form(cx, handle, view, "conn-new");
    fill(
        cx,
        handle,
        &form,
        &[
            (FormField::Name, "로컬 PG"),
            (FormField::Password, password),
        ],
    );
    form
}

/// `연결 테스트`를 누르고 결과 줄이 뜰 때까지 기다린다.
fn run_test(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    click(cx, handle, "conn-form-test");
    settle(cx, |cx| exists(cx, handle, RESULT));
    shown(cx, handle, RESULT).unwrap_or_default()
}

fn last_password(state: &FakeState) -> Option<String> {
    state.last_password.lock().unwrap().clone()
}

/// 성공하면 결과 줄에 알리고, 연결 하나를 맺었다가 닫는다. 대화상자는 그대로이고 저장하지 않는다.
#[gpui_kit::test]
fn test_button_reports_success(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    new_form(cx, handle, &view, "pw");

    assert_eq!(run_test(cx, handle), "연결했습니다");
    assert_eq!(state.connects.load(Ordering::SeqCst), 1);
    assert_eq!(state.opened.load(Ordering::SeqCst), 1);
    assert_eq!(state.live_connections.load(Ordering::SeqCst), 0);
    assert!(exists(cx, handle, "conn-form-save"));
    assert_eq!(profiles(cx, &view).len(), 0);
    assert_eq!(
        button_label(cx, handle, "conn-form-test").as_deref(),
        Some("연결 테스트")
    );
}

/// 서버가 거절하면 서버의 글을 보인다. 친 비밀번호는 글에 없다.
#[gpui_kit::test]
fn test_button_reports_rejection(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    new_form(cx, handle, &view, "wrong-s3cr3t");

    let text = run_test(cx, handle);

    assert!(text.contains("password authentication failed"), "{text}");
    assert!(!text.contains("s3cr3t"), "{text}");
}

#[gpui_kit::test]
fn test_uses_typed_password(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    new_form(cx, handle, &view, "typed pw 1");

    run_test(cx, handle);

    assert_eq!(last_password(&state).as_deref(), Some("typed pw 1"));
}

/// 편집에서 비밀번호 칸이 비어 있으면 저장할 때처럼 키체인의 값으로 연결한다.
#[gpui_kit::test]
fn edit_test_reads_saved_password(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    add_connection(cx, handle, &view, "로컬 PG", "saved pw 1");
    select(cx, handle, 0);
    open_form(cx, handle, &view, "conn-edit");

    assert_eq!(run_test(cx, handle), "연결했습니다");
    assert_eq!(last_password(&state).as_deref(), Some("saved pw 1"));
}

/// 빈 비밀번호로 바꾸기를 고르면 빈 비밀번호로 연결한다.
#[gpui_kit::test]
fn edit_test_with_cleared_password(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    add_connection(cx, handle, &view, "로컬 PG", "saved pw 1");
    select(cx, handle, 0);
    open_form(cx, handle, &view, "conn-edit");
    click(cx, handle, "conn-clear-password");

    run_test(cx, handle);

    assert_eq!(last_password(&state).as_deref(), Some(""));
}

/// 저장과 같은 검증에 걸리면 그 칸의 오류를 보이고 연결하지 않는다.
#[gpui_kit::test]
fn test_validation_error_shows_field_error(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let form = new_form(cx, handle, &view, "pw");
    fill(cx, handle, &form, &[(FormField::Port, "포트")]);

    click(cx, handle, "conn-form-test");
    settle(cx, |cx| exists(cx, handle, "conn-form-error"));

    assert!(!exists(cx, handle, RESULT));
    assert_eq!(state.connects.load(Ordering::SeqCst), 0);
}

/// 처음 보는 SSH 서버는 대화상자 안에서 믿지 않는다. 지문과 함께 저장한 뒤 연결하라고 알리고 `known_hosts`에 쓰지 않는다.
#[gpui_kit::test]
fn unknown_host_key_is_not_trusted_in_dialog(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = open_main_view(cx);
    let form = new_form(cx, handle, &view, "pw");
    fill_bastion(cx, handle, &form, "ssh-pw");
    fx.tunnels
        .fail_with(SshFailure::UnknownHostKey(Box::new(fake_host_key())));

    let text = run_test(cx, handle);

    assert_eq!(
        text,
        "처음 보는 SSH 서버입니다(bastion.example.com:2222, 지문 \
         SHA256:8F9VQwK3dp7fwWLZK72t5hOPot34). 저장한 뒤 연결하면 호스트 키를 확인하고 신뢰할 수 \
         있습니다"
    );
    assert!(!fx.dir.path().join(KNOWN_HOSTS_FILE).exists());
    assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    assert!(!exists(cx, handle, "host-key-trust"));
    // 터널을 쓰면 그 길로 연결해 본다.
    let text = run_test_again(cx, handle);
    assert_eq!(text, "연결했습니다");
    assert_eq!(
        fx.tunnels.log(),
        ["open", "open", "editor main localhost:5432"]
    );
}

/// 같은 입력으로 다시 누른다(앞 결과가 남아 있다).
fn run_test_again(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    let before = shown(cx, handle, RESULT);
    click(cx, handle, "conn-form-test");
    settle(cx, |cx| {
        exists(cx, handle, RESULT) && shown(cx, handle, RESULT) != before
    });
    shown(cx, handle, RESULT).unwrap_or_default()
}

/// 대화상자를 닫으면 진행 중인 테스트를 버린다. 붙잡힌 연결 시도를 놓아도 연결을 맺지 않는다(작업이 멈췄다).
#[gpui_kit::test]
fn closing_dialog_drops_running_test(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    state.hold_connects.store(true, Ordering::SeqCst);
    let form = new_form(cx, handle, &view, "pw");
    let weak: WeakEntity<ConnectionForm> = form.downgrade();
    drop(form);

    click(cx, handle, "conn-form-test");
    settle(cx, |_| state.connects.load(Ordering::SeqCst) == 1);
    assert_eq!(
        button_label(cx, handle, "conn-form-test").as_deref(),
        Some("테스트 중…")
    );
    assert!(disabled(cx, handle, "conn-form-test"));

    click(cx, handle, "conn-form-cancel");
    settle(cx, |cx| {
        weak.upgrade().is_none() && !exists(cx, handle, "conn-form-save")
    });
    state.connect_release.notify_waiters();
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(100));
    cx.run_until_parked();

    assert_eq!(state.opened.load(Ordering::SeqCst), 0);
    assert_eq!(state.live_connections.load(Ordering::SeqCst), 0);
    assert_eq!(profiles(cx, &view).len(), 0);
}

/// 테스트하는 동안 입력을 바꾸면 그 테스트를 버리고 단추를 바로 되살린다(최종 검토: 바닥 줄은 폼보다 먼저 그려진다).
#[gpui_kit::test]
fn edit_input_while_testing_restores_button(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    state.hold_connects.store(true, Ordering::SeqCst);
    let form = new_form(cx, handle, &view, "pw");
    click(cx, handle, "conn-form-test");
    settle(cx, |_| state.connects.load(Ordering::SeqCst) == 1);
    assert_eq!(
        button_label(cx, handle, "conn-form-test").as_deref(),
        Some("테스트 중…")
    );

    fill(cx, handle, &form, &[(FormField::Host, "db.internal")]);

    // 입력을 바꾼 뒤 그려진 첫 프레임을 그대로 읽는다. 다시 그리면 폼이 이미 테스트를 버려 그 프레임은 맞다.
    let drawn = cx
        .update_window(handle, |_, window, _| {
            window
                .try_find("conn-form-test")
                .and_then(|element| element.label().map(str::to_owned))
        })
        .unwrap();
    assert_eq!(drawn.as_deref(), Some("연결 테스트"));
    assert!(!disabled(cx, handle, "conn-form-test"));
    state.connect_release.notify_waiters();
}

/// 입력을 바꾸면 결과를 지운다.
#[gpui_kit::test]
fn edit_input_resets_result(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    let form = new_form(cx, handle, &view, "pw");
    run_test(cx, handle);

    fill(cx, handle, &form, &[(FormField::Host, "db.internal")]);

    assert!(!exists(cx, handle, RESULT));
    // 비밀번호만 바꿔도 지운다.
    run_test(cx, handle);
    fill(cx, handle, &form, &[(FormField::Password, "other")]);
    assert!(!exists(cx, handle, RESULT));
}

/// 읽기 전용을 켜면 테스트 연결도 읽기 전용으로 맺는다.
#[gpui_kit::test]
fn read_only_test_applies_access(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let form = new_form(cx, handle, &view, "pw");
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| form.set_read_only(true, window, cx));
    })
    .unwrap();

    run_test(cx, handle);

    assert_eq!(
        *state.connect_accesses.lock().unwrap(),
        [AccessMode::ReadOnly]
    );
}

/// 새 연결 대화상자를 열고 비밀번호를 연결할 때 묻게 한다.
fn asking_form(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> Entity<ConnectionForm> {
    let form = new_form(cx, handle, view, "");
    save_password(cx, handle, &form, false);
    form
}

fn save_password(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    form: &Entity<ConnectionForm>,
    on: bool,
) {
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| form.set_save_password(on, window, cx));
    })
    .unwrap();
}

fn fill_asked(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    form: &Entity<ConnectionForm>,
    kind: SecretKind,
    secret: &str,
) {
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| form.fill_asked(kind, secret, window, cx));
    })
    .unwrap();
}

/// 연결할 때 묻는 비밀번호는 칸을 열어 받는다. 칸만 연 누름은 서버에 가지 않는다(로그인 실패를 남기지 않는다, #124).
#[gpui_kit::test]
fn asked_password_is_taken_in_dialog(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = open_main_view(cx);
    let form = asking_form(cx, handle, &view);
    assert!(!exists(cx, handle, ASKED));

    click(cx, handle, "conn-form-test");
    settle(cx, |cx| exists(cx, handle, ASKED));

    assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    assert!(!exists(cx, handle, RESULT));

    fill_asked(cx, handle, &form, SecretKind::Password, "only for test");
    assert_eq!(run_test(cx, handle), "연결했습니다");
    assert_eq!(last_password(&state).as_deref(), Some("only for test"));

    // 저장해도 그 값은 어디에도 남지 않는다.
    click(cx, handle, "conn-form-save");
    super::wait_saved(cx, &view);
    let saved = profiles(cx, &view);
    assert_eq!(saved.len(), 1);
    assert_eq!(fx.password(saved[0].id), None);
    assert!(!fx.file().contains("only for test"), "{}", fx.file());
}

/// 비워 두고 다시 누르면 빈 비밀번호로 시도한다. 비밀번호가 없는 서버도 테스트할 수 있다.
#[gpui_kit::test]
fn empty_asked_password_is_tried(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    asking_form(cx, handle, &view);
    click(cx, handle, "conn-form-test");
    settle(cx, |cx| exists(cx, handle, ASKED));

    run_test(cx, handle);

    assert_eq!(state.connects.load(Ordering::SeqCst), 1);
    assert_eq!(last_password(&state).as_deref(), Some(""));
}

/// 칸이 열리면 바로 칠 수 있고, Enter는 테스트를 돌린다. 연결을 저장하지 않는다.
#[gpui_kit::test]
fn enter_in_asked_password_runs_the_test(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let form = asking_form(cx, handle, &view);
    click(cx, handle, "conn-form-test");
    settle(cx, |cx| exists(cx, handle, ASKED));
    fill_asked(cx, handle, &form, SecretKind::Password, "typed pw 2");

    press(cx, handle, "enter");
    settle(cx, |cx| exists(cx, handle, RESULT));

    assert_eq!(last_password(&state).as_deref(), Some("typed pw 2"));
    assert!(exists(cx, handle, "conn-form-save"));
    assert_eq!(profiles(cx, &view).len(), 0);
}

/// 실패 글에 친 비밀번호가 없고, 비밀번호를 고치면 결과를 지운다.
#[gpui_kit::test]
fn asked_password_stays_out_of_the_result(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    let form = asking_form(cx, handle, &view);
    click(cx, handle, "conn-form-test");
    settle(cx, |cx| exists(cx, handle, ASKED));
    fill_asked(cx, handle, &form, SecretKind::Password, "wrong-s3cr3t");

    let text = run_test(cx, handle);

    assert!(text.contains("password authentication failed"), "{text}");
    assert!(!text.contains("s3cr3t"), "{text}");
    fill_asked(cx, handle, &form, SecretKind::Password, "other");
    assert!(!exists(cx, handle, RESULT));
}

/// 키체인에 두기로 바꾸면 칸이 사라지고 폼의 비밀번호 칸을 쓴다.
#[gpui_kit::test]
fn saving_password_closes_the_asked_field(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let form = asking_form(cx, handle, &view);
    click(cx, handle, "conn-form-test");
    settle(cx, |cx| exists(cx, handle, ASKED));
    fill_asked(cx, handle, &form, SecretKind::Password, "only for test");

    save_password(cx, handle, &form, true);
    assert!(!exists(cx, handle, ASKED));
    fill(cx, handle, &form, &[(FormField::Password, "to be saved")]);
    run_test(cx, handle);

    assert_eq!(last_password(&state).as_deref(), Some("to be saved"));
    // 다시 묻기로 바꾸면 앞서 친 값은 없다.
    save_password(cx, handle, &form, false);
    click(cx, handle, "conn-form-test");
    settle(cx, |cx| exists(cx, handle, ASKED));
    assert_eq!(state.connects.load(Ordering::SeqCst), 1);
}

/// SSH 비밀번호도 묻기로 두면 칸을 함께 연다. 터널을 끄면 그 칸만 사라진다.
#[gpui_kit::test]
fn asked_ssh_password_gets_its_own_field(cx: &mut TestAppContext) {
    let (handle, view, state, fx) = open_main_view(cx);
    let form = asking_form(cx, handle, &view);
    fill_bastion(cx, handle, &form, "");
    cx.update_window(handle, |_, window, cx| {
        let server = form.read(cx).ssh_form().read(cx).server().clone();
        server.update(cx, |server, cx| server.set_save_secret(false, window, cx));
    })
    .unwrap();

    click(cx, handle, "conn-form-test");
    settle(cx, |cx| exists(cx, handle, ASKED));
    assert!(exists(cx, handle, ASKED_SSH));
    assert_eq!(fx.tunnels.log().len(), 0);
    fill_asked(cx, handle, &form, SecretKind::Password, "db pw");
    fill_asked(cx, handle, &form, SecretKind::SshPassword, "ssh pw");

    assert_eq!(run_test(cx, handle), "연결했습니다");
    assert_eq!(last_password(&state).as_deref(), Some("db pw"));

    click(cx, handle, "conn-form-ssh-enabled");
    assert!(exists(cx, handle, ASKED));
    assert!(!exists(cx, handle, ASKED_SSH));
}
