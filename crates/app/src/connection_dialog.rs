//! 연결 편집 대화상자와 삭제 확인.
//!
//! 입력값 검증은 여기서만 한다. 검증에 실패하면 대화상자 안에 문구를 보이고 닫지 않는다. 연결 상태는
//! 건드리지 않는다(실제 연결을 시도하지 않았으므로).
//!
//! GPUI Kit의 대화상자 빌더는 다시 불릴 수 있어서, 입력 상태(엔티티)는 열기 전에 만들어 넘긴다.

use std::rc::Rc;

use dadb_config::{
    ConnectionId, ConnectionProfile, ConnectionTag, FieldError, PasswordStorage, ProfileInput,
    SecretChange, TlsKind, build_profile, secret_change,
};
use dadb_core::TlsMode;
use dadb_core::{AccessMode, Password, TargetKind};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::{DialogAction, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, SharedString, Styled as _, Subscription, Window,
    div, px,
};

const DEFAULT_HOST: &str = "localhost";
const DEFAULT_PORT: &str = "5432";
const DEFAULT_USER: &str = "postgres";
const DEFAULT_DATABASE: &str = "postgres";
/// 편집에서 비밀번호 입력란을 비워 두면 키체인 값을 바꾸지 않는다는 안내.
const KEEP_PASSWORD_HINT: &str = "비워 두면 바꾸지 않는다";
const KEYCHAIN_UNSUPPORTED: &str = "이 OS에서는 아직 키체인을 쓰지 않는다. 연결할 때 묻는다";
const PRODUCTION_HELP: &str = "목록과 작업 영역에 빨간색으로 보인다";
const READ_ONLY_HELP: &str = "DB가 쓰기를 거절한다. 실수를 막는 장치이고 DB 권한을 대신하지 않는다";

/// TLS 모드 선택 상자의 상태. 항목은 [`TlsKind::ALL`]의 이름이다.
type TlsSelect = SelectState<SearchableVec<&'static str>>;

/// 편집 폼의 입력란. 테스트가 값을 채울 때 쓴다.
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub enum FormField {
    Name,
    Host,
    Port,
    Password,
    CaFile,
}

/// 연결 편집 폼(대화상자 내용).
pub struct ConnectionForm {
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    database: Entity<InputState>,
    save_password: bool,
    keychain_supported: bool,
    /// 편집이면 원래 비밀번호 저장 방식, 새 연결이면 `None`.
    previous: Option<PasswordStorage>,
    tls_select: Entity<TlsSelect>,
    /// 고른 TLS 모드의 종류. 선택 상자의 값과 같다.
    tls: TlsKind,
    /// CA 파일 경로. 검증 모드가 아니면 쓸 수 없지만 친 값은 지우지 않는다(모드를 다시 바꿀 때 남는다).
    ca_file: Entity<InputState>,
    /// 쓰기를 허용하는지. 편집이면 프로필의 값, 새 연결이면 읽기·쓰기다.
    access: AccessMode,
    /// 연결 표시. 편집이면 프로필의 값, 새 연결이면 표시 없음이다.
    tag: ConnectionTag,
    error: Option<FieldError>,
    _tls_events: Subscription,
}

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
    /// `profile`이 있으면 편집, 없으면 새 연결이다. 편집할 때 비밀번호는 키체인에서 읽지 않는다.
    pub fn new(
        profile: Option<&ConnectionProfile>,
        keychain_supported: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let previous = profile.and_then(ConnectionProfile::password_storage);
        let network = profile.and_then(ConnectionProfile::network);
        let port = network.map(|network| network.port.to_string());
        let text = |value: Option<&str>, default: &'static str| value.unwrap_or(default).to_owned();
        let hint = (previous == Some(PasswordStorage::Keychain)).then_some(KEEP_PASSWORD_HINT);
        let save_password = keychain_supported && previous != Some(PasswordStorage::Ask);
        let tls = network.map_or(TlsKind::NEW_CONNECTION, |n| TlsKind::of(&n.tls));
        let tls_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(TlsKind::ALL.map(TlsKind::label).to_vec()),
                Some(IndexPath::new(tls_index(tls))),
                window,
                cx,
            )
        });
        let tls_events = cx.subscribe_in(
            &tls_select,
            window,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
                let SelectEvent::Confirm(Some(label)) = event else {
                    return;
                };
                if let Some(kind) = TlsKind::ALL.into_iter().find(|kind| kind.label() == *label) {
                    this.apply_tls(kind, window, cx);
                }
            },
        );
        let ca_file = input(
            &network.map_or_else(String::new, |n| ca_file_text(&n.tls)),
            false,
            None,
            window,
            cx,
        );
        let form = Self {
            name: input(
                &text(profile.map(|p| p.name.as_str()), ""),
                false,
                None,
                window,
                cx,
            ),
            host: input(
                &text(network.map(|n| n.host.as_str()), DEFAULT_HOST),
                false,
                None,
                window,
                cx,
            ),
            port: input(
                port.as_deref().unwrap_or(DEFAULT_PORT),
                false,
                None,
                window,
                cx,
            ),
            user: input(
                &text(network.map(|n| n.user.as_str()), DEFAULT_USER),
                false,
                None,
                window,
                cx,
            ),
            password: input("", true, hint, window, cx),
            database: input(
                &text(network.map(|n| n.database.as_str()), DEFAULT_DATABASE),
                false,
                None,
                window,
                cx,
            ),
            save_password,
            keychain_supported,
            previous,
            tls_select,
            tls,
            ca_file,
            access: profile.map_or(AccessMode::ReadWrite, |p| p.access),
            tag: profile.map_or(ConnectionTag::Untagged, |p| p.tag),
            error: None,
            _tls_events: tls_events,
        };
        form.apply_save_password(cx);
        form.apply_ca_file_state(window, cx);
        form
    }

    /// 지금 입력값.
    pub fn input(&self, cx: &App) -> ProfileInput {
        let value = |state: &Entity<InputState>| state.read(cx).value().to_string();
        ProfileInput {
            name: value(&self.name),
            kind: TargetKind::Network,
            host: value(&self.host),
            port: value(&self.port),
            user: value(&self.user),
            database: value(&self.database),
            password: if self.save_password {
                PasswordStorage::Keychain
            } else {
                PasswordStorage::Ask
            },
            tls: self.tls,
            ca_file: value(&self.ca_file),
            path: String::new(),
            access: self.access,
            tag: self.tag,
        }
    }

    pub fn typed_password(&self, cx: &App) -> SharedString {
        self.password.read(cx).value()
    }

    pub fn set_error(&mut self, error: Option<FieldError>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    /// "비밀번호를 키체인에 저장"을 켜거나 끈다. 끄면 비밀번호 입력란을 쓸 수 없다.
    pub fn set_save_password(&mut self, on: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.save_password = on && self.keychain_supported;
        self.apply_save_password(cx);
        cx.notify();
    }

    fn apply_save_password(&self, cx: &mut Context<Self>) {
        let disabled = !self.save_password;
        self.password
            .update(cx, |state, cx| state.set_disabled(disabled, cx));
    }

    /// "운영 DB"를 켜거나 끈다. 켜면 읽기 전용도 켠다(사용자가 다시 끌 수 있다). 끄면 읽기 전용은 그대로
    /// 둔다. 안전한 쪽이다.
    pub fn set_production(&mut self, on: bool, _: &mut Window, cx: &mut Context<Self>) {
        if on {
            self.tag = ConnectionTag::Production;
            self.access = AccessMode::ReadOnly;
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

    /// OS 파일 선택 창으로 CA 파일을 고른다. 고르면 입력란에 경로를 넣는다.
    fn browse_ca_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let ca_file = self.ca_file.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let value = SharedString::from(path.display().to_string());
            cx.update(|window, cx| {
                ca_file.update(cx, |state, cx| state.set_value(value, window, cx));
            })
            .ok();
        })
        .detach();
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
            let state = match field {
                FormField::Name => &self.name,
                FormField::Host => &self.host,
                FormField::Port => &self.port,
                FormField::Password => &self.password,
                FormField::CaFile => &self.ca_file,
            };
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
        TlsKind::VerifyCa => "CA 파일(PEM)이 필요하다",
        TlsKind::VerifyFull => "비우면 OS 인증서 저장소로 검증한다",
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
    h_flex()
        .gap_2()
        .items_center()
        .child(div().w(px(70.)).flex_none().child(label))
        .child(
            div()
                .id(id)
                .flex_1()
                .child(Input::new(state).aria_label(label).disabled(disabled)),
        )
}

impl ConnectionForm {
    /// "운영 DB"와 "읽기 전용" 체크 상자와 설명.
    fn render_marks(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let production = Checkbox::new("conn-form-production")
            .label("운영 DB")
            .checked(self.tag == ConnectionTag::Production)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_production(*checked, window, cx);
            }));
        let read_only = Checkbox::new("conn-form-read-only")
            .label("읽기 전용")
            .checked(self.access == AccessMode::ReadOnly)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_read_only(*checked, window, cx);
            }));
        v_flex()
            .gap_1()
            .pl(px(78.))
            .child(production)
            .child(Label::new(PRODUCTION_HELP).text_xs().text_color(muted))
            .child(read_only)
            .child(Label::new(READ_ONLY_HELP).text_xs().text_color(muted))
    }
}

impl Render for ConnectionForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (danger, muted) = (theme.danger, theme.muted_foreground);
        let save_password = Checkbox::new("conn-form-save-password")
            .label("비밀번호를 키체인에 저장")
            .checked(self.save_password)
            .disabled(!self.keychain_supported)
            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.set_save_password(*checked, window, cx);
            }));
        v_flex()
            .gap_2()
            .child(field("연결 이름", "conn-form-name", &self.name, false))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(field(
                        "호스트",
                        "conn-form-host",
                        &self.host,
                        false,
                    )))
                    .child(
                        h_flex().gap_2().items_center().child("포트").child(
                            div()
                                .id("conn-form-port")
                                .w(px(70.))
                                .child(Input::new(&self.port).aria_label("포트")),
                        ),
                    ),
            )
            .child(field("사용자", "conn-form-user", &self.user, false))
            .child(field(
                "비밀번호",
                "conn-form-password",
                &self.password,
                !self.save_password,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .pl(px(78.))
                    .child(save_password)
                    .when(!self.keychain_supported, |row| {
                        row.child(Label::new(KEYCHAIN_UNSUPPORTED).text_color(muted))
                    }),
            )
            .child(field("DB", "conn-form-database", &self.database, false))
            .child(self.render_marks(cx))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(70.)).flex_none().child("TLS"))
                    .child(
                        div().flex_1().child(
                            Select::new(&self.tls_select)
                                .id("conn-form-tls")
                                .accessibility_label("TLS"),
                        ),
                    ),
            )
            .child(
                h_flex().pl(px(78.)).child(
                    Label::new(self.tls.description())
                        .id("conn-form-tls-help")
                        .text_color(muted),
                ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(field(
                        "CA 파일",
                        "conn-form-ca-file",
                        &self.ca_file,
                        !self.tls.uses_ca_file(),
                    )))
                    .child(
                        Button::new("conn-form-ca-browse")
                            .label("찾아보기…")
                            .disabled(!self.tls.uses_ca_file())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.browse_ca_file(window, cx);
                            })),
                    ),
            )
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
pub type OnSave = Rc<dyn Fn(ConnectionProfile, SecretChange, &mut App)>;
/// 삭제 확인에서 삭제를 눌렀다.
pub type OnConfirm = Rc<dyn Fn(&mut Window, &mut App)>;

/// 새 연결(`form`이 새 연결 폼)이나 연결 편집 대화상자를 연다. 저장을 누르면 검증하고, 통과하면
/// `on_save`에 프로필과 키체인에 할 일을 넘긴 뒤 닫는다.
pub fn open_connection_dialog(
    window: &mut Window,
    cx: &mut App,
    form: &Entity<ConnectionForm>,
    id: ConnectionId,
    driver: String,
    on_save: OnSave,
) {
    let title = if form.read(cx).previous.is_some() {
        "연결 편집"
    } else {
        "새 연결"
    };
    let content = form.clone();
    let dialog_form = form.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let form = dialog_form.clone();
        let driver = driver.clone();
        let on_save = Rc::clone(&on_save);
        dialog
            .title(title)
            .w(px(540.))
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("conn-form-cancel")
                            .label("취소")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        DialogAction::new()
                            .child(Button::new("conn-form-save").primary().label("저장")),
                    ),
            )
            .on_ok(move |_, _, cx| {
                let (input, typed, previous) = {
                    let form = form.read(cx);
                    (form.input(cx), form.typed_password(cx), form.previous)
                };
                match build_profile(id, &driver, &input) {
                    Ok(profile) => {
                        let secret = secret_change(previous, profile.password_storage(), &typed);
                        on_save(profile, secret, cx);
                        true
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

/// 비밀번호 묻기에서 연결을 눌렀다.
pub type OnPassword = Rc<dyn Fn(Password, &mut Window, &mut App)>;

/// 연결할 때 비밀번호를 묻는 폼. 여기서 친 비밀번호는 저장하지 않는다.
pub struct PasswordPrompt {
    name: String,
    password: Entity<InputState>,
    /// 묻는 이유(키체인 읽기 실패 등). 비밀값을 담지 않는다.
    reason: Option<String>,
}

impl PasswordPrompt {
    pub fn new(
        name: String,
        reason: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            name,
            password: input("", true, None, window, cx),
            reason,
        }
    }

    fn password(&self, cx: &App) -> Password {
        Password::new(self.password.read(cx).value().to_string())
    }

    #[cfg(test)]
    pub fn fill(&mut self, password: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = SharedString::from(password.to_owned());
        self.password
            .update(cx, |state, cx| state.set_value(value, window, cx));
    }
}

impl Render for PasswordPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let danger = cx.theme().danger;
        v_flex()
            .gap_2()
            .child(field(
                "비밀번호",
                "conn-prompt-password",
                &self.password,
                false,
            ))
            .when_some(self.reason.clone(), |prompt, reason| {
                prompt.child(
                    Label::new(reason)
                        .id("conn-prompt-reason")
                        .text_color(danger),
                )
            })
    }
}

/// 비밀번호 묻기 대화상자를 연다. 연결을 누르면 친 비밀번호로 `on_connect`를 부른다. 취소하면 아무것도
/// 바꾸지 않는다.
pub fn open_password_prompt(
    window: &mut Window,
    cx: &mut App,
    prompt: &Entity<PasswordPrompt>,
    on_connect: OnPassword,
) {
    let title = SharedString::from(format!("{}에 연결", prompt.read(cx).name));
    let content = prompt.clone();
    let dialog_prompt = prompt.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let prompt = dialog_prompt.clone();
        let on_connect = Rc::clone(&on_connect);
        dialog
            .title(title.clone())
            .w(px(420.))
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("conn-prompt-cancel")
                            .label("취소")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        DialogAction::new()
                            .child(Button::new("conn-prompt-connect").primary().label("연결")),
                    ),
            )
            .on_ok(move |_, window, cx| {
                let password = prompt.read(cx).password(cx);
                on_connect(password, window, cx);
                true
            })
    });
    let state = prompt.read(cx).password.clone();
    state.update(cx, |state, cx| state.focus(window, cx));
}

/// 삭제 확인 대화상자를 연다. 삭제를 누르면 `on_confirm`을 부른다. `running_write`면 실행 중인 쓰기
/// 문장이 취소된다는 줄을 더한다(지금 연결된 항목을 지우면 먼저 연결을 끊는다).
pub fn open_delete_confirm(
    window: &mut Window,
    cx: &mut App,
    name: &str,
    running_write: bool,
    on_confirm: OnConfirm,
) {
    let question = SharedString::from(format!("'{name}' 연결을 삭제할까요?"));
    window.open_dialog(cx, move |dialog, _, cx| {
        let danger = cx.theme().danger;
        let on_confirm = Rc::clone(&on_confirm);
        dialog
            .title("연결 삭제")
            .w(px(400.))
            .child(Label::new(question.clone()).id("conn-delete-question"))
            .children(running_write.then(|| {
                Label::new("실행 중인 쓰기 문장이 취소된다")
                    .id("conn-delete-running")
                    .text_color(danger)
            }))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("conn-delete-cancel")
                            .label("취소")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        DialogAction::new()
                            .child(Button::new("conn-delete-confirm").danger().label("삭제")),
                    ),
            )
            .on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                true
            })
    });
}
