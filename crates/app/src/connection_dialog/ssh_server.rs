//! SSH 서버 하나의 칸: 주소, 사용자, 인증 방식, 비밀값. SSH 탭의 SSH 서버와 점프 서버 창(#183)이 함께 쓴다.

use dadb_config::{
    PasswordStorage, SSH_DEFAULT_PORT, SshAuthKind, SshAuthProfile, SshServerInput,
    SshServerProfile,
};
use dadb_core::{Text, tr};
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IndexPath, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, TestSupportExt as _,
    Window, div,
};

use crate::single_line::single_line_input;

use super::{
    KEEP_PASSWORD_HINT, KEYCHAIN_UNSUPPORTED, NO_PASSPHRASE_HINT, NameSelect, NameSelectEvent,
    PORT_WIDTH, browse_file, field, form_label_width, help, indent, input,
};

/// 에이전트 방식에서 비밀값 칸 대신 보이는 안내.
const AGENT_HELP: Text = if cfg!(windows) {
    Text::new(
        "Windows의 OpenSSH 에이전트나 Pageant에 등록된 키로 로그인합니다",
        "Signs in with the keys in the OpenSSH agent of Windows or in Pageant",
    )
} else {
    Text::new(
        "실행 중인 SSH 에이전트에 등록된 키로 로그인합니다",
        "Signs in with the keys in the running SSH agent",
    )
};

/// 칸마다의 요소 id. SSH 탭 위에 점프 서버 창이 겹쳐 열리므로 서로 달라야 한다.
pub struct ServerIds {
    host: &'static str,
    port: &'static str,
    user: &'static str,
    auth: &'static str,
    key_file: &'static str,
    key_browse: &'static str,
    password: &'static str,
    passphrase: &'static str,
    save_secret: &'static str,
    agent_help: &'static str,
}

/// SSH 탭의 SSH 서버.
pub const TUNNEL_IDS: ServerIds = ServerIds {
    host: "conn-form-ssh-host",
    port: "conn-form-ssh-port",
    user: "conn-form-ssh-user",
    auth: "conn-form-ssh-auth",
    key_file: "conn-form-ssh-key-file",
    key_browse: "conn-form-ssh-key-browse",
    password: "conn-form-ssh-password",
    passphrase: "conn-form-ssh-passphrase",
    save_secret: "conn-form-ssh-save-secret",
    agent_help: "conn-form-ssh-agent-help",
};

/// 점프 서버 창.
pub const JUMP_IDS: ServerIds = ServerIds {
    host: "conn-jump-host",
    port: "conn-jump-port",
    user: "conn-jump-user",
    auth: "conn-jump-auth",
    key_file: "conn-jump-key-file",
    key_browse: "conn-jump-key-browse",
    password: "conn-jump-password",
    passphrase: "conn-jump-passphrase",
    save_secret: "conn-jump-save-secret",
    agent_help: "conn-jump-agent-help",
};

/// SSH 서버 하나의 입력란. 끄거나 인증 방식을 바꿔도 친 값은 남는다. SSH 비밀번호와 키 암호는 칸이 따로라(#72) 방식을
/// 오가도 한쪽 값이 다른 쪽으로 저장되지 않는다.
pub struct SshServerFields {
    ids: &'static ServerIds,
    /// 터널을 쓰지 않아 칸을 모두 막았는지.
    off: bool,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    auth: SshAuthKind,
    auth_select: Entity<NameSelect>,
    key_file: Entity<InputState>,
    /// SSH 비밀번호. 비밀번호 방식에서만 보이고 저장한다.
    password: Entity<InputState>,
    /// 키 암호. 키 방식에서만 보이고 저장한다.
    passphrase: Entity<InputState>,
    /// 지금 방식의 비밀값을 둘 곳. 키체인을 쓸 수 없으면 늘 묻기다.
    storage: PasswordStorage,
    keychain_supported: bool,
    /// 키체인에 이미 있는 비밀값의 방식. 같은 방식이면 비워 두어도 남는다.
    kept: Option<SshAuthKind>,
    _auth_events: Subscription,
}

/// 키체인에 있는 `server`의 비밀값의 방식.
pub fn kept_secret(server: &SshServerProfile) -> Option<SshAuthKind> {
    (server.secret == PasswordStorage::Keychain).then(|| SshAuthKind::of(&server.auth))
}

impl SshServerFields {
    /// `server`의 값으로 채운다. 없으면 새 서버다. `kept`는 키체인에 이미 있는 비밀값의 방식이다.
    pub fn new(
        ids: &'static ServerIds,
        server: Option<&SshServerProfile>,
        kept: Option<SshAuthKind>,
        keychain_supported: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let auth = server.map_or(SshAuthKind::Password, |ssh| SshAuthKind::of(&ssh.auth));
        let key_file = match server.map(|ssh| &ssh.auth) {
            Some(SshAuthProfile::KeyFile { path }) => path.display().to_string(),
            Some(SshAuthProfile::Password | SshAuthProfile::Agent) | None => String::new(),
        };
        let port = server.map_or(SSH_DEFAULT_PORT, |ssh| ssh.port).to_string();
        let host = server.map_or("", |ssh| ssh.host.as_str());
        let user = server.map_or("", |ssh| ssh.user.as_str());
        // 에이전트 방식은 비밀값을 두지 않아 늘 묻기로 저장된다. 방식을 바꾸면 새 서버처럼 키체인에서 시작한다.
        let asks = server.is_some_and(|ssh| {
            ssh.secret == PasswordStorage::Ask && ssh.auth != SshAuthProfile::Agent
        });
        let (auth_select, auth_events) = auth_select(auth, window, cx);
        let fields = Self {
            ids,
            off: false,
            host: input(host, false, None, window, cx),
            port: input(&port, false, None, window, cx),
            user: input(user, false, None, window, cx),
            auth,
            auth_select,
            key_file: input(&key_file, false, None, window, cx),
            password: input("", true, None, window, cx),
            passphrase: input("", true, None, window, cx),
            storage: if keychain_supported && !asks {
                PasswordStorage::Keychain
            } else {
                PasswordStorage::Ask
            },
            keychain_supported,
            kept,
            _auth_events: auth_events,
        };
        fields.apply_states(window, cx);
        fields
    }

    /// 지금 입력값.
    pub fn input(&self, cx: &App) -> SshServerInput {
        let value = |state: &Entity<InputState>| state.read(cx).value().to_string();
        SshServerInput {
            host: value(&self.host),
            port: value(&self.port),
            user: value(&self.user),
            auth: self.auth,
            key_file: value(&self.key_file),
            secret: self.storage,
        }
    }

    /// 친 SSH 비밀번호.
    pub fn typed_password(&self, cx: &App) -> SharedString {
        self.password.read(cx).value()
    }

    /// 친 키 암호.
    pub fn typed_passphrase(&self, cx: &App) -> SharedString {
        self.passphrase.read(cx).value()
    }

    /// 전에 친 비밀값을 되돌려 놓는다.
    pub fn restore_secrets(
        &self,
        password: &str,
        passphrase: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (state, text) in [(&self.password, password), (&self.passphrase, passphrase)] {
            let text = SharedString::from(text.to_owned());
            state.update(cx, |state, cx| state.set_value(text, window, cx));
        }
    }

    /// 연결할 때 비밀값을 묻는지. 에이전트 방식은 비밀값이 없다.
    pub fn asks(&self) -> Option<SshAuthKind> {
        (self.storage == PasswordStorage::Ask && self.auth != SshAuthKind::Agent)
            .then_some(self.auth)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.host.update(cx, |state, cx| state.focus(window, cx));
    }

    /// 칸을 모두 막거나 푼다.
    pub fn set_off(&mut self, off: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.off = off;
        self.apply_states(window, cx);
        cx.notify();
    }

    /// 비밀값을 키체인에 둘지.
    pub fn set_save_secret(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.storage = if on && self.keychain_supported {
            PasswordStorage::Keychain
        } else {
            PasswordStorage::Ask
        };
        self.apply_states(window, cx);
        cx.notify();
    }

    fn apply_auth(&mut self, auth: SshAuthKind, window: &mut Window, cx: &mut Context<Self>) {
        self.auth = auth;
        self.apply_states(window, cx);
        cx.notify();
    }

    /// 칸을 쓸 수 있는지와 비밀값 칸의 안내를 맞춘다.
    fn apply_states(&self, window: &mut Window, cx: &mut Context<Self>) {
        for state in [&self.host, &self.port, &self.user, &self.key_file] {
            state.update(cx, |state, cx| state.set_disabled(self.off, cx));
        }
        let secret_off = self.secret_off();
        let hint = |kind, new: &'static str| {
            if self.kept == Some(kind) {
                KEEP_PASSWORD_HINT.get()
            } else {
                new
            }
        };
        let hints = [
            (&self.password, hint(SshAuthKind::Password, "")),
            (
                &self.passphrase,
                hint(SshAuthKind::Key, NO_PASSPHRASE_HINT.get()),
            ),
        ];
        for (state, hint) in hints {
            state.update(cx, |state, cx| {
                state.set_disabled(secret_off, cx);
                state.set_placeholder(hint, window, cx);
            });
        }
    }

    fn secret_off(&self) -> bool {
        self.off || self.storage == PasswordStorage::Ask
    }

    #[cfg(test)]
    pub fn set_auth(&mut self, kind: SshAuthKind, window: &mut Window, cx: &mut Context<Self>) {
        self.auth_select.update(cx, |select, cx| {
            select.set_selected_index(Some(IndexPath::new(auth_index(kind))), window, cx);
        });
        self.apply_auth(kind, window, cx);
    }

    /// 지금 방식의 비밀값 칸의 안내.
    #[cfg(test)]
    pub fn secret_placeholder(&self, cx: &App) -> String {
        let state = match self.auth {
            SshAuthKind::Password => &self.password,
            SshAuthKind::Key => &self.passphrase,
            SshAuthKind::Agent => return String::new(),
        };
        let state = state.read(cx);
        state.presentation().placeholder().to_string()
    }

    #[cfg(test)]
    pub fn field_state(&self, field: super::FormField) -> Option<Entity<InputState>> {
        use super::FormField;

        let state = match field {
            FormField::SshHost => &self.host,
            FormField::SshPort => &self.port,
            FormField::SshUser => &self.user,
            FormField::SshKeyFile => &self.key_file,
            FormField::SshPassword => &self.password,
            FormField::SshPassphrase => &self.passphrase,
            _ => return None,
        };
        Some(state.clone())
    }

    fn render_address(&self) -> impl IntoElement + use<> {
        h_flex()
            .gap_2()
            .child(div().flex_1().child(field(
                tr!("SSH 호스트", "SSH host"),
                self.ids.host,
                &self.host,
                self.off,
            )))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(tr!("포트", "Port"))
                    .child(
                        div()
                            .id(self.ids.port)
                            .w(PORT_WIDTH)
                            .child(
                                single_line_input(&self.port)
                                    .aria_label(tr!("SSH 포트", "SSH port"))
                                    .disabled(self.off),
                            )
                            .test_support(),
                    ),
            )
    }

    fn render_auth(&self) -> impl IntoElement + use<> {
        h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .w(form_label_width())
                    .flex_none()
                    .child(tr!("인증", "Authentication")),
            )
            .child(
                div().flex_1().child(
                    Select::new(&self.auth_select)
                        .id(self.ids.auth)
                        .accessibility_label(tr!("SSH 인증", "SSH authentication"))
                        .disabled(self.off),
                ),
            )
    }

    /// 키 파일 칸과 찾아보기.
    fn render_key_file(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().child(field(
                tr!("키 파일", "Key file"),
                self.ids.key_file,
                &self.key_file,
                self.off,
            )))
            .child(
                Button::new(self.ids.key_browse)
                    .label(tr!("찾아보기…", "Browse…"))
                    .disabled(self.off)
                    .on_click(cx.listener(|this, _, window, cx| {
                        browse_file(&this.key_file.clone(), window, cx);
                    })),
            )
    }

    /// 지금 방식의 비밀번호나 키 암호 칸과 키체인에 저장할지. 에이전트 방식은 비밀값이 없어 어느 키를 쓰는지 알린다.
    fn render_secret(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let (label, id, state, save_label) = match self.auth {
            SshAuthKind::Agent => {
                return help(self.ids.agent_help, AGENT_HELP.get(), muted).into_any_element();
            }
            SshAuthKind::Password => (
                tr!("SSH 비밀번호", "SSH password"),
                self.ids.password,
                &self.password,
                tr!("비밀번호를 키체인에 저장", "Save password in keychain"),
            ),
            SshAuthKind::Key => (
                tr!("키 암호", "Key passphrase"),
                self.ids.passphrase,
                &self.passphrase,
                tr!("키 암호를 키체인에 저장", "Save key passphrase in keychain"),
            ),
        };
        let save = Checkbox::new(self.ids.save_secret)
            .label(save_label)
            .checked(self.storage == PasswordStorage::Keychain)
            .disabled(self.off || !self.keychain_supported)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_save_secret(*checked, window, cx);
            }));
        v_flex()
            .gap_2()
            .child(field(label, id, state, self.secret_off()))
            .child(
                h_flex()
                    .gap_2()
                    .pl(indent())
                    .child(save)
                    .when(!self.keychain_supported, |row| {
                        row.child(Label::new(KEYCHAIN_UNSUPPORTED.get()).text_color(muted))
                    }),
            )
            .into_any_element()
    }
}

impl Render for SshServerFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let key_file = (self.auth == SshAuthKind::Key).then(|| self.render_key_file(cx));
        v_flex()
            .gap_2()
            .child(self.render_address())
            .child(field(
                tr!("SSH 사용자", "SSH user"),
                self.ids.user,
                &self.user,
                self.off,
            ))
            .child(self.render_auth())
            .children(key_file)
            .child(self.render_secret(cx))
    }
}

/// 인증 방식 선택 상자. 고르면 칸에 적용한다.
fn auth_select(
    auth: SshAuthKind,
    window: &mut Window,
    cx: &mut Context<SshServerFields>,
) -> (Entity<NameSelect>, Subscription) {
    let select = cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(SshAuthKind::ALL.map(SshAuthKind::label).to_vec()),
            Some(IndexPath::new(auth_index(auth))),
            window,
            cx,
        )
    });
    let events = cx.subscribe_in(
        &select,
        window,
        |this, _, event: &NameSelectEvent, window, cx| {
            let SelectEvent::Confirm(Some(label)) = event else {
                return;
            };
            let chosen = SshAuthKind::ALL
                .into_iter()
                .find(|kind| kind.label() == *label);
            if let Some(kind) = chosen {
                this.apply_auth(kind, window, cx);
            }
        },
    );
    (select, events)
}

/// 선택 상자에서 `kind`의 자리.
fn auth_index(kind: SshAuthKind) -> usize {
    SshAuthKind::ALL
        .iter()
        .position(|candidate| *candidate == kind)
        .expect("SshAuthKind::ALL에는 모든 종류가 있다")
}
