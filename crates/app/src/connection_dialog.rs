//! 연결 편집 대화상자와 삭제 확인.
//!
//! 입력값 검증은 여기서만 한다. 검증에 실패하면 대화상자 안에 문구를 보이고 닫지 않는다. 연결 상태는
//! 건드리지 않는다(실제 연결을 시도하지 않았으므로).
//!
//! GPUI Kit의 대화상자 빌더는 다시 불릴 수 있어서, 입력 상태(엔티티)는 열기 전에 만들어 넘긴다.

mod client_cert;
mod connection_test;
mod jumps;
mod login;
mod proxy;
mod ssh;
mod ssh_server;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use dadb_config::{
    ClientCertInput, ConnectionId, ConnectionProfile, ConnectionTag, FieldError, FieldSection,
    JumpSlot, NetworkProfile, PasswordStorage, ProfileInput, ProfileTarget, SecretChanges,
    SecretKind, Secrets, TlsKind, TypedPassword, TypedSecrets, build_profile, secret_changes,
};
use dadb_core::{
    AccessMode, ClientCertSupport, CommitMode, CreateFileError, Driver, HostForm, LoginMethod,
    Password, TargetForm, TargetKind, Text, TlsMode, split_instance, tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Pixels, Render, SharedString, Styled as _, Subscription,
    Task, TestSupportExt as _, Window, div, px,
};

use crate::confirm_dialog::{
    FocusOnDialog, close_finished, confirm_footer, losing_edits_text, rollback_text,
};
use crate::connection_store::ConnectionStore;
use crate::dialog_style::{dialog_body, footer_gap, main_action, open_dialog};
use crate::driver_choice::DriverChoice;
use crate::language::width_by_language;
use crate::run_guard::LosingWork;
use crate::runtime;
use crate::single_line::single_line_input;
use crate::tab_item::tab_item;
use crate::tunnel::TunnelOpener;

use self::client_cert::ClientCertForm;
use self::connection_test::{TestOutcome, TestState};
use self::login::{LoginField, WINDOWS_ACCOUNT_HELP};
use self::proxy::ProxyForm;
use self::ssh::SshForm;

/// 편집 폼의 이름표 칸의 폭. 가장 긴 이름표("SSH 사용자", "Connection name")가 들어간다.
fn form_label_width() -> Pixels {
    width_by_language(88., 116.)
}

/// 비밀값 묻기의 이름표 칸의 폭. 가장 긴 이름표("인증서 키 암호", "Client key passphrase")가 들어간다.
fn prompt_label_width(with_jumps: bool) -> Pixels {
    if with_jumps {
        width_by_language(128., 160.)
    } else {
        width_by_language(108., 148.)
    }
}

/// 이름표 칸과 간격만큼 들여 쓴 자리(입력란의 왼쪽 끝).
fn indent() -> Pixels {
    form_label_width() + px(8.)
}

/// 포트 칸의 폭.
const PORT_WIDTH: Pixels = px(70.);

const DEFAULT_HOST: &str = "localhost";
/// 편집에서 비밀번호 입력란을 비워 두면 키체인 값을 바꾸지 않는다는 안내.
const KEEP_PASSWORD_HINT: Text = Text::new(
    "비워 두면 바꾸지 않습니다",
    "Leave empty to keep it unchanged",
);
/// 새 키 암호 칸(SSH 키, 인증서의 키)의 안내.
const NO_PASSPHRASE_HINT: Text = Text::new(
    "암호가 없는 키면 비워 두세요",
    "Leave empty if the key has no passphrase",
);
const CLEAR_PASSWORD_LABEL: Text = Text::new("빈 비밀번호로 바꾸기", "Change to an empty password");
const KEYCHAIN_UNSUPPORTED: Text = Text::new(
    "이 OS에서는 아직 키체인을 쓰지 않습니다. 연결할 때 묻습니다",
    "The keychain is not supported on this OS yet. You will be asked when you connect",
);
/// 호스트에 인스턴스를 적어 포트 칸이 꺼졌을 때 보인다(#181).
const FINDS_PORT_HELP: Text = Text::new(
    "인스턴스의 포트는 연결할 때 서버에 물어 찾습니다",
    "The port of the instance is found by asking the server when you connect",
);
const PRODUCTION_HELP: Text = Text::new(
    "목록과 작업 영역에 빨간색으로 표시합니다",
    "Shown in red in the list and the work area",
);
const READ_ONLY_HELP: Text = Text::new(
    "DB가 쓰기를 거부합니다. 실수 방지용이며 DB 권한을 대신하지 않습니다",
    "The database rejects writes. This prevents mistakes and does not replace database permissions",
);
const MANUAL_COMMIT_HELP: Text = Text::new(
    "커밋이나 롤백을 누를 때까지 변경이 트랜잭션에 남습니다. 연결된 동안 에디터 위에서 바꿀 수 \
     있습니다",
    "Changes stay in the transaction until you commit or roll back. You can switch this above the \
     editor while connected",
);
/// 읽기 전용이면 수동 커밋 칸 아래에 보인다(#63 최종 검토). 칸의 값은 남아 읽기 전용을 끄면 그 값으로 연결한다.
const MANUAL_COMMIT_READ_ONLY_HELP: Text = Text::new(
    "읽기 전용이면 자동 커밋으로 연결합니다. 조회로 열린 트랜잭션이 잠금을 쥔 채 남지 않게 합니다",
    "Read-only connections use auto-commit, so a transaction opened by a query does not keep \
     holding locks",
);

/// 이름 목록에서 하나를 고르는 상자의 상태. TLS 모드는 [`TlsKind::ALL`]의 이름, DB는 드라이버 이름이다.
type NameSelect = SelectState<SearchableVec<&'static str>>;
type NameSelectEvent = SelectEvent<SearchableVec<&'static str>>;

/// 편집 폼의 입력란. 테스트가 값을 채우고 읽을 때 쓴다.
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub enum FormField {
    Name,
    Host,
    Port,
    User,
    Password,
    Database,
    CaFile,
    Path,
    SshHost,
    SshPort,
    SshUser,
    SshKeyFile,
    SshPassword,
    SshPassphrase,
    ProxyHost,
    ProxyPort,
    ProxyUser,
    ProxyPassword,
    ClientCertFile,
    ClientKeyFile,
    ClientKeyPassphrase,
}

/// 편집에서 저장된 비밀번호를 빈 비밀번호로 바꿀지(#72).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasswordClear {
    /// 비밀번호 칸을 따른다(비워 두면 바꾸지 않는다).
    Keep,
    /// 빈 비밀번호로 바꾼다. 비밀번호 칸은 비우고 막는다.
    ClearToEmpty,
}

/// 네트워크 DB 폼의 탭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormTab {
    Connection,
    Ssh,
    Proxy,
    /// 인증서를 받는 드라이버에만 있다(#182).
    ClientCert,
}

impl FormTab {
    fn label(self) -> &'static str {
        match self {
            Self::Connection => tr!("연결", "Connection"),
            Self::Ssh => tr!("SSH 터널", "SSH tunnel"),
            Self::Proxy => tr!("프록시", "Proxy"),
            Self::ClientCert => tr!("클라이언트 인증서", "Client certificate"),
        }
    }
}

/// 대화상자의 DB 칸.
enum DriverField {
    /// 새 연결: 드라이버를 고른다.
    Choose {
        drivers: Vec<DriverChoice>,
        select: Entity<NameSelect>,
        /// 고른 드라이버의 자리. 선택 상자의 값과 같다.
        index: usize,
        _events: Subscription,
    },
    /// 편집: 프로필의 드라이버를 보이기만 한다. 이 빌드에 없는 드라이버면 id를 이름으로 보인다.
    Fixed {
        id: String,
        name: SharedString,
        /// 이 빌드에 있는 드라이버.
        known: Option<DriverChoice>,
    },
}

impl DriverField {
    /// 지금 드라이버의 입력란 모양. 이 빌드에 없는 드라이버면 `None`이다.
    fn form(&self) -> Option<TargetForm> {
        self.choice().map(|choice| choice.form)
    }

    /// 지금 드라이버. 이 빌드에 없는 드라이버면 `None`이다.
    fn choice(&self) -> Option<&DriverChoice> {
        match self {
            Self::Choose { drivers, index, .. } => drivers.get(*index),
            Self::Fixed { known, .. } => known.as_ref(),
        }
    }
}

/// 연결 편집 폼(대화상자 내용).
pub struct ConnectionForm {
    driver: DriverField,
    /// 지금 그리는 입력란의 모양. 새 연결은 고른 드라이버의 모양, 편집은 프로필의 모양이다.
    kind: TargetKind,
    /// 포트·사용자·DB 이름 칸에 마지막으로 넣은 드라이버 기본값. DB를 바꾸면 이 값 그대로인 칸만 새
    /// 드라이버의 기본값으로 바꾼다(사용자가 고친 값은 둔다).
    shown_defaults: [String; 3],
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    database: Entity<InputState>,
    /// 로그인하는 방법(#181). Windows 계정이면 사용자와 비밀번호 칸을 쓸 수 없지만 친 값은 지우지 않는다.
    login: LoginField,
    /// DB 비밀번호를 둘 곳. 키체인을 쓸 수 없으면 늘 묻기다.
    password_storage: PasswordStorage,
    /// "빈 비밀번호로 바꾸기". 원래 키체인에 둔 연결을 편집할 때만 보인다.
    clear_password: PasswordClear,
    keychain_supported: bool,
    /// 편집이면 원래 프로필, 새 연결이면 `None`. 저장할 때 키체인에 할 일을 정한다.
    original: Option<ConnectionProfile>,
    tls_select: Entity<NameSelect>,
    /// 고른 TLS 모드의 종류. 선택 상자의 값과 같다.
    tls: TlsKind,
    /// CA 파일 경로. 검증 모드가 아니면 쓸 수 없지만 친 값은 지우지 않는다(모드를 다시 바꿀 때 남는다).
    ca_file: Entity<InputState>,
    /// 파일 DB의 경로. 네트워크 모양으로 바꿔도 친 값은 대화상자를 닫을 때까지 남는다.
    path: Entity<InputState>,
    /// 쓰기를 허용하는지. 편집이면 프로필의 값, 새 연결이면 읽기·쓰기다.
    access: AccessMode,
    /// 연결 표시. 편집이면 프로필의 값, 새 연결이면 표시 없음이다.
    tag: ConnectionTag,
    /// 커밋 방식(#63). 운영 DB를 켜면 수동이 된다.
    commit: CommitMode,
    /// SSH 터널 탭.
    ssh: Entity<SshForm>,
    /// 프록시 탭(#184).
    proxy: Entity<ProxyForm>,
    /// 클라이언트 인증서 탭(#182).
    client_cert: Entity<ClientCertForm>,
    /// 네트워크 DB에서 보이는 탭.
    tab: FormTab,
    error: Option<FieldError>,
    /// 드라이버와 연결 테스트에 드는 것(#85).
    tools: FormTools,
    /// `연결 테스트`의 진행과 결과.
    test: TestState,
    /// 연결할 때 묻는 비밀값을 `연결 테스트`에만 쓰려고 받는 칸(#124). 누르기 전에는 비어 있다.
    asked: Vec<(SecretKind, Entity<InputState>)>,
    /// 마지막 `새 파일…`의 결과 줄.
    file_note: Option<FileNote>,
    /// 저장 창을 띄웠거나 파일을 만드는 중인 `새 파일…`. 그동안 버튼을 끈다.
    creating: Option<Task<()>>,
    _tls_events: Subscription,
    /// 호스트에 인스턴스를 적으면 포트 칸이 꺼진다(#181).
    _host_events: Subscription,
}

/// 폼이 드라이버를 쓰는 일(새 파일, 연결 테스트, #85)에 드는 것. 화면이 만들어 준다.
pub struct FormTools {
    /// 이 빌드의 드라이버. 폼의 DB 칸 목록이 된다.
    pub engines: Vec<Arc<dyn Driver>>,
    /// 편집에서 비워 둔 키체인 칸의 저장된 값을 연결 테스트가 읽는다.
    pub store: Entity<ConnectionStore>,
    pub tunnels: Arc<dyn TunnelOpener>,
    /// 사용자 폴더. 연결 테스트가 경로의 앞 `~`를 연결할 때처럼 푼다.
    pub home: Option<PathBuf>,
}

/// `새 파일…`(#85)의 결과 줄.
enum FileNote {
    /// 만들었다. 글에 경로가 든다(대화상자를 취소해도 파일은 남는다).
    Created(SharedString),
    /// 만들지 않았다.
    Refused(SharedString),
}

/// `새 파일…` 저장 창의 처음 이름.
const NEW_FILE_NAME: Text = Text::new("새 DB.sqlite", "New database.sqlite");
/// 고른 경로에 파일이 이미 있다. 그 파일은 건드리지 않았다.
const FILE_EXISTS_TEXT: Text = Text::new(
    "이미 있는 파일이라 만들지 않았습니다. 그 파일을 쓰려면 찾아보기로 선택하세요",
    "The file already exists, so it was not created. To use it, choose it with Browse",
);

fn input(
    value: &str,
    masked: bool,
    placeholder: Option<&'static str>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let value = SharedString::from(value.to_owned());
    cx.new(|cx| {
        let state = InputState::new(window, cx)
            .default_value(value)
            .masked(masked);
        match placeholder {
            Some(placeholder) => state.placeholder(placeholder),
            None => state,
        }
    })
}

impl ConnectionForm {
    /// `profile`이 있으면 편집, 없으면 새 연결이다. 새 연결의 DB는 `tools.engines`의 첫 드라이버로 시작한다.
    /// 편집할 때 비밀번호는 키체인에서 읽지 않는다.
    pub fn new(
        profile: Option<&ConnectionProfile>,
        tools: FormTools,
        keychain_supported: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let drivers: Vec<DriverChoice> = tools
            .engines
            .iter()
            .map(|driver| DriverChoice::of(driver.as_ref()))
            .collect();
        let previous = profile.and_then(ConnectionProfile::password_storage);
        let network = profile.and_then(ConnectionProfile::network);
        let first = drivers.first().copied();
        let kind = match (profile, first) {
            (Some(profile), _) => profile.target.kind(),
            (None, Some(first)) => first.form.kind(),
            (None, None) => TargetKind::Network,
        };
        // 새 연결은 첫 드라이버의 기본값으로 시작한다. 파일 드라이버면 네트워크 칸은 비워 둔다.
        let defaults = match first.map(|choice| choice.form) {
            Some(TargetForm::Network(defaults)) if profile.is_none() => [
                defaults.port.to_string(),
                defaults.user.to_owned(),
                defaults.database.to_owned(),
            ],
            _ => Default::default(),
        };
        let [port, user, database] = match network {
            Some(n) => [n.port.to_string(), n.user.clone(), n.database.clone()],
            None => defaults.clone(),
        };
        let hint =
            (previous == Some(PasswordStorage::Keychain)).then_some(KEEP_PASSWORD_HINT.get());
        let password_storage = if keychain_supported && previous != Some(PasswordStorage::Ask) {
            PasswordStorage::Keychain
        } else {
            PasswordStorage::Ask
        };
        let tls = network.map_or(TlsKind::NEW_CONNECTION, |n| TlsKind::of(&n.tls));
        let (tls_select, tls_events) = tls_select(tls, window, cx);
        let driver = driver_field(profile, drivers, window, cx);
        let ca_file = input(
            &network.map_or_else(String::new, |n| ca_file_text(&n.tls)),
            false,
            None,
            window,
            cx,
        );
        let path = match profile.map(|p| &p.target) {
            Some(ProfileTarget::File { path }) => path.display().to_string(),
            _ => String::new(),
        };
        let login = LoginField::new(driver.form(), network.map(|n| n.login), window, cx);
        let (host, host_events) = host_input(network, window, cx);
        let form = Self {
            driver,
            kind,
            shown_defaults: defaults,
            name: input(
                profile.map_or("", |p| p.name.as_str()),
                false,
                None,
                window,
                cx,
            ),
            host,
            port: input(&port, false, None, window, cx),
            user: input(&user, false, None, window, cx),
            password: input("", true, hint, window, cx),
            database: input(&database, false, None, window, cx),
            login,
            password_storage,
            clear_password: PasswordClear::Keep,
            keychain_supported,
            original: profile.cloned(),
            tls_select,
            tls,
            ca_file,
            path: input(&path, false, None, window, cx),
            access: profile.map_or(AccessMode::ReadWrite, |p| p.access),
            tag: profile.map_or(ConnectionTag::Untagged, |p| p.tag),
            commit: profile.map_or(CommitMode::Auto, |p| p.commit),
            ssh: cx.new(|cx| SshForm::new(profile, keychain_supported, window, cx)),
            proxy: cx.new(|cx| ProxyForm::new(profile, keychain_supported, window, cx)),
            client_cert: cx.new(|cx| ClientCertForm::new(profile, keychain_supported, window, cx)),
            tab: FormTab::Connection,
            error: None,
            tools,
            test: TestState::Idle,
            asked: Vec::new(),
            file_note: None,
            creating: None,
            _tls_events: tls_events,
            _host_events: host_events,
        };
        form.apply_password_state(window, cx);
        form.apply_ca_file_state(window, cx);
        form
    }

    /// 지금 입력값.
    pub fn input(&self, cx: &App) -> ProfileInput {
        let value = |state: &Entity<InputState>| state.read(cx).value().to_string();
        ProfileInput {
            name: value(&self.name),
            kind: self.kind,
            host: value(&self.host),
            port: value(&self.port),
            login: self.login.chosen,
            user: value(&self.user),
            database: value(&self.database),
            password: self.password_storage,
            tls: self.tls,
            ca_file: value(&self.ca_file),
            client_cert: if self.takes_client_cert() {
                self.client_cert.read(cx).input(cx)
            } else {
                ClientCertInput::off()
            },
            path: value(&self.path),
            access: self.access,
            tag: self.tag,
            commit: if self.takes_manual_commit() {
                self.commit
            } else {
                CommitMode::Auto
            },
            ssh: self.ssh.read(cx).input(cx),
            proxy: self.proxy.read(cx).input(cx),
        }
    }

    /// 저장할 연결의 드라이버 id. 새 연결은 고른 드라이버, 편집은 프로필의 드라이버다.
    pub fn driver_id(&self) -> String {
        match &self.driver {
            DriverField::Choose { drivers, index, .. } => drivers
                .get(*index)
                .map_or_else(String::new, |choice| choice.id.to_owned()),
            DriverField::Fixed { id, .. } => id.clone(),
        }
    }

    fn is_edit(&self) -> bool {
        matches!(self.driver, DriverField::Fixed { .. })
    }

    /// DB 칸에서 `index` 자리의 드라이버를 골랐다. 입력란을 그 모양으로 바꾸고, 포트·사용자·DB 이름 칸
    /// 가운데 앞 드라이버의 기본값 그대로인 칸만 새 기본값으로 바꾼다. 파일 모양으로 바꿔도 네트워크 칸의
    /// 값은 남는다.
    fn apply_driver(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let DriverField::Choose {
            drivers,
            index: current,
            ..
        } = &mut self.driver
        else {
            return;
        };
        let Some(choice) = drivers.get(index).copied() else {
            return;
        };
        *current = index;
        self.kind = choice.form.kind();
        if let TargetForm::Network(defaults) = choice.form {
            let next = [
                defaults.port.to_string(),
                defaults.user.to_owned(),
                defaults.database.to_owned(),
            ];
            let fields = [&self.port, &self.user, &self.database];
            for ((state, shown), value) in fields.into_iter().zip(&self.shown_defaults).zip(&next) {
                if state.read(cx).value().as_ref() == shown.as_str() {
                    let value = SharedString::from(value.clone());
                    state.update(cx, |state, cx| state.set_value(value, window, cx));
                }
            }
            self.shown_defaults = next;
            self.login = LoginField::new(Some(choice.form), None, window, cx);
        }
        if !self.tabs().contains(&self.tab) {
            self.tab = FormTab::Connection;
        }
        cx.notify();
    }

    /// `인증` 상자에서 골랐다(#181).
    fn apply_login(&mut self, login: LoginMethod, cx: &mut Context<Self>) {
        self.login.chosen = login;
        cx.notify();
    }

    /// 호스트 칸에 인스턴스를 적어 드라이버가 포트를 찾는지(#181).
    fn finds_port(&self, cx: &App) -> bool {
        login::network(self.driver.form())
            .is_some_and(|defaults| defaults.host == HostForm::AddressOrInstance)
            && split_instance(&self.host.read(cx).value()).1.is_some()
    }

    /// 드라이버가 클라이언트 인증서를 받는지(#182). 이 빌드에 없는 드라이버의 연결은 저장된 인증서가 있으면 받는 것으로 본다. 이름만
    /// 고쳐 저장해도 설정이 사라지지 않게 하려는 것이다.
    fn takes_client_cert(&self) -> bool {
        match login::network(self.driver.form()) {
            Some(defaults) => defaults.client_cert == ClientCertSupport::Supported,
            None => {
                (self.original.as_ref()).is_some_and(|original| original.client_cert().is_some())
            }
        }
    }

    /// 수동 커밋을 고를 수 있는지. 트랜잭션이 없는 DB(#185)는 칸을 보이지 않는다. 이 빌드에 없는 드라이버의 연결은 저장된 값을
    /// 그대로 보인다.
    fn takes_manual_commit(&self) -> bool {
        self.driver
            .choice()
            .is_none_or(|choice| choice.dialect.has_transactions())
    }

    /// 보이는 탭. 순서대로다.
    fn tabs(&self) -> Vec<FormTab> {
        let mut tabs = vec![FormTab::Connection, FormTab::Ssh, FormTab::Proxy];
        if self.takes_client_cert() {
            tabs.push(FormTab::ClientCert);
        }
        tabs
    }

    /// DB 칸에서 이름이 `name`인 드라이버의 자리.
    fn driver_index(&self, name: &str) -> Option<usize> {
        match &self.driver {
            DriverField::Choose { drivers, .. } => {
                drivers.iter().position(|choice| choice.name == name)
            }
            DriverField::Fixed { .. } => None,
        }
    }

    /// DB 칸에서 `index` 자리를 고른 것처럼 한다. 선택 상자가 고를 때처럼 값을 바꾸고 `Confirm`을 보내므로
    /// 폼은 실제와 같은 구독으로 받는다(바뀐 칸은 이 갱신이 끝난 뒤에 보인다).
    #[cfg(test)]
    pub fn set_driver(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let DriverField::Choose {
            drivers, select, ..
        } = &self.driver
        else {
            return;
        };
        let name = drivers.get(index).map(|choice| choice.name);
        select.update(cx, |select, cx| {
            select.set_selected_index(Some(IndexPath::new(index)), window, cx);
            cx.emit(SelectEvent::Confirm(name));
        });
    }

    /// DB 칸의 목록. 편집이면 비어 있다.
    #[cfg(test)]
    pub fn driver_names(&self) -> Vec<&'static str> {
        match &self.driver {
            DriverField::Choose { drivers, .. } => {
                drivers.iter().map(|choice| choice.name).collect()
            }
            DriverField::Fixed { .. } => Vec::new(),
        }
    }

    /// DB 칸에 보이는 드라이버 이름.
    #[cfg(test)]
    pub fn selected_driver(&self, cx: &App) -> Option<String> {
        match &self.driver {
            DriverField::Choose { select, .. } => select
                .read(cx)
                .selected_value()
                .map(|name| (*name).to_owned()),
            DriverField::Fixed { name, .. } => Some(name.to_string()),
        }
    }

    #[cfg(test)]
    pub fn field_text(&self, field: FormField, cx: &App) -> String {
        self.field_state(field, cx).read(cx).value().to_string()
    }

    /// 칸에 포커스를 준다.
    #[cfg(test)]
    pub fn focus_field(&self, field: FormField, window: &mut Window, cx: &mut App) {
        self.field_state(field, cx)
            .update(cx, |state, cx| state.focus(window, cx));
    }

    #[cfg(test)]
    pub fn field_enabled(&self, field: FormField, cx: &App) -> bool {
        let state = self.field_state(field, cx).read(cx);
        !state.presentation().is_disabled()
    }

    #[cfg(test)]
    pub fn ssh_form(&self) -> &Entity<SshForm> {
        &self.ssh
    }

    #[cfg(test)]
    fn field_state(&self, field: FormField, cx: &App) -> Entity<InputState> {
        if let Some(state) = self.ssh.read(cx).field_state(field, cx) {
            return state;
        }
        if let Some(state) = self.proxy.read(cx).field_state(field) {
            return state.clone();
        }
        if let Some(state) = self.client_cert.read(cx).field_state(field) {
            return state.clone();
        }
        let state = match field {
            FormField::Name => &self.name,
            FormField::Host => &self.host,
            FormField::Port => &self.port,
            FormField::User => &self.user,
            FormField::Password => &self.password,
            FormField::Database => &self.database,
            FormField::CaFile => &self.ca_file,
            FormField::Path => &self.path,
            FormField::SshHost
            | FormField::SshPort
            | FormField::SshUser
            | FormField::SshKeyFile
            | FormField::SshPassword
            | FormField::SshPassphrase
            | FormField::ProxyHost
            | FormField::ProxyPort
            | FormField::ProxyUser
            | FormField::ProxyPassword
            | FormField::ClientCertFile
            | FormField::ClientKeyFile
            | FormField::ClientKeyPassphrase => panic!("다른 탭의 칸은 위에서 찾는다"),
        };
        state.clone()
    }

    pub fn typed_password(&self, cx: &App) -> SharedString {
        self.password.read(cx).value()
    }

    /// "빈 비밀번호로 바꾸기"를 보일지. 원래 키체인에 두었고 지금도 키체인에 두는 편집이다.
    fn can_clear_password(&self) -> bool {
        self.login.uses_password()
            && self.password_storage == PasswordStorage::Keychain
            && self
                .original
                .as_ref()
                .and_then(ConnectionProfile::password_storage)
                == Some(PasswordStorage::Keychain)
    }

    /// 빈 비밀번호로 바꾸는지. 확인란이 보이지 않으면 켜 두었어도 따르지 않는다.
    fn clearing_password(&self) -> bool {
        self.can_clear_password() && self.clear_password == PasswordClear::ClearToEmpty
    }

    /// 비밀번호 칸을 막는지: 비밀번호로 로그인하지 않거나, 연결할 때 묻거나, 빈 비밀번호로 바꾼다.
    fn password_disabled(&self) -> bool {
        self.password_storage == PasswordStorage::Ask || self.clearing_password()
    }

    /// `profile`로 저장할 때 종류마다 키체인에 할 일. 친 비밀값을 모두 본다.
    fn secret_changes(&self, profile: &ConnectionProfile, cx: &App) -> SecretChanges {
        let password = self.typed_password(cx);
        let ssh = self.ssh.read(cx);
        let jumps = ssh.typed_jumps();
        let typed = TypedSecrets {
            password: self.typed_password_change(&password),
            proxy_password: &self.proxy.read(cx).typed_password(cx),
            ssh_password: &ssh.typed_password(cx),
            ssh_passphrase: &ssh.typed_passphrase(cx),
            client_key_passphrase: &self.client_cert.read(cx).typed_passphrase(cx),
            jumps: &jumps,
        };
        secret_changes(self.original.as_ref(), profile, &typed)
    }

    /// 저장할 DB 비밀번호 칸.
    fn typed_password_change<'a>(&self, typed: &'a str) -> TypedPassword<'a> {
        if self.clearing_password() {
            TypedPassword::ClearToEmpty
        } else {
            TypedPassword::Typed(typed)
        }
    }

    /// 검증 오류를 보인다. 오류가 난 칸의 탭을 연다.
    pub fn set_error(&mut self, error: Option<FieldError>, cx: &mut Context<Self>) {
        self.error = error;
        if let Some(error) = error {
            self.tab = match error.section() {
                FieldSection::Server => FormTab::Connection,
                FieldSection::Ssh => FormTab::Ssh,
                FieldSection::Proxy => FormTab::Proxy,
                FieldSection::ClientCert => FormTab::ClientCert,
            };
        }
        cx.notify();
    }

    /// "비밀번호를 키체인에 저장"을 켜거나 끈다. 끄면 비밀번호 입력란을 쓸 수 없다.
    pub fn set_save_password(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.password_storage = if on && self.keychain_supported {
            PasswordStorage::Keychain
        } else {
            PasswordStorage::Ask
        };
        self.apply_password_state(window, cx);
        cx.notify();
    }

    /// "빈 비밀번호로 바꾸기"를 켜거나 끈다(#72). 켜면 비밀번호 칸을 비우고 막는다.
    pub fn set_clear_password(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_password = if on {
            PasswordClear::ClearToEmpty
        } else {
            PasswordClear::Keep
        };
        if on {
            self.password
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.apply_password_state(window, cx);
        cx.notify();
    }

    /// 비밀번호 칸을 쓸 수 있는지와 안내를 맞춘다.
    fn apply_password_state(&self, window: &mut Window, cx: &mut Context<Self>) {
        let disabled = self.password_disabled();
        let keep_hint = !self.clearing_password()
            && self
                .original
                .as_ref()
                .and_then(ConnectionProfile::password_storage)
                == Some(PasswordStorage::Keychain);
        self.password.update(cx, |state, cx| {
            state.set_disabled(disabled, cx);
            state.set_placeholder(
                if keep_hint {
                    KEEP_PASSWORD_HINT.get()
                } else {
                    ""
                },
                window,
                cx,
            );
        });
    }

    /// "운영 DB"를 켜거나 끈다. 켜면 읽기 전용과 수동 커밋도 켠다(사용자가 다시 끌 수 있다). 끄면 둘 다 그대로
    /// 둔다. 안전한 쪽이다.
    pub fn set_production(&mut self, on: bool, _: &mut Window, cx: &mut Context<Self>) {
        if on {
            self.tag = ConnectionTag::Production;
            self.access = AccessMode::ReadOnly;
            self.commit = CommitMode::Manual;
        } else {
            self.tag = ConnectionTag::Untagged;
        }
        cx.notify();
    }

    /// "읽기 전용"을 켜거나 끈다.
    pub fn set_read_only(&mut self, on: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.access = if on {
            AccessMode::ReadOnly
        } else {
            AccessMode::ReadWrite
        };
        cx.notify();
    }

    #[cfg(test)]
    pub fn read_only_checked(&self) -> bool {
        self.access == AccessMode::ReadOnly
    }

    /// "수동 커밋"을 켜거나 끈다(#63).
    pub fn set_manual_commit(&mut self, on: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.commit = if on {
            CommitMode::Manual
        } else {
            CommitMode::Auto
        };
        cx.notify();
    }

    #[cfg(test)]
    pub fn manual_commit_checked(&self) -> bool {
        self.commit == CommitMode::Manual
    }

    /// 고른 TLS 모드를 적용한다. 검증 모드에서만 CA 파일 칸을 쓸 수 있다.
    fn apply_tls(&mut self, kind: TlsKind, window: &mut Window, cx: &mut Context<Self>) {
        self.tls = kind;
        self.apply_ca_file_state(window, cx);
        cx.notify();
    }

    fn apply_ca_file_state(&self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.tls;
        self.ca_file.update(cx, |state, cx| {
            state.set_disabled(!kind.uses_ca_file(), cx);
            state.set_placeholder(ca_file_hint(kind), window, cx);
        });
    }

    #[cfg(test)]
    pub fn set_tls(&mut self, kind: TlsKind, window: &mut Window, cx: &mut Context<Self>) {
        self.tls_select.update(cx, |select, cx| {
            select.set_selected_index(Some(IndexPath::new(tls_index(kind))), window, cx);
        });
        self.apply_tls(kind, window, cx);
    }

    /// 선택 상자에 보이는 모드.
    #[cfg(test)]
    pub fn selected_tls(&self, cx: &App) -> Option<TlsKind> {
        let label = *self.tls_select.read(cx).selected_value()?;
        TlsKind::ALL.into_iter().find(|kind| kind.label() == label)
    }

    #[cfg(test)]
    pub fn password_enabled(&self, cx: &App) -> bool {
        !self.password.read(cx).presentation().is_disabled()
    }

    #[cfg(test)]
    pub fn ca_file_enabled(&self, cx: &App) -> bool {
        !self.ca_file.read(cx).presentation().is_disabled()
    }

    /// 연결 이름 입력란에 포커스를 준다. 대화상자를 연 직후 부른다.
    pub fn focus_name(&self, window: &mut Window, cx: &mut App) {
        self.name.update(cx, |state, cx| state.focus(window, cx));
    }

    #[cfg(test)]
    pub fn fill(
        &mut self,
        values: &[(FormField, &str)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (field, value) in values {
            let state = self.field_state(*field, cx);
            let value = SharedString::from((*value).to_owned());
            state.update(cx, |state, cx| state.set_value(value, window, cx));
        }
    }

    #[cfg(test)]
    pub fn password_masked(&self, cx: &App) -> bool {
        self.password.read(cx).presentation().is_masked()
    }

    #[cfg(test)]
    pub fn password_placeholder(&self, cx: &App) -> Option<String> {
        let placeholder = self
            .password
            .read(cx)
            .presentation()
            .placeholder()
            .to_string();
        (!placeholder.is_empty()).then_some(placeholder)
    }
}

/// 호스트 칸. 인스턴스를 적거나 지우면 포트 칸이 바뀌므로 칠 때마다 폼을 다시 그린다(#181).
fn host_input(
    network: Option<&NetworkProfile>,
    window: &mut Window,
    cx: &mut Context<ConnectionForm>,
) -> (Entity<InputState>, Subscription) {
    let host = network.map_or(DEFAULT_HOST, |network| network.host.as_str());
    let state = input(host, false, None, window, cx);
    let events = cx.subscribe(&state, |_, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    });
    (state, events)
}

/// DB 칸: 편집은 프로필의 드라이버를 보이기만 하고, 새 연결은 고르기 상자다.
fn driver_field(
    profile: Option<&ConnectionProfile>,
    drivers: Vec<DriverChoice>,
    window: &mut Window,
    cx: &mut Context<ConnectionForm>,
) -> DriverField {
    match profile {
        Some(profile) => {
            let known = drivers.iter().find(|choice| choice.id == profile.driver);
            DriverField::Fixed {
                id: profile.driver.clone(),
                name: known.map_or_else(
                    || SharedString::from(profile.driver.clone()),
                    |choice| SharedString::from(choice.name),
                ),
                known: known.copied(),
            }
        }
        None => driver_select(drivers, window, cx),
    }
}

/// `새 파일…` 저장 창이 처음 보일 폴더. 경로 칸에 절대 경로가 있으면 그 폴더, 없으면 사용자 폴더다. 폴더가 있는지는
/// 보지 않는다(UI 스레드에서 파일을 읽지 않는다). 없으면 OS 창이 알아서 고른다.
fn start_folder(typed: &Path) -> PathBuf {
    typed
        .parent()
        .filter(|_| typed.is_absolute())
        .map(Path::to_path_buf)
        .or_else(std::env::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// OS 파일 선택 창으로 파일 하나를 고른다. 고르면 `target` 입력란에 경로를 넣는다.
fn browse_file<T: 'static>(target: &Entity<InputState>, window: &mut Window, cx: &mut Context<T>) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    let target = target.clone();
    cx.spawn_in(window, async move |_, cx| {
        let Ok(Ok(Some(paths))) = paths.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        let value = SharedString::from(path.display().to_string());
        cx.update(|window, cx| {
            target.update(cx, |state, cx| state.set_value(value, window, cx));
        })
        .ok();
    })
    .detach();
}

/// TLS 모드 선택 상자. 고르면 폼에 적용한다.
fn tls_select(
    tls: TlsKind,
    window: &mut Window,
    cx: &mut Context<ConnectionForm>,
) -> (Entity<NameSelect>, Subscription) {
    let select = cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(TlsKind::ALL.map(TlsKind::label).to_vec()),
            Some(IndexPath::new(tls_index(tls))),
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
            if let Some(kind) = TlsKind::ALL.into_iter().find(|kind| kind.label() == *label) {
                this.apply_tls(kind, window, cx);
            }
        },
    );
    (select, events)
}

/// 새 연결의 DB 칸. 처음 값은 첫 드라이버다.
fn driver_select(
    drivers: Vec<DriverChoice>,
    window: &mut Window,
    cx: &mut Context<ConnectionForm>,
) -> DriverField {
    let names: Vec<&'static str> = drivers.iter().map(|choice| choice.name).collect();
    let first = (!drivers.is_empty()).then(|| IndexPath::new(0));
    let select = cx.new(|cx| SelectState::new(SearchableVec::new(names), first, window, cx));
    let events = cx.subscribe_in(
        &select,
        window,
        |this, _, event: &NameSelectEvent, window, cx| {
            let SelectEvent::Confirm(Some(name)) = event else {
                return;
            };
            if let Some(index) = this.driver_index(name) {
                this.apply_driver(index, window, cx);
            }
        },
    );
    DriverField::Choose {
        drivers,
        select,
        index: 0,
        _events: events,
    }
}

/// 선택 상자에서 `kind`의 자리.
fn tls_index(kind: TlsKind) -> usize {
    TlsKind::ALL
        .iter()
        .position(|candidate| *candidate == kind)
        .expect("TlsKind::ALL에는 모든 종류가 있다")
}

/// CA 파일 입력란의 안내. 검증 모드가 아니면 쓸 수 없는 칸이라 안내도 없다.
fn ca_file_hint(kind: TlsKind) -> &'static str {
    match kind {
        TlsKind::VerifyCa => tr!("CA 파일(PEM)이 필요합니다", "A CA file (PEM) is required"),
        TlsKind::VerifyFull => tr!(
            "비워 두면 OS 인증서 저장소로 검증합니다",
            "Leave empty to verify with the OS certificate store"
        ),
        TlsKind::Disable | TlsKind::Prefer | TlsKind::Require => "",
    }
}

/// 모드에 든 CA 파일 경로. 없으면 빈 문자열이다.
fn ca_file_text(mode: &TlsMode) -> String {
    match mode {
        TlsMode::VerifyCa { ca_file }
        | TlsMode::VerifyFull {
            ca_file: Some(ca_file),
        } => ca_file.display().to_string(),
        TlsMode::Disable
        | TlsMode::Prefer
        | TlsMode::Require
        | TlsMode::VerifyFull { ca_file: None } => String::new(),
    }
}

/// 이름표와 입력란 한 줄.
///
/// 쓸 수 있는지는 입력란 요소에 넘긴다. GPUI Kit의 `Input`은 그릴 때마다 요소의 `disabled` 값을 상태에
/// 덮어쓰므로, 상태의 `set_disabled`만으로는 다음 그리기에서 풀린다.
fn field(
    label: &'static str,
    id: &'static str,
    state: &Entity<InputState>,
    disabled: bool,
) -> impl IntoElement {
    wide_field(form_label_width(), label, id, state, disabled)
}

/// 입력란 아래에 입력란 너비로 줄을 바꿔 보이는 안내.
fn help(id: &'static str, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    div()
        .pl(indent())
        .child(Label::new(text).id(id).text_xs().text_color(color))
}

/// 이름표 칸의 폭을 정한 [`field`].
fn wide_field(
    label_width: Pixels,
    label: &'static str,
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    disabled: bool,
) -> impl IntoElement {
    h_flex()
        .gap_2()
        .items_center()
        .child(div().w(label_width).flex_none().child(label))
        .child(
            div()
                .id(id)
                .flex_1()
                .child(
                    single_line_input(state)
                        .aria_label(label)
                        .disabled(disabled),
                )
                .test_support(),
        )
}

impl ConnectionForm {
    /// "운영 DB", "읽기 전용", "수동 커밋" 체크 상자와 설명. 트랜잭션이 없는 DB에는 "수동 커밋"이 없다.
    fn render_marks(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let production = Checkbox::new("conn-form-production")
            .label(tr!("운영 DB", "Production"))
            .checked(self.tag == ConnectionTag::Production)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_production(*checked, window, cx);
            }));
        let read_only = Checkbox::new("conn-form-read-only")
            .label(tr!("읽기 전용", "Read-only"))
            .checked(self.access == AccessMode::ReadOnly)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_read_only(*checked, window, cx);
            }));
        let read_only_access = self.access == AccessMode::ReadOnly;
        let manual_commit = Checkbox::new("conn-form-manual-commit")
            .label(tr!("수동 커밋", "Manual commit"))
            .checked(self.commit == CommitMode::Manual)
            .disabled(read_only_access)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_manual_commit(*checked, window, cx);
            }));
        let manual_commit_help = if read_only_access {
            MANUAL_COMMIT_READ_ONLY_HELP.get()
        } else {
            MANUAL_COMMIT_HELP.get()
        };
        v_flex()
            .gap_1()
            .pl(indent())
            .child(production)
            .child(
                Label::new(PRODUCTION_HELP.get())
                    .text_xs()
                    .text_color(muted),
            )
            .child(read_only)
            .child(Label::new(READ_ONLY_HELP.get()).text_xs().text_color(muted))
            .when(self.takes_manual_commit(), |marks| {
                marks.child(manual_commit).child(
                    Label::new(manual_commit_help)
                        .id("conn-form-manual-commit-help")
                        .text_xs()
                        .text_color(muted),
                )
            })
    }
}

impl ConnectionForm {
    /// DB 칸. 새 연결은 선택 상자, 편집은 드라이버 이름만 보인다.
    fn render_driver(&self) -> impl IntoElement {
        let value = match &self.driver {
            DriverField::Choose { select, .. } => Select::new(select)
                .id("conn-form-driver")
                .accessibility_label("DB")
                .into_any_element(),
            DriverField::Fixed { name, .. } => Label::new(name.clone())
                .id("conn-form-driver-fixed")
                .into_any_element(),
        };
        h_flex()
            .gap_2()
            .items_center()
            .child(div().w(form_label_width()).flex_none().child("DB"))
            .child(div().flex_1().child(value))
    }

    /// 네트워크 DB의 탭 줄. 터널을 쓰지 않는 연결의 화면이 길어지지 않게 나눈다.
    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = self.tabs();
        let selected = tabs.iter().position(|tab| *tab == self.tab);
        TabBar::new("conn-form-tabs")
            .selected_index(selected.unwrap_or_default())
            .children(tabs.iter().map(|tab| tab_item().label(tab.label())))
            .on_click(cx.listener(move |this, index: &usize, _, cx| {
                if let Some(tab) = tabs.get(*index) {
                    this.tab = *tab;
                    cx.notify();
                }
            }))
    }

    /// 네트워크 DB의 서버 칸: 호스트, 포트, 사용자, 비밀번호, DB 이름.
    fn render_server(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let finds_port = self.finds_port(cx);
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(field(
                        tr!("호스트", "Host"),
                        "conn-form-host",
                        &self.host,
                        false,
                    )))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(tr!("포트", "Port"))
                            .child(
                                div()
                                    .id("conn-form-port")
                                    .w(PORT_WIDTH)
                                    .child(
                                        single_line_input(&self.port)
                                            .aria_label(tr!("포트", "Port"))
                                            .disabled(finds_port),
                                    )
                                    .test_support(),
                            ),
                    ),
            )
            .when(finds_port, |form| {
                form.child(help("conn-form-port-help", FINDS_PORT_HELP.get(), muted))
            })
            .when(self.login.is_shown(), |form| {
                form.child(self.render_login(cx))
            })
            .when(self.login.uses_password(), |form| {
                form.child(self.render_account(cx))
            })
            .child(field(
                tr!("DB 이름", "Database"),
                "conn-form-database",
                &self.database,
                false,
            ))
    }

    /// 사용자와 비밀번호 칸. Windows 계정으로 연결하면 쓰지 않으므로 보이지 않는다. 친 값은 남아 있어 다시 고르면 보인다.
    fn render_account(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let save_password = Checkbox::new("conn-form-save-password")
            .label(tr!("비밀번호를 키체인에 저장", "Save password in keychain"))
            .checked(self.password_storage == PasswordStorage::Keychain)
            .disabled(!self.keychain_supported)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_save_password(*checked, window, cx);
            }));
        let clear_password = self.can_clear_password().then(|| {
            Checkbox::new("conn-clear-password")
                .label(CLEAR_PASSWORD_LABEL.get())
                .checked(self.clear_password == PasswordClear::ClearToEmpty)
                .on_click(cx.listener(|this, checked: &bool, window, cx| {
                    this.set_clear_password(*checked, window, cx);
                }))
        });
        v_flex()
            .gap_2()
            .child(field(
                tr!("사용자", "User"),
                "conn-form-user",
                &self.user,
                false,
            ))
            .child(field(
                tr!("비밀번호", "Password"),
                "conn-form-password",
                &self.password,
                self.password_disabled(),
            ))
            .child(
                h_flex()
                    .gap_2()
                    .pl(indent())
                    .child(save_password)
                    .children(clear_password)
                    .when(!self.keychain_supported, |row| {
                        row.child(Label::new(KEYCHAIN_UNSUPPORTED.get()).text_color(muted))
                    }),
            )
    }

    /// 로그인하는 방법을 고르는 칸과, 비밀번호가 아니면 그 설명.
    fn render_login(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = tr!("인증", "Authentication");
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(form_label_width()).flex_none().child(label))
                    .child(
                        div().flex_1().child(
                            Select::new(&self.login.select)
                                .id("conn-form-login")
                                .accessibility_label(label),
                        ),
                    ),
            )
            .when(!self.login.uses_password(), |form| {
                let muted = cx.theme().muted_foreground;
                form.child(help(
                    "conn-form-login-help",
                    WINDOWS_ACCOUNT_HELP.get(),
                    muted,
                ))
            })
    }

    /// 네트워크 DB의 TLS 칸과 CA 파일.
    fn render_tls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(form_label_width()).flex_none().child("TLS"))
                    .child(
                        div().flex_1().child(
                            Select::new(&self.tls_select)
                                .id("conn-form-tls")
                                .accessibility_label("TLS"),
                        ),
                    ),
            )
            .child(help("conn-form-tls-help", self.tls.description(), muted))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(field(
                        tr!("CA 파일", "CA file"),
                        "conn-form-ca-file",
                        &self.ca_file,
                        !self.tls.uses_ca_file(),
                    )))
                    .child(
                        Button::new("conn-form-ca-browse")
                            .label(tr!("찾아보기…", "Browse…"))
                            .disabled(!self.tls.uses_ca_file())
                            .on_click(cx.listener(|this, _, window, cx| {
                                browse_file(&this.ca_file.clone(), window, cx);
                            })),
                    ),
            )
    }

    /// 파일 DB의 경로 칸, 찾아보기, 새 파일과 그 결과 줄.
    fn render_path(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let row = h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().child(field(
                tr!("파일", "File"),
                "conn-form-path",
                &self.path,
                false,
            )))
            .child(
                Button::new("conn-form-browse")
                    .label(tr!("찾아보기…", "Browse…"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        browse_file(&this.path.clone(), window, cx);
                    })),
            )
            .child(
                Button::new("conn-form-new-file")
                    .label(tr!("새 파일…", "New file…"))
                    .disabled(self.creating.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.new_file(window, cx))),
            );
        let theme = cx.theme();
        let note = self.file_note.as_ref().map(|note| match note {
            FileNote::Created(text) => Label::new(text.clone())
                .id("conn-form-file-note")
                .text_sm()
                .text_color(theme.muted_foreground),
            FileNote::Refused(text) => Label::new(text.clone())
                .id("conn-form-file-note")
                .text_sm()
                .text_color(theme.danger),
        });
        v_flex().gap_1().child(row).children(note)
    }

    /// `새 파일…`(#85): 저장 창에서 고른 경로에 고른 드라이버가 빈 DB 파일을 만들고, 만들면 경로 칸에 넣는다. 이미 있는
    /// 파일은 드라이버가 거절한다(저장 창에서 바꾸기를 골라도). 파일 일은 드라이버 런타임에서 한다.
    fn new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.driver_id();
        let Some(driver) = self
            .tools
            .engines
            .iter()
            .find(|driver| driver.id() == id)
            .cloned()
        else {
            return;
        };
        let typed = PathBuf::from(self.path.read(cx).value().as_ref());
        let folder = start_folder(&typed);
        let chosen = cx.prompt_for_new_path(&folder, Some(NEW_FILE_NAME.get()));
        self.file_note = None;
        self.creating = Some(cx.spawn_in(window, async move |form, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                form.update(cx, |form, cx| {
                    form.creating = None;
                    cx.notify();
                })
                .ok();
                return;
            };
            let target = path.clone();
            let created = match runtime::spawn(async move { driver.create_file(&target).await }) {
                Ok(task) => task.await.unwrap_or_else(|| {
                    Err(CreateFileError::Io(
                        tr!("작업이 멈췄습니다", "The task stopped").into(),
                    ))
                }),
                Err(err) => Err(CreateFileError::Io(Box::new(err))),
            };
            form.update_in(cx, |form, window, cx| {
                form.file_created(&path, created, window, cx);
            })
            .ok();
        }));
        cx.notify();
    }

    /// 새 파일을 만든 결과를 보인다. 만들었으면 경로 칸에 넣는다.
    fn file_created(
        &mut self,
        path: &Path,
        created: Result<(), CreateFileError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.creating = None;
        self.file_note = Some(match created {
            Ok(()) => {
                let value = SharedString::from(path.display().to_string());
                self.path
                    .update(cx, |state, cx| state.set_value(value, window, cx));
                FileNote::Created(
                    tr_format!(
                        "빈 DB 파일을 만들었습니다: {}",
                        "Created an empty database file: {}",
                        path.display()
                    )
                    .into(),
                )
            }
            Err(CreateFileError::Exists) => FileNote::Refused(FILE_EXISTS_TEXT.get().into()),
            Err(CreateFileError::Unsupported) => FileNote::Refused(
                tr!(
                    "이 DB는 새 파일을 만들지 않습니다",
                    "This database does not create new files"
                )
                .into(),
            ),
            Err(CreateFileError::Io(source)) => FileNote::Refused(
                tr_format!(
                    "파일을 만들지 못했습니다: {source}",
                    "Could not create the file: {source}"
                )
                .into(),
            ),
        });
        cx.notify();
    }
}

impl Render for ConnectionForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drop_stale_asked(cx);
        self.drop_stale_test(cx);
        let danger = cx.theme().danger;
        let success = cx.theme().success;
        let form = v_flex().gap_2().child(self.render_driver()).child(field(
            tr!("연결 이름", "Connection name"),
            "conn-form-name",
            &self.name,
            false,
        ));
        let form = match (self.kind, self.tab) {
            (TargetKind::File, _) => form
                .child(self.render_path(cx))
                .child(self.render_marks(cx)),
            (TargetKind::Network, FormTab::Connection) => form
                .child(self.render_tabs(cx))
                .child(self.render_server(cx))
                .child(self.render_marks(cx))
                .child(self.render_tls(cx)),
            (TargetKind::Network, FormTab::Ssh) => {
                form.child(self.render_tabs(cx)).child(self.ssh.clone())
            }
            (TargetKind::Network, FormTab::Proxy) => {
                form.child(self.render_tabs(cx)).child(self.proxy.clone())
            }
            (TargetKind::Network, FormTab::ClientCert) => form
                .child(self.render_tabs(cx))
                .child(self.client_cert.clone()),
        };
        let tested = self.test_outcome().map(|outcome| match outcome {
            TestOutcome::Passed => Label::new(connection_test::TEST_PASSED_TEXT.get())
                .id("conn-form-test-result")
                .text_color(success),
            TestOutcome::Failed(text) => Label::new(text.clone())
                .id("conn-form-test-result")
                .text_color(danger),
        });
        form.children(self.render_asked(cx))
            .children(tested)
            .when_some(self.error, |form, error| {
                form.child(
                    Label::new(error.text())
                        .id("conn-form-error")
                        .text_color(danger),
                )
            })
    }
}

/// 편집 대화상자에서 저장을 눌렀고 검증을 통과했다: 저장할 프로필과 키체인에 할 일.
pub type OnSave = Rc<dyn Fn(ConnectionProfile, SecretChanges, &mut App)>;
/// 삭제 확인에서 삭제를 눌렀다.
pub type OnConfirm = Rc<dyn Fn(&mut Window, &mut App)>;

/// 새 연결(`form`이 새 연결 폼)이나 연결 편집 대화상자를 연다. 저장을 누르면 검증하고, 통과하면
/// `on_save`에 프로필과 키체인에 할 일을 넘긴 뒤 닫는다. 드라이버는 폼의 DB 칸 값이다.
pub fn open_connection_dialog(
    window: &mut Window,
    cx: &mut App,
    form: &Entity<ConnectionForm>,
    id: ConnectionId,
    on_save: OnSave,
) {
    let title = if form.read(cx).is_edit() {
        tr!("연결 편집", "Edit connection")
    } else {
        tr!("새 연결", "New connection")
    };
    let content = form.clone();
    let dialog_form = form.clone();
    open_dialog(window, cx, move |dialog, _, cx| {
        let form = dialog_form.clone();
        let on_save = Rc::clone(&on_save);
        let testing = form.read(cx).testing(cx);
        let test_form = form.clone();
        // 바깥을 눌러 닫히면 친 값이 사라진다(#72 18-16). Esc와 취소는 그대로 닫는다.
        dialog
            .title(title)
            .overlay_closable(false)
            .w(px(540.))
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("conn-form-test")
                            .label(if testing {
                                tr!("테스트 중…", "Testing…")
                            } else {
                                tr!("연결 테스트", "Test connection")
                            })
                            .disabled(testing)
                            .on_click(move |_, window, cx| {
                                test_form.update(cx, |form, cx| form.run_test(window, cx));
                            }),
                    )
                    .child(footer_gap())
                    .child(
                        Button::new("conn-form-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(main_action(
                        Button::new("conn-form-save")
                            .primary()
                            .label(tr!("저장", "Save")),
                    )),
            )
            .on_ok(move |_, window, cx| {
                let (input, driver) = {
                    let form = form.read(cx);
                    (form.input(cx), form.driver_id())
                };
                match build_profile(id, &driver, &input) {
                    Ok(profile) => {
                        let secrets = form.read(cx).secret_changes(&profile, cx);
                        on_save(profile, secrets, cx);
                        close_finished(window, cx)
                    }
                    Err(error) => {
                        form.update(cx, |form, cx| form.set_error(Some(error), cx));
                        false
                    }
                }
            })
    });
    form.update(cx, |form, cx| form.focus_name(window, cx));
}

/// 비밀값 묻기에서 연결을 눌렀다.
pub type OnSecrets = Rc<dyn Fn(Secrets, &mut Window, &mut App)>;

/// 묻는 비밀값 하나.
pub struct MissingSecret {
    pub kind: SecretKind,
    /// 점프 서버의 것이면 그 서버의 주소.
    place: Option<SharedString>,
    /// 묻는 이유(키체인 읽기 실패). 비밀값을 담지 않는다.
    reason: Option<String>,
}

impl MissingSecret {
    /// `profile`이 쓰는 `kind`를 묻는다.
    pub fn new(kind: SecretKind, profile: &ConnectionProfile, reason: Option<String>) -> Self {
        Self {
            kind,
            place: profile.secret_place(kind).map(SharedString::from),
            reason,
        }
    }
}

/// 연결할 때 비밀값(DB 비밀번호, SSH 비밀번호나 키 암호, 인증서의 키 암호)을 묻는 폼. 필요한 칸만 보인다. 여기서 친 값은 저장하지
/// 않는다.
pub struct SecretPrompt {
    name: String,
    note: Option<&'static str>,
    fields: Vec<(MissingSecret, Entity<InputState>)>,
}

impl SecretPrompt {
    /// `note`는 열린 연결에서 다시 묻는 까닭이다.
    pub fn new(
        (name, note): (String, Option<&'static str>),
        missing: Vec<MissingSecret>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            name,
            note,
            fields: missing
                .into_iter()
                .map(|missing| (missing, input("", true, None, window, cx)))
                .collect(),
        }
    }

    fn secrets(&self, cx: &App) -> Secrets {
        self.fields
            .iter()
            .map(|(missing, state)| {
                let typed = Password::new(state.read(cx).value().to_string());
                (missing.kind, typed)
            })
            .collect()
    }

    /// 제목에 보이는 연결 이름.
    #[cfg(test)]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 처음 칸을 채운다. 칸이 하나인 테스트가 쓴다.
    #[cfg(test)]
    pub fn fill(&mut self, secret: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((first, _)) = self.fields.first() {
            self.fill_secret(first.kind, secret, window, cx);
        }
    }

    #[cfg(test)]
    pub fn fill_secret(
        &mut self,
        kind: SecretKind,
        secret: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = SharedString::from(secret.to_owned());
        for (_, state) in self.fields.iter().filter(|(field, _)| field.kind == kind) {
            let value = value.clone();
            state.update(cx, |state, cx| state.set_value(value, window, cx));
        }
    }
}

/// 묻는 칸의 이름. 문장 속에 쓰는 [`SecretKind::label`]과 달리 영어도 대문자로 시작한다.
fn secret_field_label(kind: SecretKind) -> &'static str {
    match kind {
        SecretKind::Password => tr!("비밀번호", "Password"),
        SecretKind::SshPassword => tr!("SSH 비밀번호", "SSH password"),
        SecretKind::SshPassphrase => tr!("SSH 키 암호", "SSH key passphrase"),
        SecretKind::ClientKeyPassphrase => tr!("인증서 키 암호", "Client key passphrase"),
        SecretKind::ProxyPassword => tr!("프록시 비밀번호", "Proxy password"),
        SecretKind::JumpPassword(_) => tr!("점프 서버 비밀번호", "Jump server password"),
        SecretKind::JumpPassphrase(_) => tr!("점프 서버 키 암호", "Jump key passphrase"),
    }
}

/// 묻는 칸의 요소 id.
fn secret_field_id(kind: SecretKind) -> ElementId {
    match kind {
        SecretKind::Password => "conn-prompt-password".into(),
        SecretKind::SshPassword => "conn-prompt-ssh-password".into(),
        SecretKind::SshPassphrase => "conn-prompt-ssh-passphrase".into(),
        SecretKind::ClientKeyPassphrase => "conn-prompt-cert-passphrase".into(),
        SecretKind::ProxyPassword => "conn-prompt-proxy-password".into(),
        SecretKind::JumpPassword(slot) => jump_id("conn-prompt-jump-password", slot),
        SecretKind::JumpPassphrase(slot) => jump_id("conn-prompt-jump-passphrase", slot),
    }
}

/// 점프 서버마다 하나씩 있는 요소의 id.
fn jump_id(name: &'static str, slot: JumpSlot) -> ElementId {
    (name, usize::from(slot.number())).into()
}

/// 비밀값 칸 아래에 어느 점프 서버의 것인지 보이는 글.
fn secret_place(
    label_width: Pixels,
    slot: JumpSlot,
    place: SharedString,
    color: Hsla,
) -> impl IntoElement {
    div().pl(label_width + px(8.)).child(
        Label::new(place)
            .id(jump_id("conn-secret-place", slot))
            .text_xs()
            .text_color(color),
    )
}

impl Render for SecretPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (danger, muted) = (cx.theme().danger, cx.theme().muted_foreground);
        let with_jumps = (self.fields.iter()).any(|(missing, _)| missing.place.is_some());
        let label_width = prompt_label_width(with_jumps);
        let reasons: Vec<&str> = self
            .fields
            .iter()
            .filter_map(|(missing, _)| missing.reason.as_deref())
            .collect();
        let reason = (!reasons.is_empty()).then(|| SharedString::from(reasons.join("\n")));
        v_flex()
            .gap_2()
            .children(
                self.note
                    .map(|note| Label::new(note).id("conn-prompt-note")),
            )
            .children(self.fields.iter().map(|(missing, state)| {
                let place = missing.kind.jump().zip(missing.place.clone());
                v_flex()
                    .gap_1()
                    .child(wide_field(
                        label_width,
                        secret_field_label(missing.kind),
                        secret_field_id(missing.kind),
                        state,
                        false,
                    ))
                    .children(
                        place.map(|(slot, place)| secret_place(label_width, slot, place, muted)),
                    )
            }))
            .when_some(reason, |prompt, reason| {
                prompt.child(
                    Label::new(reason)
                        .id("conn-prompt-reason")
                        .text_color(danger),
                )
            })
    }
}

/// 비밀값 묻기 대화상자를 연다. 연결을 누르면 친 값들로 `on_connect`를 부른다. 취소하면 아무것도 바꾸지 않는다.
pub fn open_secret_prompt(
    window: &mut Window,
    cx: &mut App,
    prompt: &Entity<SecretPrompt>,
    on_connect: OnSecrets,
) {
    let title = SharedString::from(tr_format!(
        "{}에 연결",
        "Connect to {}",
        prompt.read(cx).name
    ));
    let content = prompt.clone();
    let dialog_prompt = prompt.clone();
    open_dialog(window, cx, move |dialog, _, _| {
        let prompt = dialog_prompt.clone();
        let on_connect = Rc::clone(&on_connect);
        dialog
            .title(title.clone())
            .overlay_closable(false)
            .w(px(420.))
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("conn-prompt-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(main_action(
                        Button::new("conn-prompt-connect")
                            .primary()
                            .label(tr!("연결", "Connect")),
                    )),
            )
            .on_ok(move |_, window, cx| {
                let secrets = prompt.read(cx).secrets(cx);
                let closed = close_finished(window, cx);
                on_connect(secrets, window, cx);
                closed
            })
    });
    if let Some((_, state)) = prompt.read(cx).fields.first() {
        let state = state.clone();
        state.update(cx, |state, cx| state.focus(window, cx));
    }
}

/// 삭제 확인 대화상자를 연다. 삭제를 누르면 `on_confirm`을 부른다. `losing`이 있으면(지금 연결된 항목을 지우면 먼저
/// 연결을 끊는다) 실행 중인 쓰기의 취소와 트랜잭션의 롤백을 한 줄씩 더하고, Enter로는 지우지 않는다.
pub fn open_delete_confirm(
    window: &mut Window,
    cx: &mut App,
    name: &str,
    losing: Option<&LosingWork>,
    on_confirm: OnConfirm,
) {
    let question = SharedString::from(tr_format!(
        "'{name}' 연결을 삭제할까요?",
        "Delete the connection '{name}'?"
    ));
    let running_write = losing.is_some_and(|work| work.running_write.is_some());
    let rollback = losing.and_then(|work| work.transaction).map(rollback_text);
    let edits = losing.and_then(|work| losing_edits_text(work.unsaved_edits));
    // 잃는 작업이 있으면 Enter로 지우지 않는다. 버튼을 눌러야 한다(확인 창들과 같다).
    let enter_deletes = losing.is_none();
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let danger = cx.theme().danger;
        let on_confirm = Rc::clone(&on_confirm);
        dialog
            .title(tr!("연결 삭제", "Delete connection"))
            .w(px(400.))
            .child(
                dialog_body()
                    .child(Label::new(question.clone()).id("conn-delete-question"))
                    .children(running_write.then(|| {
                        Label::new(tr!(
                            "실행 중인 쓰기 문장이 취소됩니다",
                            "The running write statement will be canceled"
                        ))
                        .id("conn-delete-running")
                        .text_color(danger)
                    }))
                    .children(rollback.map(|text| {
                        Label::new(text)
                            .id("conn-delete-transaction")
                            .text_color(danger)
                    }))
                    .children(
                        edits.clone().map(|text| {
                            Label::new(text).id("conn-delete-edits").text_color(danger)
                        }),
                    ),
            )
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("conn-delete-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("conn-delete-confirm")
                            .danger()
                            .label(tr!("삭제", "Delete"))
                            .on_click({
                                let on_confirm = Rc::clone(&on_confirm);
                                move |_, window, cx| {
                                    window.close_dialog(cx);
                                    on_confirm(window, cx);
                                }
                            }),
                    ),
            ))
            .on_ok(move |_, window, cx| {
                if !enter_deletes {
                    return false;
                }
                let closed = close_finished(window, cx);
                on_confirm(window, cx);
                closed
            })
    });
}
