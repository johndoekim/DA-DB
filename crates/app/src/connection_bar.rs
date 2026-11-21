//! 창 맨 위의 연결 줄: 연결 정보 입력란, 연결 버튼, 연결 상태.
//!
//! 연결 정보는 어디에도 저장하지 않는다. 비밀번호는 가린 입력란에만 있고, 연결할 때
//! [`Password`]로 넘긴다. 화면에 보이는 문자열(라벨, 에러)에는 비밀번호가 들어가지 않는다.

use dadb_core::{ConnectError, ConnectionConfig, Password};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Window, div, px,
};

/// 안전 장치(읽기 전용, 위험한 SQL 확인)가 아직 없다는 안내. Phase 1에서 안전 장치를 넣을 때 뺀다.
pub const SAFETY_NOTICE: &str = "테스트용 DB에만 연결한다(안전 장치 없음)";

const DEFAULT_HOST: &str = "localhost";
const DEFAULT_PORT: &str = "5432";
const DEFAULT_USER: &str = "postgres";
const DEFAULT_DATABASE: &str = "postgres";

/// 연결 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connecting,
    /// `label`은 [`connection_label`]이다(비밀번호 없음).
    Connected {
        label: String,
    },
    Failed {
        message: String,
    },
}

/// 사용자가 연결을 요청했다(연결 버튼이나 입력란에서 Enter).
pub struct ConnectRequested(pub ConnectionConfig);

/// 입력란 값이 연결 정보로 맞지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldError {
    EmptyHost,
    BadPort,
}

impl FieldError {
    pub fn text(self) -> &'static str {
        match self {
            Self::EmptyHost => "호스트를 입력한다",
            Self::BadPort => "포트는 1~65535 숫자다",
        }
    }
}

/// 입력란 값으로 연결 정보를 만든다. 호스트, 사용자, DB 이름, 포트의 앞뒤 공백은 지운다.
/// 비밀번호는 공백도 비밀번호의 일부일 수 있어 그대로 둔다.
pub fn config_from_fields(
    host: &str,
    port: &str,
    user: &str,
    password: &str,
    database: &str,
) -> Result<ConnectionConfig, FieldError> {
    let host = host.trim();
    if host.is_empty() {
        return Err(FieldError::EmptyHost);
    }
    let port = port
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .ok_or(FieldError::BadPort)?;
    Ok(ConnectionConfig {
        host: host.to_owned(),
        port,
        user: user.trim().to_owned(),
        password: Password::new(password),
        database: database.trim().to_owned(),
    })
}

/// 연결을 보여 주는 라벨: `사용자@호스트:포트/DB`. 비밀번호는 넣지 않는다.
pub fn connection_label(config: &ConnectionConfig) -> String {
    format!(
        "{}@{}:{}/{}",
        config.user, config.host, config.port, config.database
    )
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
        ConnectionStatus::Connecting => "연결 중…".to_owned(),
        ConnectionStatus::Connected { label } => format!("연결됨: {label}"),
        ConnectionStatus::Failed { message } => format!("연결 실패: {message}"),
    }
}

/// 연결 줄 뷰.
pub struct ConnectionBar {
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    database: Entity<InputState>,
    status: ConnectionStatus,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ConnectRequested> for ConnectionBar {}

impl ConnectionBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut field = |value: &str, masked: bool| {
            let value = SharedString::from(value.to_owned());
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .masked(masked)
            })
        };
        let host = field(DEFAULT_HOST, false);
        let port = field(DEFAULT_PORT, false);
        let user = field(DEFAULT_USER, false);
        let password = field("", true);
        let database = field(DEFAULT_DATABASE, false);
        let subscriptions = [&host, &port, &user, &password, &database]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.request_connect(cx);
                    }
                })
            })
            .collect();
        Self {
            host,
            port,
            user,
            password,
            database,
            status: ConnectionStatus::Disconnected,
            _subscriptions: subscriptions,
        }
    }

    #[cfg(test)]
    pub fn status(&self) -> &ConnectionStatus {
        &self.status
    }

    pub fn set_status(&mut self, status: ConnectionStatus, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    /// 입력란을 연결 정보로 채운다. 비밀번호 칸은 채우지 않는다. 측정 모드가 쓴다.
    pub fn fill(&mut self, config: &ConnectionConfig, window: &mut Window, cx: &mut Context<Self>) {
        let values = [
            (&self.host, config.host.clone()),
            (&self.port, config.port.to_string()),
            (&self.user, config.user.clone()),
            (&self.database, config.database.clone()),
        ];
        for (input, value) in values {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    /// 비밀번호 입력란에 포커스를 준다. 화면 테스트가 쓴다(입력란은 id로 찾을 수 없다).
    #[cfg(test)]
    pub fn focus_password(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.password
            .update(cx, |input, cx| input.focus(window, cx));
    }

    #[cfg(test)]
    pub fn password_masked(&self, cx: &gpui_kit::App) -> bool {
        self.password.read(cx).presentation().is_masked()
    }

    fn request_connect(&mut self, cx: &mut Context<Self>) {
        let value = |input: &Entity<InputState>| input.read(cx).value();
        let result = config_from_fields(
            &value(&self.host),
            &value(&self.port),
            &value(&self.user),
            &value(&self.password),
            &value(&self.database),
        );
        match result {
            Ok(config) => cx.emit(ConnectRequested(config)),
            Err(err) => self.set_status(
                ConnectionStatus::Failed {
                    message: err.text().to_owned(),
                },
                cx,
            ),
        }
    }
}

fn field(
    label: &'static str,
    id: &'static str,
    input: &Entity<InputState>,
    width: Pixels,
) -> impl IntoElement {
    h_flex().gap_1().items_center().child(label).child(
        div()
            .id(id)
            .w(width)
            .child(Input::new(input).aria_label(label)),
    )
}

impl Render for ConnectionBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inputs = h_flex()
            .gap_3()
            .items_center()
            .child(field("호스트", "conn-host", &self.host, px(160.)))
            .child(field("포트", "conn-port", &self.port, px(70.)))
            .child(field("사용자", "conn-user", &self.user, px(120.)))
            .child(field("비밀번호", "conn-password", &self.password, px(140.)))
            .child(field("DB", "conn-database", &self.database, px(120.)))
            .child(
                Button::new("conn-connect")
                    .label("연결")
                    .on_click(cx.listener(|this, _, _, cx| this.request_connect(cx))),
            );
        // Label은 글자를 접근성 값으로 남겨 화면 테스트가 보이는 문구를 읽을 수 있다.
        let status = h_flex()
            .gap_4()
            .child(Label::new(status_text(&self.status)).id("conn-status"))
            .child(
                Label::new(SAFETY_NOTICE)
                    .id("conn-notice")
                    .text_color(cx.theme().muted_foreground),
            );
        v_flex().gap_1().p_2().child(inputs).child(status)
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{ConnectError, ConnectionConfig, Password, ServerError};

    use super::{
        ConnectionStatus, FieldError, config_from_fields, connect_error_text, connection_label,
        status_text,
    };

    #[test]
    fn config_requires_host_and_numeric_port() {
        let ok = |port| config_from_fields("localhost", port, "postgres", "pw", "postgres");

        assert_eq!(
            config_from_fields(" ", "5432", "postgres", "pw", "postgres").unwrap_err(),
            FieldError::EmptyHost
        );
        assert_eq!(ok("abc").unwrap_err(), FieldError::BadPort);
        assert_eq!(ok("0").unwrap_err(), FieldError::BadPort);
        assert_eq!(ok("70000").unwrap_err(), FieldError::BadPort);
        let config = ok(" 5432 ").unwrap();
        assert_eq!(
            (&*config.host, config.port, &*config.user, &*config.database),
            ("localhost", 5432, "postgres", "postgres")
        );
        assert_eq!(config.password.expose(), "pw");
    }

    #[test]
    fn label_never_contains_password() {
        let config = ConnectionConfig {
            host: "localhost".into(),
            port: 5432,
            user: "postgres".into(),
            password: Password::new("s3cr3t"),
            database: "postgres".into(),
        };

        let label = connection_label(&config);

        assert_eq!(label, "postgres@localhost:5432/postgres");
        assert!(!label.contains("s3cr3t"));
    }

    #[test]
    fn status_texts() {
        assert_eq!(status_text(&ConnectionStatus::Disconnected), "연결 안 됨");
        assert_eq!(status_text(&ConnectionStatus::Connecting), "연결 중…");
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                label: "postgres@localhost:5432/postgres".into()
            }),
            "연결됨: postgres@localhost:5432/postgres"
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
