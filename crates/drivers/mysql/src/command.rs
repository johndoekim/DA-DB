//! 결과가 없는 문장 하나를 `COM_QUERY`로 실행한다(연결 설정, `KILL QUERY` 등).

use std::io;

use dadb_core::{QueryError, tr};
use mysql_common::constants::{CapabilityFlags, StatusFlags};
use mysql_common::io::ParseBuf;
use mysql_common::packets::{CommonOkPacket, OkPacketDeserializer, ResultSetTerminator};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::error::{lost, query_error, server_error, unexpected};
use crate::packet::Packets;

/// `COM_QUERY` 명령 바이트.
pub(crate) const COM_QUERY: u8 = 0x03;
/// `COM_QUIT` 명령 바이트. 서버는 답하지 않고 연결을 닫는다.
const COM_QUIT: u8 = 0x01;

/// 서버에 끝 인사(`COM_QUIT`)를 보낸다. 인사 없이 끊으면 서버가 `Aborted_clients`를 늘리고 `MariaDB`는 로그에 경고를
/// 남긴다(#75). 답을 기다리지 않는다.
pub(crate) async fn send_quit<S: AsyncRead + AsyncWrite + Unpin>(
    packets: &mut Packets<S>,
) -> io::Result<()> {
    packets.reset_seq();
    packets.write(&[COM_QUIT]).await
}

/// 결과 없는 문장이 끝났다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CommandOk {
    pub affected_rows: u64,
    /// 마지막 OK 패킷의 상태 플래그.
    pub status: StatusFlags,
}

/// 결과 하나의 끝에 서버가 알려 준 것(OK·EOF 패킷).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ending {
    pub status: StatusFlags,
    /// 경고의 수. 글은 `SHOW WARNINGS`로 묻는다(#155).
    pub warnings: u16,
}

/// 응답 패킷의 종류.
pub(crate) enum Reply {
    Ok {
        affected_rows: u64,
        ending: Ending,
    },
    Err,
    LocalInfile,
    /// 열이 있는 결과의 첫 패킷(열 수).
    Columns,
}

/// 문장을 보낼 `COM_QUERY` 내용.
pub(crate) fn query_payload(sql: &str) -> Vec<u8> {
    let mut payload = Vec::with_capacity(1 + sql.len());
    payload.push(COM_QUERY);
    payload.extend_from_slice(sql.as_bytes());
    payload
}

/// 명령 응답의 첫 패킷을 가른다.
pub(crate) fn classify(payload: &[u8], capabilities: CapabilityFlags) -> io::Result<Reply> {
    match payload.first() {
        Some(0x00) => {
            let ok = ParseBuf(payload)
                .parse::<OkPacketDeserializer<'_, CommonOkPacket>>(capabilities)?
                .into_inner();
            Ok(Reply::Ok {
                affected_rows: ok.affected_rows(),
                ending: Ending {
                    status: ok.status_flags(),
                    warnings: ok.warnings(),
                },
            })
        }
        Some(0xFF) => Ok(Reply::Err),
        Some(0xFB) => Ok(Reply::LocalInfile),
        Some(_) => Ok(Reply::Columns),
        None => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            tr!("빈 응답", "Empty response"),
        )),
    }
}

/// 결과 집합의 끝(EOF 또는 `CLIENT_DEPRECATE_EOF`의 OK)인지. 끝이면 상태 플래그와 경고 수를 돌려준다.
///
/// 행 패킷도 `0xFE`로 시작할 수 있다(8바이트 길이 값). `CLIENT_DEPRECATE_EOF`에서는 `0xFF_FFFF` 바이트보다
/// 짧은 `0xFE` 패킷이 끝이고(그만큼 긴 값은 여러 패킷이 된다), 아니면 9바이트보다 짧은 `0xFE` 패킷이 끝이다.
pub(crate) fn terminator(
    payload: &[u8],
    capabilities: CapabilityFlags,
) -> io::Result<Option<Ending>> {
    if payload.first() != Some(&0xFE) {
        return Ok(None);
    }
    if capabilities.contains(CapabilityFlags::CLIENT_DEPRECATE_EOF) {
        if payload.len() >= 0xFF_FFFF {
            return Ok(None);
        }
        let ok = ParseBuf(payload)
            .parse::<OkPacketDeserializer<'_, ResultSetTerminator>>(capabilities)?
            .into_inner();
        return Ok(Some(Ending {
            status: ok.status_flags(),
            warnings: ok.warnings(),
        }));
    }
    if payload.len() >= 9 {
        return Ok(None);
    }
    // 옛 EOF: 0xFE, 경고 수 2바이트, 상태 2바이트.
    let number = |from: usize| {
        payload
            .get(from..from + 2)
            .map_or(0, |bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
    };
    Ok(Some(Ending {
        status: StatusFlags::from_bits_truncate(number(3)),
        warnings: number(1),
    }))
}

/// 결과 없는 문장 하나를 실행한다.
///
/// 열이 있는 결과가 오면 남은 패킷을 받아서 버리고 [`QueryError::Unexpected`]다. 서버가 클라이언트 파일을
/// 요청하면(LOCAL INFILE) 파일을 읽지 않고 빈 패킷을 보내 끝내고 [`QueryError::Unexpected`]다.
pub(crate) async fn run_command<S: AsyncRead + AsyncWrite + Unpin>(
    packets: &mut Packets<S>,
    capabilities: CapabilityFlags,
    sql: &str,
) -> Result<CommandOk, QueryError> {
    packets.reset_seq();
    packets.write(&query_payload(sql)).await.map_err(lost)?;
    loop {
        let payload = packets.read().await.map_err(lost)?;
        match classify(payload, capabilities).map_err(unexpected)? {
            Reply::Ok {
                affected_rows,
                ending: Ending { status, .. },
            } => {
                if !status.contains(StatusFlags::SERVER_MORE_RESULTS_EXISTS) {
                    return Ok(CommandOk {
                        affected_rows,
                        status,
                    });
                }
            }
            Reply::Err => return Err(query_error(server_error(payload, capabilities))),
            Reply::LocalInfile => {
                refuse_local_infile(packets, capabilities).await?;
                return Err(unexpected(tr!(
                    "서버가 클라이언트 파일을 요청했습니다(보내지 않았습니다)",
                    "The server requested a file from this computer (it was not sent)"
                )));
            }
            Reply::Columns => {
                let more = skip_result_set(packets, capabilities).await?;
                if !more {
                    return Err(unexpected(tr!(
                        "결과 없는 문장에 열이 있는 결과가 왔습니다",
                        "A statement that returns no result returned columns"
                    )));
                }
            }
        }
    }
}

/// LOCAL INFILE 요청에 빈 패킷(파일 끝)을 보내고 서버의 응답을 받는다. 파일은 열지 않는다.
pub(crate) async fn refuse_local_infile<S: AsyncRead + AsyncWrite + Unpin>(
    packets: &mut Packets<S>,
    capabilities: CapabilityFlags,
) -> Result<(), QueryError> {
    packets.write(&[]).await.map_err(lost)?;
    let reply = packets.read().await.map_err(lost)?;
    match classify(reply, capabilities).map_err(unexpected)? {
        Reply::Ok { .. } | Reply::Err => Ok(()),
        Reply::LocalInfile | Reply::Columns => Err(unexpected(tr!(
            "파일 요청 뒤 응답이 맞지 않습니다",
            "The response after the file request is not valid"
        ))),
    }
}

/// 열 정의와 행을 받아서 버린다. 결과 뒤에 결과가 더 있으면 `true`다.
pub(crate) async fn skip_result_set<S: AsyncRead + AsyncWrite + Unpin>(
    packets: &mut Packets<S>,
    capabilities: CapabilityFlags,
) -> Result<bool, QueryError> {
    let deprecate_eof = capabilities.contains(CapabilityFlags::CLIENT_DEPRECATE_EOF);
    let mut seen_columns_end = deprecate_eof;
    loop {
        let payload = packets.read().await.map_err(lost)?;
        if payload.first() == Some(&0xFF) {
            return Err(query_error(server_error(payload, capabilities)));
        }
        if let Some(ending) = terminator(payload, capabilities).map_err(unexpected)? {
            if seen_columns_end {
                return Ok(ending
                    .status
                    .contains(StatusFlags::SERVER_MORE_RESULTS_EXISTS));
            }
            seen_columns_end = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::QueryError;
    use mysql_common::constants::CapabilityFlags;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream, duplex};

    use super::run_command;
    use crate::packet::Packets;

    const CAPS: CapabilityFlags = CapabilityFlags::CLIENT_PROTOCOL_41
        .union(CapabilityFlags::CLIENT_DEPRECATE_EOF)
        .union(CapabilityFlags::CLIENT_TRANSACTIONS);

    /// 서버 쪽에서 패킷 하나를 읽어 (순번, 내용)을 돌려준다.
    async fn read_packet(server: &mut DuplexStream) -> (u8, Vec<u8>) {
        let mut header = [0_u8; 4];
        server.read_exact(&mut header).await.unwrap();
        let len = usize::from(header[0]) | usize::from(header[1]) << 8;
        let mut payload = vec![0_u8; len];
        server.read_exact(&mut payload).await.unwrap();
        (header[3], payload)
    }

    async fn send(server: &mut DuplexStream, seq: u8, payload: &[u8]) {
        let len = u8::try_from(payload.len()).unwrap();
        server.write_all(&[len, 0, 0, seq]).await.unwrap();
        server.write_all(payload).await.unwrap();
    }

    #[tokio::test]
    async fn ok_packet_gives_affected_rows() {
        let (client, mut server) = duplex(1024);
        let mut packets = Packets::new(client);
        let fake = tokio::spawn(async move {
            let (seq, query) = read_packet(&mut server).await;
            assert_eq!((seq, query.as_slice()), (0, b"\x03DO 1".as_slice()));
            send(&mut server, 1, &[0x00, 3, 0, 0x02, 0x00, 0x00, 0x00]).await;
        });

        let ok = run_command(&mut packets, CAPS, "DO 1").await.unwrap();

        fake.await.unwrap();
        assert_eq!(ok.affected_rows, 3);
    }

    #[tokio::test]
    async fn err_packet_is_server_error() {
        let (client, mut server) = duplex(1024);
        let mut packets = Packets::new(client);
        let fake = tokio::spawn(async move {
            read_packet(&mut server).await;
            let mut err = vec![0xFF];
            err.extend_from_slice(&1064_u16.to_le_bytes());
            err.extend_from_slice(b"#42000syntax");
            send(&mut server, 1, &err).await;
        });

        let err = run_command(&mut packets, CAPS, "DO 1; DO 2")
            .await
            .unwrap_err();

        fake.await.unwrap();
        match err {
            QueryError::Server(err) => assert_eq!(err.native_code, Some(1064)),
            other => panic!("서버 에러여야 한다: {other:?}"),
        }
    }

    /// 서버가 클라이언트 파일을 요청하면 읽지 않고 빈 패킷으로 끝낸다. 연결은 어긋나지 않는다.
    #[tokio::test]
    async fn local_infile_request_is_refused_without_reading() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret.txt");
        std::fs::write(&secret, "비밀").unwrap();
        let mut request = vec![0xFB];
        request.extend_from_slice(secret.display().to_string().as_bytes());
        let (client, mut server) = duplex(1024);
        let mut packets = Packets::new(client);
        let fake = tokio::spawn(async move {
            read_packet(&mut server).await;
            send(&mut server, 1, &request).await;
            let reply = read_packet(&mut server).await;
            send(&mut server, 3, &[0x00, 0, 0, 0x02, 0x00, 0x00, 0x00]).await;
            reply
        });

        let err = run_command(
            &mut packets,
            CAPS,
            "LOAD DATA LOCAL INFILE 'x' INTO TABLE t",
        )
        .await
        .unwrap_err();

        let (seq, reply) = fake.await.unwrap();
        assert_eq!((seq, reply), (2, Vec::new()));
        assert!(matches!(err, QueryError::Unexpected(_)), "{err:?}");
    }

    #[tokio::test]
    async fn closed_socket_is_connection_lost() {
        let (client, server) = duplex(1024);
        let mut packets = Packets::new(client);
        drop(server);

        let err = run_command(&mut packets, CAPS, "DO 1").await.unwrap_err();

        assert!(matches!(err, QueryError::ConnectionLost(_)), "{err:?}");
    }
}
