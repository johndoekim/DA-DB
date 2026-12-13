//! 연결 대화상자의 `연결 테스트`(#85): 지금 입력으로 연결 하나를 맺어 보고 바로 닫는다.
//!
//! - 저장과 같은 검증(`build_profile`)을 지나야 연결한다. 틀린 칸은 저장할 때처럼 그 칸의 오류로 보인다.
//! - 비밀값은 저장할 때와 같은 뜻으로 고른다: 친 값, 편집에서 비워 둔 키체인 칸은 저장된 값, 비우기를 골랐으면 빈 값.
//!   연결할 때 묻는 비밀값은 넣지 않는다(칸이 꺼져 있다).
//! - 처음 보는 SSH 호스트 키는 대화상자 안에서 믿지 않는다. 믿는 곳은 연결할 때의 확인 창 하나다.
//! - 결과 글은 연결 실패 글 함수만으로 만든다. 비밀값은 글에 넣지 않는다.
//! - 입력이 바뀌면 결과를 버리고, 진행 중이면 그 작업도 버린다. 대화상자를 닫으면 폼과 함께 버린다.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use dadb_config::{
    ConnectionId, ConnectionProfile, PasswordStorage, ProfileInput, SecretChange, SecretKind,
    TypedSecrets, build_profile, secret_changes,
};
use dadb_core::{ConnectError, Driver, Password, SshFailure};
use gpui_kit::{App, Context, SharedString, Task, Window};

use super::ConnectionForm;
use crate::connection_panel::connect_error_text;
use crate::connection_store::SecretRead;
use crate::session;
use crate::tunnel::{TunnelOpener, TunnelRequest};

/// 성공한 테스트의 결과 글.
pub const TEST_PASSED_TEXT: &str = "연결했다";
/// 폼의 드라이버가 이 빌드에 없다(손으로 고친 연결 목록의 편집).
const NO_DRIVER_TEXT: &str = "이 빌드에 없는 드라이버라 연결해 볼 수 없다";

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
        )
            .hash(&mut hasher);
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

    /// 지금 입력으로 연결해 본다. 검증에 걸리면 그 칸의 오류를 보이고 연결하지 않는다.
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
                self.finish(key, TestOutcome::Failed(NO_DRIVER_TEXT.into()), cx);
                return;
            }
            (Some(_), Some(Err(err))) => {
                self.finish(key, TestOutcome::Failed(err.to_string().into()), cx);
                return;
            }
        };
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
        let password = self.typed_password(cx);
        let (ssh_password, ssh_passphrase) = {
            let ssh = self.ssh.read(cx);
            (ssh.typed_password(cx), ssh.typed_passphrase(cx))
        };
        let typed = TypedSecrets {
            password: self.typed_password_change(&password),
            ssh_password: &ssh_password,
            ssh_passphrase: &ssh_passphrase,
        };
        let changes = secret_changes(self.original.as_ref(), profile, &typed);
        let mut secrets = TestSecrets::default();
        for kind in SecretKind::ALL {
            match (profile.secret_storage(kind), changes.get(kind)) {
                (None, _) => {}
                (Some(PasswordStorage::Ask), _) => secrets.asked.push(kind),
                (Some(PasswordStorage::Keychain), SecretChange::Set(secret)) => {
                    secrets.known.push((kind, secret.clone()));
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
    /// 친 값(새 값, 비우기를 고른 빈 값).
    known: Vec<(SecretKind, Password)>,
    /// 키체인에서 읽을 종류.
    stored: Vec<SecretKind>,
    /// 연결할 때 묻는 종류. 넣지 않고 연결한다.
    asked: Vec<SecretKind>,
}

/// 비밀값을 모아 연결 하나를 맺어 보고 결과를 돌려준다.
async fn connect_once(
    driver: Arc<dyn Driver>,
    profile: &ConnectionProfile,
    tunnels: Arc<dyn TunnelOpener>,
    secrets: TestSecrets,
    stored: Vec<(SecretKind, SecretRead)>,
) -> TestOutcome {
    let TestSecrets {
        mut known, asked, ..
    } = secrets;
    for (kind, read) in stored {
        match read {
            Ok(Some(secret)) => known.push((kind, secret)),
            // 저장된 값이 없다: 빈 값으로 연결한다(저장된 연결도 그렇게 연결하다 묻는다).
            Ok(None) => {}
            Err(err) => {
                let text = format!("키체인에서 {}를 읽지 못했다: {err}", kind.label());
                return TestOutcome::Failed(text.into());
            }
        }
    }
    let (mut password, mut ssh_secret) = (None, None);
    for (kind, secret) in known {
        match kind {
            SecretKind::Password => password = Some(secret),
            // 프로필이 쓰는 SSH 종류는 하나다.
            SecretKind::SshPassword | SecretKind::SshPassphrase => ssh_secret = Some(secret),
        }
    }
    let config = profile.config(password);
    let tunnel = profile.ssh_config(ssh_secret).map(|config| TunnelRequest {
        opener: tunnels,
        config,
    });
    match session::try_connect(driver, config, tunnel).await {
        Ok(()) => TestOutcome::Passed,
        Err(err) => TestOutcome::Failed(failure_text(&err, &asked).into()),
    }
}

/// 실패 글. 처음 보는 호스트 키는 믿을 곳(저장한 뒤 연결)을 알린다. 묻는 비밀값을 넣지 않았으면 덧붙인다.
fn failure_text(err: &ConnectError, asked: &[SecretKind]) -> String {
    let text = match err {
        ConnectError::Ssh(SshFailure::UnknownHostKey(key)) => format!(
            "처음 보는 SSH 서버다({}:{}, 지문 {}). 저장한 뒤 연결하면 호스트 키를 확인하고 믿을 수 있다",
            key.host, key.port, key.fingerprint
        ),
        err => connect_error_text(err),
    };
    if asked.is_empty() {
        return text;
    }
    let labels: Vec<&str> = asked.iter().map(|kind| kind.label()).collect();
    format!(
        "{text}. 연결할 때 묻는 {}는 넣지 않고 연결해 봤다",
        labels.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use dadb_config::SecretKind;
    use dadb_core::{ConnectError, SshFailure};

    use super::failure_text;
    use crate::fake_tunnel::fake_host_key;

    #[test]
    fn unknown_host_key_text_points_to_saving() {
        let err = ConnectError::Ssh(SshFailure::UnknownHostKey(Box::new(fake_host_key())));

        assert_eq!(
            failure_text(&err, &[]),
            "처음 보는 SSH 서버다(bastion.example.com:2222, 지문 SHA256:8F9VQwK3dp7fwWLZK72t5hOPot34). \
             저장한 뒤 연결하면 호스트 키를 확인하고 믿을 수 있다"
        );
    }

    #[test]
    fn asked_secrets_are_mentioned() {
        let err = ConnectError::UnsupportedTarget;

        assert_eq!(
            failure_text(&err, &[SecretKind::Password, SecretKind::SshPassword]),
            "연결 설정이 드라이버와 맞지 않는다. 연결을 새로 만든다. 연결할 때 묻는 비밀번호, SSH \
             비밀번호는 넣지 않고 연결해 봤다"
        );
    }
}
