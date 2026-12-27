//! 연결 대화상자의 `연결 테스트`(#85): 지금 입력으로 연결 하나를 맺어 보고 바로 닫는다.
//!
//! - 저장과 같은 검증(`build_profile`)을 지나야 연결한다. 틀린 칸은 저장할 때처럼 그 칸의 오류로 보인다.
//! - 비밀값은 저장할 때와 같은 뜻으로 고른다: 친 값, 편집에서 비워 둔 키체인 칸은 저장된 값, 비우기를 골랐으면 빈 값.
//! - 연결할 때 묻는 비밀값은 대화상자 안에 테스트에만 쓰는 칸을 열어 받는다(#124). 칸이 없던 첫 누름은 칸만 열고 연결하지
//!   않는다. 비밀번호 없이 시도하면 서버에 로그인 실패가 남는다. 친 값은 저장하지 않고 폼과 함께 버린다.
//! - 처음 보는 SSH 호스트 키는 대화상자 안에서 믿지 않는다. 믿는 곳은 연결할 때의 확인 창 하나다.
//! - 결과 글은 연결 실패 글 함수만으로 만든다. 비밀값은 글에 넣지 않는다.
//! - 입력이 바뀌면 결과를 버리고, 진행 중이면 그 작업도 버린다. 대화상자를 닫으면 폼과 함께 버린다.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use dadb_config::{
    ConnectionId, ConnectionProfile, PasswordStorage, ProfileInput, SecretChange, SecretKind,
    Secrets, build_profile,
};
use dadb_core::{ConnectError, Driver, Password, SshFailure, TargetKind, Text, tr, tr_format};
use gpui_kit::component::input::Enter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    App, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, Styled as _, Task, Window,
};

use super::{ConnectionForm, input, jump_id, secret_place, wide_field};
use crate::connection_panel::connect_error_text;
use crate::connection_store::SecretRead;
use crate::language::width_by_language;
use crate::session;
use crate::tunnel::{TunnelOpener, TunnelRequest};

/// 성공한 테스트의 결과 글.
pub const TEST_PASSED_TEXT: Text = Text::new("연결했습니다", "Connected");
/// 테스트에만 쓰는 비밀값 칸 아래의 안내.
const ASKED_HELP: Text = Text::new(
    "저장하지 않습니다. 비워 두면 빈 값으로 테스트합니다",
    "This is not saved. If left empty, the test uses an empty value",
);
/// 테스트에만 쓰는 비밀값 칸의 이름표 폭. 가장 긴 이름표("테스트에 쓸 인증서 키 암호", "Client key passphrase for the
/// test")가 들어간다.
fn asked_label_width(with_jumps: bool) -> Pixels {
    if with_jumps {
        width_by_language(200., 232.)
    } else {
        width_by_language(168., 218.)
    }
}
/// 폼의 드라이버가 이 빌드에 없다(손으로 고친 연결 목록의 편집).
const NO_DRIVER_TEXT: Text = Text::new(
    "이 빌드에 없는 드라이버라 연결해 볼 수 없습니다",
    "Cannot test the connection because its driver is not in this build",
);

/// 테스트한 입력. 바뀌면 결과를 버린다. 비밀값은 글 대신 해시로 든다.
#[derive(PartialEq, Eq)]
pub(super) struct TestKey {
    driver: String,
    input: ProfileInput,
    secrets: u64,
}

/// 연결 테스트의 진행.
pub(super) enum TestState {
    Idle,
    /// 연결해 보는 중. 작업을 버리면 런타임의 연결 시도도 멈춘다.
    Running {
        key: TestKey,
        _task: Task<()>,
    },
    Done {
        key: TestKey,
        outcome: TestOutcome,
    },
}

/// 연결 테스트의 결과.
pub(super) enum TestOutcome {
    Passed,
    Failed(SharedString),
}

impl ConnectionForm {
    /// 지금 입력의 [`TestKey`].
    fn test_key(&self, cx: &App) -> TestKey {
        let ssh = self.ssh.read(cx);
        let mut hasher = DefaultHasher::new();
        (
            self.typed_password(cx).as_ref(),
            self.clearing_password(),
            ssh.typed_password(cx).as_ref(),
            ssh.typed_passphrase(cx).as_ref(),
            self.proxy.read(cx).typed_password(cx).as_ref(),
            self.client_cert.read(cx).typed_passphrase(cx).as_ref(),
        )
            .hash(&mut hasher);
        for jump in ssh.typed_jumps() {
            (jump.slot, jump.added, jump.password, jump.passphrase).hash(&mut hasher);
        }
        for (kind, state) in &self.asked {
            (*kind, state.read(cx).value().as_ref()).hash(&mut hasher);
        }
        TestKey {
            driver: self.driver_id(),
            input: self.input(cx),
            secrets: hasher.finish(),
        }
    }

    /// 지금 입력으로 연결해 보는 중인지. 버튼을 끄고 글을 바꾼다. 입력이 바뀐 테스트는 폼을 그릴 때 버리는데,
    /// 대화상자 바닥 줄은 같은 프레임에 폼보다 먼저 그려져 여기서도 입력을 본다(#85 최종 검토).
    pub fn testing(&self, cx: &App) -> bool {
        matches!(&self.test, TestState::Running { key, .. } if *key == self.test_key(cx))
    }

    /// 보일 테스트 결과.
    pub(super) fn test_outcome(&self) -> Option<&TestOutcome> {
        match &self.test {
            TestState::Done { outcome, .. } => Some(outcome),
            TestState::Idle | TestState::Running { .. } => None,
        }
    }

    /// 입력이 바뀌었으면 결과와 진행 중인 테스트를 버린다. 폼을 그릴 때마다 본다(SSH 탭의 칸이 바뀌어도 폼을 다시 그린다).
    pub(super) fn drop_stale_test(&mut self, cx: &App) {
        let key = match &self.test {
            TestState::Idle => return,
            TestState::Running { key, .. } | TestState::Done { key, .. } => key,
        };
        if *key != self.test_key(cx) {
            self.test = TestState::Idle;
        }
    }

    /// 지금 입력에서 연결할 때 묻는 비밀값의 종류.
    fn asked_kinds(&self, cx: &App) -> Vec<SecretKind> {
        if self.kind != TargetKind::Network {
            return Vec::new();
        }
        let password = (self.login.uses_password()
            && self.password_storage == PasswordStorage::Ask)
            .then_some(SecretKind::Password);
        let client_cert = (self.takes_client_cert())
            .then(|| self.client_cert.read(cx).asked_kind())
            .flatten();
        password
            .into_iter()
            .chain(self.proxy.read(cx).asked_kind(cx))
            .chain(self.ssh.read(cx).asked_kinds(cx))
            .chain(client_cert)
            .collect()
    }

    /// 더는 묻지 않는 비밀값의 칸을 친 값과 함께 버린다. 폼을 그릴 때마다 본다.
    pub(super) fn drop_stale_asked(&mut self, cx: &App) {
        if self.asked.is_empty() {
            return;
        }
        let kinds = self.asked_kinds(cx);
        self.asked.retain(|(kind, _)| kinds.contains(kind));
    }

    /// 묻는 비밀값인데 칸이 없는 것이 있으면 칸을 열고 첫 칸에 포커스를 준다. 이미 친 값은 둔다. 열었으면 `true`.
    fn open_asked(
        &mut self,
        kinds: &[SecretKind],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut opened = None;
        for kind in kinds {
            if self.asked.iter().any(|(shown, _)| shown == kind) {
                continue;
            }
            let state = input("", true, None, window, cx);
            opened.get_or_insert_with(|| state.clone());
            self.asked.push((*kind, state));
        }
        let Some(first) = opened else {
            return false;
        };
        self.asked
            .sort_by_key(|(kind, _)| kinds.iter().position(|listed| listed == kind));
        first.update(cx, |state, cx| state.focus(window, cx));
        true
    }

    /// 테스트에만 쓰는 비밀값 칸들. Enter는 테스트를 돌린다(대화상자의 저장이 아니다).
    pub(super) fn render_asked(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.asked.is_empty() {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        let ssh = self.ssh.read(cx);
        let label_width =
            asked_label_width(self.asked.iter().any(|(kind, _)| kind.jump().is_some()));
        let fields = self.asked.iter().map(|(kind, state)| {
            let place = (kind.jump()).and_then(|slot| Some((slot, ssh.jump_address(slot)?)));
            v_flex()
                .gap_1()
                .child(wide_field(
                    label_width,
                    asked_label(*kind),
                    asked_field_id(*kind),
                    state,
                    false,
                ))
                .children(
                    place.map(|(slot, place)| secret_place(label_width, slot, place.into(), muted)),
                )
        });
        Some(
            v_flex()
                .gap_2()
                .on_action(cx.listener(|this, _: &Enter, window, cx| {
                    if !this.testing(cx) {
                        this.run_test(window, cx);
                    }
                }))
                .children(fields)
                .child(
                    Label::new(ASKED_HELP.get())
                        .id("conn-form-test-asked-help")
                        .text_xs()
                        .text_color(muted),
                ),
        )
    }

    /// 테스트에만 쓰는 칸을 채운다.
    #[cfg(test)]
    pub fn fill_asked(
        &self,
        kind: SecretKind,
        secret: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (_, state) = self
            .asked
            .iter()
            .find(|(shown, _)| *shown == kind)
            .expect("묻는 칸이 열려 있다");
        let value = SharedString::from(secret.to_owned());
        state.update(cx, |state, cx| state.set_value(value, window, cx));
    }

    /// 지금 입력으로 연결해 본다. 검증에 걸리면 그 칸의 오류를 보이고 연결하지 않는다. 묻는 비밀값의 칸이 없으면 칸만 연다.
    pub fn run_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.test_key(cx);
        let id = self
            .original
            .as_ref()
            .map_or(ConnectionId(0), |profile| profile.id);
        let profile = match build_profile(id, &key.driver, &key.input) {
            Ok(profile) => profile,
            Err(error) => {
                self.test = TestState::Idle;
                self.set_error(Some(error), cx);
                return;
            }
        };
        self.error = None;
        let driver = self
            .tools
            .engines
            .iter()
            .find(|driver| driver.id() == key.driver)
            .cloned();
        let profile = driver
            .as_ref()
            .map(|_| profile.with_home(self.tools.home.as_deref()));
        let (driver, profile) = match (driver, profile) {
            (Some(driver), Some(Ok(profile))) => (driver, profile),
            (None, _) | (_, None) => {
                self.finish(key, TestOutcome::Failed(NO_DRIVER_TEXT.get().into()), cx);
                return;
            }
            (Some(_), Some(Err(err))) => {
                self.finish(key, TestOutcome::Failed(err.to_string().into()), cx);
                return;
            }
        };
        let asked: Vec<SecretKind> = (profile.secret_kinds().into_iter())
            .filter(|kind| profile.secret_storage(*kind) == Some(PasswordStorage::Ask))
            .collect();
        if self.open_asked(&asked, window, cx) {
            self.test = TestState::Idle;
            cx.notify();
            return;
        }
        let secrets = self.test_secrets(&profile, cx);
        let read = (!secrets.stored.is_empty()).then(|| {
            self.tools
                .store
                .read(cx)
                .read_secrets(id, secrets.stored.clone())
        });
        let tunnels = Arc::clone(&self.tools.tunnels);
        let task = cx.spawn_in(window, async move |form, cx| {
            let stored = match read {
                Some(read) => read.await,
                None => Vec::new(),
            };
            let outcome = connect_once(driver, &profile, tunnels, secrets, stored).await;
            form.update(cx, |form, cx| {
                if let TestState::Running { .. } = form.test {
                    let TestState::Running { key, .. } =
                        std::mem::replace(&mut form.test, TestState::Idle)
                    else {
                        return;
                    };
                    form.finish(key, outcome, cx);
                }
            })
            .ok();
        });
        self.test = TestState::Running { key, _task: task };
        cx.notify();
    }

    fn finish(&mut self, key: TestKey, outcome: TestOutcome, cx: &mut Context<Self>) {
        self.test = TestState::Done { key, outcome };
        cx.notify();
    }

    /// 종류마다 테스트에 쓸 비밀값. 저장할 때의 키체인 일([`secret_changes`])과 같은 뜻이다.
    fn test_secrets(&self, profile: &ConnectionProfile, cx: &App) -> TestSecrets {
        let changes = self.secret_changes(profile, cx);
        let mut secrets = TestSecrets::default();
        for kind in SecretKind::ALL {
            match (profile.secret_storage(kind), changes.get(kind)) {
                (None, _) => {}
                // 테스트에만 쓰는 칸의 값. 비워 두면 연결할 때처럼 빈 값이다.
                (Some(PasswordStorage::Ask), _) => {
                    let asked = self.asked.iter().find(|(shown, _)| *shown == kind);
                    if let Some((_, state)) = asked {
                        let typed = Password::new(state.read(cx).value().to_string());
                        secrets.known.set(kind, typed);
                    }
                }
                (Some(PasswordStorage::Keychain), SecretChange::Set(secret)) => {
                    secrets.known.set(kind, secret.clone());
                }
                // 편집에서 비워 둔 칸: 저장된 값을 쓴다.
                (Some(PasswordStorage::Keychain), SecretChange::Keep | SecretChange::Delete) => {
                    secrets.stored.push(kind);
                }
            }
        }
        secrets
    }
}

/// 테스트에 쓸 비밀값. 비밀번호를 담으므로 `Debug`를 두지 않는다.
#[derive(Default)]
struct TestSecrets {
    /// 친 값(새 값, 비우기를 고른 빈 값, 테스트에만 쓰는 칸의 값).
    known: Secrets,
    /// 키체인에서 읽을 종류.
    stored: Vec<SecretKind>,
}

/// 테스트에만 쓰는 칸의 이름표. 폼의 꺼진 비밀번호 칸과 이름이 갈려야 한다.
fn asked_label(kind: SecretKind) -> &'static str {
    match kind {
        SecretKind::Password => tr!("테스트에 쓸 비밀번호", "Password for the test"),
        SecretKind::SshPassword => tr!("테스트에 쓸 SSH 비밀번호", "SSH password for the test"),
        SecretKind::SshPassphrase => {
            tr!("테스트에 쓸 SSH 키 암호", "SSH key passphrase for the test")
        }
        SecretKind::ClientKeyPassphrase => {
            tr!(
                "테스트에 쓸 인증서 키 암호",
                "Client key passphrase for the test"
            )
        }
        SecretKind::ProxyPassword => {
            tr!("테스트에 쓸 프록시 비밀번호", "Proxy password for the test")
        }
        SecretKind::JumpPassword(_) => {
            tr!(
                "테스트에 쓸 점프 서버 비밀번호",
                "Jump server password for the test"
            )
        }
        SecretKind::JumpPassphrase(_) => {
            tr!(
                "테스트에 쓸 점프 서버 키 암호",
                "Jump key passphrase for the test"
            )
        }
    }
}

/// 테스트에만 쓰는 칸의 요소 id.
fn asked_field_id(kind: SecretKind) -> ElementId {
    match kind {
        SecretKind::Password => "conn-form-test-password".into(),
        SecretKind::SshPassword => "conn-form-test-ssh-password".into(),
        SecretKind::SshPassphrase => "conn-form-test-ssh-passphrase".into(),
        SecretKind::ClientKeyPassphrase => "conn-form-test-cert-passphrase".into(),
        SecretKind::ProxyPassword => "conn-form-test-proxy-password".into(),
        SecretKind::JumpPassword(slot) => jump_id("conn-form-test-jump-password", slot),
        SecretKind::JumpPassphrase(slot) => jump_id("conn-form-test-jump-passphrase", slot),
    }
}

/// 비밀값을 모아 연결 하나를 맺어 보고 결과를 돌려준다.
async fn connect_once(
    driver: Arc<dyn Driver>,
    profile: &ConnectionProfile,
    tunnels: Arc<dyn TunnelOpener>,
    secrets: TestSecrets,
    stored: Vec<(SecretKind, SecretRead)>,
) -> TestOutcome {
    let TestSecrets { mut known, .. } = secrets;
    for (kind, read) in stored {
        match read {
            Ok(Some(secret)) => known.set(kind, secret),
            // 저장된 값이 없다: 빈 값으로 연결한다(저장된 연결도 그렇게 연결하다 묻는다).
            Ok(None) => {}
            Err(err) => {
                let text = tr_format!(
                    "키체인에서 {}를 읽지 못했습니다: {err}",
                    "Could not read the {} from the keychain: {err}",
                    kind.label()
                );
                return TestOutcome::Failed(text.into());
            }
        }
    }
    let config = profile.config(&known);
    let tunnel = (profile.tunnel_config(&known)).map(|config| TunnelRequest {
        opener: tunnels,
        config,
    });
    match session::try_connect(driver, config, tunnel).await {
        Ok(()) => TestOutcome::Passed,
        Err(err) => TestOutcome::Failed(failure_text(&err).into()),
    }
}

/// 실패 글. 처음 보는 호스트 키는 믿을 곳(저장한 뒤 연결)을 알린다.
fn failure_text(err: &ConnectError) -> String {
    match err {
        ConnectError::Ssh(SshFailure::UnknownHostKey(key)) => tr_format!(
            "처음 보는 SSH 서버입니다({}:{}, 지문 {}). 저장한 뒤 연결하면 호스트 키를 확인하고 \
             신뢰할 수 있습니다",
            "This SSH server is unknown ({}:{}, fingerprint {}). Save and connect to verify its \
             host key and trust it",
            key.host,
            key.port,
            key.fingerprint
        ),
        err => connect_error_text(err),
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{ConnectError, SshFailure};

    use super::failure_text;
    use crate::fake_tunnel::fake_host_key;

    #[test]
    fn unknown_host_key_text_points_to_saving() {
        let err = ConnectError::Ssh(SshFailure::UnknownHostKey(Box::new(fake_host_key())));

        assert_eq!(
            failure_text(&err),
            "처음 보는 SSH 서버입니다(bastion.example.com:2222, 지문 \
             SHA256:8F9VQwK3dp7fwWLZK72t5hOPot34). 저장한 뒤 연결하면 호스트 키를 확인하고 신뢰할 \
             수 있습니다"
        );
    }
}
