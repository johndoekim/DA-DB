//! 엔진의 오류를 core 오류로 바꾼다.
//!
//! 연결을 열 때 오류를 JSON으로 달라고 하므로([`crate::engine`]) 문장의 오류에는 종류와 난 자리가 있다. 파일을 열다 난 오류는
//! 그 설정이 걸리기 전이라 글이다.

use std::path::Path;

use dadb_core::{ConnectError, QueryError, ServerError, tr, tr_format};
use serde_json::Value as Json;

use crate::engine::{ENGINE_VERSION, Fault, LoadError};

/// 멈추기로 끝난 오류의 종류.
const INTERRUPTED: &str = "INTERRUPT";

/// 엔진이 못 쓰게 된 오류의 종류. 파일을 다시 열어야 한다.
const FATAL: &str = "FATAL";

/// 읽은 오류.
#[derive(Debug, PartialEq, Eq)]
struct Report {
    /// `Catalog`, `Parser` 등. 글로 온 오류는 비어 있다.
    kind: String,
    /// `Catalog Error: …`. 엔진의 명령줄 도구가 보이는 것과 같다.
    message: String,
    /// 오류가 난 자리(0부터 센 바이트).
    offset: Option<usize>,
}

/// 엔진이 준 글을 읽는다. JSON 앞에 `Catalog Error: `가 붙기도 한다.
fn read(text: &str) -> Report {
    let parsed = text
        .find('{')
        .and_then(|start| serde_json::from_str::<Json>(&text[start..]).ok());
    let field = |name: &str| {
        let value = parsed.as_ref()?.get(name)?;
        value.as_str().map(str::to_owned)
    };
    match (field("exception_type"), field("exception_message")) {
        (Some(kind), Some(message)) => Report {
            message: format!("{kind} Error: {message}"),
            offset: field("position").and_then(|position| position.parse().ok()),
            kind,
        },
        _ => Report {
            kind: String::new(),
            message: text.trim().to_owned(),
            offset: None,
        },
    }
}

/// 바이트 자리를 1부터 센 글자 자리로 바꾼다.
fn position(sql: &str, offset: usize) -> Option<u32> {
    u32::try_from(sql.get(..offset)?.chars().count() + 1).ok()
}

/// 자리가 없는 오류.
fn refused(message: impl Into<Box<str>>) -> ServerError {
    ServerError {
        sqlstate: "".into(),
        message: message.into(),
        detail: None,
        hint: None,
        position: None,
        native_code: None,
    }
}

/// 드라이버가 실행하지 않고 거절한 SQL.
pub(crate) fn refused_sql(message: &str) -> QueryError {
    QueryError::Server(refused(message))
}

/// 실행 중 오류. 취소한 문장이 멈춘 것이면 취소다.
pub(crate) fn query_error(fault: &Fault, sql: &str, cancelled: bool) -> QueryError {
    let report = read(&fault.text);
    if report.kind == FATAL {
        return QueryError::ConnectionLost(report.message.into());
    }
    if cancelled && report.kind == INTERRUPTED {
        return QueryError::Cancelled;
    }
    QueryError::Server(ServerError {
        position: report.offset.and_then(|offset| position(sql, offset)),
        ..refused(report.message)
    })
}

/// 연결을 거절한다. 화면은 `Rejected`의 문구만 보인다(`Unreachable`은 "서버에 연결하지 못했습니다"를 붙여 파일에 맞지 않는다).
pub(crate) fn rejected(message: impl Into<Box<str>>) -> ConnectError {
    ConnectError::Rejected(refused(message))
}

/// 이 앱의 다른 연결이 같은 파일을 다른 방식으로 열고 있는지.
pub(crate) fn is_open_otherwise(fault: &Fault) -> bool {
    fault
        .text
        .contains("different configuration than existing connections")
}

/// 파일을 열지 못한 오류.
pub(crate) fn open_error(fault: &Fault) -> ConnectError {
    let message = read(&fault.text).message;
    if is_open_otherwise(fault) {
        return rejected(tr!(
            "이 파일이 이미 다른 방식(읽기 전용 또는 읽기·쓰기)으로 열려 있습니다. 그 연결을 끊고 다시 연결하세요",
            "This file is already open in the other mode (read-only or read-write). Disconnect \
             that connection and try again"
        ));
    }
    match holder(&message) {
        Some(program) => ConnectError::Rejected(ServerError {
            detail: Some(message.as_str().into()),
            ..refused(tr_format!(
                "다른 프로그램이 이 파일을 열고 있습니다: {program}",
                "Another program has this file open: {program}"
            ))
        }),
        None => rejected(message),
    }
}

/// 파일을 열고 있는 프로그램(`경로 (PID 번호)`). Windows와 그 밖의 OS에서 글이 다르다.
fn holder(message: &str) -> Option<&str> {
    let (_, after) = message
        .split_once("File is already open in")
        .or_else(|| message.split_once("Conflicting lock is held in"))?;
    let end = after.find(')')?;
    Some(after[..=end].trim())
}

/// 엔진을 부르지 못한 오류.
pub(crate) fn load_error(err: &LoadError, library: &Path) -> ConnectError {
    let library = library.display();
    match err {
        LoadError::Missing => rejected(tr_format!(
            "DuckDB 엔진 파일이 없습니다: {library}. 앱을 다시 설치하세요",
            "The DuckDB engine file is missing: {library}. Reinstall the app"
        )),
        LoadError::Broken(cause) => ConnectError::Rejected(ServerError {
            detail: Some(cause.to_string().into()),
            ..refused(tr_format!(
                "DuckDB 엔진 파일을 불러오지 못했습니다: {library}. 앱을 다시 설치하세요",
                "Could not load the DuckDB engine file: {library}. Reinstall the app"
            ))
        }),
        LoadError::OtherVersion { found } => rejected(tr_format!(
            "DuckDB 엔진 파일의 버전이 {found}입니다. {ENGINE_VERSION} 버전이 필요합니다. 앱을 다시 설치하세요",
            "The DuckDB engine file is version {found}, but {ENGINE_VERSION} is required. \
             Reinstall the app"
        )),
    }
}

/// 연결 스레드가 끝났다.
pub(crate) fn worker_gone() -> QueryError {
    QueryError::ConnectionLost(
        tr!(
            "연결을 맡은 스레드가 끝났습니다",
            "The thread that handles this connection has ended"
        )
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use dadb_core::QueryError;

    use super::{holder, position, query_error, read};
    use crate::engine::Fault;

    fn fault(text: &str) -> Fault {
        Fault { text: text.into() }
    }

    #[test]
    fn json_is_read_with_or_without_the_words_before_it() {
        let json = r#"{"exception_type":"Binder","exception_message":"Column \"x\" {not} found","position":"17"}"#;
        for text in [json.to_owned(), format!("Binder Error: {json}")] {
            let report = read(&text);
            assert_eq!(report.kind, "Binder");
            assert_eq!(report.message, "Binder Error: Column \"x\" {not} found");
            assert_eq!(report.offset, Some(17));
        }
        for text in ["IO Error: 파일을 열지 못했습니다\n", "a { b", ""] {
            let report = read(text);
            assert_eq!((&*report.kind, &*report.message), ("", text.trim()));
        }
    }

    #[test]
    fn positions_count_characters() {
        assert_eq!(position("select '한글', x", 17), Some(14));
        assert_eq!(position("a", 0), Some(1));
        assert_eq!(position("한", 1), None, "글자 중간");
        assert_eq!(position("a", 9), None);
    }

    #[test]
    fn only_stopped_statements_that_were_cancelled_are_cancellations() {
        let stopped = fault(r#"{"exception_type":"INTERRUPT","exception_message":"Interrupted!"}"#);
        assert!(matches!(
            query_error(&stopped, "", true),
            QueryError::Cancelled
        ));
        assert!(matches!(
            query_error(&stopped, "", false),
            QueryError::Server(_)
        ));
        // 취소가 늦게 닿아 다른 오류로 끝났으면 그 오류를 보인다.
        let other = fault(r#"{"exception_type":"Parser","exception_message":"syntax error"}"#);
        assert!(matches!(
            query_error(&other, "", true),
            QueryError::Server(_)
        ));
        let fatal = fault(r#"{"exception_type":"FATAL","exception_message":"invalidated"}"#);
        assert!(matches!(
            query_error(&fatal, "", false),
            QueryError::ConnectionLost(cause) if cause.to_string() == "FATAL Error: invalidated"
        ));
    }

    #[test]
    fn the_program_holding_the_file_is_found() {
        assert_eq!(
            holder(
                "IO Error: Cannot open file \"C:\\a (1).db\": 사용 중\n\nFile is already open in \nC:\\b\\python.exe (PID 12)"
            ),
            Some("C:\\b\\python.exe (PID 12)")
        );
        assert_eq!(
            holder(
                "IO Error: Could not set lock on file \"/a.db\": Conflicting lock is held in /usr/bin/duckdb (PID 7) by user a. See also https://duckdb.org"
            ),
            Some("/usr/bin/duckdb (PID 7)")
        );
        assert_eq!(holder("IO Error: no"), None);
    }
}
