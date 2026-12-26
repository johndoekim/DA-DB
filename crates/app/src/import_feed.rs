//! 테이블에 넣을 행을 넘기는 길. 읽는 쪽(CSV 파일 #169, 다른 DB #170)이 `INSERT` 묶음을 만들어 보내고, 넣는 세션
//! (`session::import`)이 받는다.
//!
//! 묶음은 둘까지만 쌓인다. 서버가 느리면 읽기도 기다리므로 넣을 것이 많아도 메모리는 늘지 않는다.

use std::fmt;
use std::sync::Arc;

use dadb_core::{ImportBatch, QueryError, RowError, tr};
use tokio::sync::mpsc::{Receiver, Sender, channel};

use crate::csv_file::FileError;

/// 서버가 받기를 기다리는 묶음 수.
const WAITING_BATCHES: usize = 2;

/// 읽은 묶음과, 거기까지 읽은 파일의 바이트 수. 파일에서 읽지 않으면 0이다.
#[derive(Debug)]
pub struct ReadBatch {
    pub batch: ImportBatch,
    pub read: u64,
}

/// 읽는 쪽이 보내는 것. 끝이나 실패 뒤로는 없다.
#[derive(Debug)]
pub enum FeedStep {
    Batch(ReadBatch),
    /// 끝까지 읽었다. 이것 없이 길이 닫히면 읽던 쪽이 죽은 것이라, 받은 것만 넣고 끝내면 안 된다.
    End,
    Failed(FeedError),
}

/// 넣을 행을 끝까지 읽지 못한 까닭.
#[derive(Debug)]
pub enum FeedError {
    File(FileError),
    Source(SourceError),
    /// 읽던 쪽이 끝을 알리지 않고 사라졌다.
    Stopped,
}

/// 다른 DB에서 읽지 못한 까닭(#170). 글은 화면에 그대로 보인다.
#[derive(Debug)]
pub enum SourceError {
    /// 보내는 서버가 실패를 알렸거나 연결이 끊겼다.
    Query(Arc<QueryError>),
    /// 창에서 고른 뒤에 결과의 열이 바뀌었다. 다른 열에 넣을 수 있다.
    ColumnsChanged,
    /// 받는 열에 담을 수 없는 값이다.
    Row(RowError),
}

impl FeedError {
    /// 읽지 못한 줄이나 행. 그것과 상관없는 까닭이면 `None`이다.
    pub fn line(&self) -> Option<u64> {
        match self {
            Self::File(error) => error.line(),
            Self::Source(SourceError::Row(error)) => Some(error.line),
            Self::Source(SourceError::Query(_) | SourceError::ColumnsChanged) | Self::Stopped => {
                None
            }
        }
    }
}

impl fmt::Display for FeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(error) => error.fmt(f),
            Self::Source(SourceError::Query(error)) => {
                f.write_str(&crate::query_state::query_error_text(error))
            }
            Self::Source(SourceError::ColumnsChanged) => f.write_str(tr!(
                "창을 연 뒤에 보내는 쪽의 열이 바뀌었습니다. 창을 닫고 다시 여세요",
                "The source columns changed after this dialog opened. Close it and open it again"
            )),
            Self::Source(SourceError::Row(error)) => error.fmt(f),
            Self::Stopped => f.write_str(tr!(
                "읽기가 도중에 멈췄습니다",
                "Reading stopped unexpectedly"
            )),
        }
    }
}

pub type FeedSender = Sender<FeedStep>;
pub type FeedReceiver = Receiver<FeedStep>;

pub fn feed_channel() -> (FeedSender, FeedReceiver) {
    channel(WAITING_BATCHES)
}
