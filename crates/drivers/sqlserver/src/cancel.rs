//! 취소: 같은 연결로 Attention을 보낸다. 다른 드라이버처럼 연결을 따로 맺지 않는다.
//!
//! 쓰기 쪽([`Link`])을 연결과 취소 핸들이 잠금 하나로 나눠 쓴다. 잠금 안에 "응답을 기다리는 요청이 있는지"와 "Attention을
//! 보냈는지"가 함께 있어, 요청이 없으면 보내지 않고, 보냈으면 연결이 확인 응답까지 읽은 뒤에만 다음 요청을 보낸다. 순서가 한
//! 연결 안에서 정해지므로 늦은 취소가 다음 문장을 멈추는 일이 없다.
//!
//! **문장과 거의 동시에 닿은 Attention은 듣지 않는다.** SQL Server 2025는 문장을 시작하기 전(0.3 ms쯤)에 온 것을 문장이 끝난
//! 뒤에야 본다. 한 번 더 보내도 같고, 둘을 바로 이어 보내면 연결을 끊는다(2022도). 그래서 요청마다 한 번만, 문장을 보낸 지
//! [`SETTLE`]이 지난 뒤에 보낸다. 2022는 그런 것을 에러 3980으로 끝낸다.

use std::io;
use std::sync::Weak;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dadb_core::{CancelError, CancelHandle, tr};
use tokio::io::WriteHalf;
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::packet::{Message, Sender};
use crate::stream::Stream;

/// 취소 전체 시간 제한. 세션은 나가 있는 취소를 최대 5초 기다린 뒤 다음 문장을 보내므로 그보다 짧게 둔다.
pub const CANCEL_TIMEOUT: Duration = Duration::from_secs(4);

/// 문장을 보내고 취소를 보내기까지 두는 시간. 사용자가 누르는 취소는 대개 이보다 늦어 기다리지 않는다.
const SETTLE: Duration = Duration::from_millis(100);

/// 기다린다. 0이면 바로 돌아온다(`sleep`은 0이어도 타이머 눈금까지, Windows에서 최대 15 ms를 기다린다).
async fn pause(wait: Duration) {
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
}

/// 쓰기 쪽과 그 순서를 정하는 상태.
pub(crate) struct Link {
    sender: Sender<WriteHalf<Stream>>,
    /// 보낸(보내는 중인) 요청의 응답을 다 읽지 않았다.
    in_flight: bool,
    /// 그 요청에 Attention을 보냈다. 확인 응답(`DONE_ATTN`)이 온다.
    attention: bool,
    /// 지금까지 보낸 요청의 수. 기다렸다 취소할 때 같은 요청인지 본다.
    requests: u64,
    /// 요청을 다 보낸 때.
    sent: Instant,
}

impl Link {
    pub(crate) fn new(sender: Sender<WriteHalf<Stream>>) -> Self {
        Self {
            sender,
            in_flight: false,
            attention: false,
            requests: 0,
            sent: Instant::now(),
        }
    }

    /// 문장을 보낸다. 버려지면 [`Link::finish_sending`]이 마저 보낸다.
    pub(crate) async fn send_batch(&mut self, payload: &[u8]) -> io::Result<()> {
        // 보내기 전부터 응답을 기다리는 것으로 둔다. 여기서 버려져도 다음 문장이 마저 보내고 답을 받아서 버린다.
        self.in_flight = true;
        self.requests += 1;
        self.sender.send(Message::SqlBatch, payload).await?;
        self.sent = Instant::now();
        Ok(())
    }

    /// 보내다 버려진 바이트(문장이나 Attention)를 마저 보낸다.
    pub(crate) async fn finish_sending(&mut self) -> io::Result<()> {
        if self.sender.is_sending() {
            self.sender.finish().await?;
            self.sent = Instant::now();
        }
        Ok(())
    }

    /// 응답을 끝까지 읽었다. 취소의 확인이 아직 남았으면 `true`다. `acknowledged`는 확인을 이미 읽었는지다.
    pub(crate) fn response_ended(&mut self, acknowledged: bool) -> bool {
        let waiting = self.attention && !acknowledged;
        self.in_flight = waiting;
        self.attention = waiting;
        waiting
    }

    /// 취소할 요청이 있으면, 보내도 되는 때까지 남은 시간.
    fn cancellable_in(&self) -> Option<Duration> {
        (self.in_flight && !self.attention).then(|| SETTLE.saturating_sub(self.sent.elapsed()))
    }

    /// 취소할 요청이 있으면 때를 기다려 Attention을 보낸다. 보내다 버려지면 [`Link::finish_sending`]이 마저 보낸다.
    pub(crate) async fn interrupt(&mut self) -> io::Result<()> {
        let Some(wait) = self.cancellable_in() else {
            return Ok(());
        };
        pause(wait).await;
        self.attention = true;
        self.sender.send(Message::Attention, &[]).await
    }
}

/// 연결 하나의 취소 핸들. 연결을 버리면 소켓이 닫히도록 쓰기 쪽은 약한 참조로 든다.
pub(crate) struct SqlServerCancelHandle {
    link: Weak<Mutex<Link>>,
    /// 사용자가 취소를 요청했다.
    requested: AtomicBool,
}

impl SqlServerCancelHandle {
    pub(crate) fn new(link: Weak<Mutex<Link>>) -> Self {
        Self {
            link,
            requested: AtomicBool::new(false),
        }
    }

    pub(crate) fn was_requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl CancelHandle for SqlServerCancelHandle {
    fn reset(&self) {
        self.requested.store(false, Ordering::SeqCst);
    }

    async fn cancel(&self) -> Result<(), CancelError> {
        // 큰 SQL을 보내는 동안에는 연결이 잠금을 쥐고 있다. 그때는 연결이 다 보낸 뒤 이 표시를 보고 스스로 멈춘다.
        self.requested.store(true, Ordering::SeqCst);
        let Some(link) = self.link.upgrade() else {
            return Ok(());
        };
        let interrupted = async {
            let (request, wait) = {
                let link = link.lock().await;
                (link.requests, link.cancellable_in())
            };
            // 기다리는 동안 잠금을 놓아, 그사이 끝난 문장의 결과가 늦지 않게 한다.
            pause(wait.unwrap_or_default()).await;
            let mut link = link.lock().await;
            if link.requests == request {
                link.interrupt().await?;
            }
            Ok(())
        };
        tokio::time::timeout(CANCEL_TIMEOUT, interrupted)
            .await
            .map_err(|_| {
                CancelError::Unreachable(
                    tr!(
                        "취소 요청이 시간 안에 끝나지 않았습니다",
                        "The cancel request timed out"
                    )
                    .into(),
                )
            })?
            .map_err(|err: io::Error| CancelError::Unreachable(Box::new(err)))
    }
}
