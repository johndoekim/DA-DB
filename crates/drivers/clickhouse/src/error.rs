//! 서버의 오류 글과 소켓 에러를 core 에러로 바꾼다.
//!
//! 서버는 오류를 `Code: 62. DB::Exception: … (SYNTAX_ERROR) (version 26.12.9.19 (official build))` 모양의 글로 준다.

use dadb_core::{BoxError, ConnectError, QueryError, ServerError, tr, tr_format};

use crate::exchange::End;

/// 비밀번호가 틀렸거나 없는 사용자다.
pub(crate) const AUTHENTICATION_FAILED: i32 = 516;

/// 서버에 그 세션이 없다.
pub(crate) const SESSION_NOT_FOUND: i32 = 372;

/// 설정을 바꿀 수 없다: 모르는 설정(115), 읽기 전용(164), 관리자가 막은 설정(452).
pub(crate) const SETTING_REFUSED: [i32; 3] = [115, 164, 452];

/// 서버의 오류 글을 읽는다. `sql`은 보낸 글이고, 오류 위치(바이트)를 글자 위치로 바꾸는 데 쓴다. 모양이 다르면 글 전체를
/// 메시지로 둔다.
pub(crate) fn server_error(text: &str, sql: &str) -> ServerError {
    let text = text.trim();
    let (native_code, message) = match split_code(text) {
        Some((code, message)) => (Some(code), message),
        None => (None, text),
    };
    let message = message.strip_prefix("DB::Exception: ").unwrap_or(message);
    let message = message
        .rfind(" (version ")
        .map_or(message, |at| &message[..at]);
    ServerError {
        sqlstate: "".into(),
        message: message.into(),
        detail: None,
        hint: None,
        position: position(message, sql),
        native_code,
    }
}

/// `Code: 62. …`의 번호와 나머지.
pub(crate) fn split_code(text: &str) -> Option<(i32, &str)> {
    let (code, message) = text.strip_prefix("Code: ")?.split_once(". ")?;
    Some((code.parse().ok()?, message))
}

/// 문법 오류의 자리. 서버는 `failed at position 22 (t)`처럼 1부터 센 바이트 자리를 준다.
fn position(message: &str, sql: &str) -> Option<u32> {
    if !message.starts_with("Syntax error") {
        return None;
    }
    let (_, rest) = message.split_once("failed at position ")?;
    let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    let at: usize = digits.parse().ok()?;
    let before = sql.floor_char_boundary(at.checked_sub(1)?);
    u32::try_from(sql[..before].chars().count() + 1).ok()
}

/// 연결 중 서버에 닿지 못했다.
pub(crate) fn unreachable(err: impl Into<BoxError>) -> ConnectError {
    ConnectError::Unreachable(err.into())
}

/// 드라이버가 처리하지 못한 응답.
pub(crate) fn unexpected(err: impl Into<BoxError>) -> QueryError {
    QueryError::Unexpected(err.into())
}

/// 답을 다 받기 전에 끝난 응답의 까닭.
pub(crate) fn cut_reason(end: Option<End>) -> BoxError {
    match end {
        Some(End::Cut(Some(err))) => err.into(),
        Some(End::Bad(bad)) => bad.into(),
        Some(End::Whole | End::Cut(None) | End::HungUp) | None => tr!(
            "서버가 답을 마치지 않고 연결을 끊었습니다",
            "The server closed the connection before finishing its response"
        )
        .into(),
    }
}

/// `ClickHouse`가 아닌 HTTP 서버의 답.
pub(crate) fn not_clickhouse(status: u16, body: &[u8]) -> String {
    /// 보일 글의 최대 글자 수. 웹 서버는 HTML 한 쪽을 보낸다.
    const SHOWN: usize = 200;
    let text = String::from_utf8_lossy(body);
    let shown: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(SHOWN)
        .collect();
    let detail = if shown.is_empty() {
        String::new()
    } else {
        format!(": {shown}")
    };
    tr_format!(
        "ClickHouse 서버의 응답이 아닙니다(HTTP {status}{detail})",
        "This is not a response from a ClickHouse server (HTTP {status}{detail})"
    )
}

#[cfg(test)]
mod tests {
    use super::{not_clickhouse, server_error};

    #[test]
    fn server_text_is_taken_apart() {
        let err = server_error(
            "Code: 516. DB::Exception: dev: Authentication failed: password is incorrect, or there \
             is no user with such name. (AUTHENTICATION_FAILED) (version 25.8.33.6 (official \
             build))\n",
            "",
        );
        assert_eq!(
            err.to_string(),
            "dev: Authentication failed: password is incorrect, or there is no user with such \
             name. (AUTHENTICATION_FAILED) (오류 516)"
        );
        assert_eq!(err.position, None);
    }

    /// 서버는 바이트로 세고 앱은 글자로 센다.
    #[test]
    fn syntax_error_position_counts_characters() {
        let position = |at: &str, sql: &str| {
            let text = format!(
                "Code: 62. DB::Exception: Syntax error: failed at position {at}: t. Expected one \
                 of: token (SYNTAX_ERROR) (version 25.8.33.6 (official build))"
            );
            server_error(&text, sql).position
        };
        assert_eq!(position("8 (FORM)", "SELECT FORM t"), Some(8));
        assert_eq!(position("22 (t)", "SELECT '가나' FORM t"), Some(18));
        assert_eq!(
            position("22 (t) (line 2, col 3)", "SELECT '가나' FORM t"),
            Some(18)
        );
        assert_eq!(position("99 (end of query)", "SELECT 가"), Some(9));
        assert_eq!(position("0 (x)", "SELECT 1"), None);
        assert_eq!(position("x", "SELECT 1"), None);

        let other = "Code: 47. DB::Exception: Unknown identifier: failed at position 3";
        assert_eq!(server_error(other, "SELECT 1").position, None);
    }

    #[test]
    fn unknown_text_is_kept_whole() {
        for text in ["", "upstream timed out", "Code: x. y", "Code: 62"] {
            let err = server_error(text, "SELECT 1");
            assert_eq!((&*err.message, err.native_code), (text, None));
        }
    }

    #[test]
    fn other_servers_show_one_short_line() {
        assert_eq!(
            not_clickhouse(404, b"<html>\r\n  <h1>Not Found</h1>\n"),
            "ClickHouse 서버의 응답이 아닙니다(HTTP 404: <html> <h1>Not Found</h1>)"
        );
        assert_eq!(
            not_clickhouse(502, b""),
            "ClickHouse 서버의 응답이 아닙니다(HTTP 502)"
        );
        assert!(not_clickhouse(200, &[b'a'; 10_000]).len() < 400);
    }
}
