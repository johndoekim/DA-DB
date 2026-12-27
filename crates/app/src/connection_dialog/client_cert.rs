//! 연결 편집 대화상자의 "클라이언트 인증서" 탭(#182). 인증서를 받는 드라이버에만 있다.

use dadb_config::{ClientCertInput, ConnectionProfile, PasswordStorage, SecretKind};
use dadb_core::{Text, tr};
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Entity, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div,
};

use super::{
    KEEP_PASSWORD_HINT, KEYCHAIN_UNSUPPORTED, NO_PASSPHRASE_HINT, browse_file, field, help, indent,
    input,
};

const FILES_HELP: Text = Text::new(
    "PEM과 DER 파일을 읽습니다. 서버가 인증서를 요구할 때만 보냅니다",
    "Reads PEM and DER files. The certificate is sent only when the server asks for it",
);

/// 인증서 탭의 입력란. 껐다 켜거나 드라이버를 바꿔도 친 값은 남는다.
pub struct ClientCertForm {
    enabled: bool,
    cert_file: Entity<InputState>,
    key_file: Entity<InputState>,
    passphrase: Entity<InputState>,
    /// 키 암호를 둘 곳. 키체인을 쓸 수 없으면 늘 묻기다.
    storage: PasswordStorage,
    keychain_supported: bool,
    /// 편집이고 키 암호가 키체인에 있는지. 있으면 비워 두어도 남는다.
    kept: bool,
}

impl ClientCertForm {
    pub fn new(
        profile: Option<&ConnectionProfile>,
        keychain_supported: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let client = profile.and_then(ConnectionProfile::client_cert);
        let storage = client.map(|client| client.secret);
        let path = |path: Option<&std::path::PathBuf>| {
            path.map_or_else(String::new, |path| path.display().to_string())
        };
        let cert_file = path(client.map(|client| &client.cert_file));
        let key_file = path(client.map(|client| &client.key_file));
        let form = Self {
            enabled: client.is_some(),
            cert_file: input(&cert_file, false, None, window, cx),
            key_file: input(&key_file, false, None, window, cx),
            passphrase: input("", true, None, window, cx),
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
    pub fn input(&self, cx: &App) -> ClientCertInput {
        let value = |state: &Entity<InputState>| state.read(cx).value().to_string();
        ClientCertInput {
            enabled: self.enabled,
            cert_file: value(&self.cert_file),
            key_file: value(&self.key_file),
            secret: self.storage,
        }
    }

    /// 친 키 암호.
    pub fn typed_passphrase(&self, cx: &App) -> SharedString {
        self.passphrase.read(cx).value()
    }

    /// 연결할 때 묻는 비밀값의 종류. 인증서를 쓰지 않거나 키체인에 두면 없다.
    pub fn asked_kind(&self) -> Option<SecretKind> {
        (self.enabled && self.storage == PasswordStorage::Ask)
            .then_some(SecretKind::ClientKeyPassphrase)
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

    fn passphrase_off(&self) -> bool {
        !self.enabled || self.storage == PasswordStorage::Ask
    }

    /// 칸을 쓸 수 있는지와 키 암호 칸의 안내를 맞춘다.
    fn apply_states(&self, window: &mut Window, cx: &mut Context<Self>) {
        for state in [&self.cert_file, &self.key_file] {
            state.update(cx, |state, cx| state.set_disabled(!self.enabled, cx));
        }
        let hint = if self.kept {
            KEEP_PASSWORD_HINT
        } else {
            NO_PASSPHRASE_HINT
        };
        self.passphrase.update(cx, |state, cx| {
            state.set_disabled(self.passphrase_off(), cx);
            state.set_placeholder(hint.get(), window, cx);
        });
    }

    #[cfg(test)]
    pub fn field_state(&self, field: super::FormField) -> Option<&Entity<InputState>> {
        use super::FormField;

        match field {
            FormField::ClientCertFile => Some(&self.cert_file),
            FormField::ClientKeyFile => Some(&self.key_file),
            FormField::ClientKeyPassphrase => Some(&self.passphrase),
            _ => None,
        }
    }

    /// 파일 칸과 찾아보기.
    fn render_file(
        &self,
        label: &'static str,
        (id, browse_id): (&'static str, &'static str),
        state: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let off = !self.enabled;
        let target = state.clone();
        h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().child(field(label, id, state, off)))
            .child(
                Button::new(browse_id)
                    .label(tr!("찾아보기…", "Browse…"))
                    .disabled(off)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        browse_file(&target, window, cx);
                    })),
            )
    }
}

impl Render for ClientCertForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let cert_ids = ("conn-form-cert-file", "conn-form-cert-browse");
        let key_ids = ("conn-form-cert-key-file", "conn-form-cert-key-browse");
        let save = Checkbox::new("conn-form-cert-save-secret")
            .label(tr!(
                "키 암호를 키체인에 저장",
                "Save key passphrase in keychain"
            ))
            .checked(self.storage == PasswordStorage::Keychain)
            .disabled(!self.enabled || !self.keychain_supported)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_save_secret(*checked, window, cx);
            }));
        v_flex()
            .gap_2()
            .child(
                Checkbox::new("conn-form-cert-enabled")
                    .label(tr!(
                        "클라이언트 인증서로 연결",
                        "Connect with a client certificate"
                    ))
                    .checked(self.enabled)
                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                        this.set_enabled(*checked, window, cx);
                    })),
            )
            .child(self.render_file(
                tr!("인증서 파일", "Certificate file"),
                cert_ids,
                &self.cert_file,
                cx,
            ))
            .child(self.render_file(tr!("키 파일", "Key file"), key_ids, &self.key_file, cx))
            .child(help("conn-form-cert-help", FILES_HELP.get(), muted))
            .child(field(
                tr!("키 암호", "Key passphrase"),
                "conn-form-cert-passphrase",
                &self.passphrase,
                self.passphrase_off(),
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
    }
}
