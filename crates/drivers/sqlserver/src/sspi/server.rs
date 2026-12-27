//! 시험에서 서버 노릇을 하는 SSPI(#181). 로그인 토큰이 진짜인지 Windows가 확인하고 계정의 이름을 알려 준다.

use std::ptr;

use windows::Win32::Security::Authentication::Identity::{
    ASC_REQ_ALLOCATE_MEMORY, ASC_REQ_CONNECTION, AcceptSecurityContext, AcquireCredentialsHandleW,
    FreeContextBuffer, GetUserNameExW, NameSamCompatible, QueryContextAttributesW, SECBUFFER_TOKEN,
    SECPKG_ATTR_NAMES, SECPKG_CRED_INBOUND, SECURITY_NATIVE_DREP, SecBuffer, SecPkgContext_NamesW,
};
use windows::Win32::Security::Credentials::SecHandle;
use windows::core::{PCWSTR, PWSTR, w};

use super::{Credentials, Exchange, describe, take};

/// 로그인을 받는 쪽.
pub(crate) struct Acceptor {
    exchange: Option<Exchange>,
    credentials: Credentials,
}

/// 받은 토큰에 대한 답.
pub(crate) enum Answer {
    /// 이 토큰을 보내고 다음 토큰을 기다린다.
    Continue(Vec<u8>),
    /// 이 계정이 맞다. `last`는 비었거나, 클라이언트가 답하지 않는 마지막 토큰이다.
    Accepted {
        account: String,
        last: Vec<u8>,
    },
    Refused,
}

impl Acceptor {
    pub(crate) fn new() -> Self {
        let mut credentials = SecHandle::default();
        // SAFETY: 이름은 널로 끝나는 상수이고 핸들은 이 함수 안의 자리다.
        unsafe {
            AcquireCredentialsHandleW(
                PCWSTR::null(),
                w!("Negotiate"),
                SECPKG_CRED_INBOUND,
                None,
                None,
                None,
                None,
                &raw mut credentials,
                None,
            )
        }
        .expect("받는 쪽 자격을 얻어야 한다");
        Self {
            exchange: None,
            credentials: Credentials(credentials),
        }
    }

    pub(crate) fn answer(&mut self, mut token: Vec<u8>) -> Answer {
        let mut received = SecBuffer {
            cbBuffer: u32::try_from(token.len()).expect("짧은 토큰이다"),
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: token.as_mut_ptr().cast(),
        };
        let input = describe(&mut received);
        let mut made = SecBuffer {
            cbBuffer: 0,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: ptr::null_mut(),
        };
        let mut output = describe(&mut made);
        let mut attributes = 0;
        let mut first = SecHandle::default();
        let (before, after) = match &mut self.exchange {
            Some(exchange) => {
                let handle = &raw mut exchange.0;
                (Some(handle.cast_const()), handle)
            }
            None => (None, &raw mut first),
        };
        // SAFETY: 핸들은 `self`가 들고 있고, 버퍼는 이 함수 안에 있으며 길이가 맞다.
        let status = unsafe {
            AcceptSecurityContext(
                Some(&raw const self.credentials.0),
                before,
                Some(&raw const input),
                ASC_REQ_CONNECTION | ASC_REQ_ALLOCATE_MEMORY,
                SECURITY_NATIVE_DREP,
                Some(after),
                Some(&raw mut output),
                &raw mut attributes,
                None,
            )
        };
        let token = take(&made);
        if status.is_err() {
            return Answer::Refused;
        }
        let exchange = self.exchange.get_or_insert_with(|| Exchange(first));
        // 0(`SEC_E_OK`)이면 끝났고, 그 밖의 성공은 더 주고받아야 한다는 뜻이다.
        if status.0 != 0 {
            return Answer::Continue(token.to_vec());
        }
        let mut names = SecPkgContext_NamesW::default();
        // SAFETY: 끝난 로그인의 핸들이고, `names`는 이 속성이 채우는 구조체다. 이름은 널로 끝나며 읽은 뒤 돌려준다.
        let name = unsafe {
            QueryContextAttributesW(
                &raw const exchange.0,
                SECPKG_ATTR_NAMES,
                (&raw mut names).cast(),
            )
            .expect("이름을 물을 수 있어야 한다");
            let name = PCWSTR(names.sUserName).to_string();
            let _ = FreeContextBuffer(names.sUserName.cast());
            name
        };
        Answer::Accepted {
            account: name.expect("이름은 UTF-16이다"),
            last: token.to_vec(),
        }
    }
}

/// 이 시험을 돌리는 계정(`도메인\사용자`).
pub(crate) fn this_account() -> String {
    let mut name = [0_u16; 512];
    let mut len = 512;
    // SAFETY: `len`은 버퍼의 글자 수이고, 성공하면 널을 뺀 길이로 바뀐다.
    let found = unsafe {
        GetUserNameExW(
            NameSamCompatible,
            Some(PWSTR(name.as_mut_ptr())),
            &raw mut len,
        )
    };
    assert!(found, "계정 이름을 알 수 있어야 한다");
    let len = usize::try_from(len).expect("512보다 작다");
    String::from_utf16(&name[..len]).expect("이름은 UTF-16이다")
}
