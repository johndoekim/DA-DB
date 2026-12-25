//! 서버와의 TCP 연결. 드라이버의 본 연결과 취소 요청이 함께 쓴다.
//!
//! 연결한 주소를 돌려준다. 취소 요청은 그 주소로 보내야 한다. 호스트 이름을 다시 조회해 보내면 다른 주소(예:
//! `localhost`의 `::1`)로 먼저 가서, 듣지 않는 주소에 Windows가 약 2초 동안 연결을 다시 시도한다.

use std::io;
use std::net::SocketAddr;

use dadb_core::tr;
use tokio::net::{TcpSocket, TcpStream};

/// 호스트의 주소를 조회해 차례로 연결한다. 앞 주소에 TCP 연결이 실패할 때만 다음 주소로 간다. tokio-postgres는
/// 주소마다 TLS와 인증까지 해 보고 실패하면 다음 주소로 가지만, 여기서는 TCP 연결만 본다(인증은 드라이버가 맺은
/// 연결 위에서 한 번 한다). 연결한 주소를 함께 돌려준다.
///
/// # Errors
///
/// 주소를 찾지 못했거나 모든 주소에 연결하지 못하면 마지막 I/O 에러.
pub(crate) async fn connect_tcp(host: &str, port: u16) -> io::Result<(TcpStream, SocketAddr)> {
    let mut last = None;
    for addr in tokio::net::lookup_host((host, port)).await? {
        match open_tcp(addr).await {
            Ok(stream) => return Ok((stream, addr)),
            Err(err) => last = Some(err),
        }
    }
    Err(last.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            tr!(
                "호스트의 주소를 찾지 못했습니다",
                "Could not find an address for the host"
            ),
        )
    }))
}

/// 주소 하나로 연결한다. 작은 메시지를 모으지 않고 바로 보내고(nodelay), 오래 조용한 연결이 끊겼는지 OS가
/// 확인하게 한다(keepalive). keepalive 간격은 OS 기본값이다(Windows·Linux·macOS 모두 2시간). tokio-postgres는
/// 같은 2시간을 소켓에 직접 건다.
///
/// # Errors
///
/// 소켓을 만들거나 연결하지 못하면 I/O 에러.
pub(crate) async fn open_tcp(addr: SocketAddr) -> io::Result<TcpStream> {
    let socket = if addr.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    socket.set_keepalive(true)?;
    let stream = socket.connect(addr).await?;
    stream.set_nodelay(true)?;
    Ok(stream)
}
