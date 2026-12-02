//! MySQL 패킷 틀: 내용 길이 3바이트(리틀 엔디언), 순번 1바이트, 내용. 내용이 `0xFF_FFFF` 바이트 이상이면 그
//! 길이의 패킷으로 나눠 잇고, 마지막 조각이 꽉 차면 빈 패킷을 하나 더 보낸다.
//!
//! 순번은 명령마다 0에서 시작해 패킷마다 하나씩 는다. 서버가 보낸 순번을 다음 쓰기의 순번으로 이어 쓴다.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, BufReader};

/// 패킷 하나에 담는 내용의 최대 길이.
const MAX_PAYLOAD: usize = 0xFF_FFFF;

/// 패킷을 읽고 쓰는 연결. 읽은 내용은 안에 두고 다음 읽기 전까지 빌려준다(행마다 할당하지 않는다).
pub(crate) struct Packets<S> {
    io: BufReader<S>,
    seq: u8,
    payload: Vec<u8>,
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
        }
    }

    /// 명령을 시작한다. 순번을 0으로 돌린다.
    pub(crate) fn reset_seq(&mut self) {
        self.seq = 0;
    }

    /// 다음 패킷의 내용. 이어진 패킷은 이어 붙인다. 돌려준 내용은 다음 읽기 전까지 쓴다.
    pub(crate) async fn read(&mut self) -> io::Result<&[u8]> {
        self.payload.clear();
        loop {
            let mut header = [0_u8; 4];
            self.io.read_exact(&mut header).await?;
            let len =
                usize::from(header[0]) | usize::from(header[1]) << 8 | usize::from(header[2]) << 16;
            self.seq = header[3].wrapping_add(1);
            let start = self.payload.len();
            self.payload.resize(start + len, 0);
            self.io.read_exact(&mut self.payload[start..]).await?;
            if len < MAX_PAYLOAD {
                return Ok(&self.payload);
            }
        }
    }

    /// 내용 하나를 패킷으로 보낸다. 빈 내용은 길이 0인 패킷 하나다.
    pub(crate) async fn write(&mut self, payload: &[u8]) -> io::Result<()> {
        let mut out = Vec::with_capacity(payload.len() + 4 * (payload.len() / MAX_PAYLOAD + 1));
        let mut last = 0;
        for chunk in payload.chunks(MAX_PAYLOAD) {
            self.push_header(&mut out, chunk.len());
            out.extend_from_slice(chunk);
            last = chunk.len();
        }
        if payload.is_empty() || last == MAX_PAYLOAD {
            self.push_header(&mut out, 0);
        }
        self.io.get_mut().write_all(&out).await?;
        self.io.get_mut().flush().await
    }

    fn push_header(&mut self, out: &mut Vec<u8>, len: usize) {
        let len = u32::try_from(len).expect("패킷 조각은 MAX_PAYLOAD 이하다");
        out.extend_from_slice(&len.to_le_bytes()[..3]);
        out.push(self.seq);
        self.seq = self.seq.wrapping_add(1);
    }

    /// 스트림을 바꾸려고(TLS) 꺼낸다. 읽어 둔 바이트가 남았으면 순서가 어긋난 것이라 에러다.
    pub(crate) fn into_parts(self) -> io::Result<(S, u8)> {
        if !self.io.buffer().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "TLS로 바꾸기 전에 서버가 데이터를 더 보냈다",
            ));
        }
        Ok((self.io.into_inner(), self.seq))
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, duplex};

    use super::{MAX_PAYLOAD, Packets};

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
