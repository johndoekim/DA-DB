//! 연결 창의 `인증` 상자와 인스턴스 이름(#181).

use dadb_core::{HostForm, LoginMethod, NetworkDefaults, TargetForm};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    Fixture, Probes, click, exists, field_text, fill, open_form, open_with_drivers, press,
    profiles, select, set_driver, settle, shown, type_keys, wait_ready, wait_saved,
};
use crate::connection_dialog::{ConnectionForm, FormField};
use crate::fake_driver::FakeDriver;
use crate::main_view::{ConnectionStatus, MainView};

const LOGIN: &str = "conn-form-login";
const LOGIN_HELP: &str = "conn-form-login-help";
const PORT_HELP: &str = "conn-form-port-help";

struct Screen {
    handle: AnyWindowHandle,
    view: Entity<MainView>,
    fixture: Fixture,
    form: Entity<ConnectionForm>,
}

impl Screen {
    /// 비밀번호만 받는 드라이버와, Windows 계정과 인스턴스도 받는 드라이버로 새 연결 창을 연다.
    fn open(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let form = |logins, host| {
            TargetForm::Network(NetworkDefaults {
                port: 1433,
                user: "sa",
                database: "",
                logins,
                host,
                client_cert: dadb_core::ClientCertSupport::Unsupported,
            })
        };
        let drivers = vec![
            FakeDriver::with_form(
                "fake",
                "비밀번호만",
                form(LoginMethod::PASSWORD_ONLY, HostForm::Address),
            ),
            FakeDriver::with_form(
                "fake-ms",
                "둘 다",
                form(
                    &[LoginMethod::Password, LoginMethod::WindowsAccount],
                    HostForm::AddressOrInstance,
                ),
            ),
        ];
        let fixture = Fixture::new();
        let (handle, view) = open_with_drivers(cx, &fixture, Probes::default(), drivers);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");
        Self {
            handle,
            view,
            fixture,
            form,
        }
    }

    fn driver(&self, cx: &mut TestAppContext, index: usize) {
        set_driver(cx, self.handle, &self.form, index);
    }

    /// `인증` 상자를 눌러 키보드로 다음 것을 고른다.
    fn choose_windows(&self, cx: &mut TestAppContext) {
        click(cx, self.handle, LOGIN);
        press(cx, self.handle, "down");
        press(cx, self.handle, "enter");
        settle(cx, |cx| exists(cx, self.handle, LOGIN_HELP));
    }

    /// 사용자와 비밀번호 칸이 보이는지.
    fn has_account(&self, cx: &mut TestAppContext) -> bool {
        let shown = [
            "conn-form-user",
            "conn-form-password",
            "conn-form-save-password",
        ]
        .map(|id| exists(cx, self.handle, id));
        assert!(shown.iter().all(|one| *one == shown[0]), "{shown:?}");
        shown[0]
    }

    fn enabled(&self, cx: &mut TestAppContext, field: FormField) -> bool {
        cx.update(|cx| self.form.read(cx).field_enabled(field, cx))
    }

    fn save(&self, cx: &mut TestAppContext) {
        click(cx, self.handle, "conn-form-save");
        wait_saved(cx, &self.view);
    }
}

/// 로그인 방법이 하나인 드라이버에는 상자가 없고, 드라이버를 바꾸면 처음 값으로 돌아온다.
#[gpui_kit::test]
fn the_box_is_shown_only_when_there_is_a_choice(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    assert!(!exists(cx, screen.handle, LOGIN));

    screen.driver(cx, 1);
    assert!(exists(cx, screen.handle, LOGIN));
    assert!(screen.has_account(cx));
    screen.choose_windows(cx);
    assert!(!screen.has_account(cx));

    screen.driver(cx, 0);
    assert!(!exists(cx, screen.handle, LOGIN));
    assert!(screen.has_account(cx));
    screen.driver(cx, 1);
    assert!(!exists(cx, screen.handle, LOGIN_HELP));
    assert!(screen.has_account(cx));
}

/// 다시 비밀번호를 고르면 앞에 친 사용자와 비밀번호가 그대로 있다.
#[gpui_kit::test]
fn switching_back_keeps_what_was_typed(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.driver(cx, 1);
    let typed = [(FormField::User, "app"), (FormField::Password, "pw")];
    fill(cx, screen.handle, &screen.form, &typed);
    screen.choose_windows(cx);
    click(cx, screen.handle, LOGIN);
    press(cx, screen.handle, "up");
    press(cx, screen.handle, "enter");
    settle(cx, |cx| !exists(cx, screen.handle, LOGIN_HELP));

    assert!(screen.has_account(cx));
    for (field, text) in typed {
        assert_eq!(field_text(cx, &screen.form, field), text, "{field:?}");
    }
}

/// Windows 계정으로 저장하면 사용자와 비밀번호를 파일과 키체인에 두지 않고, 연결할 때 묻지 않는다.
#[gpui_kit::test]
fn a_windows_connection_does_not_ask(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.driver(cx, 1);
    fill(
        cx,
        screen.handle,
        &screen.form,
        &[
            (FormField::Name, "사내"),
            (FormField::Password, "쓰지 않는 값"),
        ],
    );
    screen.choose_windows(cx);
    screen.save(cx);

    let saved = profiles(cx, &screen.view);
    let network = saved[0].network().unwrap();
    assert_eq!(network.login, LoginMethod::WindowsAccount);
    assert_eq!(network.user, "");
    assert_eq!(screen.fixture.password(saved[0].id), None);
    let file = screen.fixture.file();
    assert!(file.contains("login = \"windows\""), "{file}");

    select(cx, screen.handle, 0);
    click(cx, screen.handle, "conn-connect");
    settle(cx, |cx| {
        matches!(
            super::connection_status(cx, &screen.view),
            ConnectionStatus::Connected { .. }
        )
    });

    // 다시 열면 고른 방법이 보인다.
    open_form(cx, screen.handle, &screen.view, "conn-edit");
    assert!(exists(cx, screen.handle, LOGIN_HELP));
    assert!(!screen.has_account(cx));
}

/// 호스트에 인스턴스를 적는 동안 포트 칸이 꺼지고 이유가 보인다. 지우면 다시 켜진다.
#[gpui_kit::test]
fn an_instance_turns_the_port_off(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.driver(cx, 1);
    fill(cx, screen.handle, &screen.form, &[(FormField::Host, "")]);
    cx.update_window(screen.handle, |_, window, cx| {
        screen
            .form
            .update(cx, |form, cx| form.focus_field(FormField::Host, window, cx));
    })
    .unwrap();

    type_keys(cx, screen.handle, r"db01\S");

    assert_eq!(field_text(cx, &screen.form, FormField::Host), r"db01\S");
    assert!(!screen.enabled(cx, FormField::Port));
    assert!(shown(cx, screen.handle, PORT_HELP).is_some());

    press(cx, screen.handle, "backspace");
    press(cx, screen.handle, "backspace");
    assert!(screen.enabled(cx, FormField::Port));
    assert!(!exists(cx, screen.handle, PORT_HELP));

    // 인스턴스를 받지 않는 드라이버에서는 그대로 둔다.
    type_keys(cx, screen.handle, r"\S");
    screen.driver(cx, 0);
    assert!(screen.enabled(cx, FormField::Port));
    assert!(!exists(cx, screen.handle, PORT_HELP));
}

/// Windows 계정이면 `연결 테스트`도 비밀번호를 묻지 않는다.
#[gpui_kit::test]
fn the_test_button_does_not_ask(cx: &mut TestAppContext) {
    let screen = Screen::open(cx);
    screen.driver(cx, 1);
    click(cx, screen.handle, "conn-form-save-password");
    screen.choose_windows(cx);

    click(cx, screen.handle, "conn-form-test");
    settle(cx, |cx| exists(cx, screen.handle, "conn-form-test-result"));

    assert!(!exists(cx, screen.handle, "conn-form-test-password"));
}
