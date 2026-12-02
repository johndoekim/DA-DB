//! 연결할 때 서버에 알리는 클라이언트 능력.
//!
//! 다중 문장(`CLIENT_MULTI_STATEMENTS`)과 클라이언트 파일 전송(`CLIENT_LOCAL_FILES`)은 켜지 않는다. 앞의 것이
//! 꺼져 있으면 서버는 `;`로 이은 둘째 문장을 문법 오류로 거절하므로, 화면의 실행 전 확인을 거치지 않은 문장이
//! 실행되지 않는다. 뒤의 것이 꺼져 있으면 서버는 `LOAD DATA LOCAL INFILE`을 거절한다. 프로시저(`CALL`)의 결과를
//! 받으려고 `CLIENT_MULTI_RESULTS`는 켠다.

use mysql_common::constants::CapabilityFlags;

/// 서버가 알린 능력(`server`) 가운데 이 드라이버가 쓰는 것. `tls`면 TLS 요청을, `database`면 연결할 때 DB를
/// 고른다.
///
/// `CLIENT_LONG_PASSWORD`는 서버와 상관없이 켠다. MariaDB 서버는 이 비트(`CLIENT_MYSQL`)를 알리지 않는데, 켜
/// 두면 MariaDB 확장 능력을 읽지 않는 MySQL 클라이언트로 본다.
pub(crate) fn client_capabilities(
    server: CapabilityFlags,
    tls: bool,
    database: bool,
) -> CapabilityFlags {
    let mut wanted = CapabilityFlags::CLIENT_PROTOCOL_41
        | CapabilityFlags::CLIENT_SECURE_CONNECTION
        | CapabilityFlags::CLIENT_PLUGIN_AUTH
        | CapabilityFlags::CLIENT_PLUGIN_AUTH_LENENC_CLIENT_DATA
        | CapabilityFlags::CLIENT_LONG_FLAG
        | CapabilityFlags::CLIENT_TRANSACTIONS
        | CapabilityFlags::CLIENT_MULTI_RESULTS
        | CapabilityFlags::CLIENT_DEPRECATE_EOF
        | CapabilityFlags::CLIENT_CONNECT_ATTRS;
    if tls {
        wanted |= CapabilityFlags::CLIENT_SSL;
    }
    if database {
        wanted |= CapabilityFlags::CLIENT_CONNECT_WITH_DB;
    }
    (wanted & server) | CapabilityFlags::CLIENT_LONG_PASSWORD
}

#[cfg(test)]
mod tests {
    use mysql_common::constants::CapabilityFlags as F;

    use super::client_capabilities;

    #[test]
    fn never_multi_statements_or_local_files() {
        let caps = client_capabilities(F::all(), true, true);

        assert!(!caps.contains(F::CLIENT_MULTI_STATEMENTS));
        assert!(!caps.contains(F::CLIENT_LOCAL_FILES));
        assert!(caps.contains(F::CLIENT_MULTI_RESULTS));
        assert!(caps.contains(F::CLIENT_PROTOCOL_41));
    }

    #[test]
    fn ssl_and_db_flags_follow_inputs() {
        let plain = client_capabilities(F::all(), false, false);
        assert!(!plain.contains(F::CLIENT_SSL));
        assert!(!plain.contains(F::CLIENT_CONNECT_WITH_DB));

        let both = client_capabilities(F::all(), true, true);
        assert!(both.contains(F::CLIENT_SSL));
        assert!(both.contains(F::CLIENT_CONNECT_WITH_DB));
    }

    #[test]
    fn flags_the_server_lacks_are_dropped() {
        let server = F::CLIENT_PROTOCOL_41 | F::CLIENT_SECURE_CONNECTION | F::CLIENT_PLUGIN_AUTH;

        let caps = client_capabilities(server, false, false);

        assert!(!caps.contains(F::CLIENT_DEPRECATE_EOF));
        assert!(!caps.contains(F::CLIENT_CONNECT_ATTRS));
        // MariaDB 서버는 이 비트(CLIENT_MYSQL)를 알리지 않는다. 켜 두어 MySQL 클라이언트로 읽게 한다.
        assert!(caps.contains(F::CLIENT_LONG_PASSWORD));
    }
}
