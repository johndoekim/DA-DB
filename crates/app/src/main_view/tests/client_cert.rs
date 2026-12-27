//! 연결 창의 "클라이언트 인증서" 탭(#182)과, 그 값이 드라이버까지 가는 길.

use std::sync::Arc;

use dadb_config::{ConnectionId, PasswordStorage, SecretKind, TlsKind};
use dadb_core::{ClientCertSupport, HostForm, LoginMethod, NetworkDefaults, TargetForm};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::duplicate::MENU_DUPLICATE;
use super::ssh_form::click_tab;
use super::{
    Fixture, Probes, abs, answer_prompt, click, disabled, exists, field_text, fill, menu_item,
    open_form, open_with_drivers, profiles, select, set_driver, settle, shown, wait_connected,
    wait_prompt, wait_ready, wait_saved, wait_shown,
};
use crate::connection_dialog::{ConnectionForm, FormField};
use crate::fake_driver::{FakeDriver, FakeState};
use crate::main_view::MainView;

const ENABLED: &str = "conn-form-cert-enabled";
const CERT_FILE: &str = "conn-form-cert-file";
const SAVE_SECRET: &str = "conn-form-cert-save-secret";
const ERROR: &str = "conn-form-error";
/// 인증서 탭의 자리.
const TAB: usize = 3;
const PASSPHRASE: &str = "key-pass";

struct Screen {
    handle: AnyWindowHandle,
    view: Entity<MainView>,
    fixture: Fixture,
    /// 인증서를 받는 드라이버의 기록.
    state: Arc<FakeState>,
}

impl Screen {
    /// 인증서를 받는 드라이버와 받지 않는 드라이버로 창을 연다.
    fn open(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let form = |client_cert| {
            TargetForm::Network(NetworkDefaults {
                port: 5432,
                user: "dev",
                database: "",
                logins: LoginMethod::PASSWORD_ONLY,
                host: HostForm::Address,
                client_cert,
            })
        };
        let takes = FakeDriver::with_form("fake", "받음", form(ClientCertSupport::Supported));
        let state = Arc::clone(&takes.state);
        let refuses =
            FakeDriver::with_form("fake-2", "받지 않음", form(ClientCertSupport::Unsupported));
        let fixture = Fixture::new();
        let (handle, view) =
            open_with_drivers(cx, &fixture, Probes::default(), vec![takes, refuses]);
        wait_ready(cx, &view);
        Self {
            handle,
            view,
            fixture,
            state,
        }
    }

    /// 새 연결 창을 열고 인증서를 켜서 채운다.
    fn new_connection(&self, cx: &mut TestAppContext) -> Entity<ConnectionForm> {
        let form = open_form(cx, self.handle, &self.view, "conn-new");
        fill(
            cx,
            self.handle,
            &form,
            &[(FormField::Name, "인증서 DB"), (FormField::Password, "pw")],
        );
        click_tab(cx, self.handle, TAB);
        click(cx, self.handle, ENABLED);
        fill(
            cx,
            self.handle,
            &form,
            &[
                (FormField::ClientCertFile, &abs("client.crt")),
                (FormField::ClientKeyFile, &abs("client.key")),
                (FormField::ClientKeyPassphrase, PASSPHRASE),
            ],
        );
        form
    }

    fn save(&self, cx: &mut TestAppContext) -> ConnectionId {
        click(cx, self.handle, "conn-form-save");
        wait_saved(cx, &self.view);
        profiles(cx, &self.view)[0].id
    }

    fn passphrase(&self, id: ConnectionId) -> Option<String> {
        self.fixture
            .keychain
            .get_secret(id, SecretKind::ClientKeyPassphrase)
            .unwrap()
            .map(|secret| secret.expose().to_owned())
    }

    /// 드라이버가 마지막 연결 시도에 받은 인증서, 키, 키 암호.
    fn received(&self) -> Option<[String; 3]> {
        self.state.last_client_cert.lock().unwrap().clone()
    }

    fn error(&self, cx: &mut TestAppContext) -> Option<String> {
        shown(cx, self.handle, ERROR)
    }
}

fn expected(passphrase: &str) -> [String; 3] {
    [abs("client.crt"), abs("client.key"), passphrase.to_owned()]
}

/// 저장하면 경로는 파일에, 키 암호는 키체인에 있고, 연결하면 묻지 않고 드라이버에 간다.
#[gpui_kit::test]
fn a_saved_certificate_reaches_the_driver(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    let id = screen.save(cx);

    let file = screen.fixture.file();
    assert!(file.contains("[connections.client_cert]"), "{file}");
    assert!(!file.contains(PASSPHRASE), "{file}");
    assert_eq!(screen.passphrase(id).as_deref(), Some(PASSPHRASE));

    select(cx, screen.handle, 0);
    click(cx, screen.handle, "conn-connect");
    wait_connected(cx, &screen.view);
    assert_eq!(screen.received(), Some(expected(PASSPHRASE)));
}

/// 편집에서 키 암호를 비워 두면 저장된 값이 남는다. 인증서를 끄면 설정과 키 암호가 없어진다.
#[gpui_kit::test]
fn editing_keeps_and_turning_off_removes(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    let id = screen.save(cx);

    select(cx, screen.handle, 0);
    let form = open_form(cx, screen.handle, &screen.view, "conn-edit");
    click_tab(cx, screen.handle, TAB);
    assert_eq!(
        field_text(cx, &form, FormField::ClientCertFile),
        abs("client.crt")
    );
    assert_eq!(field_text(cx, &form, FormField::ClientKeyPassphrase), "");
    screen.save(cx);
    assert_eq!(screen.passphrase(id).as_deref(), Some(PASSPHRASE));

    open_form(cx, screen.handle, &screen.view, "conn-edit");
    click_tab(cx, screen.handle, TAB);
    click(cx, screen.handle, ENABLED);
    assert!(disabled(cx, screen.handle, "conn-form-cert-browse"));
    screen.save(cx);
    assert_eq!(profiles(cx, &screen.view)[0].client_cert(), None);
    assert_eq!(screen.passphrase(id), None);
}

/// 키체인에 두지 않으면 키체인에는 없고 연결할 때 묻는다.
#[gpui_kit::test]
fn an_unsaved_passphrase_is_asked_for(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    click(cx, screen.handle, SAVE_SECRET);
    let id = screen.save(cx);
    let saved = profiles(cx, &screen.view);
    assert_eq!(saved[0].client_cert().unwrap().secret, PasswordStorage::Ask);
    assert_eq!(screen.passphrase(id), None);

    select(cx, screen.handle, 0);
    click(cx, screen.handle, "conn-connect");
    wait_prompt(cx, screen.handle);
    assert!(exists(cx, screen.handle, "conn-prompt-cert-passphrase"));
    assert!(!exists(cx, screen.handle, "conn-prompt-password"));
    answer_prompt(cx, screen.handle, &screen.view, "typed");
    wait_connected(cx, &screen.view);
    assert_eq!(screen.received(), Some(expected("typed")));
}

/// `연결 테스트`는 저장하지 않은 인증서와 키 암호로 연결해 본다. 묻는 키 암호는 창 안에서 받는다.
#[gpui_kit::test]
fn the_test_button_uses_the_certificate(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    let form = screen.new_connection(cx);
    click(cx, screen.handle, "conn-form-test");
    settle(cx, |cx| exists(cx, screen.handle, "conn-form-test-result"));
    assert_eq!(screen.received(), Some(expected(PASSPHRASE)));

    click(cx, screen.handle, SAVE_SECRET);
    assert!(!exists(cx, screen.handle, "conn-form-test-result"));
    click(cx, screen.handle, "conn-form-test");
    wait_shown(cx, screen.handle, "conn-form-test-cert-passphrase");
    cx.update_window(screen.handle, |_, window, cx| {
        form.update(cx, |form, cx| {
            form.fill_asked(SecretKind::ClientKeyPassphrase, "asked", window, cx);
        });
    })
    .unwrap();
    click(cx, screen.handle, "conn-form-test");
    settle(cx, |cx| exists(cx, screen.handle, "conn-form-test-result"));
    assert_eq!(screen.received(), Some(expected("asked")));
}

/// 틀린 칸이 있으면 저장하지 않고 그 칸이 있는 탭을 연다. TLS를 끈 것은 "연결" 탭의 일이다.
#[gpui_kit::test]
fn mistakes_open_their_tab(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    let form = screen.new_connection(cx);
    fill(
        cx,
        screen.handle,
        &form,
        &[(FormField::ClientKeyFile, "client.key")],
    );
    click_tab(cx, screen.handle, 0);
    click(cx, screen.handle, "conn-form-save");
    assert_eq!(
        screen.error(cx).as_deref(),
        Some("인증서의 키 파일은 절대 경로로 입력하세요(~로 시작해도 됩니다)")
    );
    assert!(exists(cx, screen.handle, CERT_FILE));

    fill(
        cx,
        screen.handle,
        &form,
        &[(FormField::ClientKeyFile, &abs("client.key"))],
    );
    cx.update_window(screen.handle, |_, window, cx| {
        form.update(cx, |form, cx| form.set_tls(TlsKind::Disable, window, cx));
    })
    .unwrap();
    click(cx, screen.handle, "conn-form-save");
    assert_eq!(
        screen.error(cx).as_deref(),
        Some("클라이언트 인증서를 쓰려면 TLS를 켜세요")
    );
    assert!(exists(cx, screen.handle, "conn-form-tls"));
    assert!(!exists(cx, screen.handle, CERT_FILE));
}

/// 인증서를 받지 않는 드라이버로 바꾸면 탭이 없어지고 저장하지 않는다. 되돌리면 친 값이 남아 있다.
#[gpui_kit::test]
fn the_tab_follows_the_driver(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    let form = screen.new_connection(cx);

    set_driver(cx, screen.handle, &form, 1);
    assert!(!exists(cx, screen.handle, CERT_FILE));
    assert!(exists(cx, screen.handle, "conn-form-host"));

    set_driver(cx, screen.handle, &form, 0);
    click_tab(cx, screen.handle, TAB);
    assert_eq!(
        field_text(cx, &form, FormField::ClientCertFile),
        abs("client.crt")
    );

    set_driver(cx, screen.handle, &form, 1);
    let id = screen.save(cx);
    assert_eq!(profiles(cx, &screen.view)[0].client_cert(), None);
    assert_eq!(screen.passphrase(id), None);
}

/// 복제하면 키 암호도 따라가고, 지우면 키체인에서 없어진다.
#[gpui_kit::test]
fn copies_carry_the_passphrase_and_deleting_clears_it(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.new_connection(cx);
    let id = screen.save(cx);

    menu_item(cx, screen.handle, ("conn-item", 0usize), MENU_DUPLICATE);
    settle(cx, |cx| profiles(cx, &screen.view).len() == 2);
    wait_saved(cx, &screen.view);
    let copy = profiles(cx, &screen.view)[1].id;
    assert_eq!(screen.passphrase(copy).as_deref(), Some(PASSPHRASE));

    select(cx, screen.handle, 0);
    click(cx, screen.handle, "conn-delete");
    wait_shown(cx, screen.handle, "conn-delete-confirm");
    click(cx, screen.handle, "conn-delete-confirm");
    wait_saved(cx, &screen.view);
    assert_eq!(screen.passphrase(id), None);
    assert_eq!(screen.passphrase(copy).as_deref(), Some(PASSPHRASE));
}
