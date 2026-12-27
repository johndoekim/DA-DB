//! MySQL 패킷 틀: 내용 길이 3바이트(리틀 엔디언), 순번 1바이트, 내용. 내용이 `0xFF_FFFF` 바이트 이상이면 그
//! 길이의 패킷으로 나눠 잇고, 마지막 조각이 꽉 차면 빈 패킷을 하나 더 보낸다.
//!
//! 순번은 명령마다 0에서 시작해 패킷마다 하나씩 는다. 서버가 보낸 순번을 다음 쓰기의 순번으로 이어 쓴다.
//!
//! **읽기와 쓰기는 버려도 된다.** 세션은 결과를 받는 동안 다른 명령을 기다리며 읽기를 버린다(`select!`).
//! 그래서 읽다 멈춘 자리와 보내다 멈춘 바이트를 안에 두고, 다음 읽기·쓰기가 거기서 잇는다. 버린 읽기가
//! 읽은 바이트를 잃으면 다음 읽기가 패킷 중간을 머리로 읽어 연결이 어긋난다.

use std::io;

use dadb_core::tr;
use tokio::io::{
    AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, BufReader,
};

/// 패킷 하나에 담는 내용의 최대 길이.
const MAX_PAYLOAD: usize = 0xFF_FFFF;
/// 이어 붙인 내용 하나의 최대 길이. 서버 `max_allowed_packet`의 최댓값(1 GiB)이다. 넘게 이어 보내는 서버에
/// 메모리를 더 잡지 않는다.
const MAX_MESSAGE: usize = 1 << 30;
/// 읽고 보낼 바이트를 담는 버퍼를 이보다 크게 남겨 두지 않는다(큰 행을 읽거나 큰 SQL을 한 번 보낸 뒤, #75).
const KEEP_CAPACITY: usize = 1 << 20;

/// 읽다 멈춘 자리.
#[derive(Debug, Clone, Copy)]
enum ReadAt {
    /// 새 내용을 시작한다.
    Start,
    /// 패킷 머리를 `filled`바이트 읽었다.
    Header { header: [u8; 4], filled: usize },
    /// 패킷 내용을 `payload[start..start + len]`에 읽는 중이고 `filled`바이트 읽었다.
    Body {
        start: usize,
        len: usize,
        filled: usize,
    },
}

/// 패킷을 읽고 쓰는 연결. 읽은 내용은 안에 두고 다음 읽기 전까지 빌려준다(행마다 할당하지 않는다).
pub(crate) struct Packets<S> {
    io: BufReader<S>,
    seq: u8,
    payload: Vec<u8>,
    at: ReadAt,
    /// 보낼 바이트. `out[sent..]`가 아직 보내지 않은 것이다.
    out: Vec<u8>,
    sent: usize,
    limit: usize,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Packets<S> {
    pub(crate) fn new(stream: S) -> Self {
        Self::with_seq(stream, 0)
    }

    /// 순번을 이어 가며 새 스트림(TLS로 바꾼 스트림)을 쓴다.
    pub(crate) fn with_seq(stream: S, seq: u8) -> Self {
        Self {
            io: BufReader::new(stream),
            seq,
            payload: Vec::new(),
            at: ReadAt::Start,
            out: Vec::new(),
            sent: 0,
            limit: MAX_MESSAGE,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    /// 명령을 시작한다. 순번을 0으로 돌린다.
    pub(crate) fn reset_seq(&mut self) {
        self.seq = 0;
    }

    /// 서버의 답이 오기를 기다린다. 읽지는 않는다.
    pub(crate) async fn wait_answer(&mut self) -> io::Result<()> {
        self.finish_write().await?;
        if self.io.fill_buf().await?.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }

    /// 다음 패킷의 내용. 이어진 패킷은 이어 붙인다. 돌려준 내용은 다음 읽기 전까지 쓴다. 보내다 멈춘
    /// 바이트가 있으면 먼저 보낸다.
    pub(crate) async fn read(&mut self) -> io::Result<&[u8]> {
        self.finish_write().await?;
        loop {
            match self.at {
                ReadAt::Start => {
                    self.payload.clear();
                    // 앞 내용이 컸으면 연결이 열린 동안 그 크기를 쥐지 않는다.
                    if self.payload.capacity() > KEEP_CAPACITY {
                        self.payload.shrink_to(KEEP_CAPACITY);
                    }
                    self.at = ReadAt::Header {
                        header: [0; 4],
                        filled: 0,
                    };
                }
                ReadAt::Header {
                    mut header,
                    mut filled,
                } => {
                    while filled < header.len() {
                        filled += read_some(&mut self.io, &mut header[filled..]).await?;
                        self.at = ReadAt::Header { header, filled };
                    }
                    let len = usize::from(header[0])
                        | usize::from(header[1]) << 8
                        | usize::from(header[2]) << 16;
                    self.seq = header[3].wrapping_add(1);
                    let start = self.payload.len();
                    if start + len > self.limit {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            tr!(
                                "서버가 보낸 내용이 너무 큽니다(1 GiB 넘음)",
                                "The server sent too much data (over 1 GiB)"
                            ),
                        ));
                    }
                    self.payload.resize(start + len, 0);
                    self.at = ReadAt::Body {
                        start,
                        len,
                        filled: 0,
                    };
                }
                ReadAt::Body {
                    start,
                    len,
                    mut filled,
                } => {
                    while filled < len {
                        let target = &mut self.payload[start + filled..start + len];
                        filled += read_some(&mut self.io, target).await?;
                        self.at = ReadAt::Body { start, len, filled };
                    }
                    if len < MAX_PAYLOAD {
                        self.at = ReadAt::Start;
                        return Ok(&self.payload);
                    }
                    self.at = ReadAt::Header {
                        header: [0; 4],
                        filled: 0,
                    };
                }
            }
        }
    }

    /// 내용 하나를 패킷으로 보낸다. 빈 내용은 길이 0인 패킷 하나다.
    pub(crate) async fn write(&mut self, payload: &[u8]) -> io::Result<()> {
        self.finish_write().await?;
        let mut out = std::mem::take(&mut self.out);
        out.reserve(payload.len() + 4 * (payload.len() / MAX_PAYLOAD + 1));
        let mut last = 0;
        for chunk in payload.chunks(MAX_PAYLOAD) {
            self.push_header(&mut out, chunk.len());
            out.extend_from_slice(chunk);
            last = chunk.len();
        }
        if payload.is_empty() || last == MAX_PAYLOAD {
            self.push_header(&mut out, 0);
        }
        self.out = out;
        self.sent = 0;
        self.finish_write().await
    }

    /// 보내다 멈춘 바이트를 마저 보낸다.
    async fn finish_write(&mut self) -> io::Result<()> {
        if self.out.is_empty() {
            return Ok(());
        }
        while self.sent < self.out.len() {
            let n = self.io.get_mut().write(&self.out[self.sent..]).await?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            self.sent += n;
        }
        self.io.get_mut().flush().await?;
        self.out.clear();
        self.sent = 0;
        if self.out.capacity() > KEEP_CAPACITY {
            self.out = Vec::new();
        }
        Ok(())
    }

    fn push_header(&mut self, out: &mut Vec<u8>, len: usize) {
        let len = u32::try_from(len).expect("패킷 조각은 MAX_PAYLOAD 이하다");
        out.extend_from_slice(&len.to_le_bytes()[..3]);
        out.push(self.seq);
        self.seq = self.seq.wrapping_add(1);
    }

    /// 스트림을 바꾸려고(TLS) 꺼낸다. 읽어 둔 바이트나 읽다·보내다 멈춘 것이 남았으면 순서가 어긋난 것이라
    /// 에러다.
    pub(crate) fn into_parts(self) -> io::Result<(S, u8)> {
        if !self.io.buffer().is_empty() || !matches!(self.at, ReadAt::Start) || !self.out.is_empty()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                tr!(
                    "TLS로 바꾸기 전에 서버가 데이터를 더 보냈습니다",
                    "The server sent extra data before switching to TLS"
                ),
            ));
        }
        Ok((self.io.into_inner(), self.seq))
    }
}

/// 한 번 읽는다. 읽은 바이트 수이고 0바이트(연결 끝)는 에러다. 버려도 읽은 것을 잃지 않는다.
async fn read_some<R: AsyncRead + Unpin>(io: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    match io.read(buf).await? {
        0 => Err(io::ErrorKind::UnexpectedEof.into()),
        n => Ok(n),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, duplex};
    use tokio::time::timeout;

    use super::{KEEP_CAPACITY, MAX_PAYLOAD, Packets};

    /// 큰 패킷(큰 BLOB 한 행)을 읽은 뒤 다음 패킷을 읽을 때 읽기 버퍼를 줄인다. 연결이 열려 있는 동안 가장 큰
    /// 패킷 크기를 쥐지 않는다(#75).
    #[tokio::test]
    async fn read_buffer_shrinks_after_large_packet() {
        let large = KEEP_CAPACITY * 2;
        let (client, mut server) = duplex(large + 64);
        let mut packets = Packets::new(client);
        let mut sent = Vec::new();
        sent.extend_from_slice(&u32::try_from(large).unwrap().to_le_bytes()[..3]);
        sent.push(0);
        sent.extend(std::iter::repeat_n(b'x', large));
        sent.extend_from_slice(&[1, 0, 0, 1, b'y']);
        server.write_all(&sent).await.unwrap();

        assert_eq!(packets.read().await.unwrap().len(), large);
        assert_eq!(packets.read().await.unwrap(), b"y");
        assert!(packets.payload.capacity() <= KEEP_CAPACITY);
    }

    #[tokio::test]
    async fn writes_header_and_counts_sequence() {
        let (client, mut server) = duplex(64);
        let mut packets = Packets::new(client);

        packets.write(b"abc").await.unwrap();
        packets.write(b"").await.unwrap();

        let mut got = [0_u8; 11];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(got, [3, 0, 0, 0, b'a', b'b', b'c', 0, 0, 0, 1]);
    }

    #[tokio::test]
    async fn reads_joined_packets_and_follows_server_sequence() {
        let (client, mut server) = duplex(MAX_PAYLOAD * 2 + 64);
        let mut packets = Packets::new(client);
        let mut sent = Vec::new();
        sent.extend_from_slice(&[0xFF, 0xFF, 0xFF, 7]);
        sent.extend(std::iter::repeat_n(b'x', MAX_PAYLOAD));
        sent.extend_from_slice(&[2, 0, 0, 8, b'y', b'z']);
        server.write_all(&sent).await.unwrap();

        let payload = packets.read().await.unwrap();
        assert_eq!(payload.len(), MAX_PAYLOAD + 2);
        assert_eq!(&payload[MAX_PAYLOAD..], b"yz");

        packets.write(b"q").await.unwrap();
        let mut header = [0_u8; 5];
        server.read_exact(&mut header).await.unwrap();
        assert_eq!(header, [1, 0, 0, 9, b'q']);
    }

    /// 세션은 다른 명령을 기다리며 읽기를 버릴 수 있다(`select!`). 버린 읽기가 읽은 바이트를 잃으면 다음
    /// 읽기가 패킷 중간을 머리로 읽어 연결이 어긋난다.
    #[tokio::test]
    async fn dropped_read_resumes_where_it_stopped() {
        let (client, mut server) = duplex(64);
        let mut packets = Packets::new(client);

        server
            .write_all(&[6, 0, 0, 1, b'a', b'b', b'c'])
            .await
            .unwrap();
        assert!(
            timeout(Duration::from_millis(50), packets.read())
                .await
                .is_err()
        );
        server.write_all(b"def").await.unwrap();
        server.write_all(&[2, 0, 0, 2, b'o', b'k']).await.unwrap();

        let first = timeout(Duration::from_millis(500), packets.read())
            .await
            .expect("남은 내용을 이어 읽어야 한다")
            .unwrap()
            .to_vec();
        assert_eq!(first, b"abcdef");
        let second = timeout(Duration::from_millis(500), packets.read())
            .await
            .expect("다음 패킷을 읽어야 한다")
            .unwrap();
        assert_eq!(second, b"ok");
    }

    /// 버린 쓰기는 다음 읽기 전에 마저 보낸다. 서버는 명령을 다 받아야 답한다.
    #[tokio::test]
    async fn dropped_write_is_finished_before_next_read() {
        let (client, mut server) = duplex(8);
        let mut packets = Packets::new(client);

        assert!(
            timeout(Duration::from_millis(50), packets.write(b"0123456789"))
                .await
                .is_err()
        );
        let server_side = tokio::spawn(async move {
            let mut got = [0_u8; 14];
            server.read_exact(&mut got).await.unwrap();
            server.write_all(&[2, 0, 0, 1, b'o', b'k']).await.unwrap();
            got
        });
        let reply = timeout(Duration::from_millis(500), packets.read())
            .await
            .expect("남은 명령을 보내고 답을 읽어야 한다")
            .unwrap()
            .to_vec();
        assert_eq!(reply, b"ok");
        let sent = server_side.await.unwrap();
        assert_eq!(&sent[..4], &[10, 0, 0, 0]);
        assert_eq!(&sent[4..], b"0123456789");
    }

    /// 이어 붙인 내용이 한도를 넘으면 메모리를 더 잡지 않고 에러다(서버가 끝없이 이어 보내는 경우).
    #[tokio::test]
    async fn oversized_message_is_refused() {
        let (client, mut server) = duplex(MAX_PAYLOAD * 2 + 64);
        let mut packets = Packets::new(client).with_limit(MAX_PAYLOAD + 10);
        let mut sent = Vec::new();
        for seq in 0..2 {
            sent.extend_from_slice(&[0xFF, 0xFF, 0xFF, seq]);
            sent.extend(std::iter::repeat_n(b'x', MAX_PAYLOAD));
        }
        server.write_all(&sent).await.unwrap();

        let err = timeout(Duration::from_secs(5), packets.read())
            .await
            .expect("한도를 넘으면 더 기다리지 않는다")
            .expect_err("한도를 넘으면 에러다");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn full_last_chunk_gets_empty_packet() {
        let (client, mut server) = duplex(MAX_PAYLOAD + 64);
        let mut packets = Packets::new(client);
        let payload = vec![b'x'; MAX_PAYLOAD];

        let writer = tokio::spawn(async move {
            packets.write(&payload).await.unwrap();
        });
        let mut got = vec![0_u8; MAX_PAYLOAD + 8];
        server.read_exact(&mut got).await.unwrap();
        writer.await.unwrap();

        assert_eq!(&got[..4], &[0xFF, 0xFF, 0xFF, 0]);
        assert_eq!(&got[MAX_PAYLOAD + 4..], &[0, 0, 0, 1]);
    }
}
