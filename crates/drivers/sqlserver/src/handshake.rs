//! 연결 맺기: PRELOGIN → (TLS) → 로그인.

use std::sync::Arc;

use dadb_core::{ConnectError, NetworkTarget, TlsFailure, Transport};
use dadb_driver_net::NetStream;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncWrite, AsyncWriteExt as _, ReadHalf, WriteHalf};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use zeroize::Zeroizing;

use crate::cursor::ReadError;
use crate::error::{Kind, Messages, tls_failure, unreachable};
use crate::login::login;
use crate::packet::{LOGIN_PACKET_SIZE, Message, Reader, Sender, frame};
use crate::prelogin::{self, Encryption};
use crate::stream::{PreloginIo, Stream};
use crate::token::{EnvChange, Token, token};

/// 로그인을 마친 연결.
pub(crate) struct Established {
    pub reader: Reader<ReadHalf<Stream>>,
    pub sender: Sender<WriteHalf<Stream>>,
    pub transport: Transport,
}

/// 서버에 연결하고 로그인까지 마친다. 시간 제한은 부르는 쪽이 건다.
pub(crate) async fn establish(
    target: &NetworkTarget,
    app_name: &str,
) -> Result<Established, ConnectError> {
    let (mut stream, _) = dadb_driver_net::dial(target).await?;
    let encryption = negotiate(&mut stream, target).await?;
    let message = login(target, app_name)?;
    let mut packets = Zeroizing::new(Vec::new());
    frame(Message::Login7, &message, LOGIN_PACKET_SIZE, &mut packets);
    let (stream, transport) = match encryption {
        Encryption::Nothing => {
            write(&mut stream, &packets).await?;
            (Stream::Plain(stream), Transport::Plain)
        }
        Encryption::LoginOnly => {
            let mut tls = start_tls(stream, target).await?;
            write(&mut tls, &packets).await?;
            (
                Stream::Plain(tls.into_inner().0.into_inner()),
                Transport::Plain,
            )
        }
        Encryption::Full => {
            let mut tls = start_tls(stream, target).await?;
            write(&mut tls, &packets).await?;
            (Stream::Tls(Box::new(tls)), Transport::Tls)
        }
    };
    drop((message, packets));

    let (read, write) = tokio::io::split(stream);
    let mut reader = Reader::new(read);
    let packet_size = log_in(&mut reader).await?;
    Ok(Established {
        reader,
        sender: Sender::new(write, packet_size),
        transport,
    })
}

async fn write(io: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> Result<(), ConnectError> {
    io.write_all(bytes).await.map_err(unreachable)?;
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
    unreachable("SQL Server의 PRELOGIN 응답이 아니다")
}

async fn start_tls(
    stream: NetStream,
    target: &NetworkTarget,
) -> Result<TlsStream<PreloginIo<NetStream>>, ConnectError> {
    let failed = |failure: TlsFailure| ConnectError::Tls(failure);
    let config = dadb_driver_net::client_config(&target.tls).map_err(failed)?;
    let name = ServerName::try_from(target.host.clone())
        .map_err(|err| failed(dadb_driver_net::other_failure(err, &target.tls)))?;
    let mut tls = TlsConnector::from(Arc::new(config))
        .connect(name, PreloginIo::new(stream))
        .await
        .map_err(|err| failed(tls_failure(&err, &target.host, &target.tls)))?;
    tls.get_mut().0.finish_handshake();
    Ok(tls)
}

/// 로그인 응답을 끝까지 읽고 서버와 맞춘 패킷 크기를 돌려준다.
async fn log_in(reader: &mut Reader<ReadHalf<Stream>>) -> Result<u16, ConnectError> {
    let mut messages = Messages::default();
    let mut packet_size = LOGIN_PACKET_SIZE;
    let mut accepted = false;
    let mut routed = None;
    loop {
        let mut cursor = reader.cursor();
        match token(&mut cursor) {
            Ok(read) => {
                cursor.commit();
                let used = cursor.committed();
                reader.consume(used);
                match read {
                    Token::LoginAck => accepted = true,
                    Token::Error(message) => messages.add(message, Kind::Error),
                    Token::Info(message) => messages.add(message, Kind::Info),
                    Token::EnvChange(EnvChange::PacketSize(Some(size))) => packet_size = size,
                    Token::EnvChange(EnvChange::Routing { host, port }) => {
                        routed = Some(format!("{host}:{port}"));
                    }
                    _ => {}
                }
            }
            Err(ReadError::Short) => match reader.fill().await {
                Ok(true) => {}
                Ok(false) => break,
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
        return Err(unreachable(format!(
            "서버가 다른 주소({to})로 연결하라고 답했다. 이 주소로 바로 연결해야 한다"
        )));
    }
    if !accepted {
        return Err(unreachable("서버의 로그인 응답이 맞지 않는다"));
    }
    Ok(packet_size)
}
