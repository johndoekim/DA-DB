//! 취소: 같은 설정으로 새 연결을 맺어 `KILL QUERY {연결 번호}`를 보낸다.
//!
//! 서버는 KILL을 처리한 뒤 OK를 보내므로 "서버가 처리한 뒤에 돌아온다"는 약속을 지킨다. 새 연결을 맺으려고
//! 취소 핸들이 연결 설정(비밀번호 포함)을 연결이 열려 있는 동안 든다. PostgreSQL 드라이버는 비밀 키로 취소해
//! 비밀번호를 버리지만, MySQL 서버에는 그런 길이 없다(mysql CLI와 JDBC 드라이버도 같다).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dadb_core::{CancelError, CancelHandle, NetworkTarget, QueryError, tr};
use dadb_driver_net::CancelRoute;
use rustls::ClientConfig;

use crate::command::{run_command, send_quit};
use crate::handshake::handshake;

/// 취소 전체 시간 제한. 세션은 나가 있는 취소를 최대 5초 기다린 뒤 다음 문장을 보내므로 그보다 짧게 둔다.
/// 늦게 닿은 KILL이 다음 문장을 멈추지 않게 하려는 것이다.
pub const CANCEL_TIMEOUT: Duration = Duration::from_secs(4);

/// 연결 하나의 취소 핸들. `Debug`에 비밀번호는 나오지 않는다(`Password`가 가린다).
#[derive(Debug)]
pub(crate) struct MySqlCancelHandle {
    config: NetworkTarget,
    /// 본 연결과 같은 TLS 설정. 취소할 때 인증서 파일을 다시 읽거나 키 암호를 풀지 않는다.
    tls: Option<Arc<ClientConfig>>,
    route: CancelRoute,
    connection_id: u32,
    /// 사용자가 취소를 요청했다. 서버의 "멈춤" 에러(1317)를 사용자 취소로 볼지 가른다.
    requested: AtomicBool,
}

impl MySqlCancelHandle {
    /// 취소 연결은 DB 없이 연다. `KILL`에는 DB가 필요 없고, 프로필의 DB를 지웠거나 그 권한을 잃어도 취소가 된다(#75).
    pub(crate) fn new(
        mut config: NetworkTarget,
        tls: Option<Arc<ClientConfig>>,
        route: CancelRoute,
        connection_id: u32,
    ) -> Self {
        config.database.clear();
        // 푼 키는 `tls`에 있다. 키 암호는 다시 쓰지 않는다.
        config.client_cert = None;
        Self {
            config,
            tls,
            route,
            connection_id,
            requested: AtomicBool::new(false),
        }
    }

    pub(crate) fn was_requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }

    async fn kill(&self) -> Result<(), CancelError> {
        let unreachable =
            |err: Box<dyn std::error::Error + Send + Sync>| CancelError::Unreachable(err);
        let stream = self.route.open().await.map_err(unreachable)?;
        let mut killer = handshake(stream, &self.config, self.tls.as_ref(), crate::PROGRAM_NAME)
            .await
            .map_err(|err| unreachable(Box::new(err)))?;
        let sql = format!("KILL QUERY {}", self.connection_id);
        match run_command(&mut killer.packets, killer.capabilities, &sql).await {
            // 연결이 이미 없으면(1094 등) 멈출 것이 없다.
            Ok(_) | Err(QueryError::Server(_)) => {
                // 인사하지 못해도 KILL은 이미 닿았다.
                let _ = send_quit(&mut killer.packets).await;
                Ok(())
            }
            Err(err) => Err(unreachable(Box::new(err))),
        }
    }
}

#[async_trait::async_trait]
impl CancelHandle for MySqlCancelHandle {
    fn reset(&self) {
        self.requested.store(false, Ordering::SeqCst);
    }

    async fn cancel(&self) -> Result<(), CancelError> {
        self.requested.store(true, Ordering::SeqCst);
        tokio::time::timeout(CANCEL_TIMEOUT, self.kill())
            .await
            .map_err(|_| {
                CancelError::Unreachable(
                    tr!(
                        "취소 요청이 시간 안에 끝나지 않았습니다",
                        "The cancel request timed out"
                    )
                    .into(),
                )
            })?
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{CancelHandle as _, LoginMethod, NetworkTarget, Password, Route, TlsMode};

    use super::MySqlCancelHandle;

    /// 본 연결을 맺은 뒤 서버가 없어진 핸들. 취소 요청은 닿지 않는다.
    async fn handle() -> MySqlCancelHandle {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let config = NetworkTarget {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            user: "u".into(),
            login: LoginMethod::Password,
            password: Password::new("s3cr3t-pw"),
            database: "profile_db".into(),
            tls: TlsMode::Disable,
            route: Route::Direct,
            client_cert: None,
        };
        let (_, route) = dadb_driver_net::dial(&config).await.unwrap();
        MySqlCancelHandle::new(config, None, route, 7)
    }

    #[tokio::test]
    async fn debug_hides_password() {
        let shown = format!("{:?}", handle().await);

        assert!(!shown.contains("s3cr3t-pw"), "{shown}");
        assert!(shown.contains("connection_id: 7"), "{shown}");
    }

    #[tokio::test]
    async fn cancel_connection_opens_without_database() {
        assert_eq!(handle().await.config.database, "");
    }

    #[tokio::test]
    async fn request_mark_is_set_by_cancel_and_cleared_by_reset() {
        let handle = handle().await;
        assert!(!handle.was_requested());

        // 닿지 않는 주소라 요청은 실패하지만 표시는 먼저 선다.
        let _ = handle.cancel().await;
        assert!(handle.was_requested());

        handle.reset();
        assert!(!handle.was_requested());
    }
}
