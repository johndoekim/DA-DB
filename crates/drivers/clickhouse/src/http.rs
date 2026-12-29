//! HTTP/1.1 응답을 읽는다. 소켓을 모르고 받은 바이트만 본다.
//!
//! 이 드라이버가 받는 응답에 필요한 부분만 있다: 상태 줄, 머리, 본문의 세 모양(길이 지정, 청크, 끊길 때까지). 압축과 여러
//! 부분으로 된 본문은 청하지 않으므로 오지 않는다.
//!
//! 서버가 보낸 길이만큼 미리 잡지 않는다. 받은 만큼만 는다.

use std::time::Duration;

use dadb_core::tr;

/// 머리의 최대 길이. `ClickHouse`의 머리는 1 KiB 남짓이다.
const MAX_HEAD: usize = 256 * 1024;

/// 청크 크기 줄의 최대 길이. 16진수 뒤에 확장이 붙을 수 있다.
const MAX_CHUNK_LINE: usize = 4 * 1024;

/// HTTP로 읽을 수 없는 응답.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum BadResponse {
    /// 평문으로 물었는데 TLS로 답했다.
    #[error("{}", tr!(
        "서버가 TLS로 답했습니다. 연결 설정의 TLS를 확인하세요",
        "The server answered with TLS. Check the TLS setting of the connection"
    ))]
    Tls,
    /// HTTP가 아닌 다른 프로토콜의 답이다.
    #[error("{}", tr!(
        "HTTP 응답이 아닙니다. ClickHouse의 HTTP 포트(기본 8123)인지 확인하세요",
        "This is not an HTTP response. Check that the port is the ClickHouse HTTP port \
         (8123 by default)"
    ))]
    NotHttp,
    /// 머리가 끝나지 않는다.
    #[error("{}", tr!("서버의 응답 머리가 너무 깁니다", "The server's response header is too long"))]
    HeadTooLong,
    /// 본문의 길이를 알 수 없거나 청크가 깨졌다.
    #[error("{}", tr!(
        "서버의 HTTP 응답이 깨졌습니다",
        "The server's HTTP response is malformed"
    ))]
    Malformed,
}

/// 응답의 상태와 머리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Head {
    pub status: u16,
    /// 이름은 소문자로 둔다.
    fields: Vec<(String, String)>,
    /// HTTP/1.1이면 끊는다고 하지 않는 한 연결을 이어 쓴다.
    persistent: bool,
}

impl Head {
    /// `name`(소문자) 머리의 값. 여럿이면 처음 것이다.
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
    }

    /// `ClickHouse`의 응답인지. 성공한 응답에는 쿼리 번호와 서버 이름이 이 머리로 온다.
    pub(crate) fn is_clickhouse(&self) -> bool {
        self.fields
            .iter()
            .any(|(field, _)| field.starts_with("x-clickhouse-"))
    }

    /// 응답이 끝난 뒤 같은 연결에 다음 요청을 보내도 되는지와, 서버가 쉬는 연결을 끊기까지의 시간.
    pub(crate) fn keep_alive(&self) -> Option<Duration> {
        /// 서버가 시간을 알리지 않을 때. 옛 서버의 기본값이다.
        const DEFAULT: Duration = Duration::from_secs(10);
        let closes = self
            .get("connection")
            .is_some_and(|value| value.eq_ignore_ascii_case("close"));
        if !self.persistent || closes {
            return None;
        }
        let told = self.get("keep-alive").and_then(|value| {
            value
                .split(',')
                .find_map(|part| part.trim().strip_prefix("timeout="))
                .and_then(|secs| secs.parse().ok())
                .map(Duration::from_secs)
        });
        Some(told.unwrap_or(DEFAULT))
    }

    /// 본문이 글이 아닌지.
    pub(crate) fn is_binary(&self) -> bool {
        self.get("content-type")
            .is_some_and(|kind| kind.starts_with("application/octet-stream"))
    }

    /// 본문의 모양.
    pub(crate) fn body(&self) -> Result<Body, BadResponse> {
        let chunked = self
            .get("transfer-encoding")
            .map(|value| value.eq_ignore_ascii_case("chunked"));
        let state = match (chunked, self.get("content-length")) {
            (Some(true), _) => State::ChunkSize,
            // 청하지 않은 압축이다.
            (Some(false), _) => return Err(BadResponse::Malformed),
            (None, Some(length)) => {
                State::Length(length.trim().parse().map_err(|_| BadResponse::Malformed)?)
            }
            (None, None) if matches!(self.status, 204 | 304) => State::Length(0),
            (None, None) => State::UntilClose,
        };
        let mut body = Body {
            state,
            line: Vec::new(),
        };
        body.settle();
        Ok(body)
    }
}

/// 머리가 다 왔으면 머리와 그 길이(본문이 시작하는 자리). 아직이면 `None`이다.
pub(crate) fn parse_head(data: &[u8]) -> Result<Option<(Head, usize)>, BadResponse> {
    const START: &[u8] = b"HTTP/1.";
    // TLS 기록의 첫 두 바이트: 경고(21)나 핸드셰이크(22)와 버전 3.
    if matches!(data, [0x15 | 0x16, 3, ..]) {
        return Err(BadResponse::Tls);
    }
    let shared = data.len().min(START.len());
    if data[..shared] != START[..shared] {
        return Err(BadResponse::NotHttp);
    }
    let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") else {
        return if data.len() > MAX_HEAD {
            Err(BadResponse::HeadTooLong)
        } else {
            Ok(None)
        };
    };
    let text = String::from_utf8_lossy(&data[..end]);
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let mut words = status_line.split(' ');
    let version = words.next().unwrap_or_default();
    let status = words
        .next()
        .and_then(|status| status.parse().ok())
        .ok_or(BadResponse::NotHttp)?;
    let fields = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let head = Head {
        status,
        fields,
        persistent: version != "HTTP/1.0",
    };
    Ok(Some((head, end + 4)))
}

/// 본문을 읽는 자리.
#[derive(Debug)]
enum State {
    /// 이만큼 남았다.
    Length(u64),
    /// 청크의 크기 줄을 읽는다.
    ChunkSize,
    /// 청크의 자료가 이만큼 남았다.
    Chunk(u64),
    /// 청크 뒤의 줄바꿈을 읽는다.
    ChunkEnd,
    /// 마지막 청크 뒤의 머리를 빈 줄까지 읽는다.
    Trailer,
    /// 서버가 끊을 때까지가 본문이다.
    UntilClose,
    Done,
}

/// 본문을 조각으로 받아 자료만 꺼낸다. 어디서 잘려 와도 이어 읽는다.
#[derive(Debug)]
pub(crate) struct Body {
    state: State,
    /// 읽는 중인 줄(크기 줄, 줄바꿈, 끝의 머리).
    line: Vec<u8>,
}

impl Body {
    /// 본문이 온전히 끝났는지. 끊길 때까지인 본문은 끊겨 봐야 안다([`Body::may_close`]).
    pub(crate) fn is_done(&self) -> bool {
        matches!(self.state, State::Done)
    }

    /// 지금 끊겨도 본문이 온전한지.
    pub(crate) fn may_close(&self) -> bool {
        matches!(self.state, State::Done | State::UntilClose)
    }

    /// `input`의 자료를 `out`에 덧붙인다. 본문이 끝난 뒤의 바이트는 읽지 않는다. 읽은 길이를 돌려준다.
    pub(crate) fn push(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<usize, BadResponse> {
        let mut at = 0;
        while at < input.len() {
            let rest = &input[at..];
            match &mut self.state {
                State::Done => break,
                State::UntilClose => {
                    out.extend_from_slice(rest);
                    at = input.len();
                }
                State::Length(left) | State::Chunk(left) => {
                    let take =
                        usize::try_from(*left).map_or(rest.len(), |left| left.min(rest.len()));
                    out.extend_from_slice(&rest[..take]);
                    *left -= take as u64;
                    at += take;
                    self.settle();
                }
                State::ChunkSize | State::ChunkEnd | State::Trailer => {
                    let byte = rest[0];
                    at += 1;
                    if byte != b'\n' {
                        if self.line.len() >= MAX_CHUNK_LINE {
                            return Err(BadResponse::Malformed);
                        }
                        self.line.push(byte);
                        continue;
                    }
                    let mut line = std::mem::take(&mut self.line);
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    self.line_ended(&line)?;
                }
            }
        }
        Ok(at)
    }

    /// 줄 하나를 다 읽었다.
    fn line_ended(&mut self, line: &[u8]) -> Result<(), BadResponse> {
        self.state = match self.state {
            State::ChunkSize => match chunk_size(line).ok_or(BadResponse::Malformed)? {
                0 => State::Trailer,
                size => State::Chunk(size),
            },
            State::ChunkEnd if line.is_empty() => State::ChunkSize,
            State::Trailer if line.is_empty() => State::Done,
            State::Trailer => State::Trailer,
            _ => return Err(BadResponse::Malformed),
        };
        Ok(())
    }

    /// 남은 것이 0이면 다음 자리로 간다.
    fn settle(&mut self) {
        match self.state {
            State::Length(0) => self.state = State::Done,
            State::Chunk(0) => self.state = State::ChunkEnd,
            _ => {}
        }
    }
}

/// 크기 줄의 16진수. 뒤의 확장(`;…`)은 버린다.
fn chunk_size(line: &[u8]) -> Option<u64> {
    let digits = line.split(|byte| *byte == b';').next()?.trim_ascii();
    let text = std::str::from_utf8(digits).ok()?;
    // `from_str_radix`는 앞의 `+`를 받는다.
    if !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(text, 16).ok()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{BadResponse, Head, MAX_HEAD, parse_head};

    /// 응답 전체를 `step` 바이트씩 잘라 읽는다. 본문, 읽지 않고 남은 바이트, 본문이 온전한지를 준다.
    fn read(data: &[u8], step: usize) -> Result<(Head, Vec<u8>, usize, bool), BadResponse> {
        let mut received = Vec::new();
        let mut pieces = data.chunks(step);
        let (head, start) = loop {
            received.extend_from_slice(pieces.next().expect("머리가 있어야 한다"));
            if let Some(found) = parse_head(&received)? {
                break found;
            }
        };
        let mut body = head.body()?;
        let mut out = Vec::new();
        let first = received.split_off(start);
        let mut unread = 0;
        for piece in std::iter::once(first.as_slice()).chain(pieces) {
            unread += piece.len() - body.push(piece, &mut out)?;
        }
        Ok((head, out, unread, body.may_close()))
    }

    /// 어디서 잘려 와도 같게 읽는다.
    #[test]
    fn bodies_read_the_same_however_they_arrive() {
        let cases: [(&str, &str, usize, bool); 8] = [
            (
                "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhelloREST",
                "hello",
                4,
                true,
            ),
            ("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", "", 0, true),
            (
                "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello",
                "hello",
                0,
                false,
            ),
            (
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\nA;x=1\r\n, \
                 world\r\n!\r\n0\r\nX: y\r\n\r\nNEXT",
                "hello, world\r\n!",
                4,
                true,
            ),
            (
                "HTTP/1.1 200 OK\r\ntransfer-encoding: Chunked\r\n\r\n5\r\nhello\r\n",
                "hello",
                0,
                false,
            ),
            (
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel",
                "hel",
                0,
                false,
            ),
            (
                "HTTP/1.0 200 OK\r\nConnection: Close\r\n\r\nabc",
                "abc",
                0,
                true,
            ),
            ("HTTP/1.1 204 No Content\r\n\r\n", "", 0, true),
        ];
        for (response, body, unread, whole) in cases {
            for step in [1, 2, 3, 7, 4096] {
                let (_, read, left, closes) = read(response.as_bytes(), step).unwrap();
                assert_eq!(
                    (String::from_utf8(read).unwrap().as_str(), left, closes),
                    (body, unread, whole),
                    "{response:?} {step}"
                );
            }
        }
    }

    #[test]
    fn head_names_ignore_case_and_first_value_wins() {
        let response = b"HTTP/1.1 403 Forbidden\r\nX-ClickHouse-Exception-Code: 516\r\nx-a:  b: c \
            \r\nX-A: second\r\n\r\n";

        let (head, end) = parse_head(response).unwrap().unwrap();

        assert_eq!((head.status, end), (403, response.len()));
        assert_eq!(head.get("x-clickhouse-exception-code"), Some("516"));
        assert_eq!(head.get("x-a"), Some("b: c"));
        assert_eq!(head.get("x-b"), None);
    }

    #[test]
    fn keep_alive_follows_the_server() {
        let keeps = |text: &str| parse_head(text.as_bytes()).unwrap().unwrap().0.keep_alive();
        let secs = |secs| Some(Duration::from_secs(secs));
        assert_eq!(
            keeps("HTTP/1.1 200 OK\r\nKeep-Alive: timeout=30, max=9999\r\n\r\n"),
            secs(30)
        );
        assert_eq!(
            keeps("HTTP/1.1 200 OK\r\nKeep-Alive: max=9\r\n\r\n"),
            secs(10)
        );
        assert_eq!(keeps("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n"), None);
        assert_eq!(keeps("HTTP/1.0 200 OK\r\n\r\n"), None);
    }

    /// 다른 프로토콜의 답은 머리를 다 기다리지 않고 알아본다.
    #[test]
    fn other_protocols_are_told_apart() {
        for (data, expected) in [
            (&[0x15, 0x03, 0x01, 0x00, 0x02][..], BadResponse::Tls),
            (&[0x16, 0x03, 0x03][..], BadResponse::Tls),
            (b"J\0\0\0\x0a9.7.0", BadResponse::NotHttp),
            (b"SSH-2.0-OpenSSH_9.9\r\n", BadResponse::NotHttp),
            (b"HTTP/2 200\r\n\r\n", BadResponse::NotHttp),
            (b"HTTP/1.1 abc\r\n\r\n", BadResponse::NotHttp),
        ] {
            assert_eq!(parse_head(data), Err(expected), "{data:?}");
        }
        assert_eq!(parse_head(b"HTT"), Ok(None));
        assert_eq!(parse_head(b""), Ok(None));
    }

    #[test]
    fn endless_or_broken_responses_are_refused() {
        let mut endless = b"HTTP/1.1 200 OK\r\nX: ".to_vec();
        endless.resize(MAX_HEAD + 1, b'a');
        assert_eq!(parse_head(&endless), Err(BadResponse::HeadTooLong));

        for text in [
            "HTTP/1.1 200 OK\r\nContent-Length: x\r\n\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n+5\r\nhello\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhelloX\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFFFFFFFFFFFFFFFFF\r\n",
        ] {
            for step in [1, 4096] {
                assert_eq!(
                    read(text.as_bytes(), step).unwrap_err(),
                    BadResponse::Malformed,
                    "{text:?}"
                );
            }
        }
        let long = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5;{}",
            "x".repeat(5_000)
        );
        assert_eq!(
            read(long.as_bytes(), 64).unwrap_err(),
            BadResponse::Malformed
        );
    }

    /// 서버가 엄청난 길이를 알려도 받은 만큼만 잡는다.
    #[test]
    fn announced_length_is_not_allocated() {
        let huge = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:X}\r\nab",
            u64::MAX
        );
        let (_, body, _, whole) = read(huge.as_bytes(), 4096).unwrap();
        assert!(body.capacity() < 1024 && !whole);
        assert_eq!(body, b"ab");
    }
}
