//! 서버 메시지와 I/O 에러를 core 에러로 바꾼다. 고아 규칙 때문에 `From` 대신 함수로 둔다.

use std::io;

use dadb_core::{
    BoxError, ConnectError, QueryError, ServerClosed, ServerError, Text, TlsFailure, TlsMode,
    tr_format,
};
use dadb_driver_net::{certificate_failure, other_failure};

use crate::token::ServerMessage;

/// 이 심각도부터 서버가 연결을 끊는다.
const FATAL_CLASS: u8 = 20;
/// 문법 에러의 심각도.
const SYNTAX_CLASS: u8 = 15;

const UNEXPLAINED: Text = Text::new(
    "서버가 이유를 알리지 않고 문장을 실패로 끝냈습니다",
    "The server failed the statement without giving a reason",
);
const WENT_ON: Text = Text::new(
    "오류 뒤의 문장도 실행됐습니다(XACT_ABORT가 꺼져 있습니다)",
    "Statements after the error were also run (XACT_ABORT is off)",
);

/// 응답 하나에서 모은 서버 메시지들.
#[derive(Debug, Default)]
pub(crate) struct Messages {
    /// 첫 에러.
    first: Option<ServerMessage>,
    /// 마지막에 온 알림. 서버가 실패를 알림으로만 알리면 이것이 에러다.
    last_info: Option<ServerMessage>,
    /// 첫 에러와 함께 보일 글: 뒤따른 에러와 알림.
    rest: String,
    /// 서버가 연결을 끊는 에러를 보냈다.
    fatal: bool,
    /// 에러 뒤의 문장이 실행됐다.
    went_on: bool,
}

/// 쓰는 DB나 언어가 바뀌었다는 알림. `USE`마다 오며 에러를 설명하지 않는다.
const SETTING_CHANGED: [i32; 2] = [5701, 5703];
/// 이어 붙일 글의 상한. 루프에서 쏟아지는 `PRINT`가 메모리를 채우지 않게 한다.
const MAX_REST: usize = 16 * 1024;

/// 사용자가 글만 정해 낸 메시지의 번호: `PRINT`는 0, 번호 없는 `RAISERROR`는 50000이다.
const USER_TEXT: [i32; 2] = [0, 50_000];

/// 화면에 보일 서버 메시지(#155). 설정이 바뀌었다는 알림은 사용자의 문장이 낸 것이 아니라 `None`이다. 서버가 낸
/// 메시지에는 찾아볼 수 있게 번호를 붙인다.
pub(crate) fn shown_message(message: &ServerMessage) -> Option<dadb_core::ServerMessage> {
    if SETTING_CHANGED.contains(&message.number) {
        return None;
    }
    let label = (!USER_TEXT.contains(&message.number)).then(|| format!("Msg {}", message.number));
    Some(dadb_core::ServerMessage::new(
        label.as_deref(),
        &message.text,
    ))
}

impl Messages {
    /// 에러나 알림 하나를 모은다. 알림은 에러보다 먼저 와도 함께 보인다(`RAISERROR`의 앞 설명 등).
    pub(crate) fn add(&mut self, message: ServerMessage, kind: Kind) {
        if kind == Kind::Info && SETTING_CHANGED.contains(&message.number) {
            return;
        }
        self.fatal |= kind == Kind::Error && message.class >= FATAL_CLASS;
        self.keep_last_info();
        match kind {
            Kind::Info => self.last_info = Some(message),
            Kind::Error if self.first.is_none() => self.first = Some(message),
            Kind::Error => self.push(&tr_format!(
                "{} (오류 {})",
                "{} (error {})",
                message.text,
                message.number
            )),
        }
    }

    fn keep_last_info(&mut self) {
        if let Some(info) = self.last_info.take() {
            self.push(&info.text);
        }
    }

    fn push(&mut self, line: &str) {
        if self.rest.len() + line.len() <= MAX_REST {
            push_line(&mut self.rest, line);
        }
    }

    /// 서버가 문장을 실패로 끝냈다. 에러 메시지 없이 끝내는 문장이 있다(트랜잭션 안의 `SHUTDOWN`은 심각도 0인 6007만 온다).
    pub(crate) fn statement_failed(&mut self) {
        if self.first.is_none() {
            self.first = Some(self.last_info.take().unwrap_or_else(|| ServerMessage {
                number: 0,
                class: 0,
                text: UNEXPLAINED.get().into(),
                procedure: "".into(),
                line: 0,
            }));
        }
    }

    /// 문장 하나가 결과나 행 수를 냈다. 에러 뒤라면 서버가 배치를 멈추지 않은 것이다(`XACT_ABORT`가 꺼져 있으면 대개 그렇다).
    pub(crate) fn statement_ran(&mut self) {
        self.went_on |= self.first.is_some();
    }

    /// 모은 것을 서버 에러 하나로. 에러가 없으면 `None`이다. `sql`은 사용자가 보낸 글이고 줄 번호를 위치로 바꿀 때 쓴다.
    pub(crate) fn take_server(&mut self, sql: &str) -> Option<ServerError> {
        self.keep_last_info();
        let Self {
            first,
            mut rest,
            went_on,
            ..
        } = std::mem::take(self);
        if went_on {
            push_line(&mut rest, WENT_ON.get());
        }
        Some(server_error(first?, rest, sql))
    }

    /// 실행 중 모은 에러. 서버가 연결을 끊는 에러면 연결 끊김이다.
    pub(crate) fn take_error(&mut self, sql: &str) -> Option<QueryError> {
        let fatal = self.fatal;
        let err = self.take_server(sql)?;
        Some(if fatal {
            closed(&err.message, err.clone())
        } else {
            QueryError::Server(err)
        })
    }

    /// 소켓이 끊겼다. 서버가 끊으며 보낸 에러가 있으면 그것이 까닭이다.
    pub(crate) fn take_lost(&mut self, err: io::Error) -> QueryError {
        match self.take_server("") {
            Some(server) => closed(&server.message, err),
            None => lost(err),
        }
    }
}

fn push_line(text: &mut String, line: &str) {
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(line);
}

fn closed(message: &str, source: impl Into<BoxError>) -> QueryError {
    QueryError::ConnectionLost(Box::new(ServerClosed {
        message: message.to_owned(),
        source: source.into(),
    }))
}

/// 서버 메시지의 갈래.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Error,
    Info,
}

fn server_error(message: ServerMessage, rest: String, sql: &str) -> ServerError {
    // 서버는 줄만 알려 준다. 배치의 줄이면 그 줄 첫 글자를 가리키고, 프로시저 안의 줄이면 글로 적는다. `CREATE PROCEDURE`의
    // 문법 에러에는 만들려는 프로시저 이름이 붙지만 줄은 배치의 것이다.
    let in_batch = message.procedure.is_empty() || message.class == SYNTAX_CLASS;
    let mut detail = rest;
    if !in_batch && message.line > 0 {
        push_line(
            &mut detail,
            &tr_format!(
                "프로시저 {}의 {}줄",
                "Procedure {}, line {}",
                message.procedure,
                message.line
            ),
        );
    }
    ServerError {
        // TDS에는 SQLSTATE가 없다.
        sqlstate: "".into(),
        message: message.text,
        detail: (!detail.is_empty()).then(|| detail.into()),
        hint: None,
        position: in_batch.then(|| line_position(sql, message.line)).flatten(),
        native_code: (message.number != 0).then_some(message.number),
    }
}

/// `line`번째 줄(1부터)에서 빈칸 뒤 첫 글자의 위치(1부터 세는 글자 수). 한 줄짜리 SQL이면 알릴 것이 없어 `None`이다.
fn line_position(sql: &str, line: u32) -> Option<u32> {
    let mut lines = sql.split_inclusive('\n');
    sql.lines().nth(1)?;
    let index = usize::try_from(line.checked_sub(1)?).ok()?;
    let before: usize = lines
        .by_ref()
        .take(index)
        .map(|line| line.chars().count())
        .sum();
    let indent = lines
        .next()?
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .count();
    u32::try_from(before + indent + 1).ok()
}

/// 실행 중 소켓 에러: 연결이 끊겼다.
pub(crate) fn lost(err: io::Error) -> QueryError {
    QueryError::ConnectionLost(Box::new(err))
}

/// 드라이버가 처리하지 못한 응답.
pub(crate) fn unexpected(err: impl Into<BoxError>) -> QueryError {
    QueryError::Unexpected(err.into())
}

/// 연결 중 소켓 에러.
pub(crate) fn unreachable(err: impl Into<BoxError>) -> ConnectError {
    ConnectError::Unreachable(err.into())
}

/// TLS 핸드셰이크 실패. 인증서 검증 실패는 화면이 안내할 갈래로 바꾼다.
pub(crate) fn tls_failure(err: &io::Error, host: &str, mode: &TlsMode) -> TlsFailure {
    err.get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        .and_then(|tls| certificate_failure(tls, host))
        .unwrap_or_else(|| other_failure(err.to_string(), mode))
}

#[cfg(test)]
mod tests {
    use dadb_core::QueryError;

    use super::{Kind, Messages, line_position};
    use crate::token::ServerMessage;

    fn message(number: i32, class: u8, text: &str) -> ServerMessage {
        ServerMessage {
            number,
            class,
            text: text.into(),
            procedure: "".into(),
            line: 1,
        }
    }

    fn server(err: Option<QueryError>) -> dadb_core::ServerError {
        match err {
            Some(QueryError::Server(err)) => err,
            other => panic!("서버 에러여야 한다: {other:?}"),
        }
    }

    #[test]
    fn first_error_leads_and_rest_is_detail() {
        let mut messages = Messages::default();
        messages.add(message(5701, 0, "DB를 바꿨습니다"), Kind::Info);
        messages.add(message(0, 0, "준비"), Kind::Info);
        messages.add(message(547, 16, "외래 키 위반"), Kind::Error);
        messages.add(message(3621, 0, "문장이 끝났습니다"), Kind::Info);
        messages.add(message(3998, 16, "트랜잭션을 롤백"), Kind::Error);

        let err = server(messages.take_error("x"));

        assert_eq!(&*err.message, "외래 키 위반");
        assert_eq!(err.native_code, Some(547));
        assert_eq!(&*err.sqlstate, "");
        assert_eq!(
            err.detail.as_deref(),
            Some("준비\n문장이 끝났습니다\n트랜잭션을 롤백 (오류 3998)")
        );
    }

    /// 에러 앞의 문장은 알릴 것이 없고, 뒤의 문장이 실행됐으면 알린다.
    #[test]
    fn statements_after_error_are_told() {
        let mut messages = Messages::default();
        messages.statement_ran();
        messages.add(message(8134, 16, "0으로 나눔"), Kind::Error);
        assert_eq!(server(messages.take_error("x")).detail, None);

        messages.add(message(8134, 16, "0으로 나눔"), Kind::Error);
        messages.statement_ran();
        let detail = server(messages.take_error("x")).detail.unwrap();
        assert!(detail.contains("오류 뒤의 문장도 실행됐습니다"), "{detail}");
    }

    /// 서버가 실패를 알림으로만 알리면 마지막 알림이 에러다. 알림도 없으면 우리 글로 알린다.
    #[test]
    fn silent_failure_is_an_error() {
        let mut messages = Messages::default();
        messages.add(message(0, 0, "준비"), Kind::Info);
        messages.add(message(6007, 0, "트랜잭션 안에서는 안 된다"), Kind::Info);
        messages.statement_failed();

        let err = server(messages.take_error("x"));

        assert_eq!(&*err.message, "트랜잭션 안에서는 안 된다");
        assert_eq!(err.native_code, Some(6007));
        assert_eq!(err.detail.as_deref(), Some("준비"));

        messages.statement_failed();
        let err = server(messages.take_error("x"));
        assert!(err.message.contains("이유를 알리지 않고"), "{err:?}");
        assert_eq!((err.native_code, err.position), (None, None));
    }

    #[test]
    fn infos_alone_are_not_an_error() {
        let mut messages = Messages::default();
        messages.add(message(0, 0, "PRINT"), Kind::Info);

        assert!(messages.take_error("x").is_none());
    }

    /// `PRINT`가 쏟아져도 모은 글은 커지지 않는다.
    #[test]
    fn flood_of_infos_is_capped() {
        let mut messages = Messages::default();
        for _ in 0..1_000 {
            messages.add(message(0, 0, &"가".repeat(100)), Kind::Info);
        }
        messages.add(message(50_000, 16, "끝"), Kind::Error);

        let err = server(messages.take_error("x"));

        assert!(err.detail.unwrap().len() <= 16 * 1024 + 100);
        assert_eq!(&*err.message, "끝");
    }

    /// 심각도 20부터는 서버가 연결을 끊는다. 까닭은 서버 메시지다.
    #[test]
    fn fatal_error_is_connection_lost() {
        let mut messages = Messages::default();
        messages.add(message(1, 19, "자원이 모자란다"), Kind::Error);
        assert_eq!(
            &*server(messages.take_error("x")).message,
            "자원이 모자란다"
        );

        messages.add(message(596, 20, "세션이 종료 상태"), Kind::Error);

        let err = messages.take_error("x").unwrap();

        assert!(matches!(err, QueryError::ConnectionLost(_)));
        assert_eq!(err.lost_reason(), Some("세션이 종료 상태"));
    }

    #[test]
    fn line_becomes_position_of_its_first_letter() {
        let sql = "select 1\n  select 가\r\n\tselect 3";
        assert_eq!(line_position(sql, 1), Some(1));
        assert_eq!(line_position(sql, 2), Some(12));
        assert_eq!(line_position(sql, 3), Some(23));
        assert_eq!(line_position(sql, 4), None);
        assert_eq!(line_position(sql, 0), None);
        assert_eq!(line_position("select 1/0", 1), None);
    }

    #[test]
    fn line_in_procedure_is_told_in_detail() {
        let mut messages = Messages::default();
        messages.add(
            ServerMessage {
                procedure: "dbo.p".into(),
                line: 7,
                ..message(8134, 16, "0으로 나눔")
            },
            Kind::Error,
        );

        let err = server(messages.take_error("select 1\nexec p"));

        assert_eq!(err.position, None);
        assert_eq!(err.detail.as_deref(), Some("프로시저 dbo.p의 7줄"));
    }
}
