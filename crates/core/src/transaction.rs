//! 연결의 트랜잭션 상태.

use std::sync::atomic::{AtomicU8, Ordering};

/// 연결의 트랜잭션 상태. 서버(SQLite는 엔진)가 마지막으로 알려 준 값이다.
///
/// 화면은 연결을 버리기 전에 이 값으로 물을지 정한다. 연결을 버리면 서버가 열린 트랜잭션을 롤백한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransactionStatus {
    /// 트랜잭션 밖. 문장마다 자동으로 커밋된다.
    #[default]
    Idle,
    /// 트랜잭션 안(`BEGIN` 뒤, MySQL `autocommit = 0`에서 문장을 실행한 뒤 등). 아직 커밋하지 않았다.
    InTransaction,
    /// 실패한 트랜잭션(PostgreSQL). `ROLLBACK`이나 `ROLLBACK TO SAVEPOINT`까지 서버가 문장을 거절한다.
    Failed,
}

impl TransactionStatus {
    const fn to_u8(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::InTransaction => 1,
            Self::Failed => 2,
        }
    }

    const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::InTransaction,
            2 => Self::Failed,
            _ => Self::Idle,
        }
    }
}

/// 커밋 방식(#63).
///
/// 자동 커밋은 트랜잭션 밖의 문장마다 커밋된다. 수동 커밋은 트랜잭션 밖에서 문장을 실행하면 트랜잭션이 열리고,
/// `COMMIT`이나 `ROLLBACK`으로 끝낼 때까지 이어진다. PostgreSQL 서버와 SQLite 엔진에는 자동 커밋 끄기가 없어
/// 드라이버가 문장 앞에 `BEGIN`을 보낸다([`crate::begins_implicitly`]). MySQL 드라이버는 `SET autocommit`을 쓴다(DDL은
/// 그래도 저절로 커밋된다).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CommitMode {
    /// 자동 커밋. 트랜잭션 밖의 문장마다 커밋된다.
    #[default]
    Auto,
    /// 수동 커밋. `COMMIT`이나 `ROLLBACK`까지 트랜잭션이 이어진다.
    Manual,
}

/// 연결과 따로 트랜잭션 상태를 읽는 칸. [`Connection::transaction_watch`](crate::Connection::transaction_watch)로
/// 받는다.
///
/// 드라이버가 서버 응답을 받을 때 바꾸고, 화면은 언제든(다른 스레드에서, 결과 스트림이 연결을 빌리는 동안에도)
/// 읽는다.
#[derive(Debug, Default)]
pub struct TransactionWatch(AtomicU8);

impl TransactionWatch {
    /// [`TransactionStatus::Idle`]로 시작하는 칸.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 지금 상태.
    #[must_use]
    pub fn get(&self) -> TransactionStatus {
        TransactionStatus::from_u8(self.0.load(Ordering::SeqCst))
    }

    /// 상태를 바꾼다. 드라이버가 부른다.
    pub fn set(&self, status: TransactionStatus) {
        self.0.store(status.to_u8(), Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::{TransactionStatus, TransactionWatch};

    #[test]
    fn watch_starts_idle_and_keeps_last_set() {
        let watch = TransactionWatch::new();
        assert_eq!(watch.get(), TransactionStatus::Idle);

        for status in [
            TransactionStatus::InTransaction,
            TransactionStatus::Failed,
            TransactionStatus::Idle,
        ] {
            watch.set(status);
            assert_eq!(watch.get(), status);
        }
    }
}
