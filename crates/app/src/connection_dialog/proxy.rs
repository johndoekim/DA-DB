//! 연결 편집 대화상자의 "프록시" 탭(#184). 네트워크 DB에 있다.

use dadb_config::{ConnectionProfile, PROXY_DEFAULT_PORT, PasswordStorage, ProxyInput, SecretKind};
use dadb_core::{Text, tr};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, TestSupportExt as _, Window, div,
};

use crate::single_line::single_line_input;

use super::{KEEP_PASSWORD_HINT, KEYCHAIN_UNSUPPORTED, PORT_WIDTH, field, help, indent, input};

const TARGET_HELP: Text = Text::new(
    "\"연결\" 탭의 호스트와 포트에는 프록시 기준 DB 주소를 입력하세요. SSH 터널도 쓰면 프록시를 거쳐 \
     SSH 서버에 연결합니다",
    "In the \"Connection\" tab, enter the database host and port as seen from the proxy. With an \
     SSH tunnel, the SSH server is reached through the proxy",
);
const LOGIN_HELP: Text = Text::new(
    "SOCKS5는 사용자와 비밀번호를 암호화하지 않고 프록시에 보냅니다",
    "SOCKS5 sends the user and password to the proxy without encryption",
);
const NO_LOGIN_HINT: Text = Text::new(
    "로그인하지 않으면 비워 두세요",
    "Leave empty to connect without a login",
);

/// 프록시 탭의 입력란. 껐다 켜거나 드라이버를 바꿔도 친 값은 남는다.
pub struct ProxyForm {
    enabled: bool,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    /// 비밀번호를 둘 곳. 키체인을 쓸 수 없으면 늘 묻기다.
    storage: PasswordStorage,
    keychain_supported: bool,
    /// 편집이고 비밀번호가 키체인에 있는지. 있으면 비워 두어도 남는다.
    kept: bool,
}

impl ProxyForm {
    pub fn new(
        profile: Option<&ConnectionProfile>,
        keychain_supported: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let proxy = profile.and_then(ConnectionProfile::proxy);
        let login = proxy.and_then(|proxy| proxy.login.as_ref());
        let storage = login.map(|login| login.secret);
        let port = proxy.map_or(PROXY_DEFAULT_PORT, |proxy| proxy.port);
        let host = proxy.map_or("", |proxy| proxy.host.as_str());
        let user = login.map_or("", |login| login.user.as_str());
        let form = Self {
            enabled: proxy.is_some(),
            host: input(host, false, None, window, cx),
            port: input(&port.to_string(), false, None, window, cx),
            user: input(user, false, Some(NO_LOGIN_HINT.get()), window, cx),
            password: input("", true, None, window, cx),
            storage: if keychain_supported && storage != Some(PasswordStorage::Ask) {
                PasswordStorage::Keychain
            } else {
                PasswordStorage::Ask
            },
            keychain_supported,
            kept: storage == Some(PasswordStorage::Keychain),
        };
        form.apply_states(window, cx);
        form
    }

    /// 지금 입력값.
    pub fn input(&self, cx: &App) -> ProxyInput {
        let value = |state: &Entity<InputState>| state.read(cx).value().to_string();
        ProxyInput {
            enabled: self.enabled,
            host: value(&self.host),
            port: value(&self.port),
            user: value(&self.user),
            // 묻기로 바꾸면 친 비밀번호를 쓰지 않는다.
            password_typed: self.storage == PasswordStorage::Keychain
                && !self.typed_password(cx).is_empty(),
            secret: self.storage,
        }
    }

    /// 친 비밀번호.
    pub fn typed_password(&self, cx: &App) -> SharedString {
        self.password.read(cx).value()
    }

    /// 연결할 때 묻는 비밀값의 종류. 프록시를 쓰지 않거나, 로그인하지 않거나, 키체인에 두면 없다.
    pub fn asked_kind(&self, cx: &App) -> Option<SecretKind> {
        (self.enabled
            && self.storage == PasswordStorage::Ask
            && !self.user.read(cx).value().trim().is_empty())
        .then_some(SecretKind::ProxyPassword)
    }

    fn set_enabled(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.enabled = on;
        self.apply_states(window, cx);
        cx.notify();
    }

    fn set_save_secret(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.storage = if on && self.keychain_supported {
            PasswordStorage::Keychain
        } else {
            PasswordStorage::Ask
        };
        self.apply_states(window, cx);
        cx.notify();
    }

    fn password_off(&self) -> bool {
        !self.enabled || self.storage == PasswordStorage::Ask
    }

    /// 칸을 쓸 수 있는지와 비밀번호 칸의 안내를 맞춘다.
    fn apply_states(&self, window: &mut Window, cx: &mut Context<Self>) {
        for state in [&self.host, &self.port, &self.user] {
            state.update(cx, |state, cx| state.set_disabled(!self.enabled, cx));
        }
        let hint = if self.kept {
            KEEP_PASSWORD_HINT.get()
        } else {
            ""
        };
        self.password.update(cx, |state, cx| {
            state.set_disabled(self.password_off(), cx);
            state.set_placeholder(hint, window, cx);
        });
    }

    #[cfg(test)]
    pub fn field_state(&self, field: super::FormField) -> Option<&Entity<InputState>> {
        use super::FormField;

        match field {
            FormField::ProxyHost => Some(&self.host),
            FormField::ProxyPort => Some(&self.port),
            FormField::ProxyUser => Some(&self.user),
            FormField::ProxyPassword => Some(&self.password),
            _ => None,
        }
    }

    fn render_address(&self) -> impl IntoElement + use<> {
        let off = !self.enabled;
        h_flex()
            .gap_2()
            .child(div().flex_1().child(field(
                tr!("호스트", "Host"),
                "conn-form-proxy-host",
                &self.host,
                off,
            )))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(tr!("포트", "Port"))
                    .child(
                        div()
                            .id("conn-form-proxy-port")
                            .w(PORT_WIDTH)
                            .child(
                                single_line_input(&self.port)
                                    .aria_label(tr!("프록시 포트", "Proxy port"))
                                    .disabled(off),
                            )
                            .test_support(),
                    ),
            )
    }
}

impl Render for ProxyForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let save = Checkbox::new("conn-form-proxy-save-secret")
            .label(tr!("비밀번호를 키체인에 저장", "Save password in keychain"))
            .checked(self.storage == PasswordStorage::Keychain)
            .disabled(!self.enabled || !self.keychain_supported)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_save_secret(*checked, window, cx);
            }));
        v_flex()
            .gap_2()
            .child(
                Checkbox::new("conn-form-proxy-enabled")
                    .label(tr!(
                        "SOCKS5 프록시로 연결",
                        "Connect through a SOCKS5 proxy"
                    ))
                    .checked(self.enabled)
                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                        this.set_enabled(*checked, window, cx);
                    })),
            )
            .child(self.render_address())
            .child(help(
                "conn-form-proxy-target-help",
                TARGET_HELP.get(),
                muted,
            ))
            .child(field(
                tr!("사용자", "User"),
                "conn-form-proxy-user",
                &self.user,
                !self.enabled,
            ))
            .child(field(
                tr!("비밀번호", "Password"),
                "conn-form-proxy-password",
                &self.password,
                self.password_off(),
            ))
            .child(
                h_flex()
                    .gap_2()
                    .pl(indent())
                    .child(save)
                    .when(!self.keychain_supported, |row| {
                        row.child(Label::new(KEYCHAIN_UNSUPPORTED.get()).text_color(muted))
                    }),
            )
            .child(help("conn-form-proxy-login-help", LOGIN_HELP.get(), muted))
    }
}
