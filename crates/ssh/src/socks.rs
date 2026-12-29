//! SOCKS5(RFC 1928)로 프록시를 거쳐 연결한다(#184). 로그인은 사용자와 비밀번호(RFC 1929)만 한다.
//!
//! 이름은 이 PC에서 찾지 않고 그대로 프록시에 넘긴다. 프록시 안쪽에서만 아는 이름에도 닿고, 닿으려는 이름이 이 PC의
//! DNS로 나가지 않는다.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use dadb_core::{ProxyConfig, ProxyFailure, ProxyField, ProxyLogin, ProxyRefusal, tr};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpSocket, TcpStream, lookup_host};
use tokio::time::{Instant, timeout_at};

/// 프록시에 닿아 이어 주기를 기다리는 시간. 드라이버와 SSH 로그인의 제한(10초)보다 짧아야 프록시에서 막힌 것을 알릴 수
/// 있다.
const PROXY_TIMEOUT: Duration = Duration::from_secs(8);

const VERSION: u8 = 5;
const NO_LOGIN: u8 = 0x00;
const PASSWORD_LOGIN: u8 = 0x02;
const NO_METHOD: u8 = 0xFF;
/// 비밀번호 로그인의 버전. SOCKS의 버전과 따로 센다.
const LOGIN_VERSION: u8 = 1;
const CONNECT: u8 = 1;
const IPV4: u8 = 1;
const NAME: u8 = 3;
const IPV6: u8 = 4;

/// `proxy`를 거쳐 `host`의 `port`에 연결한다. 돌려준 스트림에서 처음 읽는 것은 상대가 보낸 첫 바이트다.
pub(crate) async fn connect(
    proxy: &ProxyConfig,
    host: &str,
    port: u16,
) -> Result<TcpStream, ProxyFailure> {
    connect_within(PROXY_TIMEOUT, proxy, host, port).await
}

pub(crate) async fn connect_within(
    limit: Duration,
    proxy: &ProxyConfig,
    host: &str,
    port: u16,
) -> Result<TcpStream, ProxyFailure> {
    // 보낼 수 없는 값은 프록시에 닿기 전에 알린다.
    let request = request(host, port)?;
    let login = proxy.login.as_ref().map(login_message).transpose()?;
    let deadline = Instant::now() + limit;
    let mut stream = timeout_at(deadline, reach(&proxy.host, proxy.port))
        .await
        .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
        .map_err(ProxyFailure::Unreachable)?;
    timeout_at(
        deadline,
        negotiate(&mut stream, login.as_deref(), &request, host, port),
    )
    .await
    .unwrap_or_else(|_| {
        Err(ProxyFailure::NoAnswer {
            host: host.to_owned(),
            port,
        })
    })?;
    Ok(stream)
}

/// 프록시까지의 TCP 연결. 앞 주소에 닿지 못할 때만 다음 주소로 간다. 작은 메시지를 모으지 않고, 오래 조용한 연결이
/// 끊겼는지 OS가 확인하게 한다. 프록시 없이 DB에 바로 연결할 때와 같다.
async fn reach(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut last = None;
    for addr in lookup_host((host, port)).await? {
        match open(addr).await {
            Ok(stream) => return Ok(stream),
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

async fn open(addr: SocketAddr) -> io::Result<TcpStream> {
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

/// 로그인하고 이어 달라고 한다. 답의 길이만큼만 읽어, 상대가 바로 보낸 첫 바이트를 가져가지 않는다.
async fn negotiate(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    login: Option<&[u8]>,
    request: &[u8],
    host: &str,
    port: u16,
) -> Result<(), ProxyFailure> {
    let offer: &[u8] = match login {
        Some(_) => &[VERSION, 2, NO_LOGIN, PASSWORD_LOGIN],
        None => &[VERSION, 1, NO_LOGIN],
    };
    send(stream, offer).await?;
    let [version, method] = receive(stream).await?;
    if version != VERSION {
        return Err(ProxyFailure::NotSocks5);
    }
    match (method, login) {
        (NO_LOGIN, _) => {}
        (PASSWORD_LOGIN, Some(login)) => {
            send(stream, login).await?;
            let [_, status] = receive(stream).await?;
            if status != 0 {
                return Err(ProxyFailure::LoginRejected);
            }
        }
        (NO_METHOD, None) => return Err(ProxyFailure::LoginRequired),
        (NO_METHOD, Some(_)) => return Err(ProxyFailure::LoginUnsupported),
        // 내밀지 않은 방식을 골랐다.
        _ => return Err(ProxyFailure::NotSocks5),
    }
    let refused = |reason| ProxyFailure::Refused {
        host: host.to_owned(),
        port,
        reason,
    };
    // `ssh -D`는 닿지 못하면 답 없이 끊는다. 로그인은 이미 지났으니 프록시가 아니라 주소를 보게 한다.
    let unexplained = |_| refused(ProxyRefusal::Other);
    send(stream, request).await.map_err(unexplained)?;
    let [version, reply] = receive(stream).await.map_err(unexplained)?;
    if version != VERSION {
        return Err(ProxyFailure::NotSocks5);
    }
    if let Some(reason) = refusal(reply) {
        // 거절한 답의 나머지는 보내지 않는 프록시도 있어 기다리지 않는다.
        return Err(refused(reason));
    }
    // 프록시가 쓴 주소와 포트. 쓰지 않지만 읽어 내야 그 뒤가 상대의 첫 바이트다.
    let [_, kind] = receive(stream).await?;
    match kind {
        IPV4 => drop(receive::<6>(stream).await?),
        IPV6 => drop(receive::<18>(stream).await?),
        NAME => {
            let [len] = receive(stream).await?;
            let mut rest = vec![0; usize::from(len) + 2];
            stream.read_exact(&mut rest).await.map_err(cut_off)?;
        }
        _ => return Err(ProxyFailure::NotSocks5),
    }
    Ok(())
}

/// 이어 달라는 요청. IP 주소는 주소로, 나머지는 이름으로 보낸다.
fn request(host: &str, port: u16) -> Result<Vec<u8>, ProxyFailure> {
    let mut message = vec![VERSION, CONNECT, 0];
    match host.parse() {
        Ok(IpAddr::V4(addr)) => {
            message.push(IPV4);
            message.extend(addr.octets());
        }
        Ok(IpAddr::V6(addr)) => {
            message.push(IPV6);
            message.extend(addr.octets());
        }
        Err(_) => {
            message.push(NAME);
            push_text(&mut message, host, ProxyField::Host)?;
        }
    }
    message.extend(port.to_be_bytes());
    Ok(message)
}

fn login_message(login: &ProxyLogin) -> Result<Vec<u8>, ProxyFailure> {
    let mut message = vec![LOGIN_VERSION];
    push_text(&mut message, &login.user, ProxyField::User)?;
    push_text(&mut message, login.password.expose(), ProxyField::Password)?;
    Ok(message)
}

/// 길이 한 바이트와 글. 규약은 빈 글을 허용하지 않는다.
fn push_text(message: &mut Vec<u8>, text: &str, field: ProxyField) -> Result<(), ProxyFailure> {
    let len = u8::try_from(text.len())
        .ok()
        .filter(|len| *len > 0)
        .ok_or(ProxyFailure::BadLength(field))?;
    message.push(len);
    message.extend(text.bytes());
    Ok(())
}

/// 이어 주지 않았으면 그 까닭.
fn refusal(reply: u8) -> Option<ProxyRefusal> {
    match reply {
        0 => None,
        2 => Some(ProxyRefusal::NotAllowed),
        // 네트워크에 닿지 못함, 호스트에 닿지 못함, 거친 라우터가 너무 많음.
        3 | 4 | 6 => Some(ProxyRefusal::Unreachable),
        5 => Some(ProxyRefusal::ConnectionRefused),
        8 => Some(ProxyRefusal::AddressType),
        _ => Some(ProxyRefusal::Other),
    }
}

async fn send(stream: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> Result<(), ProxyFailure> {
    stream.write_all(bytes).await.map_err(cut_off)
}

async fn receive<const N: usize>(
    stream: &mut (impl AsyncRead + Unpin),
) -> Result<[u8; N], ProxyFailure> {
    let mut bytes = [0; N];
    stream.read_exact(&mut bytes).await.map_err(cut_off)?;
    Ok(bytes)
}

/// 닿은 뒤의 소켓 에러는 모두 끊긴 것이다.
fn cut_off(_: io::Error) -> ProxyFailure {
    ProxyFailure::Closed
}
