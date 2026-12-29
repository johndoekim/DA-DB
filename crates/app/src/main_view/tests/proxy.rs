//! 연결 창의 "프록시" 탭(#184)과, 그 값이 프록시를 여는 쪽까지 가는 길.

use dadb_config::{ConnectionId, PasswordStorage, SecretKind};
use dadb_core::{ProxyConfig, ProxyFailure, SshFailure};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::duplicate::MENU_DUPLICATE;
use super::ssh_form::{click_tab, fill_bastion};
use super::{
    Fixture, answer_prompt, click, disabled, exists, field_text, fill, menu_item, open_form,
    open_three, profiles, select, settle, shown, wait_connected, wait_prompt, wait_ready,
    wait_saved, wait_shown,
};
use crate::connection_dialog::{ConnectionForm, FormField};
use crate::main_view::MainView;

const ENABLED: &str = "conn-form-proxy-enabled";
const HOST: &str = "conn-form-proxy-host";
const SAVE_SECRET: &str = "conn-form-proxy-save-secret";
const ERROR: &str = "conn-form-error";
const RESULT: &str = "conn-form-test-result";
/// 프록시 탭의 자리.
const TAB: usize = 2;
const PASSWORD: &str = "proxy-pass";

struct Screen {
    handle: AnyWindowHandle,
    view: Entity<MainView>,
    fixture: Fixture,
}

impl Screen {
    fn open(cx: &mut TestAppContext) -> Self {
        let (handle, view, fixture) = open_three(cx);
        wait_ready(cx, &view);
        Self {
            handle,
            view,
            fixture,
        }
    }

    /// 새 연결 창을 열고 프록시를 켜서 채운다.
    fn new_connection(&self, cx: &mut TestAppContext) -> Entity<ConnectionForm> {
        let form = open_form(cx, self.handle, &self.view, "conn-new");
        self.fill(
            cx,
            &form,
            &[
                (FormField::Name, "프록시 DB"),
                (FormField::Host, "db.internal"),
                (FormField::User, "dev"),
                (FormField::Password, "pw"),
            ],
        );
        click_tab(cx, self.handle, TAB);
        click(cx, self.handle, ENABLED);
        self.fill(
            cx,
            &form,
            &[
                (FormField::ProxyHost, "proxy.example.com"),
                (FormField::ProxyPort, "1081"),
                (FormField::ProxyUser, "socks"),
                (FormField::ProxyPassword, PASSWORD),
            ],
        );
        form
    }

    fn fill(
        &self,
        cx: &mut TestAppContext,
        form: &Entity<ConnectionForm>,
        values: &[(FormField, &str)],
    ) {
        fill(cx, self.handle, form, values);
    }

    fn save(&self, cx: &mut TestAppContext) -> ConnectionId {
        click(cx, self.handle, "conn-form-save");
        wait_saved(cx, &self.view);
        profiles(cx, &self.view)[0].id
    }

    fn connect(&self, cx: &mut TestAppContext) {
        select(cx, self.handle, 0);
        click(cx, self.handle, "conn-connect");
    }

    fn password(&self, id: ConnectionId) -> Option<String> {
        self.fixture
            .keychain
            .get_secret(id, SecretKind::ProxyPassword)
            .unwrap()
            .map(|secret| secret.expose().to_owned())
    }

    /// 프록시를 여는 쪽이 받은 것. 주소, 포트, 계정이다.
    fn opened(&self) -> Vec<String> {
        let proxies = self.fixture.tunnels.proxies.lock().unwrap();
        proxies.iter().map(described).collect()
    }
}

fn described(proxy: &ProxyConfig) -> String {
    let login = proxy.login.as_ref().map_or_else(String::new, |login| {
        format!("{}:{}@", login.user, login.password.expose())
    });
    format!("{login}{}:{}", proxy.host, proxy.port)
}

fn expected(password: &str) -> Vec<String> {
    vec![format!("socks:{password}@proxy.example.com:1081")]
}

/// 저장하면 주소와 사용자는 파일에, 비밀번호는 키체인에 있고, 연결하면 묻지 않고 프록시로 간다.
#[gpui_kit::test]
fn a_saved_proxy_carries_the_connection(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    let id = screen.save(cx);

    let file = screen.fixture.file();
    assert!(file.contains("[connections.proxy]"), "{file}");
    assert!(!file.contains(PASSWORD), "{file}");
    assert_eq!(screen.password(id).as_deref(), Some(PASSWORD));

    screen.connect(cx);
    wait_connected(cx, &screen.view);
    assert_eq!(screen.opened(), expected(PASSWORD));
}

/// 편집에서 비밀번호를 비워 두면 저장된 값이 남는다. 사용자를 지우면 로그인하지 않고, 끄면 설정이 없어진다.
#[gpui_kit::test]
fn editing_keeps_and_turning_off_removes(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    let id = screen.save(cx);

    select(cx, screen.handle, 0);
    let form = open_form(cx, screen.handle, &screen.view, "conn-edit");
    click_tab(cx, screen.handle, TAB);
    for (field, value) in [
        (FormField::ProxyHost, "proxy.example.com"),
        (FormField::ProxyPort, "1081"),
        (FormField::ProxyUser, "socks"),
        (FormField::ProxyPassword, ""),
    ] {
        assert_eq!(field_text(cx, &form, field), value);
    }
    screen.save(cx);
    assert_eq!(screen.password(id).as_deref(), Some(PASSWORD));

    let form = open_form(cx, screen.handle, &screen.view, "conn-edit");
    click_tab(cx, screen.handle, TAB);
    screen.fill(cx, &form, &[(FormField::ProxyUser, "")]);
    screen.save(cx);
    let saved = profiles(cx, &screen.view);
    assert_eq!(saved[0].proxy().unwrap().login, None);
    assert_eq!(screen.password(id), None);

    open_form(cx, screen.handle, &screen.view, "conn-edit");
    click_tab(cx, screen.handle, TAB);
    click(cx, screen.handle, ENABLED);
    assert!(disabled(cx, screen.handle, SAVE_SECRET));
    screen.save(cx);
    assert_eq!(profiles(cx, &screen.view)[0].proxy(), None);
}

/// 키체인에 두지 않으면 키체인에는 없고 연결할 때 묻는다.
#[gpui_kit::test]
fn an_unsaved_password_is_asked_for(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    click(cx, screen.handle, SAVE_SECRET);
    let id = screen.save(cx);
    let saved = profiles(cx, &screen.view);
    let login = saved[0].proxy().unwrap().login.clone().unwrap();
    assert_eq!(login.secret, PasswordStorage::Ask);
    assert_eq!(screen.password(id), None);

    screen.connect(cx);
    wait_prompt(cx, screen.handle);
    assert!(exists(cx, screen.handle, "conn-prompt-proxy-password"));
    assert!(!exists(cx, screen.handle, "conn-prompt-password"));
    answer_prompt(cx, screen.handle, &screen.view, "typed");
    wait_connected(cx, &screen.view);
    assert_eq!(screen.opened(), expected("typed"));
}

/// `연결 테스트`는 저장하지 않은 프록시로 연결해 본다. 묻는 비밀번호는 창 안에서 받고, 로그인하지 않으면 묻지 않는다.
#[gpui_kit::test]
fn the_test_button_goes_through_the_proxy(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    let form = screen.new_connection(cx);
    click(cx, screen.handle, "conn-form-test");
    settle(cx, |cx| exists(cx, screen.handle, RESULT));
    assert_eq!(screen.opened(), expected(PASSWORD));

    screen.fill(cx, &form, &[(FormField::ProxyPassword, "other")]);
    assert!(!exists(cx, screen.handle, RESULT));

    click(cx, screen.handle, SAVE_SECRET);
    click(cx, screen.handle, "conn-form-test");
    wait_shown(cx, screen.handle, "conn-form-test-proxy-password");
    cx.update_window(screen.handle, |_, window, cx| {
        form.update(cx, |form, cx| {
            form.fill_asked(SecretKind::ProxyPassword, "asked", window, cx);
        });
    })
    .unwrap();
    click(cx, screen.handle, "conn-form-test");
    settle(cx, |cx| exists(cx, screen.handle, RESULT));
    assert_eq!(screen.opened().last(), expected("asked").last());

    screen.fill(cx, &form, &[(FormField::ProxyUser, "")]);
    assert!(!exists(cx, screen.handle, "conn-form-test-proxy-password"));
    click(cx, screen.handle, "conn-form-test");
    settle(cx, |cx| exists(cx, screen.handle, RESULT));
    assert_eq!(
        screen.opened().last().map(String::as_str),
        Some("proxy.example.com:1081")
    );
}

/// 프록시의 실패는 연결 테스트의 결과에 이유와 할 일로 보인다.
#[gpui_kit::test]
fn a_rejected_login_is_explained(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    (screen.fixture.tunnels).fail_with(SshFailure::Proxy(ProxyFailure::LoginRejected));
    click(cx, screen.handle, "conn-form-test");
    settle(cx, |cx| exists(cx, screen.handle, RESULT));
    let text = shown(cx, screen.handle, RESULT).unwrap();
    assert!(text.contains("프록시가 로그인을 거절했습니다"), "{text}");
    assert!(!text.contains(PASSWORD), "{text}");
}

/// SSH 터널과 함께 쓰면 프록시는 SSH 서버로 가는 길이 된다.
#[gpui_kit::test]
fn an_ssh_tunnel_goes_through_the_proxy(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    let form = screen.new_connection(cx);
    fill_bastion(cx, screen.handle, &form, "ssh-pass");
    screen.save(cx);
    screen.connect(cx);
    wait_connected(cx, &screen.view);

    assert_eq!(screen.opened(), [""; 0]);
    let configs = screen.fixture.tunnels.configs.lock().unwrap();
    let proxies: Vec<String> = (configs.iter())
        .map(|ssh| ssh.proxy.as_ref().map_or_else(String::new, described))
        .collect();
    assert_eq!(proxies, expected(PASSWORD));
}

/// 틀린 칸이 있으면 저장하지 않고 그 칸이 있는 탭을 연다. 프록시와 함께 쓸 수 없는 DB 호스트는 "연결" 탭의 일이다.
#[gpui_kit::test]
fn mistakes_open_their_tab(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    let form = screen.new_connection(cx);
    screen.fill(cx, &form, &[(FormField::ProxyUser, "")]);
    click_tab(cx, screen.handle, 0);
    click(cx, screen.handle, "conn-form-save");
    assert_eq!(
        shown(cx, screen.handle, ERROR).as_deref(),
        Some("프록시 사용자를 입력하세요. 로그인하지 않으려면 비밀번호를 지우세요")
    );
    assert!(exists(cx, screen.handle, HOST));

    screen.fill(
        cx,
        &form,
        &[
            (FormField::ProxyUser, "socks"),
            (FormField::Host, "/var/run/postgresql"),
        ],
    );
    click(cx, screen.handle, "conn-form-save");
    assert_eq!(
        shown(cx, screen.handle, ERROR).as_deref(),
        Some("프록시로는 소켓 경로에 연결할 수 없습니다. 호스트 이름을 입력하세요")
    );
    assert!(exists(cx, screen.handle, "conn-form-host"));
    assert!(!exists(cx, screen.handle, HOST));
}

/// 복제하면 비밀번호도 따라가고, 지우면 키체인에서 없어진다.
#[gpui_kit::test]
fn copies_carry_the_password_and_deleting_clears_it(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    let id = screen.save(cx);

    menu_item(cx, screen.handle, ("conn-item", 0usize), MENU_DUPLICATE);
    settle(cx, |cx| profiles(cx, &screen.view).len() == 2);
    wait_saved(cx, &screen.view);
    let copy = profiles(cx, &screen.view)[1].id;
    assert_eq!(screen.password(copy).as_deref(), Some(PASSWORD));

    select(cx, screen.handle, 0);
    click(cx, screen.handle, "conn-delete");
    wait_shown(cx, screen.handle, "conn-delete-confirm");
    click(cx, screen.handle, "conn-delete-confirm");
    wait_saved(cx, &screen.view);
    assert_eq!(screen.password(id), None);
    assert_eq!(screen.password(copy).as_deref(), Some(PASSWORD));
}
