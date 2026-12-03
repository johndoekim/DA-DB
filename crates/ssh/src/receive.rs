//! 채널에서 받아 아직 넘기지 않은 바이트와, 얼마나 더 받을지의 판단. I/O는 하지 않는다.
//!
//! 드라이버가 읽지 않으면 `BUFFER_BYTES`까지 쌓고 멈춘다. 완전히 멈추면 SSH 세션이 함께 멈춰 서버의 생존 확인에
//! 답하지 못하고 끊긴다. 그래서 멈춘 동안에도 정해진 간격으로 조금씩 더 받는다.

use std::collections::VecDeque;
use std::time::Duration;

use bytes::Bytes;
use tokio::time::Instant;

/// 드라이버가 읽지 않을 때 쌓는 상한.
const BUFFER_BYTES: usize = 1 << 20;
/// 멈춘 동안 조금씩 더 받는 간격. 서버의 생존 확인(흔히 15초 이상을 세 번)보다 짧다.
pub(crate) const DRIP_EVERY: Duration = Duration::from_secs(10);
/// 한 번에 더 받는 양. 세션을 막은 채널 버퍼를 비울 만큼이면 된다.
const DRIP_BYTES: usize = 256 << 10;

#[derive(Default)]
pub(crate) struct ReceiveBuffer {
    queue: VecDeque<Bytes>,
    bytes: usize,
    /// 상한을 넘었지만 더 받아도 되는 양.
    allowance: usize,
    /// 멈췄으면 다음에 조금 더 받을 시각.
    drip_at: Option<Instant>,
}

impl ReceiveBuffer {
    /// 채널에서 더 받아도 되는지.
    pub(crate) fn wants_more(&self) -> bool {
        self.bytes < BUFFER_BYTES || self.allowance > 0
    }

    pub(crate) fn push(&mut self, data: Bytes, now: Instant) {
        if data.is_empty() {
            return;
        }
        self.allowance = self.allowance.saturating_sub(data.len());
        self.bytes += data.len();
        self.queue.push_back(data);
        if self.bytes >= BUFFER_BYTES && self.drip_at.is_none() {
            self.drip_at = Some(now + DRIP_EVERY);
        }
    }

    /// 다음에 넘길 바이트. 없으면 빈 조각이다.
    pub(crate) fn front(&self) -> &[u8] {
        self.queue.front().map_or(&[], Bytes::as_ref)
    }

    /// `count`바이트를 넘겼다. [`ReceiveBuffer::front`]의 길이 이하다.
    pub(crate) fn advance(&mut self, count: usize) {
        if let Some(front) = self.queue.front_mut() {
            let _ = front.split_to(count);
            if front.is_empty() {
                self.queue.pop_front();
            }
        }
        self.bytes -= count;
        if self.bytes < BUFFER_BYTES {
            self.allowance = 0;
            self.drip_at = None;
        }
    }

    pub(crate) fn drip_at(&self) -> Option<Instant> {
        self.drip_at
    }

    /// 멈춘 채로 간격이 지났다. 조금 더 받게 한다.
    pub(crate) fn drip(&mut self, now: Instant) {
        self.allowance = DRIP_BYTES;
        self.drip_at = Some(now + DRIP_EVERY);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bytes::Bytes;
    use tokio::time::Instant;

    use super::{BUFFER_BYTES, DRIP_EVERY, ReceiveBuffer};

    const PACKET: usize = 32 << 10;

    fn packet() -> Bytes {
        Bytes::from(vec![0; PACKET])
    }

    /// 더 받을 수 있는 만큼 받는다.
    fn fill(buffer: &mut ReceiveBuffer, now: Instant) {
        while buffer.wants_more() {
            buffer.push(packet(), now);
        }
    }

    fn held(buffer: &mut ReceiveBuffer) -> usize {
        let mut total = 0;
        while !buffer.front().is_empty() {
            let count = buffer.front().len();
            total += count;
            buffer.advance(count);
        }
        total
    }

    #[test]
    fn stops_at_the_limit_and_resumes_when_read() {
        let now = Instant::now();
        let mut buffer = ReceiveBuffer::default();
        assert_eq!(buffer.drip_at(), None);

        fill(&mut buffer, now);
        assert_eq!(buffer.drip_at(), Some(now + DRIP_EVERY));
        buffer.advance(1);

        assert!(buffer.wants_more());
        assert_eq!(buffer.drip_at(), None);
        assert_eq!(held(&mut buffer), BUFFER_BYTES - 1);
    }

    /// 세션이 결과를 열어 두는 5분 동안 멈춰 있어도 9 `MiB`를 넘지 않는다.
    #[test]
    fn five_paused_minutes_stay_under_nine_mebibytes() {
        let start = Instant::now();
        let mut buffer = ReceiveBuffer::default();
        fill(&mut buffer, start);

        let mut drips = 0;
        while let Some(at) = buffer.drip_at() {
            if at > start + Duration::from_secs(300) {
                break;
            }
            buffer.drip(at);
            assert!(buffer.wants_more());
            fill(&mut buffer, at);
            drips += 1;
        }

        assert_eq!(drips, 30);
        assert!(held(&mut buffer) <= 9 << 20);
    }

    #[test]
    fn unused_allowance_does_not_accumulate() {
        let now = Instant::now();
        let mut buffer = ReceiveBuffer::default();
        fill(&mut buffer, now);

        for _ in 0..10 {
            buffer.drip(now);
        }
        fill(&mut buffer, now);

        assert!(held(&mut buffer) <= BUFFER_BYTES + (256 << 10) + PACKET);
    }
}
