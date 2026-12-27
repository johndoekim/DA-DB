//! SSH 탭의 SSH 에이전트와 점프 서버(#183): 목록과 창, 저장하는 것, 터널을 여는 쪽이 받는 것.

use dadb_config::{ConnectionId, SecretKind, SshAuthKind};
use dadb_core::{HostKey, SshAuth, SshConfig, SshFailure};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::duplicate::MENU_DUPLICATE;
use super::ssh_form::{click_tab, fill_bastion, secret, set_auth};
use super::tasks::{fill as type_into, has_dialog};
use super::{
    Fixture, abs, answer_prompt, click, disabled, exists, fill, menu_item, open_form,
    open_main_view, press, profiles, select, settle, shown, wait_connected, wait_prompt,
    wait_ready, wait_saved, wait_shown,
};
use crate::connection_dialog::{ConnectionForm, FormField};
use crate::fake_tunnel::fake_host_key;
use crate::main_view::MainView;

const ADD: &str = "conn-jumps-add";
const EDIT: &str = "conn-jumps-edit";
const UP: &str = "conn-jumps-up";
const DOWN: &str = "conn-jumps-down";
const REMOVE: &str = "conn-jumps-remove";
const APPLY: &str = "conn-jump-apply";
const HOST: &str = "conn-jump-host";
const PASSWORD: &str = "conn-jump-password";
const SAVE_SECRET: &str = "conn-jump-save-secret";
const SAVE: &str = "conn-form-save";
/// SSH 탭의 자리.
const TAB: usize = 1;

struct Screen {
    handle: AnyWindowHandle,
    view: Entity<MainView>,
    fixture: Fixture,
}

impl Screen {
    fn open(cx: &mut TestAppContext) -> Self {
        let (handle, view, _, fixture) = open_main_view(cx);
        wait_ready(cx, &view);
        Self {
            handle,
            view,
            fixture,
        }
    }

    /// 새 연결 창을 열어 SSH 서버까지 채운다.
    fn new_connection(&self, cx: &mut TestAppContext) -> Entity<ConnectionForm> {
        let form = open_form(cx, self.handle, &self.view, "conn-new");
        fill(
            cx,
            self.handle,
            &form,
            &[(FormField::Name, "안쪽 DB"), (FormField::Password, "db-pw")],
        );
        fill_bastion(cx, self.handle, &form, "ssh-pw");
        form
    }

    /// 첫 연결의 편집 창을 SSH 탭으로 연다.
    fn edit(&self, cx: &mut TestAppContext) {
        select(cx, self.handle, 0);
        open_form(cx, self.handle, &self.view, "conn-edit");
        click_tab(cx, self.handle, TAB);
    }

    /// 비밀번호로 로그인하는 점프 서버를 추가한다.
    fn add(&self, cx: &mut TestAppContext, host: &str, password: &str) {
        self.click(cx, ADD);
        self.type_into(cx, HOST, host);
        self.type_into(cx, "conn-jump-user", "ops");
        if !password.is_empty() {
            self.type_into(cx, PASSWORD, password);
        }
        self.apply(cx);
    }

    /// 창의 값을 놓고 목록으로 돌아온다.
    fn apply(&self, cx: &mut TestAppContext) {
        self.click(cx, APPLY);
        settle(cx, |cx| !exists(cx, self.handle, APPLY));
    }

    fn pick(&self, cx: &mut TestAppContext, index: usize) {
        click(cx, self.handle, ("conn-jump-item", index));
    }

    fn click(&self, cx: &mut TestAppContext, id: &'static str) {
        click(cx, self.handle, id);
    }

    fn type_into(&self, cx: &mut TestAppContext, id: &'static str, text: &str) {
        type_into(cx, self.handle, id, text);
    }

    /// 목록에 보이는 서버. 거치는 순서다.
    fn listed(&self, cx: &mut TestAppContext) -> Vec<String> {
        (0..dadb_config::MAX_JUMPS)
            .map_while(|ix| shown(cx, self.handle, ("conn-jump-place", ix)))
            .collect()
    }

    fn save(&self, cx: &mut TestAppContext) -> ConnectionId {
        self.click(cx, SAVE);
        wait_saved(cx, &self.view);
        profiles(cx, &self.view)[0].id
    }

    /// 키체인에 있는 점프 서버의 비밀번호. 번호와 함께 놓는다.
    fn jump_passwords(&self, id: ConnectionId) -> Vec<(u8, String)> {
        SecretKind::ALL
            .into_iter()
            .filter_map(|kind| match kind {
                SecretKind::JumpPassword(slot) => {
                    Some((slot.number(), secret(&self.fixture, id, kind)?))
                }
                _ => None,
            })
            .collect()
    }

    fn connect(&self, cx: &mut TestAppContext) {
        select(cx, self.handle, 0);
        self.click(cx, "conn-connect");
    }

    /// 터널을 여는 쪽이 받은 설정.
    fn received(&self) -> Vec<SshConfig> {
        std::mem::take(&mut *self.fixture.tunnels.configs.lock().unwrap())
    }
}

/// 서버마다 주소와 비밀번호. 거치는 순서이고 마지막이 SSH 서버다.
fn route(config: &SshConfig) -> Vec<String> {
    config
        .jumps
        .iter()
        .chain([&config.server])
        .map(|server| {
            let secret = match &server.auth {
                SshAuth::Password(password) => password.expose(),
                SshAuth::KeyFile { .. } => "(키)",
                SshAuth::Agent => "(에이전트)",
            };
            format!("{}:{} {secret}", server.host, server.port)
        })
        .collect()
}

fn pairs(expected: &[(u8, &str)]) -> Vec<(u8, String)> {
    expected
        .iter()
        .map(|(slot, password)| (*slot, (*password).to_owned()))
        .collect()
}

/// 에이전트로 로그인하면 비밀값 칸이 없고, 전에 저장한 비밀번호는 키체인에서 지운다.
#[gpui_kit::test]
fn the_agent_needs_no_secret(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    let id = screen.save(cx);
    let password = |screen: &Screen| secret(&screen.fixture, id, SecretKind::SshPassword);
    assert_eq!(password(&screen).as_deref(), Some("ssh-pw"));

    select(cx, screen.handle, 0);
    let form = open_form(cx, screen.handle, &screen.view, "conn-edit");
    click_tab(cx, screen.handle, TAB);
    set_auth(cx, screen.handle, &form, SshAuthKind::Agent);
    for hidden in [
        "conn-form-ssh-password",
        "conn-form-ssh-passphrase",
        "conn-form-ssh-save-secret",
        "conn-form-ssh-key-file",
    ] {
        assert!(!exists(cx, screen.handle, hidden), "{hidden}");
    }
    assert!(exists(cx, screen.handle, "conn-form-ssh-agent-help"));
    screen.save(cx);

    let file = screen.fixture.file();
    assert!(file.contains("auth = \"agent\""), "{file}");
    assert_eq!(password(&screen), None);
    screen.connect(cx);
    wait_connected(cx, &screen.view);
    let [config] = &screen.received()[..] else {
        panic!("터널을 한 번 연다");
    };
    assert_eq!(route(config), ["bastion.example.com:2222 (에이전트)"]);
}

/// 추가한 점프 서버를 거치는 순서대로 저장하고, 비밀번호는 키체인에만 두며, 연결하면 그대로 간다.
#[gpui_kit::test]
fn added_servers_are_saved_and_used_in_order(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    assert!(!exists(cx, screen.handle, EDIT), "고칠 것이 없다");
    screen.add(cx, "outer.example.com", "outer-pw");
    screen.add(cx, "inner.example.com", "inner-pw");
    assert_eq!(
        screen.listed(cx),
        ["ops@outer.example.com:22", "ops@inner.example.com:22"]
    );
    let id = screen.save(cx);

    let file = screen.fixture.file();
    assert_eq!(file.matches("[[connections.ssh.jumps]]").count(), 2);
    for leaked in ["outer-pw", "inner-pw", "ssh-pw"] {
        assert!(!file.contains(leaked), "{file}");
    }
    assert_eq!(
        screen.jump_passwords(id),
        pairs(&[(1, "outer-pw"), (2, "inner-pw")])
    );
    screen.connect(cx);
    wait_connected(cx, &screen.view);
    assert_eq!(
        route(&screen.received()[0]),
        [
            "outer.example.com:22 outer-pw",
            "inner.example.com:22 inner-pw",
            "bastion.example.com:2222 ssh-pw"
        ]
    );
}

/// 순서를 바꾸고, 하나를 고치고, 하나를 지워도 비밀번호는 제 서버를 따라간다.
#[gpui_kit::test]
fn passwords_follow_their_server(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    for host in ["a", "b", "c"] {
        screen.add(cx, host, &format!("{host}-pw"));
    }
    let id = screen.save(cx);

    screen.edit(cx);
    assert!(disabled(cx, screen.handle, EDIT), "고른 줄이 없다");
    screen.pick(cx, 2);
    assert!(disabled(cx, screen.handle, DOWN), "이미 끝이다");
    screen.click(cx, UP);
    screen.click(cx, UP);
    assert!(disabled(cx, screen.handle, UP));
    assert_eq!(screen.listed(cx), ["ops@c:22", "ops@a:22", "ops@b:22"]);

    // 비워 두면 저장된 비밀번호가 남는다.
    screen.click(cx, EDIT);
    screen.type_into(cx, "conn-jump-port", "2200");
    screen.apply(cx);
    screen.pick(cx, 1);
    screen.click(cx, REMOVE);
    assert_eq!(screen.listed(cx), ["ops@c:2200", "ops@b:22"]);
    screen.save(cx);

    assert_eq!(
        screen.jump_passwords(id),
        pairs(&[(2, "b-pw"), (3, "c-pw")])
    );
    screen.connect(cx);
    wait_connected(cx, &screen.view);
    assert_eq!(
        route(&screen.received()[0]),
        [
            "c:2200 c-pw",
            "b:22 b-pw",
            "bastion.example.com:2222 ssh-pw"
        ]
    );
}

/// 지운 자리에 새로 추가한 서버는 옛 서버의 비밀번호를 받지 않는다. 비워 둔 채 저장해도 그렇다.
#[gpui_kit::test]
fn a_new_server_does_not_get_the_old_password(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    screen.add(cx, "old.example.com", "old-pw");
    let id = screen.save(cx);

    screen.edit(cx);
    screen.pick(cx, 0);
    screen.click(cx, REMOVE);
    assert!(!exists(cx, screen.handle, REMOVE), "남은 것이 없다");
    screen.add(cx, "new.example.com", "");
    screen.save(cx);

    assert_eq!(screen.jump_passwords(id), pairs(&[(1, "")]));
    screen.connect(cx);
    wait_connected(cx, &screen.view);
    assert_eq!(route(&screen.received()[0])[0], "new.example.com:22 ");
}

/// 저장하기 전에 창을 다시 열면 친 값이 남아 있다.
#[gpui_kit::test]
fn typed_password_survives_reopening(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    screen.add(cx, "jump.example.com", "jump-pw");
    screen.click(cx, EDIT);
    screen.type_into(cx, HOST, "jump2.example.com");
    screen.apply(cx);
    let id = screen.save(cx);

    assert_eq!(screen.jump_passwords(id), pairs(&[(1, "jump-pw")]));
    assert!(screen.fixture.file().contains("jump2.example.com"));
}

/// 틀린 칸은 창에서 알리고 목록에 넣지 않는다. Esc는 점프 서버 창만 닫는다.
#[gpui_kit::test]
fn a_wrong_field_keeps_the_window(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    screen.click(cx, ADD);
    screen.type_into(cx, HOST, "dev@jump.example.com");
    screen.click(cx, APPLY);
    assert_eq!(
        shown(cx, screen.handle, "conn-jump-error").as_deref(),
        Some("SSH 호스트에는 주소만 입력하세요(사용자와 '://' 없이)")
    );

    press(cx, screen.handle, "escape");
    settle(cx, |cx| !exists(cx, screen.handle, APPLY));
    assert!(has_dialog(cx, screen.handle));
    assert_eq!(screen.listed(cx), [""; 0]);
}

/// 다섯이면 더 추가할 수 없다. 터널을 끄면 목록도 고칠 수 없다.
#[gpui_kit::test]
fn five_servers_are_the_most(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    for host in ["a", "b", "c", "d"] {
        screen.add(cx, host, "pw");
    }
    assert!(!disabled(cx, screen.handle, ADD));
    screen.add(cx, "e", "pw");
    assert!(disabled(cx, screen.handle, ADD));
    assert_eq!(
        shown(cx, screen.handle, "conn-jumps-help").as_deref(),
        Some("점프 서버는 5개까지 추가할 수 있습니다")
    );

    assert!(!disabled(cx, screen.handle, REMOVE));
    screen.click(cx, "conn-form-ssh-enabled");
    for id in [ADD, EDIT, UP, REMOVE] {
        assert!(disabled(cx, screen.handle, id), "{id}");
    }
}

/// 키체인에 두지 않은 비밀번호는 연결할 때 어느 서버의 것인지 보이고 묻는다.
#[gpui_kit::test]
fn an_unsaved_password_is_asked_with_its_server(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    screen.click(cx, ADD);
    screen.type_into(cx, HOST, "jump.example.com");
    screen.type_into(cx, "conn-jump-user", "ops");
    screen.click(cx, SAVE_SECRET);
    screen.apply(cx);
    let id = screen.save(cx);
    assert_eq!(screen.jump_passwords(id), []);

    screen.connect(cx);
    wait_prompt(cx, screen.handle);
    assert!(exists(
        cx,
        screen.handle,
        ("conn-prompt-jump-password", 1usize)
    ));
    assert_eq!(
        shown(cx, screen.handle, ("conn-secret-place", 1usize)).as_deref(),
        Some("jump.example.com:22")
    );
    assert!(!exists(cx, screen.handle, "conn-prompt-ssh-password"));
    answer_prompt(cx, screen.handle, &screen.view, "asked-pw");
    wait_connected(cx, &screen.view);
    assert_eq!(
        route(&screen.received()[0])[0],
        "jump.example.com:22 asked-pw"
    );
}

/// 연결 테스트는 저장하기 전의 점프 서버와 친 비밀번호로 연결해 본다.
#[gpui_kit::test]
fn the_test_uses_typed_servers(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    screen.add(cx, "jump.example.com", "jump-pw");
    screen.click(cx, "conn-form-test");
    wait_shown(cx, screen.handle, "conn-form-test-result");
    assert_eq!(
        route(&screen.received()[0]),
        [
            "jump.example.com:22 jump-pw",
            "bastion.example.com:2222 ssh-pw"
        ]
    );

    // 비밀번호만 바꿔도 앞의 결과는 지금 입력의 것이 아니다.
    screen.click(cx, EDIT);
    screen.type_into(cx, PASSWORD, "other");
    screen.apply(cx);
    assert!(!exists(cx, screen.handle, "conn-form-test-result"));
}

/// 처음 보는 서버가 둘이면 거치는 순서대로 하나씩 묻고, 비밀번호는 다시 묻지 않는다.
#[gpui_kit::test]
fn unknown_servers_are_trusted_one_by_one(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    screen.add(cx, "jump.example.com", "jump-pw");
    screen.save(cx);
    let jump = HostKey {
        host: "jump.example.com".into(),
        port: 22,
        ..fake_host_key()
    };
    for key in [jump, fake_host_key()] {
        let failure = SshFailure::UnknownHostKey(Box::new(key));
        screen.fixture.tunnels.fail_with(failure);
    }

    screen.connect(cx);
    for server in ["jump.example.com:22", "bastion.example.com:2222"] {
        settle(cx, |cx| {
            shown(cx, screen.handle, "host-key-server").is_some_and(|text| text.contains(server))
        });
        click(cx, screen.handle, "host-key-trust");
    }
    wait_connected(cx, &screen.view);

    let received = screen.received();
    assert_eq!(received.len(), 3);
    assert_eq!(
        route(&received[2]),
        [
            "jump.example.com:22 jump-pw",
            "bastion.example.com:2222 ssh-pw"
        ]
    );
}

/// 복제한 연결에도 점프 서버와 비밀번호가 있다.
#[gpui_kit::test]
fn a_copy_keeps_servers_and_passwords(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    screen.add(cx, "jump.example.com", "jump-pw");
    screen.save(cx);

    menu_item(cx, screen.handle, ("conn-item", 0usize), MENU_DUPLICATE);
    settle(cx, |cx| profiles(cx, &screen.view).len() == 2);
    wait_saved(cx, &screen.view);

    let copy = profiles(cx, &screen.view).remove(1);
    let hosts: Vec<_> = (copy.ssh().unwrap().jumps.iter())
        .map(|jump| jump.server.host.clone())
        .collect();
    assert_eq!(hosts, ["jump.example.com"]);
    assert_eq!(screen.jump_passwords(copy.id), pairs(&[(1, "jump-pw")]));
}

/// 인증 방식을 고르는 상자로 키 파일을 고르면 키의 경로와 암호를 받는다.
#[gpui_kit::test]
fn a_jump_server_can_use_a_key_file(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    screen.click(cx, ADD);
    screen.type_into(cx, HOST, "jump.example.com");
    screen.type_into(cx, "conn-jump-user", "ops");
    screen.click(cx, "conn-jump-auth");
    press(cx, screen.handle, "down");
    press(cx, screen.handle, "enter");
    settle(cx, |cx| exists(cx, screen.handle, "conn-jump-key-file"));
    screen.type_into(cx, "conn-jump-key-file", &abs("id_jump"));
    screen.type_into(cx, "conn-jump-passphrase", "jump-pass");
    screen.apply(cx);
    screen.save(cx);

    screen.connect(cx);
    wait_connected(cx, &screen.view);
    let config = screen.received().remove(0);
    assert!(
        matches!(
            &config.jumps[0].auth,
            SshAuth::KeyFile { path, passphrase }
                if path.display().to_string() == abs("id_jump")
                    && passphrase.expose() == "jump-pass"
        ),
        "{:?}",
        config.jumps
    );
}
