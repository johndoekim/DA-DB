//! 연결 편집 대화상자의 "SSH 터널" 탭.

use dadb_config::{
    ConnectionProfile, JumpServers, JumpSlot, PasswordStorage, SSH_DEFAULT_PORT, SecretKind,
    SshAuthKind, SshAuthProfile, SshInput, SshServerInput, SshServerProfile,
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
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, TestSupportExt as _,
    Window, div,
};

use crate::single_line::single_line_input;

use super::{
    KEEP_PASSWORD_HINT, KEYCHAIN_UNSUPPORTED, NO_PASSPHRASE_HINT, NameSelect, NameSelectEvent,
    PORT_WIDTH, browse_file, field, form_label_width, indent, input,
};

const TARGET_HELP: Text = Text::new(
    "\"연결\" 탭의 호스트와 포트에는 SSH 서버 기준 DB 주소를 입력하세요",
    "In the \"Connection\" tab, enter the database host and port as seen from the SSH server",
);

/// SSH 탭의 입력란. 터널을 껐다 켜거나 인증 방식을 바꿔도 친 값은 남는다. SSH 비밀번호와 키 암호는 칸이
/// 따로라(#72) 방식을 오가도 한쪽 값이 다른 쪽으로 저장되지 않는다.
pub struct SshForm {
    enabled: bool,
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
    /// 편집이면 키체인에 이미 있는 비밀값의 종류. 같은 방식이면 비워 두어도 남는다.
    kept: Option<SecretKind>,
    /// 점프 서버.
    jumps: JumpServers,
    _auth_events: Subscription,
}

impl SshForm {
    pub fn new(
        profile: Option<&ConnectionProfile>,
        keychain_supported: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ssh = profile.and_then(ConnectionProfile::ssh);
        let server = ssh.map(|ssh| &ssh.server);
        let auth = server.map_or(SshAuthKind::Password, |ssh| SshAuthKind::of(&ssh.auth));
        let key_file = match server.map(|ssh| &ssh.auth) {
            Some(SshAuthProfile::KeyFile { path }) => path.display().to_string(),
            Some(SshAuthProfile::Password | SshAuthProfile::Agent) | None => String::new(),
        };
        let port = server.map_or(SSH_DEFAULT_PORT, |ssh| ssh.port).to_string();
        let host = server.map_or("", |ssh| ssh.host.as_str());
        let user = server.map_or("", |ssh| ssh.user.as_str());
        let storage = server.map(|ssh| ssh.secret);
        let kept = profile
            .filter(|_| storage == Some(PasswordStorage::Keychain))
            .and_then(ConnectionProfile::ssh_secret_kind);
        let (auth_select, auth_events) = auth_select(auth, window, cx);
        let form = Self {
            enabled: ssh.is_some(),
            host: input(host, false, None, window, cx),
            port: input(&port, false, None, window, cx),
            user: input(user, false, None, window, cx),
            auth,
            auth_select,
            key_file: input(&key_file, false, None, window, cx),
            password: input("", true, None, window, cx),
            passphrase: input("", true, None, window, cx),
            storage: if keychain_supported && storage != Some(PasswordStorage::Ask) {
                PasswordStorage::Keychain
            } else {
                PasswordStorage::Ask
            },
            keychain_supported,
            kept,
            jumps: ssh.map_or_else(JumpServers::default, |ssh| ssh.jumps.clone()),
            _auth_events: auth_events,
        };
        form.apply_states(window, cx);
        form
    }

    /// 지금 입력값.
    pub fn input(&self, cx: &App) -> SshInput {
        let value = |state: &Entity<InputState>| state.read(cx).value().to_string();
        SshInput {
            enabled: self.enabled,
            server: SshServerInput {
                host: value(&self.host),
                port: value(&self.port),
                user: value(&self.user),
                auth: self.auth,
                key_file: value(&self.key_file),
                secret: self.storage,
            },
            jumps: self.jumps.clone(),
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

    /// 지금 방식의 비밀값 칸. 에이전트 방식은 비밀값이 없다.
    fn secret_input(&self) -> Option<&Entity<InputState>> {
        match self.auth {
            SshAuthKind::Password => Some(&self.password),
            SshAuthKind::Key => Some(&self.passphrase),
            SshAuthKind::Agent => None,
        }
    }

    /// 연결할 때 묻는 비밀값의 종류. 거칠 순서대로다. 터널을 쓰지 않거나 키체인에 두면 없다.
    pub fn asked_kinds(&self) -> Vec<SecretKind> {
        if !self.enabled {
            return Vec::new();
        }
        let server = match self.auth {
            SshAuthKind::Password => Some(SecretKind::SshPassword),
            SshAuthKind::Key => Some(SecretKind::SshPassphrase),
            SshAuthKind::Agent => None,
        };
        let jumps = (self.jumps.iter()).filter_map(|jump| {
            let kind = jump.server.auth.jump_secret(jump.slot)?;
            (jump.server.secret == PasswordStorage::Ask).then_some(kind)
        });
        jumps
            .chain(server.filter(|_| self.storage == PasswordStorage::Ask))
            .collect()
    }

    /// `slot`의 점프 서버의 주소.
    pub fn jump_address(&self, slot: JumpSlot) -> Option<String> {
        self.jumps.get(slot).map(SshServerProfile::address)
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

    fn apply_auth(&mut self, auth: SshAuthKind, window: &mut Window, cx: &mut Context<Self>) {
        self.auth = auth;
        self.apply_states(window, cx);
        cx.notify();
    }

    /// 칸을 쓸 수 있는지와 비밀값 칸의 안내를 맞춘다.
    fn apply_states(&self, window: &mut Window, cx: &mut Context<Self>) {
        let off = !self.enabled;
        for state in [&self.host, &self.port, &self.user, &self.key_file] {
            state.update(cx, |state, cx| state.set_disabled(off, cx));
        }
        let secret_off = off || self.storage == PasswordStorage::Ask;
        let keep = |kind| self.kept == Some(kind);
        let hints = [
            (
                &self.password,
                if keep(SecretKind::SshPassword) {
                    KEEP_PASSWORD_HINT.get()
                } else {
                    ""
                },
            ),
            (
                &self.passphrase,
                if keep(SecretKind::SshPassphrase) {
                    KEEP_PASSWORD_HINT.get()
                } else {
                    NO_PASSPHRASE_HINT.get()
                },
            ),
        ];
        for (state, hint) in hints {
            state.update(cx, |state, cx| {
                state.set_disabled(secret_off, cx);
                state.set_placeholder(hint, window, cx);
            });
        }
    }

    /// 비밀값을 키체인에 둘지. 화면의 확인란과 같은 길이다.
    #[cfg(test)]
    pub fn save_secret(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.set_save_secret(on, window, cx);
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
        self.secret_input().map_or_else(String::new, |state| {
            let state = state.read(cx);
            state.presentation().placeholder().to_string()
        })
    }

    #[cfg(test)]
    pub fn field_state(&self, field: super::FormField) -> Option<&Entity<InputState>> {
        use super::FormField;

        match field {
            FormField::SshHost => Some(&self.host),
            FormField::SshPort => Some(&self.port),
            FormField::SshUser => Some(&self.user),
            FormField::SshKeyFile => Some(&self.key_file),
            FormField::SshPassword => Some(&self.password),
            FormField::SshPassphrase => Some(&self.passphrase),
            _ => None,
        }
    }

    /// 키 파일 칸과 찾아보기.
    fn render_key_file(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let off = !self.enabled;
        h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().child(field(
                tr!("키 파일", "Key file"),
                "conn-form-ssh-key-file",
                &self.key_file,
                off,
            )))
            .child(
                Button::new("conn-form-ssh-key-browse")
                    .label(tr!("찾아보기…", "Browse…"))
                    .disabled(off)
                    .on_click(cx.listener(|this, _, window, cx| {
                        browse_file(&this.key_file.clone(), window, cx);
                    })),
            )
    }

    /// 지금 방식의 비밀번호나 키 암호 칸과 키체인에 저장할지. 에이전트 방식은 비밀값이 없다.
    fn render_secret(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let muted = cx.theme().muted_foreground;
        let state = self.secret_input()?;
        let (label, id, save_label) = match self.auth {
            SshAuthKind::Agent => return None,
            SshAuthKind::Password => (
                tr!("SSH 비밀번호", "SSH password"),
                "conn-form-ssh-password",
                tr!("비밀번호를 키체인에 저장", "Save password in keychain"),
            ),
            SshAuthKind::Key => (
                tr!("키 암호", "Key passphrase"),
                "conn-form-ssh-passphrase",
                tr!("키 암호를 키체인에 저장", "Save key passphrase in keychain"),
            ),
        };
        let save = Checkbox::new("conn-form-ssh-save-secret")
            .label(save_label)
            .checked(self.storage == PasswordStorage::Keychain)
            .disabled(!self.enabled || !self.keychain_supported)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_save_secret(*checked, window, cx);
            }));
        Some(
            v_flex()
                .gap_2()
                .child(field(
                    label,
                    id,
                    state,
                    !self.enabled || self.storage == PasswordStorage::Ask,
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .pl(indent())
                        .child(save)
                        .when(!self.keychain_supported, |row| {
                            row.child(Label::new(KEYCHAIN_UNSUPPORTED.get()).text_color(muted))
                        }),
                ),
        )
    }
}

impl Render for SshForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let off = !self.enabled;
        let key_file =
            (self.auth == SshAuthKind::Key).then(|| self.render_key_file(cx).into_any_element());
        v_flex()
            .gap_2()
            .child(
                Checkbox::new("conn-form-ssh-enabled")
                    .label(tr!("SSH 터널로 연결", "Connect through an SSH tunnel"))
                    .checked(self.enabled)
                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                        this.set_enabled(*checked, window, cx);
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(field(
                        tr!("SSH 호스트", "SSH host"),
                        "conn-form-ssh-host",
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
                                    .id("conn-form-ssh-port")
                                    .w(PORT_WIDTH)
                                    .child(
                                        single_line_input(&self.port)
                                            .aria_label(tr!("SSH 포트", "SSH port"))
                                            .disabled(off),
                                    )
                                    .test_support(),
                            ),
                    ),
            )
            .child(field(
                tr!("SSH 사용자", "SSH user"),
                "conn-form-ssh-user",
                &self.user,
                off,
            ))
            .child(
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
                                .id("conn-form-ssh-auth")
                                .accessibility_label(tr!("SSH 인증", "SSH authentication"))
                                .disabled(off),
                        ),
                    ),
            )
            .children(key_file)
            .children(self.render_secret(cx))
            .child(Label::new(TARGET_HELP.get()).text_xs().text_color(muted))
    }
}

/// 인증 방식 선택 상자. 고르면 폼에 적용한다.
fn auth_select(
    auth: SshAuthKind,
    window: &mut Window,
    cx: &mut Context<SshForm>,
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
