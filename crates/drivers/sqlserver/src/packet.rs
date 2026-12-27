//! TDS 패킷 틀: 8바이트 머리글(종류, 상태, 머리글을 넣은 길이 2바이트 빅 엔디언, SPID, 번호, 창)과 내용. 메시지 하나는 패킷
//! 여럿으로 나뉘고 마지막 패킷의 상태에 끝 표시가 있다.
//!
//! **읽기와 쓰기는 버려도 된다.** 세션은 결과를 받는 동안 다른 명령을 기다리며 읽기를 버린다(`select!`). 읽다 멈춘 자리와
//! 보내다 멈춘 바이트를 안에 두고 다음 호출이 거기서 잇는다.

use std::io;
use std::ops::RangeInclusive;

use dadb_core::tr;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use crate::cursor::Cursor;

/// 머리글 길이.
pub(crate) const HEADER: usize = 8;
/// 로그인할 때 서버에 청하는 패킷 크기. 서버 기본값(4096)보다 크게 해 큰 결과에서 머리글과 시스템 호출을 줄인다.
/// 암호화한 연결의 서버 한도는 16383이다. Microsoft 클라이언트의 기본값도 8000이다.
pub(crate) const PACKET_SIZE: u16 = 8000;
/// 로그인이 끝나기 전의 패킷 크기.
pub(crate) const LOGIN_PACKET_SIZE: u16 = 4096;
/// 서버가 정할 수 있는 패킷 크기.
pub(crate) const PACKET_SIZES: RangeInclusive<u16> = 512..=32767;

/// 메시지의 끝을 알리는 상태 비트.
const END_OF_MESSAGE: u8 = 0x01;
/// 소켓에서 한 번에 읽는 크기.
const READ_SIZE: usize = 32 * 1024;
/// 읽고 보낼 바이트를 담는 버퍼를 이보다 크게 남겨 두지 않는다(큰 값을 읽거나 큰 SQL을 한 번 보낸 뒤).
const KEEP_CAPACITY: usize = 1 << 20;

/// 클라이언트가 보내는 메시지의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Message {
    SqlBatch = 0x01,
    Attention = 0x06,
    Login7 = 0x10,
    /// Windows 로그인의 토큰.
    Sspi = 0x11,
    PreLogin = 0x12,
}

/// 서버 응답의 종류.
const RESPONSE: u8 = 0x04;

/// 메시지를 `packet_size` 크기의 패킷들로 `out` 뒤에 쓴다. 빈 내용은 머리글만 있는 패킷 하나다.
pub(crate) fn frame(kind: Message, payload: &[u8], packet_size: u16, out: &mut Vec<u8>) {
    let room = usize::from(packet_size) - HEADER;
    let count = payload.len().div_ceil(room).max(1);
    out.reserve(payload.len() + count * HEADER);
    for index in 0..count {
        let start = index * room;
        let chunk = &payload[start..payload.len().min(start + room)];
        let status = if index + 1 == count {
            END_OF_MESSAGE
        } else {
            0
        };
        let len = u16::try_from(chunk.len() + HEADER).expect("조각은 패킷 크기 이하다");
        out.push(kind as u8);
        out.push(status);
        out.extend_from_slice(&len.to_be_bytes());
        // SPID는 클라이언트가 채우지 않는다. 번호는 1부터 세어 넘치면 0으로 돌아간다. 서버는 보지 않는다.
        out.extend_from_slice(&[0, 0, (index + 1).to_le_bytes()[0], 0]);
        out.extend_from_slice(chunk);
    }
}

/// 패킷에서 벗긴 응답 바이트를 주는 읽기 쪽.
pub(crate) struct Reader<R> {
    io: R,
    /// 소켓에서 읽은 그대로. `raw[raw_at..]`가 아직 벗기지 않은 것이다.
    raw: Vec<u8>,
    raw_at: usize,
    /// 지금 패킷의 머리글과 받은 바이트 수.
    header: [u8; HEADER],
    header_filled: usize,
    /// 지금 패킷에서 아직 벗기지 않은 내용의 길이.
    body_left: usize,
    /// 지금 메시지의 마지막 패킷까지 벗겼다.
    ended: bool,
    /// 벗긴 내용. `data[at..]`가 아직 해석하지 않은 것이다.
    data: Vec<u8>,
    at: usize,
}

impl<R: AsyncRead + Unpin> Reader<R> {
    pub(crate) fn new(io: R) -> Self {
        Self {
            io,
            raw: Vec::new(),
            raw_at: 0,
            header: [0; HEADER],
            header_filled: 0,
            body_left: 0,
            ended: false,
            data: Vec::new(),
            at: 0,
        }
    }

    /// 아직 해석하지 않은 내용을 읽는 커서.
    pub(crate) fn cursor(&self) -> Cursor<'_> {
        Cursor::new(&self.data[self.at..])
    }

    /// 커서로 해석한 만큼 지나간다.
    pub(crate) fn consume(&mut self, len: usize) {
        self.at += len;
        debug_assert!(self.at <= self.data.len(), "받은 것보다 많이 해석했습니다");
        if self.at == self.data.len() {
            self.data.clear();
            self.at = 0;
            if self.data.capacity() > KEEP_CAPACITY {
                self.data.shrink_to(KEEP_CAPACITY);
            }
        }
    }

    /// 메시지를 끝까지 받았고 모두 해석했다.
    pub(crate) fn message_done(&self) -> bool {
        self.ended && self.at == self.data.len()
    }

    /// 소켓에서 읽어 둔 것이 남지 않았다. TLS로 바꾸기 전에 본다.
    pub(crate) fn is_drained(&self) -> bool {
        self.message_done() && self.raw_at == self.raw.len()
    }

    /// 다음 메시지를 받기 시작한다. 앞 메시지의 남은 내용은 버린다.
    pub(crate) fn next_message(&mut self) {
        self.data.clear();
        self.at = 0;
        self.ended = false;
    }

    /// 내용을 더 받는다. 메시지가 끝나 더 받을 것이 없으면 `false`다. 어느 `await`에서 버려도 받은 것을 잃지 않는다.
    pub(crate) async fn fill(&mut self) -> io::Result<bool> {
        if self.ended {
            return Ok(false);
        }
        // 해석한 앞부분을 치운다. 남은 것보다 많을 때만 옮겨 옮기는 일이 받은 양을 넘지 않는다.
        if self.at > 0 && self.at >= self.data.len() - self.at {
            self.data.drain(..self.at);
            self.at = 0;
        }
        loop {
            if self.unframe()? {
                return Ok(true);
            }
            if self.ended {
                return Ok(false);
            }
            self.raw.clear();
            self.raw_at = 0;
            self.raw.reserve(READ_SIZE);
            // `read_buf`는 읽은 바이트를 바로 버퍼에 넣으므로 버려도 잃지 않는다.
            if self.io.read_buf(&mut self.raw).await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
    }

    /// 읽어 둔 바이트에서 패킷을 벗긴다. 메시지의 끝을 넘지 않는다. 내용이 늘었으면 `true`다.
    fn unframe(&mut self) -> io::Result<bool> {
        let before = self.data.len();
        while self.raw_at < self.raw.len() && !self.ended {
            let raw = &self.raw[self.raw_at..];
            if self.header_filled < HEADER {
                let take = raw.len().min(HEADER - self.header_filled);
                self.header[self.header_filled..self.header_filled + take]
                    .copy_from_slice(&raw[..take]);
                self.header_filled += take;
                self.raw_at += take;
                if self.header_filled < HEADER {
                    break;
                }
                let len = usize::from(u16::from_be_bytes([self.header[2], self.header[3]]));
                if self.header[0] != RESPONSE || len < HEADER {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        tr!(
                            "SQL Server의 응답이 아닙니다",
                            "This is not a response from SQL Server"
                        ),
                    ));
                }
                self.body_left = len - HEADER;
            } else {
                let take = raw.len().min(self.body_left);
                self.data.extend_from_slice(&raw[..take]);
                self.body_left -= take;
                self.raw_at += take;
            }
            if self.body_left == 0 {
                self.ended = self.header[1] & END_OF_MESSAGE != 0;
                self.header_filled = 0;
            }
        }
        Ok(self.data.len() > before)
    }
}

/// 로그인한 뒤 메시지를 보내는 쪽. 연결과 취소 핸들이 잠금 하나로 나눠 쓴다.
pub(crate) struct Sender<W> {
    io: W,
    packet_size: u16,
    /// 보낼 바이트. `out[sent..]`가 아직 보내지 않은 것이다.
    out: Vec<u8>,
    sent: usize,
    /// `sent`가 든 패킷의 끝. `sent`와 같으면 그 자리에서 다음 패킷이 시작한다.
    packet_end: usize,
}

impl<W: AsyncWrite + Unpin> Sender<W> {
    pub(crate) fn new(io: W, packet_size: u16) -> Self {
        Self {
            io,
            packet_size,
            out: Vec::new(),
            sent: 0,
            packet_end: 0,
        }
    }

    /// 메시지 하나를 보낸다. 앞에서 보내다 멈춘 것이 있으면 그 뒤에 잇는다. 기다리기 전에 버퍼에 넣으므로 어디서 버려도 메시지를
    /// 잃지 않고 [`Sender::finish`]가 잇는다.
    pub(crate) async fn send(&mut self, kind: Message, payload: &[u8]) -> io::Result<()> {
        frame(kind, payload, self.packet_size, &mut self.out);
        self.finish().await
    }

    /// 보내다 멈춘 바이트가 있다.
    pub(crate) fn is_sending(&self) -> bool {
        !self.out.is_empty()
    }

    /// 보내다 멈춘 바이트를 마저 보낸다.
    ///
    /// 패킷을 하나씩 쓴다(#217). TLS에서는 쓰기 하나가 기록 하나가 되고, SQL Server는 기록 하나에 패킷이 정확히 하나가 아니면
    /// 연결을 끊는다. 앞 패킷을 내보낸 뒤에 써야 TLS의 버퍼가 차서 패킷이 두 기록으로 나뉘는 일이 없다.
    pub(crate) async fn finish(&mut self) -> io::Result<()> {
        if self.out.is_empty() {
            return Ok(());
        }
        while self.sent < self.out.len() {
            if self.sent == self.packet_end {
                self.io.flush().await?;
                let len = [self.out[self.sent + 2], self.out[self.sent + 3]];
                self.packet_end += usize::from(u16::from_be_bytes(len));
            }
            let n = self.io.write(&self.out[self.sent..self.packet_end]).await?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            self.sent += n;
        }
        self.io.flush().await?;
        self.out.clear();
        self.sent = 0;
        self.packet_end = 0;
        if self.out.capacity() > KEEP_CAPACITY {
            self.out = Vec::new();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use std::time::Duration;

    use tokio::io::{AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, duplex};
    use tokio::time::timeout;

    use super::{HEADER, Message, RESPONSE, Reader, Sender, frame};

    /// 응답 패킷 하나.
    fn packet(body: &[u8], last: bool) -> Vec<u8> {
        let len = u16::try_from(body.len() + HEADER).unwrap().to_be_bytes();
        let mut out = vec![RESPONSE, u8::from(last), len[0], len[1], 0, 0, 1, 0];
        out.extend_from_slice(body);
        out
    }

    fn unread(reader: &Reader<impl Sized>) -> Vec<u8> {
        reader.data[reader.at..].to_vec()
    }

    #[test]
    fn long_message_is_split_into_numbered_packets() {
        let mut out = Vec::new();
        frame(Message::SqlBatch, &[7; 20], 16, &mut out);

        let packets: Vec<_> = out.chunks(16).collect();
        assert_eq!(packets.len(), 3);
        assert_eq!(packets[0][..8], [1, 0, 0, 16, 0, 0, 1, 0]);
        assert_eq!(packets[1][..8], [1, 0, 0, 16, 0, 0, 2, 0]);
        assert_eq!(packets[2][..8], [1, 1, 0, 12, 0, 0, 3, 0]);
        assert_eq!(packets.iter().map(|p| p.len() - 8).sum::<usize>(), 20);
    }

    #[test]
    fn empty_message_is_one_packet() {
        let mut out = Vec::new();
        frame(Message::Attention, &[], 4096, &mut out);

        assert_eq!(out, [6, 1, 0, 8, 0, 0, 1, 0]);
    }

    /// 한 바이트씩 오고 읽기를 자꾸 버려도 내용이 이어지고, 메시지의 끝을 넘지 않는다.
    #[tokio::test]
    async fn dropped_reads_lose_nothing() {
        let (near, mut far) = duplex(1);
        let mut reader = Reader::new(near);
        let bytes = [
            packet(b"hello ", false),
            packet(b"", false),
            packet(b"world", true),
            packet(b"next", true),
        ]
        .concat();
        let writer = tokio::spawn(async move {
            for byte in bytes {
                far.write_all(&[byte]).await.unwrap();
                tokio::time::sleep(Duration::from_micros(50)).await;
            }
            far
        });

        let mut seen = Vec::new();
        for expected in ["hello world", "next"] {
            while !reader.message_done() || seen.is_empty() {
                // 바로 끝나지 않으면 버린다.
                let _ = timeout(Duration::ZERO, reader.fill()).await;
                seen.extend(unread(&reader));
                reader.consume(unread(&reader).len());
                tokio::task::yield_now().await;
            }
            assert_eq!(seen, expected.as_bytes());
            assert!(!reader.fill().await.unwrap());
            seen.clear();
            reader.next_message();
        }
        drop(writer.await.unwrap());
    }

    /// 다른 프로토콜의 서버(MySQL의 인사 등)와 끊긴 연결은 에러다.
    #[tokio::test]
    async fn other_protocol_and_closed_socket_are_errors() {
        for (bytes, expected) in [
            (
                &b"J\x00\x00\x00\x0a9.7.0\x00"[..],
                io::ErrorKind::InvalidData,
            ),
            (&[RESPONSE, 1, 0, 3, 0, 0, 1, 0], io::ErrorKind::InvalidData),
            (
                &[RESPONSE, 1, 0, 20, 0, 0, 1, 0, 9],
                io::ErrorKind::UnexpectedEof,
            ),
            (&[], io::ErrorKind::UnexpectedEof),
        ] {
            let mut reader = Reader::new(bytes);
            let err = loop {
                match reader.fill().await {
                    Ok(true) => {}
                    Ok(false) => panic!("에러여야 한다: {bytes:?}"),
                    Err(err) => break err,
                }
            };
            assert_eq!(err.kind(), expected, "{bytes:?}");
        }
    }

    /// TLS처럼 쓰기마다 기록을 하나 만든다. 버퍼에 빈 만큼만 받고, 비워야 다시 받는다.
    #[derive(Default)]
    struct Records {
        made: Vec<Vec<u8>>,
        buffered: usize,
    }

    impl Records {
        const ROOM: usize = 100;
    }

    impl AsyncWrite for &mut Records {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            let taken = bytes.len().min(Records::ROOM - self.buffered);
            self.buffered += taken;
            self.made.push(bytes[..taken].to_vec());
            Poll::Ready(Ok(taken))
        }

        fn poll_flush(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            self.buffered = 0;
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// 기록 하나에 패킷이 둘 들거나 패킷이 두 기록으로 나뉘면 서버가 연결을 끊는다(#217).
    #[tokio::test]
    async fn each_packet_is_one_tls_record() {
        let mut records = Records::default();
        let mut sender = Sender::new(&mut records, 64);

        sender.send(Message::SqlBatch, &[7; 500]).await.unwrap();
        sender.send(Message::Attention, &[]).await.unwrap();

        let lens: Vec<_> = records.made.iter().map(Vec::len).collect();
        assert_eq!(lens, [64, 64, 64, 64, 64, 64, 64, 64, 60, 8]);
        for record in &records.made {
            let len = u16::from_be_bytes([record[2], record[3]]);
            assert_eq!(usize::from(len), record.len());
        }
    }

    /// 보내다 버린 메시지는 앞의 것이 막혀 한 바이트도 나가지 않았어도 남는다. 차례대로 나간다.
    #[tokio::test]
    async fn dropped_sends_are_finished_in_order() {
        let (near, mut far) = duplex(10);
        let mut sender = Sender::new(near, 4096);
        assert!(
            timeout(
                Duration::from_millis(20),
                sender.send(Message::SqlBatch, &[7; 100])
            )
            .await
            .is_err()
        );

        assert!(
            timeout(Duration::ZERO, sender.send(Message::Attention, &[]))
                .await
                .is_err()
        );

        let receiver = tokio::spawn(async move {
            let mut bytes = vec![0; 108 + 8];
            far.read_exact(&mut bytes).await.unwrap();
            bytes
        });
        sender.finish().await.unwrap();

        let bytes = receiver.await.unwrap();
        assert_eq!(bytes[..4], [1, 1, 0, 108]);
        assert_eq!(bytes[8..108], [7; 100]);
        assert_eq!(bytes[108..112], [6, 1, 0, 8]);
    }
}
