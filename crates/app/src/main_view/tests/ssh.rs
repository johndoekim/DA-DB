//! SSH 터널로 연결하는 화면 흐름: 비밀값 얻기, 호스트 키 확인, 상태.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_config::{
    ConnectionId, ConnectionProfile, ConnectionTag, KNOWN_HOSTS_FILE, NetworkProfile,
    PasswordStorage, ProfileTarget, SecretKind, SshAuthProfile, SshProfile, SshServerProfile,
    TypedPassword, TypedSecrets, secret_changes,
};
use dadb_core::{
    AccessMode, LoginMethod, SshAuth, SshFailure, TlsMode, TransactionStatus, Transport,
};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::confirm_keys::assert_keys_keep_dialog;
use super::switch::{SCRIPT_CUT_TEXT, run_script_until_second};
use super::{
    Fixture, click, connect_with, connection_status, double_click, exists, hold_io, let_settle,
    open_form, open_main_view, press, profiles, run_sql, settle, shown, status_line,
    wait_connected, wait_gone, wait_prompt, wait_ready, wait_saved, wait_shown,
};
use crate::connection_panel::{ConnectionStatus, status_text};
use crate::fake_driver::FakeState;
use crate::fake_tunnel::{FakeOpener, fake_host_key};
use crate::main_view::{HOST_KEY_BLOCKED_TEXT, MainView};
use crate::tunnel::ConnectPath;

const DB_PASSWORD: &str = "db-pw";
const SSH_SECRET: &str = "ssh-pw";

struct Setup {
    handle: AnyWindowHandle,
    view: Entity<MainView>,
    state: Arc<FakeState>,
    fx: Fixture,
}

impl Setup {
    fn opener(&self) -> &FakeOpener {
        &self.fx.tunnels
    }

    fn known_hosts(&self) -> Option<String> {
        std::fs::read_to_string(self.fx.dir.path().join(KNOWN_HOSTS_FILE)).ok()
    }
}

fn setup(cx: &mut TestAppContext) -> Setup {
    let (handle, view, state, fx) = open_main_view(cx);
    Setup {
        handle,
        view,
        state,
        fx,
    }
}

/// 터널을 쓰는 연결을 저장한다. 키체인에 두는 비밀값은 함께 쓴다.
fn save_ssh_profile(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    auth: SshAuthProfile,
    password: PasswordStorage,
    secret: PasswordStorage,
) -> ConnectionId {
    wait_ready(cx, view);
    let store = cx.update(|cx| view.read(cx).store.clone());
    let id = cx.update(|cx| store.read(cx).new_id());
    let profile = ConnectionProfile {
        id,
        name: "운영 DB".into(),
        driver: "fake".into(),
        target: ProfileTarget::Network(NetworkProfile {
            host: "db.internal".into(),
            port: 5432,
            login: LoginMethod::Password,
            user: "dev".into(),
            database: "app".into(),
            password,
            tls: TlsMode::Prefer,
            client_cert: None,
            ssh: Some(Box::new(SshProfile::direct(SshServerProfile {
                host: "bastion.example.com".into(),
                port: 2222,
                user: "dev".into(),
                auth,
                secret,
            }))),
            proxy: None,
        }),
        access: AccessMode::ReadWrite,
        tag: ConnectionTag::Untagged,
        commit: dadb_core::CommitMode::Auto,
    };
    // 인증 방식에 맞는 칸만 쓰이므로 두 칸에 같은 값을 둔다.
    let typed = TypedSecrets {
        password: TypedPassword::Typed(DB_PASSWORD),
        proxy_password: "",
        ssh_password: SSH_SECRET,
        ssh_passphrase: SSH_SECRET,
        client_key_passphrase: "",
        jumps: &[],
    };
    let secrets = secret_changes(None, &profile, &typed);
    store.update(cx, |store, cx| store.upsert(profile, secrets, cx));
    wait_saved(cx, view);
    id
}

fn save_default(cx: &mut TestAppContext, setup: &Setup) -> ConnectionId {
    save_ssh_profile(
        cx,
        &setup.view,
        SshAuthProfile::Password,
        PasswordStorage::Keychain,
        PasswordStorage::Keychain,
    )
}

fn fill_prompt(cx: &mut TestAppContext, setup: &Setup, values: &[(SecretKind, &str)]) {
    let prompt = cx.update(|cx| {
        setup
            .view
            .read(cx)
            .prompt
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade)
            .unwrap()
    });
    cx.update_window(setup.handle, |_, window, cx| {
        prompt.update(cx, |prompt, cx| {
            for (kind, value) in values {
                prompt.fill_secret(*kind, value, window, cx);
            }
        });
    })
    .unwrap();
    click(cx, setup.handle, "conn-prompt-connect");
}

fn failed_message(cx: &mut TestAppContext, setup: &Setup) -> String {
    settle(cx, |cx| {
        matches!(
            connection_status(cx, &setup.view),
            ConnectionStatus::Failed { .. }
        )
    });
    status_text(&connection_status(cx, &setup.view))
}

#[gpui_kit::test]
fn ssh_connection_reads_both_secrets_from_keychain(cx: &mut TestAppContext) {
    let setup = setup(cx);
    save_default(cx, &setup);

    double_click(cx, setup.handle, 0);
    wait_connected(cx, &setup.view);

    assert!(!exists(cx, setup.handle, "conn-prompt-connect"));
    {
        let configs = setup.opener().configs.lock().unwrap();
        assert_eq!(configs.len(), 1);
        assert_eq!(
            (configs[0].server.host.as_str(), configs[0].server.port),
            ("bastion.example.com", 2222)
        );
        assert!(
            matches!(&configs[0].server.auth, SshAuth::Password(secret) if secret.expose() == SSH_SECRET)
        );
    }
    assert_eq!(
        connection_status(cx, &setup.view),
        ConnectionStatus::Connected {
            name: "운영 DB".into(),
            transport: Transport::Tls,
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
            path: ConnectPath::Ssh,
            transaction: TransactionStatus::Idle,
            commit: dadb_core::CommitMode::Auto,
        }
    );
    // 트리 연결은 자기 길로 간다.
    settle(cx, |_| {
        setup
            .opener()
            .log()
            .contains(&"tree main db.internal:5432".to_owned())
    });
    assert_eq!(
        setup.opener().log(),
        [
            "open",
            "editor main db.internal:5432",
            "ready",
            "tree main db.internal:5432"
        ]
    );
}

#[gpui_kit::test]
fn missing_secrets_are_asked_together(cx: &mut TestAppContext) {
    let setup = setup(cx);
    // 손으로 쓴 `~` 경로는 연결할 때 사용자 폴더로 푼다(#72).
    let key = SshAuthProfile::KeyFile {
        path: "~/.ssh/id_ed25519".into(),
    };
    save_ssh_profile(
        cx,
        &setup.view,
        key,
        PasswordStorage::Ask,
        PasswordStorage::Ask,
    );

    double_click(cx, setup.handle, 0);
    wait_prompt(cx, setup.handle);
    for id in ["conn-prompt-password", "conn-prompt-ssh-passphrase"] {
        assert!(exists(cx, setup.handle, id), "{id}");
    }
    assert!(!exists(cx, setup.handle, "conn-prompt-ssh-password"));
    fill_prompt(
        cx,
        &setup,
        &[
            (SecretKind::Password, "typed-db"),
            (SecretKind::SshPassphrase, "typed-key"),
        ],
    );
    wait_connected(cx, &setup.view);

    let configs = setup.opener().configs.lock().unwrap();
    assert!(matches!(
        &configs[0].server.auth,
        SshAuth::KeyFile { path, passphrase }
            if *path == setup.fx.home().join(".ssh/id_ed25519") && passphrase.expose() == "typed-key"
    ));
}

/// DB 비밀번호는 키체인에 있고 SSH 비밀번호만 없다. 이유는 읽기에 실패했을 때만 보인다.
#[gpui_kit::test]
fn only_ssh_secret_is_asked(cx: &mut TestAppContext) {
    let setup = setup(cx);
    let id = save_default(cx, &setup);
    setup
        .fx
        .keychain
        .delete_secret(id, SecretKind::SshPassword)
        .unwrap();

    double_click(cx, setup.handle, 0);
    wait_prompt(cx, setup.handle);

    assert!(exists(cx, setup.handle, "conn-prompt-ssh-password"));
    assert!(!exists(cx, setup.handle, "conn-prompt-password"));
    assert!(!exists(cx, setup.handle, "conn-prompt-reason"));
    fill_prompt(cx, &setup, &[(SecretKind::SshPassword, "typed-ssh")]);
    wait_connected(cx, &setup.view);
    let configs = setup.opener().configs.lock().unwrap();
    assert!(
        matches!(&configs[0].server.auth, SshAuth::Password(secret) if secret.expose() == "typed-ssh")
    );
}

#[gpui_kit::test]
fn unknown_host_key_asks_then_reconnects(cx: &mut TestAppContext) {
    let setup = setup(cx);
    save_default(cx, &setup);
    setup
        .opener()
        .fail_with(SshFailure::UnknownHostKey(Box::new(fake_host_key())));

    double_click(cx, setup.handle, 0);
    wait_shown(cx, setup.handle, "host-key-trust");
    let server = shown(cx, setup.handle, "host-key-server").unwrap_or_default();
    assert!(server.contains("bastion.example.com:2222"), "{server}");
    let fingerprint = shown(cx, setup.handle, "host-key-fingerprint").unwrap_or_default();
    assert!(
        fingerprint.contains("ED25519")
            && fingerprint.contains("SHA256:8F9VQwK3dp7fwWLZK72t5hOPot34"),
        "{fingerprint}"
    );
    assert_keys_keep_dialog(cx, setup.handle, &["host-key-cancel", "host-key-trust"]);
    assert_eq!(setup.known_hosts(), None);
    assert_eq!(setup.state.connects.load(Ordering::SeqCst), 0);

    click(cx, setup.handle, "host-key-trust");
    wait_connected(cx, &setup.view);

    let saved = setup.known_hosts().unwrap_or_default();
    assert!(
        saved.starts_with("[bastion.example.com]:2222 ssh-ed25519 "),
        "{saved}"
    );
    // 비밀값을 다시 묻지 않고 같은 값으로 연결한다.
    let configs = setup.opener().configs.lock().unwrap();
    assert_eq!(configs.len(), 2);
    assert!(
        matches!(&configs[1].server.auth, SshAuth::Password(secret) if secret.expose() == SSH_SECRET)
    );
}

/// 연결하는 사이 다른 대화상자가 떴으면 그 위에 호스트 키 창을 띄우지 않고 연결을 실패로 둔다(29-5).
#[gpui_kit::test]
fn host_key_is_not_asked_over_another_dialog(cx: &mut TestAppContext) {
    let setup = setup(cx);
    save_default(cx, &setup);
    setup
        .opener()
        .fail_with(SshFailure::UnknownHostKey(Box::new(fake_host_key())));
    let release = hold_io(cx, &setup.view);
    double_click(cx, setup.handle, 0);
    let_settle(cx);
    open_form(cx, setup.handle, &setup.view, "conn-new");
    release.send(()).unwrap();

    let message = failed_message(cx, &setup);

    assert_eq!(message, format!("연결 실패: {HOST_KEY_BLOCKED_TEXT}"));
    assert!(!exists(cx, setup.handle, "host-key-trust"));
    assert!(exists(cx, setup.handle, "conn-form-save"));
    assert_eq!(setup.known_hosts(), None);
}

/// 처음 보는 SSH 서버를 믿으면 연결을 다시 시작한다. 그래도 연결을 바꾸며 남긴 알림(여러 문장 실행이 멈춘
/// 곳)은 남는다. 사용자에게는 연결 한 번이다.
#[gpui_kit::test]
fn trusting_host_key_keeps_switch_notice(cx: &mut TestAppContext) {
    let setup = setup(cx);
    connect_with(cx, setup.handle, &setup.view, &setup.state, "pw");
    save_default(cx, &setup);
    run_script_until_second(cx, setup.handle, &setup.view, &setup.state);
    setup
        .opener()
        .fail_with(SshFailure::UnknownHostKey(Box::new(fake_host_key())));

    double_click(cx, setup.handle, 1);
    wait_shown(cx, setup.handle, "host-key-trust");
    assert_eq!(
        shown(cx, setup.handle, "result-notice").as_deref(),
        Some(SCRIPT_CUT_TEXT)
    );
    click(cx, setup.handle, "host-key-trust");
    wait_connected(cx, &setup.view);

    assert_eq!(
        shown(cx, setup.handle, "result-notice").as_deref(),
        Some(SCRIPT_CUT_TEXT)
    );
}

#[gpui_kit::test]
fn cancelling_host_key_saves_nothing(cx: &mut TestAppContext) {
    let setup = setup(cx);
    save_default(cx, &setup);
    setup
        .opener()
        .fail_with(SshFailure::UnknownHostKey(Box::new(fake_host_key())));
    double_click(cx, setup.handle, 0);
    wait_shown(cx, setup.handle, "host-key-cancel");

    click(cx, setup.handle, "host-key-cancel");
    wait_gone(cx, setup.handle, "host-key-cancel");
    let_settle(cx);

    assert_eq!(setup.known_hosts(), None);
    assert_eq!(setup.opener().log(), ["open"]);
    let text = failed_message(cx, &setup);
    assert!(text.contains("처음 보는 SSH 서버"), "{text}");
}

/// 한글 조합을 확정하는 Enter나 습관처럼 누른 Enter로 믿으면 안 된다.
#[gpui_kit::test]
fn enter_does_not_trust_host_key(cx: &mut TestAppContext) {
    let setup = setup(cx);
    save_default(cx, &setup);
    setup
        .opener()
        .fail_with(SshFailure::UnknownHostKey(Box::new(fake_host_key())));
    double_click(cx, setup.handle, 0);
    wait_shown(cx, setup.handle, "host-key-trust");

    press(cx, setup.handle, "enter");
    let_settle(cx);

    assert!(exists(cx, setup.handle, "host-key-trust"));
    assert_eq!(setup.known_hosts(), None);
    assert_eq!(setup.opener().log(), ["open"]);
}

#[gpui_kit::test]
fn trust_failure_is_reported(cx: &mut TestAppContext) {
    let setup = setup(cx);
    save_default(cx, &setup);
    setup
        .opener()
        .fail_with(SshFailure::UnknownHostKey(Box::new(fake_host_key())));
    // 폴더가 있어 파일로 쓸 수 없다.
    std::fs::create_dir(setup.fx.dir.path().join(KNOWN_HOSTS_FILE)).unwrap();
    double_click(cx, setup.handle, 0);
    wait_shown(cx, setup.handle, "host-key-trust");

    click(cx, setup.handle, "host-key-trust");
    settle(cx, |cx| {
        status_text(&connection_status(cx, &setup.view)).contains("저장하지 못했습니다")
    });

    assert_eq!(
        setup.opener().log(),
        ["open"],
        "저장하지 못하면 연결하지 않는다"
    );
}

#[gpui_kit::test]
fn changed_host_key_has_no_trust_button(cx: &mut TestAppContext) {
    let setup = setup(cx);
    save_default(cx, &setup);
    setup.opener().fail_with(SshFailure::HostKeyChanged {
        key: Box::new(fake_host_key()),
        file: "app/known_hosts".into(),
        line: 3,
    });

    double_click(cx, setup.handle, 0);
    let text = failed_message(cx, &setup);

    assert!(text.contains("app/known_hosts"), "{text}");
    assert!(text.contains("3번째 줄"), "{text}");
    assert!(!exists(cx, setup.handle, "host-key-trust"));
}

/// 두 번째 로그인이 실패하면 취소할 수 없는 연결이 되므로 연결하지 않는다.
#[gpui_kit::test]
fn second_login_failure_is_shown(cx: &mut TestAppContext) {
    let setup = setup(cx);
    save_default(cx, &setup);
    *setup.opener().ready_failure.lock().unwrap() = Some(SshFailure::AuthRejected {
        accepted: vec!["publickey".into()],
    });

    double_click(cx, setup.handle, 0);
    let text = failed_message(cx, &setup);

    assert!(text.contains("publickey"), "{text}");
}

#[gpui_kit::test]
fn lost_tunnel_is_named_in_the_result(cx: &mut TestAppContext) {
    let setup = setup(cx);
    save_default(cx, &setup);
    double_click(cx, setup.handle, 0);
    wait_connected(cx, &setup.view);
    *setup.opener().lost.lock().unwrap() =
        Some("SSH 터널이 끊겼습니다: SSH 서버가 응답하지 않습니다".into());

    run_sql(cx, setup.handle, &setup.view, "fake lost");
    settle(cx, |cx| {
        connection_status(cx, &setup.view) == ConnectionStatus::Disconnected
    });

    assert_eq!(
        status_line(cx, setup.handle).as_deref(),
        Some("오류: SSH 터널이 끊겼습니다: SSH 서버가 응답하지 않습니다. 다시 연결하세요")
    );
}

#[gpui_kit::test]
fn direct_connection_does_not_open_tunnel(cx: &mut TestAppContext) {
    let setup = setup(cx);
    super::add_connection(cx, setup.handle, &setup.view, "바로", "pw");

    double_click(cx, setup.handle, 0);
    wait_connected(cx, &setup.view);

    assert_eq!(setup.opener().log(), [] as [&str; 0]);
}

#[gpui_kit::test]
fn deleting_connection_removes_every_secret(cx: &mut TestAppContext) {
    let setup = setup(cx);
    let id = save_default(cx, &setup);
    let left = |kind| setup.fx.keychain.get_secret(id, kind).unwrap().is_some();
    assert!(left(SecretKind::Password) && left(SecretKind::SshPassword));

    super::select(cx, setup.handle, 0);
    click(cx, setup.handle, "conn-delete");
    wait_shown(cx, setup.handle, "conn-delete-confirm");
    click(cx, setup.handle, "conn-delete-confirm");
    settle(cx, |cx| profiles(cx, &setup.view).is_empty());
    wait_saved(cx, &setup.view);

    for kind in SecretKind::ALL {
        assert!(!left(kind), "{kind:?}");
    }
}
