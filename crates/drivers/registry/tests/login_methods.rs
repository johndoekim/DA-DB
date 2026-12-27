//! 드라이버가 받지 않는 로그인 방법은 서버에 닿기 전에 거절한다(#181). 손으로 고친 연결 파일로 올 수 있다.

use std::time::Duration;

use dadb_core::{
    AccessMode, AuthFailure, CommitMode, ConnectError, ConnectionConfig, ConnectionPurpose,
    LoginMethod, NetworkTarget, Password, Route, Target, TargetForm, TlsMode,
};
use tokio::net::TcpListener;
use tokio::time::timeout;

#[tokio::test]
async fn unlisted_login_methods_are_refused_before_connecting() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut seen = 0;
    for driver in dadb_drivers::drivers() {
        let TargetForm::Network(form) = driver.target_form() else {
            continue;
        };
        assert_eq!(form.logins.first(), Some(&LoginMethod::Password));
        for login in [LoginMethod::Password, LoginMethod::WindowsAccount] {
            if form.logins.contains(&login) {
                continue;
            }
            let config = ConnectionConfig {
                target: Target::Network(NetworkTarget {
                    host: "127.0.0.1".into(),
                    port,
                    login,
                    user: String::new(),
                    password: Password::new(""),
                    database: String::new(),
                    tls: TlsMode::Disable,
                    route: Route::Direct,
                    client_cert: None,
                }),
                access: AccessMode::ReadWrite,
                purpose: ConnectionPurpose::Editor,
                commit: CommitMode::Auto,
            };

            let result = driver.connect(&config).await.err();

            assert!(
                matches!(
                    result,
                    Some(ConnectError::Auth(AuthFailure::UnsupportedMethod { .. }))
                ),
                "{}: {result:?}",
                driver.id()
            );
            seen += 1;
        }
    }
    assert_ne!(seen, 0);
    assert!(
        timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
}
