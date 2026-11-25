//! 창 왼쪽의 연결 패널: 저장된 연결 목록, 새 연결·편집·삭제·연결 버튼, 연결 상태.
//!
//! 패널은 무엇을 할지 [`PanelEvent`]로 알리기만 하고, 대화상자와 연결은 `MainView`가 한다.
//! 화면에 보이는 문자열(이름, 연결 대상, 상태, 에러)에는 비밀번호가 들어가지 않는다.

use dadb_config::{ConnectionId, ConnectionProfile, ConnectionTag};
use dadb_core::{AccessMode, AuthFailure, ConnectError, TlsFailure, TlsMode, Transport};
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window, div, px,
};

use crate::connection_store::{ConnectionStore, StoreState};

/// 연결된 항목의 읽기 전용이나 운영 표시를 바꿨는데 아직 다시 연결하지 않았다는 안내.
const RECONNECT_HINT: &str = "다시 연결하면 반영된다";
/// 패널 너비. 결과 표의 폭이 이만큼 준다.
pub const PANEL_WIDTH: Pixels = px(240.);

/// 연결 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connecting {
        name: String,
    },
    /// `name`, `access`, `tag`는 연결할 때의 값이다(연결한 뒤 편집해도 다시 연결하기 전까지 그대로다).
    /// `transport`는 연결이 실제로 암호화됐는지다.
    Connected {
        name: String,
        transport: Transport,
        access: AccessMode,
        tag: ConnectionTag,
    },
    Failed {
        message: String,
    },
}

/// 패널이 `MainView`에 알리는 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelEvent {
    New,
    Edit(ConnectionId),
    Delete(ConnectionId),
    Connect(ConnectionId),
}

/// 연결 에러를 화면에 보일 문장으로 바꾼다.
pub fn connect_error_text(err: &ConnectError) -> String {
    match err {
        ConnectError::Unreachable(source) => format!("서버에 연결하지 못했습니다: {source}"),
        ConnectError::Rejected(server) => server.to_string(),
        ConnectError::Tls(failure) => tls_failure_text(failure),
        ConnectError::Auth(AuthFailure::UnsupportedMethod { supported }) => format!(
            "서버가 요구한 인증 방식을 지원하지 않는다. 지원하는 방식: {}. 서버의 인증 설정을 바꾼다",
            supported.join(", ")
        ),
        ConnectError::Auth(AuthFailure::Other(source)) => format!("인증 중에 실패했다: {source}"),
        ConnectError::ReadOnlyNotApplied => concat!(
            "읽기 전용을 걸지 못했다. 연결 풀러를 거친다면 ",
            "시작 매개변수(options)를 넘기도록 설정한다"
        )
        .to_owned(),
    }
}

/// TLS 실패를 사용자가 할 일과 함께 보일 문장으로 바꾼다.
fn tls_failure_text(failure: &TlsFailure) -> String {
    match failure {
        TlsFailure::ServerRefused => {
            "서버가 TLS를 지원하지 않는다. 서버에서 TLS를 켜거나 TLS 모드를 \"가능하면\"으로 바꾼다"
                .to_owned()
        }
        TlsFailure::UnknownIssuer => concat!(
            "서버 인증서를 발급한 기관을 믿을 수 없다. 그 서버의 CA 파일을 지정하거나, ",
            "암호화만 하려면 TLS 모드를 \"필수\"로 바꾼다"
        )
        .to_owned(),
        TlsFailure::NameMismatch { host, presented } => {
            let names = if presented.is_empty() {
                String::new()
            } else {
                format!(" 인증서에 적힌 이름: {}.", presented.join(", "))
            };
            format!(
                "서버 인증서가 이 호스트({host}) 것이 아니다.{names} {}",
                "IP나 터널로 연결한다면 \"인증서 검증(CA만)\"을 쓴다"
            )
        }
        TlsFailure::Expired { not_after } => match not_after {
            Some(date) => format!("서버 인증서의 유효 기간이 끝났다({date})"),
            None => "서버 인증서의 유효 기간이 끝났다".to_owned(),
        },
        TlsFailure::NotYetValid { not_before } => match not_before {
            Some(date) => format!("서버 인증서의 유효 기간이 아직 시작되지 않았다({date}부터)"),
            None => "서버 인증서의 유효 기간이 아직 시작되지 않았다".to_owned(),
        },
        TlsFailure::Revoked => "서버 인증서가 폐기되었다".to_owned(),
        TlsFailure::CaFile { path, reason } => {
            format!("CA 파일을 읽지 못했다: {}: {reason}", path.display())
        }
        // 암호화를 요구한 연결(운영 DB일 수 있다)에는 암호화를 끄라고 안내하지 않는다. "가능하면"은 이미
        // 평문을 받아들인 모드다.
        TlsFailure::Other { source, mode } => match mode {
            TlsMode::Prefer => format!(
                "TLS 연결에 실패했다: {source}. {}",
                "서버의 TLS 설정을 확인하거나, 암호화 없이 연결하려면 TLS 모드를 \"끔\"으로 바꾼다"
            ),
            TlsMode::Disable
            | TlsMode::Require
            | TlsMode::VerifyCa { .. }
            | TlsMode::VerifyFull { .. } => {
                format!("TLS 연결에 실패했다: {source}. 서버의 TLS 설정을 확인한다")
            }
        },
    }
}

/// 연결 상태를 화면에 보일 문장으로 바꾼다.
pub fn status_text(status: &ConnectionStatus) -> String {
    match status {
        ConnectionStatus::Disconnected => "연결 안 됨".to_owned(),
        ConnectionStatus::Connecting { .. } => "연결 중…".to_owned(),
        ConnectionStatus::Connected {
            name,
            transport,
            access,
            ..
        } => {
            let transport = match transport {
                Transport::Tls => "TLS",
                Transport::Plain => "암호화 안 됨",
            };
            match access {
                AccessMode::ReadWrite => format!("연결됨: {name} · {transport}"),
                AccessMode::ReadOnly => format!("연결됨: {name} · {transport} · 읽기 전용"),
            }
        }
        ConnectionStatus::Failed { message } => format!("연결 실패: {message}"),
    }
}

/// 운영 연결에 연결된 동안 작업 영역 위에 보이는 띠의 문구.
pub fn production_band_text(name: &str, access: AccessMode) -> String {
    match access {
        AccessMode::ReadOnly => format!("운영 · {name} · 읽기 전용"),
        AccessMode::ReadWrite => format!("운영 · {name} · 쓰기 가능"),
    }
}

/// 저장된 설정(`profile`)이 지금 연결(`status`)과 달라 다시 연결해야 반영되는지. 읽기 전용은 세션에 걸리는
/// 설정이라 편집만으로는 바뀌지 않는다.
pub fn needs_reconnect(profile: &ConnectionProfile, status: &ConnectionStatus) -> bool {
    match status {
        ConnectionStatus::Connected { access, tag, .. } => {
            (*access, *tag) != (profile.access, profile.tag)
        }
        ConnectionStatus::Disconnected
        | ConnectionStatus::Connecting { .. }
        | ConnectionStatus::Failed { .. } => false,
    }
}

/// 연결 패널 뷰.
pub struct ConnectionPanel {
    store: Entity<ConnectionStore>,
    /// 이 빌드에 있는 드라이버 id. 없는 드라이버의 연결은 연결할 수 없다.
    driver_ids: Vec<&'static str>,
    selected: Option<ConnectionId>,
    status: ConnectionStatus,
    /// 지금 연결(또는 연결 중)인 저장된 연결. 측정 모드 연결은 `None`이다.
    active: Option<ConnectionId>,
    _observe: Subscription,
}

impl EventEmitter<PanelEvent> for ConnectionPanel {}

impl ConnectionPanel {
    pub fn new(
        store: Entity<ConnectionStore>,
        driver_ids: Vec<&'static str>,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            driver_ids,
            selected: None,
            status: ConnectionStatus::Disconnected,
            active: None,
            _observe: observe,
        }
    }

    pub fn status(&self) -> &ConnectionStatus {
        &self.status
    }

    /// 지금 연결(또는 연결 중)인 저장된 연결.
    pub fn active(&self) -> Option<ConnectionId> {
        self.active
    }

    pub fn set_status(
        &mut self,
        status: ConnectionStatus,
        active: Option<ConnectionId>,
        cx: &mut Context<Self>,
    ) {
        self.status = status;
        self.active = active;
        cx.notify();
    }

    /// `id`가 지금 연결됐거나 연결 중인 항목인지.
    fn is_live(&self, id: ConnectionId) -> bool {
        self.active == Some(id)
            && matches!(
                self.status,
                ConnectionStatus::Connected { .. } | ConnectionStatus::Connecting { .. }
            )
    }

    fn knows_driver(&self, driver: &str) -> bool {
        self.driver_ids.contains(&driver)
    }

    fn emit_for_selected(&mut self, event: fn(ConnectionId) -> PanelEvent, cx: &mut Context<Self>) {
        if let Some(id) = self.selected {
            cx.emit(event(id));
        }
    }

    fn render_items(&self, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let theme = cx.theme();
        let (muted, danger, danger_foreground) = (
            theme.muted_foreground,
            theme.danger,
            theme.danger_foreground,
        );
        match store.state() {
            StoreState::Loading => div().into_any_element(),
            StoreState::Unreadable { message } => Label::new(message.clone())
                .id("conn-load-error")
                .text_color(cx.theme().danger)
                .into_any_element(),
            StoreState::Ready if store.profiles().is_empty() => Label::new("저장된 연결이 없다")
                .id("conn-empty")
                .text_color(muted)
                .into_any_element(),
            StoreState::Ready => {
                let selected_bg = cx.theme().accent;
                let items = store.profiles().iter().enumerate().map(|(index, profile)| {
                    let id = profile.id;
                    let known = self.knows_driver(&profile.driver);
                    let name = match (&self.status, self.active == Some(id)) {
                        (ConnectionStatus::Connected { .. }, true) => format!("● {}", profile.name),
                        (ConnectionStatus::Connecting { .. }, true) => {
                            format!("{} 연결 중…", profile.name)
                        }
                        _ => profile.name.clone(),
                    };
                    let target = if known {
                        profile.target()
                    } else {
                        format!("이 빌드에 없는 드라이버: {}", profile.driver)
                    };
                    // 긴 연결 대상은 패널 폭에서 끝이 잘리므로 읽기 전용 표시는 줄 앞에 둔다.
                    let target = match profile.access {
                        AccessMode::ReadOnly => format!("읽기 전용 · {target}"),
                        AccessMode::ReadWrite => target,
                    };
                    let production = profile.tag == ConnectionTag::Production;
                    div()
                        .id(("conn-item", index))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .overflow_hidden()
                        .when(self.selected == Some(id), |item| item.bg(selected_bg))
                        .child(
                            h_flex()
                                .gap_1()
                                .min_w_0()
                                .when(production, |row| {
                                    row.child(
                                        Label::new("운영")
                                            .id(("conn-tag", index))
                                            .flex_none()
                                            .px_1()
                                            .rounded_sm()
                                            .text_xs()
                                            .bg(danger)
                                            .text_color(danger_foreground),
                                    )
                                })
                                .child(Label::new(name).id(("conn-name", index)).text_ellipsis()),
                        )
                        .child(
                            Label::new(target)
                                .id(("conn-target", index))
                                .text_xs()
                                .text_color(muted)
                                .text_ellipsis(),
                        )
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            this.selected = Some(id);
                            cx.notify();
                            // 이미 연결(또는 연결 중)인 항목은 두 번 클릭으로 다시 연결하지 않는다. 다시
                            // 연결하면 실행 중인 쿼리와 커밋하지 않은 트랜잭션이 확인 없이 사라진다.
                            // 일부러 다시 연결할 때는 연결 버튼을 쓴다.
                            if event.click_count() >= 2 && known && !this.is_live(id) {
                                cx.emit(PanelEvent::Connect(id));
                            }
                        }))
                        .test_support()
                        .into_any_element()
                });
                v_flex().gap_1().children(items).into_any_element()
            }
        }
    }
}

impl Render for ConnectionPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let ready = *store.state() == StoreState::Ready;
        // 지워진 항목을 가리키던 선택은 없는 것으로 본다.
        let selected = self.selected.and_then(|id| store.profile(id));
        let can_act = ready && selected.is_some();
        let can_connect = can_act && selected.is_some_and(|p| self.knows_driver(&p.driver));
        let save_error = store.save_error().map(str::to_owned);
        let reconnect = self
            .active
            .and_then(|id| store.profile(id))
            .is_some_and(|profile| needs_reconnect(profile, &self.status));
        let theme = cx.theme();
        let (border, danger, muted) = (theme.border, theme.danger, theme.muted_foreground);

        let header = h_flex()
            .justify_between()
            .items_center()
            .child(Label::new("연결"))
            .child(
                Button::new("conn-new")
                    .label("+ 새 연결")
                    .disabled(!ready)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::New))),
            );
        let actions = h_flex()
            .gap_1()
            .child(
                Button::new("conn-connect")
                    .label("연결")
                    .disabled(!can_connect)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emit_for_selected(PanelEvent::Connect, cx);
                    })),
            )
            .child(
                Button::new("conn-edit")
                    .label("편집")
                    .disabled(!can_act)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emit_for_selected(PanelEvent::Edit, cx);
                    })),
            )
            .child(
                Button::new("conn-delete")
                    .label("삭제")
                    .disabled(!can_act)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emit_for_selected(PanelEvent::Delete, cx);
                    })),
            );
        // Label은 글자를 접근성 값으로 남겨 화면 테스트가 보이는 문구를 읽을 수 있다.
        let footer = v_flex()
            .gap_1()
            .when_some(save_error, |footer, message| {
                footer.child(
                    Label::new(message)
                        .id("conn-store-error")
                        .text_color(danger),
                )
            })
            .child(Label::new(status_text(&self.status)).id("conn-status"))
            .when(reconnect, |footer| {
                footer.child(
                    Label::new(RECONNECT_HINT)
                        .id("conn-reconnect-hint")
                        .text_color(muted),
                )
            });

        v_flex()
            .w(PANEL_WIDTH)
            .flex_none()
            .h_full()
            .p_2()
            .gap_2()
            .border_r_1()
            .border_color(border)
            .child(header)
            .child(
                div()
                    .id("conn-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.render_items(cx)),
            )
            .child(actions)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use dadb_config::{ConnectionId, ConnectionProfile, ConnectionTag, PasswordStorage};
    use dadb_core::{AccessMode, AuthFailure, ConnectError, ServerError, TlsMode, Transport};

    use super::{ConnectionStatus, connect_error_text, needs_reconnect, status_text};

    #[test]
    fn status_texts() {
        assert_eq!(status_text(&ConnectionStatus::Disconnected), "연결 안 됨");
        assert_eq!(
            status_text(&ConnectionStatus::Connecting {
                name: "로컬 PG".into()
            }),
            "연결 중…"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Plain,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
            }),
            "연결됨: 로컬 PG · 암호화 안 됨"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "운영 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Production,
            }),
            "연결됨: 운영 PG · TLS"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "운영 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadOnly,
                tag: ConnectionTag::Production,
            }),
            "연결됨: 운영 PG · TLS · 읽기 전용"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Plain,
                access: AccessMode::ReadOnly,
                tag: ConnectionTag::Untagged,
            }),
            "연결됨: 로컬 PG · 암호화 안 됨 · 읽기 전용"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Failed {
                message: "서버에 연결하지 못했습니다".into()
            }),
            "연결 실패: 서버에 연결하지 못했습니다"
        );
    }

    #[test]
    fn needs_reconnect_compares_access_and_tag() {
        let profile = ConnectionProfile {
            id: ConnectionId(1),
            name: "운영 PG".into(),
            driver: "postgres".into(),
            host: "db".into(),
            port: 5432,
            user: "app".into(),
            database: "app".into(),
            password: PasswordStorage::Ask,
            tls: TlsMode::Prefer,
            access: AccessMode::ReadOnly,
            tag: ConnectionTag::Production,
        };
        let connected = |access, tag| ConnectionStatus::Connected {
            name: "운영 PG".into(),
            transport: Transport::Tls,
            access,
            tag,
        };

        assert!(!needs_reconnect(
            &profile,
            &connected(AccessMode::ReadOnly, ConnectionTag::Production)
        ));
        assert!(needs_reconnect(
            &profile,
            &connected(AccessMode::ReadWrite, ConnectionTag::Production)
        ));
        assert!(needs_reconnect(
            &profile,
            &connected(AccessMode::ReadOnly, ConnectionTag::Untagged)
        ));
        assert!(!needs_reconnect(&profile, &ConnectionStatus::Disconnected));
    }

    #[test]
    fn tls_failure_texts() {
        use std::path::PathBuf;

        use dadb_core::{Date, TlsFailure, TlsMode};

        let text = |failure| connect_error_text(&ConnectError::Tls(failure));
        let date = Date::from_ymd(2025, 3, 1).unwrap();

        assert_eq!(
            text(TlsFailure::ServerRefused),
            "서버가 TLS를 지원하지 않는다. 서버에서 TLS를 켜거나 TLS 모드를 \"가능하면\"으로 바꾼다"
        );
        assert_eq!(
            text(TlsFailure::UnknownIssuer),
            "서버 인증서를 발급한 기관을 믿을 수 없다. 그 서버의 CA 파일을 지정하거나, 암호화만 하려면 TLS 모드를 \"필수\"로 바꾼다"
        );
        assert_eq!(
            text(TlsFailure::NameMismatch {
                host: "10.0.0.5".into(),
                presented: vec!["db.example.test".into(), "db2.example.test".into()],
            }),
            "서버 인증서가 이 호스트(10.0.0.5) 것이 아니다. 인증서에 적힌 이름: db.example.test, db2.example.test. IP나 터널로 연결한다면 \"인증서 검증(CA만)\"을 쓴다"
        );
        assert_eq!(
            text(TlsFailure::NameMismatch {
                host: "10.0.0.5".into(),
                presented: Vec::new(),
            }),
            "서버 인증서가 이 호스트(10.0.0.5) 것이 아니다. IP나 터널로 연결한다면 \"인증서 검증(CA만)\"을 쓴다"
        );
        assert_eq!(
            text(TlsFailure::Expired {
                not_after: Some(date)
            }),
            "서버 인증서의 유효 기간이 끝났다(2025-03-01)"
        );
        assert_eq!(
            text(TlsFailure::Expired { not_after: None }),
            "서버 인증서의 유효 기간이 끝났다"
        );
        assert_eq!(
            text(TlsFailure::NotYetValid {
                not_before: Some(date)
            }),
            "서버 인증서의 유효 기간이 아직 시작되지 않았다(2025-03-01부터)"
        );
        assert_eq!(
            text(TlsFailure::NotYetValid { not_before: None }),
            "서버 인증서의 유효 기간이 아직 시작되지 않았다"
        );
        assert_eq!(text(TlsFailure::Revoked), "서버 인증서가 폐기되었다");
        let path = PathBuf::from(r"C:\인증서\ca.pem");
        assert_eq!(
            text(TlsFailure::CaFile {
                path: path.clone(),
                reason: "파일이 없다".into(),
            }),
            format!("CA 파일을 읽지 못했다: {}: 파일이 없다", path.display())
        );
        assert_eq!(
            text(TlsFailure::Other {
                source: "handshake failure".into(),
                mode: TlsMode::Prefer,
            }),
            "TLS 연결에 실패했다: handshake failure. 서버의 TLS 설정을 확인하거나, 암호화 없이 연결하려면 TLS 모드를 \"끔\"으로 바꾼다"
        );
        // 암호화를 요구한 연결(운영 DB일 수 있다)에는 암호화를 끄라고 안내하지 않는다.
        for mode in [
            TlsMode::Require,
            TlsMode::VerifyCa {
                ca_file: path.clone(),
            },
            TlsMode::VerifyFull { ca_file: None },
        ] {
            assert_eq!(
                text(TlsFailure::Other {
                    source: "handshake failure".into(),
                    mode: mode.clone(),
                }),
                "TLS 연결에 실패했다: handshake failure. 서버의 TLS 설정을 확인한다",
                "{mode:?}"
            );
        }
    }

    #[test]
    fn connect_error_texts() {
        let rejected = ConnectError::Rejected(ServerError {
            sqlstate: "28P01".into(),
            message: "password authentication failed".into(),
            detail: None,
            hint: None,
            position: None,
        });
        let unreachable = ConnectError::Unreachable("connection refused".into());

        assert_eq!(
            connect_error_text(&rejected),
            "password authentication failed (SQLSTATE 28P01)"
        );
        assert_eq!(
            connect_error_text(&unreachable),
            "서버에 연결하지 못했습니다: connection refused"
        );
        assert_eq!(
            connect_error_text(&ConnectError::Auth(AuthFailure::UnsupportedMethod {
                supported: &["password", "md5", "scram-sha-256"],
            })),
            "서버가 요구한 인증 방식을 지원하지 않는다. 지원하는 방식: password, md5, scram-sha-256. 서버의 인증 설정을 바꾼다"
        );
        assert_eq!(
            connect_error_text(&ConnectError::Auth(AuthFailure::Other(
                "invalid nonce".into()
            ))),
            "인증 중에 실패했다: invalid nonce"
        );
        assert_eq!(
            connect_error_text(&ConnectError::ReadOnlyNotApplied),
            "읽기 전용을 걸지 못했다. 연결 풀러를 거친다면 시작 매개변수(options)를 넘기도록 설정한다"
        );
    }
}
