//! 네트워크로 연결하는 드라이버가 함께 쓰는 TCP 연결과 TLS 설정.
//!
//! TLS 모드의 뜻과 인증서 검증 실패의 갈래([`TlsFailure`](dadb_core::TlsFailure))를 드라이버마다 같게 하려고 한
//! 곳에 둔다. 화면(`dadb-app`)은 이 크레이트를 의존하지 않는다.

mod tcp;
mod tls;

pub use tcp::{connect_tcp, open_tcp};
pub use tls::{certificate_failure, client_config, load_ca_roots, other_failure};
