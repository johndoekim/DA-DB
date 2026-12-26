//! 트랜잭션 안의 읽기를 취소해도 트랜잭션이 남게 저장점을 둔다(#122).
//!
//! 서버는 트랜잭션 안의 문장이 취소되면 트랜잭션 전체를 실패시킨다. 되돌려도 잃을 것이 없는 읽기
//! ([`dadb_core::is_undoable_read`]) 앞에 저장점을 두고, 취소되면 그 앞으로 되돌린다.
//!
//! 저장점은 그런 읽기마다 새로 두고, 다음 문장을 보내기 전에 푼다. 그래서 늘 가장 안쪽에 있어 사용자의 저장점과 엇갈리지
//! 않고, 쓰기와 이미 끝난 읽기는 저장점 밖에 남는다. 끝난 읽기도 밖에 두는 것은 뷰 뒤의 함수처럼 SQL만 보고 가리지
//! 못하는 쓰기가 있을 수 있어서다.

use std::sync::atomic::{AtomicBool, Ordering};

use dadb_core::{QueryError, TransactionStatus};

use crate::connection::{Asking, PgConnection, from_server, settled};
use crate::error::query_error;

/// 되돌리기를 다시 해 보는 횟수. 늦게 닿은 취소가 되돌리는 문장에 걸릴 수 있다.
const UNDO_TRIES: usize = 3;

/// 우리 저장점이 열려 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Point {
    /// 열려 있고 가장 안쪽이다.
    Open,
    /// 없다.
    Closed,
}

/// 문장 앞에 보낼 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Prelude {
    /// 보낼 문장들. 없으면 `None`이다.
    pub sql: Option<&'static str>,
    /// 그 뒤의 저장점.
    pub point: Point,
}

/// 문장 앞에 보낼 것을 정한다. `begin`은 수동 커밋의 `BEGIN`이 필요한지, `in_transaction`은 이미 트랜잭션 안인지,
/// `point`는 지금 저장점, `undoable`은 이 문장이 되돌려도 잃을 것이 없는 읽기인지다.
///
/// 트랜잭션 안이 아니면 저장점은 이미 없다. 실패한 트랜잭션에서는 풀 수 없고, 사용자가 그 상태를 벗어나는 길은 모두 우리
/// 저장점을 없앤다.
pub(crate) fn prelude(begin: bool, in_transaction: bool, point: Point, undoable: bool) -> Prelude {
    let (sql, point) = match (begin, in_transaction, point, undoable) {
        (true, _, _, true) => (Some("BEGIN; SAVEPOINT dadb_read"), Point::Open),
        (true, _, _, false) => (Some("BEGIN"), Point::Closed),
        (false, true, Point::Closed, true) => (Some("SAVEPOINT dadb_read"), Point::Open),
        (false, true, Point::Open, true) => (
            Some("RELEASE SAVEPOINT dadb_read; SAVEPOINT dadb_read"),
            Point::Open,
        ),
        (false, true, Point::Open, false) => (Some("RELEASE SAVEPOINT dadb_read"), Point::Closed),
        (false, true, Point::Closed, false) | (false, false, _, _) => (None, Point::Closed),
    };
    Prelude { sql, point }
}

/// 연결의 저장점 표시. 결과 스트림이 연결을 빌린 동안에도 바꾼다.
pub(crate) struct ReadPoint(AtomicBool);

impl ReadPoint {
    pub(crate) fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    pub(crate) fn get(&self) -> Point {
        if self.0.load(Ordering::SeqCst) {
            Point::Open
        } else {
            Point::Closed
        }
    }

    pub(crate) fn set(&self, point: Point) {
        self.0.store(point == Point::Open, Ordering::SeqCst);
    }
}

impl PgConnection {
    /// 문장 하나를 다 받았거나 에러로 끝났다. 취소됐으면 저장점으로 되돌리고, 붙잡아 둔 실패를 상태 칸에 보인다. 실행 계획을
    /// 묻던 것(#163)이면 다른 에러도 되돌린다. 계획만 보려다 커밋하지 않은 변경을 잃지 않게 한다.
    ///
    /// 아직 응답이 남은 채 놓은 결과(값 해석 실패 등)와, 취소 뒤의 상태가 [`crate::ready::SETTLE_LIMIT`] 안에 오지 않은
    /// 읽기는 다음 문장 앞에서 되돌린다([`Self::undo_read`]). 그때까지 실패를 붙잡아 둔다.
    pub(crate) async fn end_read(&self, error: Option<&QueryError>) {
        if self.ready.is_abandoned() {
            return;
        }
        let undoes = match error {
            Some(QueryError::Cancelled) => true,
            Some(_) => self.asking == Asking::Plan,
            None => false,
        };
        if undoes {
            if !self.ready.is_settled() {
                return;
            }
            self.undo_read().await;
        }
        self.ready.release_failure();
    }

    /// 결과를 끝낸 에러가 `failure`에 있으면 끝맺고 돌려준다. 없으면 `Ok`다.
    ///
    /// 도중에 버려져도 된다. 에러가 `failure`에 남아 다음에 부를 때 이어서 끝맺고, 부르지 않고 결과를 놓으면 다음 문장
    /// 앞에서 되돌린다.
    pub(crate) async fn end_failed(
        &self,
        failure: &mut Option<QueryError>,
    ) -> Result<(), QueryError> {
        if let Some(err) = failure.as_ref() {
            if from_server(err) {
                self.ready.settle().await;
            }
            self.end_read(Some(err)).await;
        }
        failure.take().map_or(Ok(()), Err)
    }

    /// 저장점이 열려 있고 트랜잭션이 실패했으면 저장점으로 되돌린다. 저장점은 열린 채로 둔다.
    ///
    /// 되돌리지 못하면 트랜잭션은 실패한 채로 남는다. 부른 쪽은 이미 알릴 에러가 있고, 상태 칸이 실패를 보인다.
    pub(crate) async fn undo_read(&self) {
        for _ in 0..UNDO_TRIES {
            if self.read_point.get() == Point::Closed
                || self.ready.server_status() != TransactionStatus::Failed
            {
                return;
            }
            let undone = self
                .client
                .batch_execute("ROLLBACK TO SAVEPOINT dadb_read")
                .await
                .map_err(|err| query_error(err, &self.cancel));
            match settled(undone, &self.ready).await {
                Ok(()) => return,
                // 늦게 닿은 취소다. 취소 표시가 이미 지워졌으면 서버 에러로 보인다.
                Err(err) if from_server(&err) => {}
                Err(_) => break,
            }
        }
        self.read_point.set(Point::Closed);
    }
}

#[cfg(test)]
mod tests {
    use super::{Point, prelude};

    #[test]
    fn prelude_keeps_our_savepoint_innermost() {
        use Point::{Closed, Open};
        // (BEGIN 필요, 트랜잭션 안, 저장점, 되돌릴 수 있는 읽기) → (보낼 것, 그 뒤 저장점)
        let cases = [
            (
                (true, false, Closed, true),
                Some("BEGIN; SAVEPOINT dadb_read"),
                Open,
            ),
            ((true, false, Closed, false), Some("BEGIN"), Closed),
            (
                (false, true, Closed, true),
                Some("SAVEPOINT dadb_read"),
                Open,
            ),
            (
                (false, true, Open, true),
                Some("RELEASE SAVEPOINT dadb_read; SAVEPOINT dadb_read"),
                Open,
            ),
            (
                (false, true, Open, false),
                Some("RELEASE SAVEPOINT dadb_read"),
                Closed,
            ),
            ((false, true, Closed, false), None, Closed),
            // 트랜잭션 밖이거나 실패한 트랜잭션. 남은 표시만 지운다.
            ((false, false, Closed, true), None, Closed),
            ((false, false, Open, false), None, Closed),
        ];
        for ((begin, inside, point, undoable), sql, after) in cases {
            let got = prelude(begin, inside, point, undoable);
            assert_eq!(
                (got.sql, got.point),
                (sql, after),
                "{begin} {inside} {point:?} {undoable}"
            );
        }
    }
}
