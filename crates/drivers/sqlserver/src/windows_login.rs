//! Windows 계정으로 로그인하는 동안 서버와 주고받는 토큰(#181). 토큰은 Windows가 만든다([`crate::sspi`]).
//!
//! 토큰을 만들 때 Windows가 도메인 컨트롤러에 물을 수 있어 막혀도 되는 스레드에서 부른다. 부르는 쪽이 시간 제한으로 버려도 그
//! 스레드는 끝까지 돌고 자원을 돌려준다.

use dadb_core::{AuthFailure, BoxError, ConnectError, tr_format};
use zeroize::Zeroizing;

#[cfg(windows)]
use crate::sspi::Context;
#[cfg(not(windows))]
use unsupported::Context;

/// 서버에 보낼 토큰. 비었으면 더 보낼 것이 없다. 버릴 때 0으로 덮는다.
pub(crate) type Token = Zeroizing<Vec<u8>>;

pub(crate) struct WindowsLogin(Context);

impl WindowsLogin {
    /// 지금 Windows 계정으로 `host`의 `port`에 있는 서버에 로그인하기 시작한다. 처음 보낼 토큰을 함께 준다.
    ///
    /// # Errors
    ///
    /// 토큰을 만들지 못하면 [`ConnectError::Auth`]. 토큰과 계정 이름은 에러에 넣지 않는다.
    pub(crate) async fn begin(host: &str, port: u16) -> Result<(Self, Token), ConnectError> {
        let host = host.to_owned();
        blocking(move || Context::new(&host, port)?.next(None)).await
    }

    /// 서버가 답한 토큰을 넣고 다음에 보낼 토큰을 받는다.
    ///
    /// # Errors
    ///
    /// 서버의 토큰이 맞지 않으면 [`ConnectError::Auth`].
    pub(crate) async fn answer(self, server: Vec<u8>) -> Result<(Self, Token), ConnectError> {
        blocking(move || self.0.next(Some(server))).await
    }
}

async fn blocking(
    work: impl FnOnce() -> Result<(Context, Token), BoxError> + Send + 'static,
) -> Result<(WindowsLogin, Token), ConnectError> {
    let made = match tokio::task::spawn_blocking(work).await {
        Ok(made) => made,
        Err(stopped) => Err(stopped.into()),
    };
    match made {
        Ok((context, token)) => Ok((WindowsLogin(context), token)),
        Err(error) => Err(ConnectError::Auth(AuthFailure::Other(
            tr_format!(
                "Windows 계정으로 인증하지 못했습니다: {error}",
                "Could not authenticate with the Windows account: {error}"
            )
            .into(),
        ))),
    }
}

#[cfg(windows)]
#[cfg(test)]
mod tests;

/// Windows가 아닌 OS. 드라이버가 이 로그인 방법을 내놓지 않으므로 손으로 고친 연결 파일로만 온다.
#[cfg(not(windows))]
mod unsupported {
    use dadb_core::{BoxError, tr};

    use super::Token;

    pub(crate) enum Context {}

    impl Context {
        pub(crate) fn new(_: &str, _: u16) -> Result<Self, BoxError> {
            Err(tr!("Windows에서만 할 수 있습니다", "This works only on Windows").into())
        }

        pub(crate) fn next(self, _: Option<Vec<u8>>) -> Result<(Self, Token), BoxError> {
            match self {}
        }
    }
}
