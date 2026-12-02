//! DA-DB의 MySQL·MariaDB 드라이버.
//!
//! 연결과 주고받기는 직접 짜고, 패킷 해석과 인증 암호는 `mysql_common`에 맡긴다. `mysql_async`와 `sqlx-mysql`은
//! 다중 문장(`CLIENT_MULTI_STATEMENTS`)과 클라이언트 파일 전송(`CLIENT_LOCAL_FILES`)을 늘 켜고 끌 수 없어 쓰지
//! 않는다. 이 드라이버는 둘 다 켜지 않아, 서버가 한 번에 문장 하나만 실행하고 클라이언트 파일을 읽지 않는다.
//! TLS는 PostgreSQL 드라이버와 같은 설정(`dadb-driver-net`)이다.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "연결 계층만 있고 Driver 구현은 다음 단계다. 지금은 테스트만 쓴다"
    )
)]

mod auth;
mod capabilities;
mod command;
mod error;
mod handshake;
mod packet;
mod stream;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use std::time::Duration;

/// 연결 시간 제한. PostgreSQL 드라이버와 같다.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 서버에 알리는 앱 이름(연결 속성 `program_name`). `performance_schema.session_connect_attrs`에서 이 앱의
/// 연결을 알아볼 수 있다.
const PROGRAM_NAME: &str = "DA-DB";
