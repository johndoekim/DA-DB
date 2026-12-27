//! Windows의 SSPI로 지금 계정의 로그인 토큰을 만든다(#181). Kerberos와 NTLM은 Windows가 고른다(`Negotiate`).
//!
//! 이 크레이트의 `unsafe`는 모두 여기 있다.

use std::net::IpAddr;
use std::ptr;

use dadb_core::BoxError;
use windows::Win32::Networking::WinSock::{ADDRINFOW, AI_FQDN, FreeAddrInfoW, GetAddrInfoW};
use windows::Win32::Security::Authentication::Identity::{
    AcquireCredentialsHandleW, DeleteSecurityContext, FreeContextBuffer, FreeCredentialsHandle,
    ISC_REQ_ALLOCATE_MEMORY, ISC_REQ_CONNECTION, ISC_REQ_INTEGRITY, ISC_REQ_MUTUAL_AUTH,
    InitializeSecurityContextW, SECBUFFER_TOKEN, SECBUFFER_VERSION, SECPKG_CRED_OUTBOUND,
    SECURITY_NATIVE_DREP, SecBuffer, SecBufferDesc,
};
use windows::Win32::Security::Credentials::SecHandle;
use windows::core::{HSTRING, PCWSTR, w};
use zeroize::{Zeroize as _, Zeroizing};

use crate::windows_login::Token;

#[cfg(test)]
pub(crate) mod server;

/// 지금 계정의 자격. 버리면 Windows에 돌려준다.
struct Credentials(SecHandle);

impl Drop for Credentials {
    fn drop(&mut self) {
        // SAFETY: `AcquireCredentialsHandleW`가 준 핸들이고 여기서 한 번만 돌려준다.
        let _ = unsafe { FreeCredentialsHandle(&raw const self.0) };
    }
}

/// 주고받는 중인 로그인. 버리면 Windows에 돌려준다.
struct Exchange(SecHandle);

impl Drop for Exchange {
    fn drop(&mut self) {
        // SAFETY: `InitializeSecurityContextW`가 만든 핸들이고 여기서 한 번만 지운다.
        let _ = unsafe { DeleteSecurityContext(&raw const self.0) };
    }
}

/// 서버 하나에 로그인하는 중.
pub(crate) struct Context {
    /// 첫 토큰을 만들면 생긴다. 자격보다 먼저 지워지게 앞에 둔다.
    exchange: Option<Exchange>,
    credentials: Credentials,
    /// 로그인할 서비스의 이름(SPN). Kerberos는 이 이름의 서버만 풀 수 있는 토큰을 만든다.
    service: HSTRING,
}

impl Context {
    pub(crate) fn new(host: &str, port: u16) -> Result<Self, BoxError> {
        let mut credentials = SecHandle::default();
        // SAFETY: 이름은 널로 끝나는 상수이고, 자격과 콜백은 주지 않는다(지금 계정). 핸들은 이 함수 안의 자리다.
        unsafe {
            AcquireCredentialsHandleW(
                PCWSTR::null(),
                w!("Negotiate"),
                SECPKG_CRED_OUTBOUND,
                None,
                None,
                None,
                None,
                &raw mut credentials,
                None,
            )?;
        }
        Ok(Self {
            exchange: None,
            credentials: Credentials(credentials),
            service: HSTRING::from(format!("MSSQLSvc/{}:{port}", full_name(host))),
        })
    }

    /// 서버의 토큰(처음에는 없다)을 넣고 다음에 보낼 토큰을 받는다.
    pub(crate) fn next(mut self, server: Option<Vec<u8>>) -> Result<(Self, Token), BoxError> {
        // 연결 하나에 쓸 토큰이다. 서버가 이 계정으로 다른 서버에 접속하는 위임(`ISC_REQ_DELEGATE`)은 청하지 않는다.
        let wants =
            ISC_REQ_CONNECTION | ISC_REQ_INTEGRITY | ISC_REQ_MUTUAL_AUTH | ISC_REQ_ALLOCATE_MEMORY;
        let mut server = server.map(Zeroizing::new);
        let mut received = SecBuffer {
            cbBuffer: 0,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: ptr::null_mut(),
        };
        if let Some(bytes) = &mut server {
            received.cbBuffer = u32::try_from(bytes.len())?;
            received.pvBuffer = bytes.as_mut_ptr().cast();
        }
        let input = describe(&mut received);
        let mut made = SecBuffer {
            cbBuffer: 0,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: ptr::null_mut(),
        };
        let mut output = describe(&mut made);
        let mut attributes = 0;
        // 두 번째부터는 넣은 핸들의 자리에 그대로 돌려받는다.
        let mut first = SecHandle::default();
        let (before, after) = match &mut self.exchange {
            Some(exchange) => {
                let handle = &raw mut exchange.0;
                (Some(handle.cast_const()), handle)
            }
            None => (None, &raw mut first),
        };
        // SAFETY: 핸들은 `self`가 들고 있어 살아 있다. `input`과 `output`은 이 함수 안의 버퍼 하나씩을 가리키고,
        // 받은 토큰의 길이는 그 버퍼의 길이다. 이름은 널로 끝나는 `HSTRING`이다. 만든 토큰의 메모리는 Windows가 잡는다.
        let status = unsafe {
            InitializeSecurityContextW(
                Some(&raw const self.credentials.0),
                before,
                Some(self.service.as_ptr()),
                wants,
                0,
                SECURITY_NATIVE_DREP,
                server.is_some().then_some(&raw const input),
                0,
                Some(after),
                Some(&raw mut output),
                &raw mut attributes,
                None,
            )
        };
        let token = take(&made);
        // 실패하면 새 핸들이 생기지 않는다. 앞에서 만든 것은 `self`를 버릴 때 지워진다.
        status.ok()?;
        if self.exchange.is_none() {
            self.exchange = Some(Exchange(first));
        }
        Ok((self, token))
    }
}

/// 버퍼 하나를 가리키는 설명.
fn describe(buffer: &mut SecBuffer) -> SecBufferDesc {
    SecBufferDesc {
        ulVersion: SECBUFFER_VERSION,
        cBuffers: 1,
        pBuffers: ptr::from_mut(buffer),
    }
}

/// Windows가 잡은 메모리의 토큰을 옮기고 그 메모리를 돌려준다.
fn take(made: &SecBuffer) -> Token {
    if made.pvBuffer.is_null() {
        return Zeroizing::default();
    }
    // u32는 이 OS의 `usize`에 들어간다.
    let len = usize::try_from(made.cbBuffer).unwrap_or(0);
    // SAFETY: Windows가 `cbBuffer` 바이트를 채워 준 메모리이고, 돌려주기 전까지 이 함수만 쓴다.
    let bytes = unsafe { std::slice::from_raw_parts_mut(made.pvBuffer.cast::<u8>(), len) };
    let token = Zeroizing::new(bytes.to_vec());
    bytes.zeroize();
    // SAFETY: `ISC_REQ_ALLOCATE_MEMORY`로 Windows가 잡은 메모리이고 여기서 한 번만 돌려준다.
    let _ = unsafe { FreeContextBuffer(made.pvBuffer) };
    token
}

/// 도메인이 붙은 호스트 이름. 서비스 이름은 대개 이 이름으로 등록되어 있다. 이미 붙어 있거나 알아내지 못하면 적은 그대로다.
fn full_name(host: &str) -> String {
    if host.contains('.') || host.parse::<IpAddr>().is_ok() {
        return host.to_owned();
    }
    let hints = ADDRINFOW {
        ai_flags: i32::try_from(AI_FQDN).unwrap_or(0),
        ..ADDRINFOW::default()
    };
    let mut found = ptr::null_mut();
    // SAFETY: 이름은 널로 끝나는 `HSTRING`이고, 결과는 성공했을 때만 읽는다. Winsock은 TCP로 연결할 때 켜져 있다.
    let status = unsafe {
        GetAddrInfoW(
            &HSTRING::from(host),
            PCWSTR::null(),
            Some(&raw const hints),
            &raw mut found,
        )
    };
    if status != 0 || found.is_null() {
        return host.to_owned();
    }
    // SAFETY: 성공했으므로 `found`는 첫 결과를 가리키고, 이름은 널이거나 널로 끝나는 글이다.
    let name = unsafe {
        let name = PCWSTR((*found).ai_canonname.0);
        if name.is_null() {
            None
        } else {
            name.to_string().ok()
        }
    };
    // SAFETY: `GetAddrInfoW`가 준 목록이고 여기서 한 번만 돌려준다.
    unsafe { FreeAddrInfoW(Some(found)) };
    name.filter(|name| !name.is_empty())
        .unwrap_or_else(|| host.to_owned())
}

#[cfg(test)]
mod tests {
    use super::full_name;

    /// 도메인이 붙은 이름과 IP 주소는 묻지 않고 그대로 쓴다.
    #[test]
    fn known_names_are_kept() {
        for host in ["db.example.test", "10.0.0.7", "::1"] {
            assert_eq!(full_name(host), host);
        }
        assert_ne!(full_name("localhost"), "");
    }
}
