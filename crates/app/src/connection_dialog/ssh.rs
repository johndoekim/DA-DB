//! 연결 편집 대화상자의 "SSH 터널" 탭.

use dadb_config::{
    ConnectionProfile, JumpServers, JumpSlot, SecretKind, SshAuthKind, SshInput, SshServerProfile,
    TypedJump,
};
use dadb_core::{Text, tr};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window,
};

use super::help;
use super::jumps::JumpList;
use super::ssh_server::{SshServerFields, TUNNEL_IDS, kept_secret};

const TARGET_HELP: Text = Text::new(
    "\"연결\" 탭의 호스트와 포트에는 SSH 서버 기준 DB 주소를 입력하세요",
    "In the \"Connection\" tab, enter the database host and port as seen from the SSH server",
);

/// SSH 탭의 입력란. 터널을 껐다 켜도 친 값은 남는다.
pub struct SshForm {
    enabled: bool,
    server: Entity<SshServerFields>,
    pub(super) jumps: JumpList,
    keychain_supported: bool,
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
        let kept = server.and_then(kept_secret);
        let enabled = ssh.is_some();
        Self {
            enabled,
            server: cx.new(|cx| {
                let supported = keychain_supported;
                let mut fields =
                    SshServerFields::new(&TUNNEL_IDS, server, kept, supported, window, cx);
                fields.set_off(!enabled, window, cx);
                fields
            }),
            jumps: JumpList::new(ssh.map_or_else(JumpServers::default, |ssh| ssh.jumps.clone())),
            keychain_supported,
        }
    }

    /// 지금 입력값.
    pub fn input(&self, cx: &App) -> SshInput {
        SshInput {
            enabled: self.enabled,
            server: self.server.read(cx).input(cx),
            jumps: self.jumps.servers().clone(),
        }
    }

    /// 친 SSH 비밀번호.
    pub fn typed_password(&self, cx: &App) -> SharedString {
        self.server.read(cx).typed_password(cx)
    }

    /// 친 키 암호.
    pub fn typed_passphrase(&self, cx: &App) -> SharedString {
        self.server.read(cx).typed_passphrase(cx)
    }

    /// 추가하거나 편집한 점프 서버에 친 비밀값.
    pub fn typed_jumps(&self) -> Vec<TypedJump<'_>> {
        self.jumps.typed()
    }

    /// 연결할 때 묻는 비밀값의 종류. 거칠 순서대로다. 터널을 쓰지 않거나 키체인에 두면 없다.
    pub fn asked_kinds(&self, cx: &App) -> Vec<SecretKind> {
        if !self.enabled {
            return Vec::new();
        }
        let server = match self.server.read(cx).asks() {
            Some(SshAuthKind::Password) => Some(SecretKind::SshPassword),
            Some(SshAuthKind::Key) => Some(SecretKind::SshPassphrase),
            Some(SshAuthKind::Agent) | None => None,
        };
        self.jumps.asked_kinds().chain(server).collect()
    }

    /// `slot`의 점프 서버의 주소.
    pub fn jump_address(&self, slot: JumpSlot) -> Option<String> {
        (self.jumps.servers().get(slot)).map(SshServerProfile::address)
    }

    /// 터널을 쓰지 않아 칸과 단추를 막는지.
    pub(super) fn is_off(&self) -> bool {
        !self.enabled
    }

    pub(super) fn keychain_supported(&self) -> bool {
        self.keychain_supported
    }

    fn set_enabled(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.enabled = on;
        self.server
            .update(cx, |server, cx| server.set_off(!on, window, cx));
        cx.notify();
    }

    /// SSH 서버의 칸.
    #[cfg(test)]
    pub fn server(&self) -> &Entity<SshServerFields> {
        &self.server
    }

    #[cfg(test)]
    pub fn field_state(
        &self,
        field: super::FormField,
        cx: &App,
    ) -> Option<Entity<gpui_kit::component::input::InputState>> {
        self.server.read(cx).field_state(field)
    }
}

impl Render for SshForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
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
            .child(self.server.clone())
            .child(help("conn-form-ssh-target-help", TARGET_HELP.get(), muted))
            .child(self.render_jumps(cx))
    }
}
