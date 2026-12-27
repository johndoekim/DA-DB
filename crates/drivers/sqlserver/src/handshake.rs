//! 연결 맺기: PRELOGIN → (TLS) → 로그인.

use std::sync::Arc;

use dadb_core::{ConnectError, LoginMethod, NetworkTarget, TlsFailure, Transport, tr, tr_format};
use dadb_driver_net::NetStream;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _, ReadHalf, WriteHalf};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use zeroize::Zeroizing;

use crate::cursor::ReadError;
use crate::error::{Kind, Messages, tls_failure, unreachable};
use crate::login::login;
use crate::packet::{LOGIN_PACKET_SIZE, Message, PACKET_SIZES, Reader, Sender, frame};
use crate::prelogin::{self, Encryption};
use crate::stream::{PreloginIo, Stream};
use crate::token::{EnvChange, Token, token};
use crate::windows_login::WindowsLogin;

/// 로그인을 마친 연결.
pub(crate) struct Established {
    pub reader: Reader<ReadHalf<Stream>>,
    pub sender: Sender<WriteHalf<Stream>>,
    pub transport: Transport,
    /// 지금 쓰는 DB.
    pub database: Box<str>,
}

/// 서버에 연결하고 로그인까지 마친다. 시간 제한은 부르는 쪽이 건다.
pub(crate) async fn establish(
    target: &NetworkTarget,
    app_name: &str,
) -> Result<Established, ConnectError> {
    let (mut stream, _) = dadb_driver_net::dial(target).await?;
    let encryption = negotiate(&mut stream, target).await?;
    let windows = match target.login {
        LoginMethod::Password => None,
        LoginMethod::WindowsAccount => Some(WindowsLogin::begin(&target.host, target.port).await?),
    };
    let (windows, first) = windows.unzip();
    let message = login(target, app_name, first.as_deref().map(Vec::as_slice))?;
    let mut packets = Zeroizing::new(Vec::new());
    frame(Message::Login7, &message, LOGIN_PACKET_SIZE, &mut packets);
    let (stream, transport) = match encryption {
        Encryption::Nothing => {
            write(&mut stream, &packets).await?;
            (Stream::Plain(stream), Transport::Plain)
        }
        Encryption::LoginOnly => {
            // 첫 패킷만 암호화한다. 토큰이 길어 패킷이 더 있으면 나머지와 뒤의 토큰은 그대로 보낸다. 사용자와 비밀번호는 늘
            // 첫 패킷에 있다.
            let (first, rest) = packets.split_at(packets.len().min(usize::from(LOGIN_PACKET_SIZE)));
            let mut tls = start_tls(stream, target).await?;
            write(&mut tls, first).await?;
            let mut stream = tls.into_inner().0.into_inner();
            write(&mut stream, rest).await?;
            (Stream::Plain(stream), Transport::Plain)
        }
        Encryption::Full => {
            let mut tls = start_tls(stream, target).await?;
            write(&mut tls, &packets).await?;
            (Stream::Tls(Box::new(tls)), Transport::Tls)
        }
    };
    drop((message, packets, first));

    let (read, mut write) = tokio::io::split(stream);
    let mut reader = Reader::new(read);
    let (packet_size, database) = log_in(&mut reader, &mut write, windows).await?;
    Ok(Established {
        reader,
        database,
        sender: Sender::new(write, packet_size),
        transport,
    })
}

/// 로그인하는 동안의 패킷들을 하나씩 보낸다. 이때 서버는 TLS 기록 하나에 패킷이 둘 들어 있으면 연결을 끊는다. 긴 Windows 토큰은
/// 패킷이 여럿이다.
async fn write(io: &mut (impl AsyncWrite + Unpin), packets: &[u8]) -> Result<(), ConnectError> {
    for packet in packets.chunks(usize::from(LOGIN_PACKET_SIZE)) {
        io.write_all(packet).await.map_err(unreachable)?;
    }
    io.flush().await.map_err(unreachable)
}

/// PRELOGIN을 주고받아 암호화 범위를 정한다.
async fn negotiate(
    stream: &mut NetStream,
    target: &NetworkTarget,
) -> Result<Encryption, ConnectError> {
    let mut packets = Vec::new();
    frame(
        Message::PreLogin,
        &prelogin::request(&target.tls),
        LOGIN_PACKET_SIZE,
        &mut packets,
    );
    write(stream, &packets).await?;
    let mut reader = Reader::new(stream);
    while reader.fill().await.map_err(unreachable)? {}
    let mut cursor = reader.cursor();
    let left = cursor.left();
    let server = cursor
        .take(left)
        .and_then(prelogin::server_encryption)
        .map_err(not_sql_server)?;
    reader.consume(left);
    if !reader.is_drained() {
        // 뒤의 바이트를 버리면 TLS나 로그인이 어긋난다.
        return Err(not_sql_server(ReadError::Short));
    }
    prelogin::negotiate(&target.tls, server).map_err(ConnectError::Tls)
}

fn not_sql_server(_: ReadError) -> ConnectError {
    unreachable(tr!(
        "SQL Server의 PRELOGIN 응답이 아닙니다",
        "This is not a PRELOGIN response from SQL Server"
    ))
}

async fn start_tls(
    stream: NetStream,
    target: &NetworkTarget,
) -> Result<TlsStream<PreloginIo<NetStream>>, ConnectError> {
    let failed = |failure: TlsFailure| ConnectError::Tls(failure);
    let config = dadb_driver_net::client_config(&target.tls, None)
        .await
        .map_err(failed)?;
    let name = ServerName::try_from(target.host.clone())
        .map_err(|err| failed(dadb_driver_net::other_failure(err, &target.tls)))?;
    let mut tls = TlsConnector::from(Arc::new(config))
        .connect(name, PreloginIo::new(stream))
        .await
        .map_err(|err| failed(tls_failure(&err, &target.host, &target.tls)))?;
    tls.get_mut().0.finish_handshake();
    Ok(tls)
}

/// 로그인 응답을 끝까지 읽고 서버와 맞춘 패킷 크기와, 들어간 DB의 이름을 돌려준다. `windows`가 있으면 로그인이 끝날 때까지 서버의
/// 토큰에 답한다.
async fn log_in(
    reader: &mut Reader<impl AsyncRead + Unpin>,
    writer: &mut (impl AsyncWrite + Unpin),
    mut windows: Option<WindowsLogin>,
) -> Result<(u16, Box<str>), ConnectError> {
    let mut messages = Messages::default();
    let mut packet_size = LOGIN_PACKET_SIZE;
    let mut database = Box::default();
    let mut accepted = false;
    let mut routed = None;
    let mut asked = None;
    loop {
        let mut cursor = reader.cursor();
        match token(&mut cursor) {
            Ok(read) => {
                cursor.commit();
                let used = cursor.committed();
                reader.consume(used);
                match read {
                    Token::LoginAck => accepted = true,
                    Token::Sspi(token) => asked = Some(token),
                    Token::Error(message) => messages.add(message, Kind::Error),
                    Token::Info(message) => messages.add(message, Kind::Info),
                    Token::EnvChange(EnvChange::PacketSize(size)) => {
                        packet_size =
                            size.filter(|size| PACKET_SIZES.contains(size))
                                .ok_or_else(|| {
                                    unreachable(tr!(
                                        "서버가 정한 패킷 크기가 맞지 않습니다",
                                        "The packet size set by the server is not valid"
                                    ))
                                })?;
                    }
                    Token::EnvChange(EnvChange::Database(name)) => database = name,
                    Token::EnvChange(EnvChange::Routing { host, port }) => {
                        routed = Some(format!("{host}:{port}"));
                    }
                    _ => {}
                }
            }
            Err(ReadError::Short) => match reader.fill().await {
                Ok(true) => {}
                Ok(false) => {
                    // 받아들인 뒤에 온 토큰은 서버가 자신을 밝히는 것이라 답하지 않는다.
                    let answering = asked.take().filter(|_| !accepted).zip(windows.take());
                    let Some((server, login)) = answering else {
                        break;
                    };
                    let (login, token) = login.answer(server).await?;
                    // 서버의 마지막 토큰이면 답할 것이 없다. 로그인의 결과는 그다음 메시지로 온다.
                    if !token.is_empty() {
                        let mut packets = Zeroizing::new(Vec::new());
                        frame(Message::Sspi, &token, LOGIN_PACKET_SIZE, &mut packets);
                        write(writer, &packets).await?;
                    }
                    windows = Some(login);
                    reader.next_message();
                }
                // 로그인을 거절한 서버는 까닭을 보내고 끊는다.
                Err(err) => {
                    return Err(messages
                        .take_server("")
                        .map_or_else(|| unreachable(err), ConnectError::Rejected));
                }
            },
            Err(ReadError::Invalid(reason)) => return Err(unreachable(reason)),
        }
    }
    if let Some(err) = messages.take_server("") {
        return Err(ConnectError::Rejected(err));
    }
    if let Some(to) = routed {
        return Err(unreachable(tr_format!(
            "서버가 다른 주소({to})로 연결하라고 답했습니다. 이 주소로 바로 연결하세요",
            "The server asked to connect to another address ({to}). Connect directly to that \
             address"
        )));
    }
    if !accepted {
        return Err(unreachable(tr!(
            "서버의 로그인 응답이 맞지 않습니다",
            "The login response from the server is not valid"
        )));
    }
    Ok((packet_size, database))
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use tokio::io::AsyncWrite;

    use super::{LOGIN_PACKET_SIZE, Message, Reader, frame, log_in, write};
    use crate::cursor::push_utf16;

    /// 받은 쓰기를 하나씩 적는다. TLS에서는 쓰기 하나가 기록 하나다.
    struct Writes(Vec<Vec<u8>>);

    impl AsyncWrite for Writes {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.0.push(bytes.to_vec());
            Poll::Ready(Ok(bytes.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn login_packets_are_written_one_by_one() {
        let mut packets = Vec::new();
        frame(
            Message::Login7,
            &[7; 10_000],
            LOGIN_PACKET_SIZE,
            &mut packets,
        );
        let mut io = Writes(Vec::new());

        write(&mut io, &packets).await.unwrap();

        assert_eq!(io.0.len(), 3);
        for packet in &io.0 {
            let len = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
            assert_eq!(len, packet.len());
        }
        assert_eq!(io.0.concat(), packets);
    }

    /// 로그인을 받아들이며 패킷 크기를 `size`로 정하는 응답.
    fn login_response(size: &str) -> Vec<u8> {
        let mut change = vec![4, u8::try_from(size.len()).unwrap()];
        push_utf16(&mut change, size);
        change.push(0);
        let mut body = vec![0xE3];
        body.extend(u16::try_from(change.len()).unwrap().to_le_bytes());
        body.extend(change);
        // 버전 정보, 이름(비움), 서버 버전.
        body.extend([0xAD, 10, 0, 1, 0x74, 0, 0, 4, 0, 16, 0, 0, 0]);
        body.extend([0xFD; 1]);
        body.extend([0; 12]);
        let len = u16::try_from(body.len() + 8).unwrap().to_be_bytes();
        let mut out = vec![4, 1, len[0], len[1], 0, 0, 1, 0];
        out.extend(body);
        out
    }

    /// 머리글보다 작은 패킷 크기를 받아들이면 문장을 나눌 수 없다.
    #[tokio::test]
    async fn packet_size_out_of_range_is_refused() {
        for (size, accepted) in [
            ("512", true),
            ("8000", true),
            ("32767", true),
            ("8", false),
            ("0", false),
            ("511", false),
            ("32768", false),
            ("x", false),
        ] {
            let response = login_response(size);
            let result = log_in(
                &mut Reader::new(&response[..]),
                &mut tokio::io::sink(),
                None,
            )
            .await;
            assert_eq!(
                result.ok().map(|(size, _)| size.to_string()).as_deref(),
                accepted.then_some(size),
                "{size}"
            );
        }
    }
}
