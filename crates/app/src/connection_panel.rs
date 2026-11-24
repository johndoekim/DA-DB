//! 창 왼쪽의 연결 패널: 저장된 연결 목록, 새 연결·편집·삭제·연결 버튼, 연결 상태.
//!
//! 패널은 무엇을 할지 [`PanelEvent`]로 알리기만 하고, 대화상자와 연결은 `MainView`가 한다.
//! 화면에 보이는 문자열(이름, 연결 대상, 상태, 에러)에는 비밀번호가 들어가지 않는다.

use dadb_config::ConnectionId;
use dadb_core::ConnectError;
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

/// 안전 장치(읽기 전용, 위험한 SQL 확인)가 아직 없다는 안내. 안전 장치를 넣을 때 뺀다.
pub const SAFETY_NOTICE: &str = "테스트용 DB에만 연결한다(안전 장치 없음)";
/// 패널 너비. 결과 표의 폭이 이만큼 준다.
pub const PANEL_WIDTH: Pixels = px(240.);

/// 연결 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connecting {
        name: String,
    },
    /// `name`은 연결할 때의 이름이다(연결한 뒤 이름을 바꿔도 다시 연결하기 전까지 그대로다).
    Connected {
        name: String,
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
    }
}

/// 연결 상태를 화면에 보일 문장으로 바꾼다.
pub fn status_text(status: &ConnectionStatus) -> String {
    match status {
        ConnectionStatus::Disconnected => "연결 안 됨".to_owned(),
        ConnectionStatus::Connecting { .. } => "연결 중…".to_owned(),
        ConnectionStatus::Connected { name } => format!("연결됨: {name}"),
        ConnectionStatus::Failed { message } => format!("연결 실패: {message}"),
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

    #[cfg(test)]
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
        let muted = cx.theme().muted_foreground;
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
                    div()
                        .id(("conn-item", index))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .overflow_hidden()
                        .when(self.selected == Some(id), |item| item.bg(selected_bg))
                        .child(Label::new(name).id(("conn-name", index)).text_ellipsis())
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
            .child(
                Label::new(SAFETY_NOTICE)
                    .id("conn-notice")
                    .text_color(muted),
            );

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
    use dadb_core::{ConnectError, ServerError};

    use super::{ConnectionStatus, connect_error_text, status_text};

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
                name: "로컬 PG".into()
            }),
            "연결됨: 로컬 PG"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Failed {
                message: "서버에 연결하지 못했습니다".into()
            }),
            "연결 실패: 서버에 연결하지 못했습니다"
        );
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
    }
}
