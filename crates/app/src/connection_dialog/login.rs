//! 연결 창의 `인증` 상자(#181). 드라이버가 로그인 방법을 둘 이상 받을 때만 보인다.

use dadb_core::{LoginMethod, NetworkDefaults, TargetForm, Text};
use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};

use super::{ConnectionForm, NameSelect, NameSelectEvent};

const PASSWORD: Text = Text::new("사용자 이름과 비밀번호", "User name and password");
const WINDOWS_ACCOUNT: Text = Text::new("Windows 계정", "Windows account");
/// Windows 계정을 골랐을 때 상자 아래에 보인다.
pub(super) const WINDOWS_ACCOUNT_HELP: Text = Text::new(
    "이 앱을 실행한 Windows 계정으로 연결합니다. 비밀번호를 저장하거나 묻지 않습니다",
    "Connects as the Windows account that runs this app. No password is saved or asked for",
);

fn label(login: LoginMethod) -> &'static str {
    match login {
        LoginMethod::Password => PASSWORD.get(),
        LoginMethod::WindowsAccount => WINDOWS_ACCOUNT.get(),
    }
}

/// 고른 로그인 방법과 상자.
pub(super) struct LoginField {
    pub(super) chosen: LoginMethod,
    /// 상자의 목록. 하나면 상자를 보이지 않는다.
    options: Vec<LoginMethod>,
    pub(super) select: Entity<NameSelect>,
    _events: Subscription,
}

impl LoginField {
    /// `form`의 드라이버가 받는 방법에서 고른다. `saved`는 편집하는 연결의 방법이다. 이 OS의 드라이버가 받지 않아도(다른 PC에서
    /// 옮긴 연결 파일) 목록에 두어, 열어 보기만 해서는 바뀌지 않게 한다.
    pub(super) fn new(
        form: Option<TargetForm>,
        saved: Option<LoginMethod>,
        window: &mut Window,
        cx: &mut Context<ConnectionForm>,
    ) -> Self {
        let mut options = network(form).map_or_else(
            || LoginMethod::PASSWORD_ONLY.to_vec(),
            |defaults| defaults.logins.to_vec(),
        );
        if let Some(saved) = saved.filter(|saved| !options.contains(saved)) {
            options.push(saved);
        }
        let chosen = saved.unwrap_or_else(|| options.first().copied().unwrap_or_default());
        let index = options.iter().position(|login| *login == chosen);
        let names = options
            .iter()
            .map(|login| label(*login))
            .collect::<Vec<_>>();
        let select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(names),
                index.map(IndexPath::new),
                window,
                cx,
            )
        });
        let events = cx.subscribe_in(
            &select,
            window,
            |this, _, event: &NameSelectEvent, _, cx| {
                let SelectEvent::Confirm(Some(name)) = event else {
                    return;
                };
                let chosen = this
                    .login
                    .options
                    .iter()
                    .find(|login| label(**login) == *name);
                if let Some(chosen) = chosen.copied() {
                    this.apply_login(chosen, cx);
                }
            },
        );
        Self {
            chosen,
            options,
            select,
            _events: events,
        }
    }

    /// 고를 것이 있는지.
    pub(super) fn is_shown(&self) -> bool {
        self.options.len() > 1
    }

    pub(super) fn uses_password(&self) -> bool {
        self.chosen == LoginMethod::Password
    }
}

/// 네트워크 드라이버의 폼.
pub(super) fn network(form: Option<TargetForm>) -> Option<NetworkDefaults> {
    match form {
        Some(TargetForm::Network(defaults)) => Some(defaults),
        Some(TargetForm::File) | None => None,
    }
}
