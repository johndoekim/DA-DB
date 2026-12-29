//! 연결 대화상자의 SSH 탭.

use dadb_config::{ConnectionId, PasswordStorage, SecretKind, SshAuthKind, SshAuthProfile};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};

use super::{
    Fixture, abs, add_connection, click, disabled, exists, fill, open_form, open_main_view,
    open_three, profiles, select, set_driver, settle, shown, wait_ready, wait_saved,
};
use crate::connection_dialog::{ConnectionForm, FormField};
use crate::main_view::MainView;

/// 대화상자의 탭을 누른다. 0은 "연결", 1은 "SSH 터널"이다.
pub(super) fn click_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("conn-form-tabs").click(index, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn tabs_shown(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    let bar = ElementId::from("conn-form-tabs");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window
            .find_all(0usize)
            .iter()
            .any(|tab| tab.path().contains(&bar))
    })
    .unwrap()
}

pub(super) fn set_auth(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    form: &Entity<ConnectionForm>,
    kind: SshAuthKind,
) {
    cx.update_window(handle, |_, window, cx| {
        let server = form.read(cx).ssh_form().read(cx).server().clone();
        server.update(cx, |server, cx| server.set_auth(kind, window, cx));
    })
    .unwrap();
}

/// SSH 탭을 열어 터널을 켜고 배스천을 채운다.
pub(super) fn fill_bastion(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    form: &Entity<ConnectionForm>,
    secret: &str,
) {
    click_tab(cx, handle, 1);
    click(cx, handle, "conn-form-ssh-enabled");
    fill(
        cx,
        handle,
        form,
        &[
            (FormField::SshHost, "bastion.example.com"),
            (FormField::SshPort, "2222"),
            (FormField::SshUser, "dev"),
            (FormField::SshPassword, secret),
        ],
    );
}

/// 키 방식의 터널 연결을 대화상자로 저장한다.
fn add_key_connection(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> ConnectionId {
    wait_ready(cx, view);
    let form = open_form(cx, handle, view, "conn-new");
    fill(
        cx,
        handle,
        &form,
        &[
            (FormField::Name, "운영 DB"),
            (FormField::Host, "db.internal"),
            (FormField::Password, "db-pw"),
        ],
    );
    // 비밀번호 방식에서 친 값은 키 방식으로 저장하면 쓰지 않는다(#72 29-7).
    fill_bastion(cx, handle, &form, "ssh-pw");
    set_auth(cx, handle, &form, SshAuthKind::Key);
    fill(
        cx,
        handle,
        &form,
        &[
            (FormField::SshKeyFile, &abs("id_ed25519")),
            (FormField::SshPassphrase, "key-pass"),
        ],
    );
    click(cx, handle, "conn-form-save");
    wait_saved(cx, view);
    profiles(cx, view)[0].id
}

pub(super) fn secret(fx: &Fixture, id: ConnectionId, kind: SecretKind) -> Option<String> {
    fx.keychain
        .get_secret(id, kind)
        .unwrap()
        .map(|secret| secret.expose().to_owned())
}

#[gpui_kit::test]
fn tabs_are_shown_for_network_only(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_three(cx);
    wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");
    assert!(tabs_shown(cx, handle));
    assert!(exists(cx, handle, "conn-form-host"));
    assert!(!exists(cx, handle, "conn-form-ssh-host"));

    click_tab(cx, handle, 1);
    assert!(exists(cx, handle, "conn-form-ssh-host"));
    assert!(!exists(cx, handle, "conn-form-host"));
    // 이름과 DB는 탭과 상관없이 보인다.
    assert!(exists(cx, handle, "conn-form-name"));

    // 파일 DB는 터널이 없다.
    set_driver(cx, handle, &form, 2);
    settle(cx, |cx| exists(cx, handle, "conn-form-path"));
    assert!(!tabs_shown(cx, handle));
    assert!(!exists(cx, handle, "conn-form-ssh-host"));
}

#[gpui_kit::test]
fn ssh_fields_follow_checkbox_and_auth(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = open_main_view(cx);
    wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");
    click_tab(cx, handle, 1);
    let enabled =
        |cx: &mut TestAppContext, field| cx.update(|cx| form.read(cx).field_enabled(field, cx));
    for field in [FormField::SshHost, FormField::SshPassword] {
        assert!(!enabled(cx, field), "{field:?}");
    }

    click(cx, handle, "conn-form-ssh-enabled");
    for field in [
        FormField::SshHost,
        FormField::SshPort,
        FormField::SshUser,
        FormField::SshPassword,
    ] {
        assert!(enabled(cx, field), "{field:?}");
    }
    assert!(!exists(cx, handle, "conn-form-ssh-key-file"));

    set_auth(cx, handle, &form, SshAuthKind::Key);
    assert!(exists(cx, handle, "conn-form-ssh-key-file"));
    assert!(!disabled(cx, handle, "conn-form-ssh-key-browse"));
    // 지금 방식의 칸만 보인다.
    assert!(exists(cx, handle, "conn-form-ssh-passphrase"));
    assert!(!exists(cx, handle, "conn-form-ssh-password"));
    assert!(enabled(cx, FormField::SshPassphrase));

    // 키체인에 두지 않으면 연결할 때 묻는다.
    click(cx, handle, "conn-form-ssh-save-secret");
    assert!(!enabled(cx, FormField::SshPassphrase));
    assert!(!enabled(cx, FormField::SshPassword));
}

/// SSH 비밀번호와 키 암호는 칸이 따로다(#72 29-7). 방식을 오가도 각 칸의 값이 남고, 저장은 지금 방식의 칸만 쓴다.
#[gpui_kit::test]
fn ssh_secrets_keep_separate_fields(cx: &mut TestAppContext) {
    let (handle, view, _, fx) = open_main_view(cx);
    wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");
    fill(
        cx,
        handle,
        &form,
        &[(FormField::Name, "터널 DB"), (FormField::Password, "db-pw")],
    );
    fill_bastion(cx, handle, &form, "pw");
    set_auth(cx, handle, &form, SshAuthKind::Key);
    fill(
        cx,
        handle,
        &form,
        &[
            (FormField::SshKeyFile, &abs("id_ed25519")),
            (FormField::SshPassphrase, "pp"),
        ],
    );
    set_auth(cx, handle, &form, SshAuthKind::Password);

    let text = |cx: &mut TestAppContext, field| cx.update(|cx| form.read(cx).field_text(field, cx));
    assert_eq!(text(cx, FormField::SshPassword), "pw");
    assert_eq!(text(cx, FormField::SshPassphrase), "pp");
    assert!(exists(cx, handle, "conn-form-ssh-password"));
    assert!(!exists(cx, handle, "conn-form-ssh-passphrase"));

    set_auth(cx, handle, &form, SshAuthKind::Key);
    click(cx, handle, "conn-form-save");
    wait_saved(cx, &view);

    let id = profiles(cx, &view)[0].id;
    assert_eq!(
        secret(&fx, id, SecretKind::SshPassphrase).as_deref(),
        Some("pp")
    );
    assert_eq!(secret(&fx, id, SecretKind::SshPassword), None);
}

#[gpui_kit::test]
fn saving_ssh_connection_writes_file_and_keychain(cx: &mut TestAppContext) {
    let (handle, view, _, fx) = open_main_view(cx);

    let id = add_key_connection(cx, handle, &view);

    let profile = profiles(cx, &view).remove(0);
    let ssh = profile.ssh().expect("SSH 설정이 있어야 한다");
    assert_eq!(
        (
            ssh.server.host.as_str(),
            ssh.server.port,
            ssh.server.user.as_str()
        ),
        ("bastion.example.com", 2222, "dev")
    );
    assert_eq!(
        ssh.server.auth,
        SshAuthProfile::KeyFile {
            path: abs("id_ed25519").into()
        }
    );
    assert_eq!(ssh.server.secret, PasswordStorage::Keychain);
    let file = fx.file();
    assert!(file.contains("[connections.ssh]"), "{file}");
    for leaked in ["key-pass", "db-pw", "ssh-pw"] {
        assert!(!file.contains(leaked), "{file}");
    }
    assert_eq!(
        secret(&fx, id, SecretKind::SshPassphrase).as_deref(),
        Some("key-pass")
    );
    assert_eq!(secret(&fx, id, SecretKind::SshPassword), None);
    assert_eq!(
        secret(&fx, id, SecretKind::Password).as_deref(),
        Some("db-pw")
    );
}

/// 다른 탭의 칸이 틀리면 그 탭을 열어 보인다.
#[gpui_kit::test]
fn error_in_hidden_tab_switches_to_it(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = open_main_view(cx);
    wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");
    fill_bastion(cx, handle, &form, "pw");
    fill(cx, handle, &form, &[(FormField::SshUser, " ")]);
    click_tab(cx, handle, 0);

    click(cx, handle, "conn-form-save");
    assert_eq!(
        shown(cx, handle, "conn-form-error").as_deref(),
        Some("SSH 사용자를 입력하세요")
    );
    assert!(exists(cx, handle, "conn-form-ssh-user"));

    fill(
        cx,
        handle,
        &form,
        &[(FormField::SshUser, "dev"), (FormField::Port, "0")],
    );
    click(cx, handle, "conn-form-save");
    assert_eq!(
        shown(cx, handle, "conn-form-error").as_deref(),
        Some("포트는 1~65535 사이의 숫자로 입력하세요")
    );
    assert!(exists(cx, handle, "conn-form-port"));
}

#[gpui_kit::test]
fn turning_off_tunnel_removes_ssh(cx: &mut TestAppContext) {
    let (handle, view, _, fx) = open_main_view(cx);
    let id = add_key_connection(cx, handle, &view);
    select(cx, handle, 0);
    open_form(cx, handle, &view, "conn-edit");
    click_tab(cx, handle, 1);

    click(cx, handle, "conn-form-ssh-enabled");
    click(cx, handle, "conn-form-save");
    wait_saved(cx, &view);

    assert_eq!(profiles(cx, &view)[0].ssh(), None);
    assert!(!fx.file().contains("ssh"), "{}", fx.file());
    assert_eq!(secret(&fx, id, SecretKind::SshPassphrase), None);
    assert!(secret(&fx, id, SecretKind::Password).is_some());
}

/// 터널을 껐다 켜거나 방식을 바꿨다 돌려도 친 값은 대화상자를 닫을 때까지 남는다.
#[gpui_kit::test]
fn typed_ssh_values_survive_toggle(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = open_main_view(cx);
    wait_ready(cx, &view);
    let form = open_form(cx, handle, &view, "conn-new");
    fill_bastion(cx, handle, &form, "pw");
    set_auth(cx, handle, &form, SshAuthKind::Key);
    fill(cx, handle, &form, &[(FormField::SshKeyFile, "id_rsa")]);

    click(cx, handle, "conn-form-ssh-enabled");
    set_auth(cx, handle, &form, SshAuthKind::Password);
    click_tab(cx, handle, 0);
    click_tab(cx, handle, 1);
    click(cx, handle, "conn-form-ssh-enabled");
    set_auth(cx, handle, &form, SshAuthKind::Key);

    let text = |cx: &mut TestAppContext, field| cx.update(|cx| form.read(cx).field_text(field, cx));
    assert_eq!(text(cx, FormField::SshHost), "bastion.example.com");
    assert_eq!(text(cx, FormField::SshKeyFile), "id_rsa");
}

#[gpui_kit::test]
fn editing_ssh_keeps_secret_when_left_blank(cx: &mut TestAppContext) {
    let (handle, view, _, fx) = open_main_view(cx);
    let id = add_key_connection(cx, handle, &view);
    select(cx, handle, 0);
    let form = open_form(cx, handle, &view, "conn-edit");
    click_tab(cx, handle, 1);
    let text = |cx: &mut TestAppContext, field| cx.update(|cx| form.read(cx).field_text(field, cx));
    assert_eq!(text(cx, FormField::SshHost), "bastion.example.com");
    assert_eq!(text(cx, FormField::SshPort), "2222");
    assert_eq!(text(cx, FormField::SshKeyFile), abs("id_ed25519"));
    assert_eq!(
        text(cx, FormField::SshPassphrase),
        "",
        "비밀값은 읽지 않는다"
    );
    let hint = cx.update(|cx| {
        let server = form.read(cx).ssh_form().read(cx).server();
        server.read(cx).secret_placeholder(cx)
    });
    assert_eq!(hint, "비워 두면 바꾸지 않습니다");

    fill(cx, handle, &form, &[(FormField::SshUser, "ops")]);
    click(cx, handle, "conn-form-save");
    wait_saved(cx, &view);

    assert_eq!(profiles(cx, &view)[0].ssh().unwrap().server.user, "ops");
    assert_eq!(
        secret(&fx, id, SecretKind::SshPassphrase).as_deref(),
        Some("key-pass")
    );
}

#[gpui_kit::test]
fn connection_row_shows_ssh(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = open_main_view(cx);
    add_key_connection(cx, handle, &view);
    add_connection(cx, handle, &view, "바로", "pw");

    let target = |cx: &mut TestAppContext, index: usize| {
        shown(cx, handle, ("conn-target", index)).unwrap_or_default()
    };
    assert_eq!(
        target(cx, 0),
        "SSH · 가짜 DB · postgres@db.internal:5432/postgres"
    );
    assert_eq!(target(cx, 1), "가짜 DB · postgres@localhost:5432/postgres");
}
