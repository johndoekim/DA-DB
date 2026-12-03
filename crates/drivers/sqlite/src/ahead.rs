//! 미리 읽어 둔 행. I/O가 없는 자료 구조다.
//!
//! SQLite 기본 저널 모드에서는 끝까지 읽지 않은 결과가 파일의 공유 잠금을 쥐어 다른 프로그램의 쓰기를 막는다. 그래서 화면이
//! 달라고 하지 않아도 한도까지 읽어 여기에 둔다. 끝까지 읽으면 잠금이 바로 풀린다.

use std::collections::VecDeque;

use dadb_core::{ChunkLimit, ResultChunk, Value};

use crate::value::{heap_bytes, wire_bytes};

/// 미리 읽어 두는 값의 메모리 어림 한도. 이만큼 쌓이면 화면이 가져갈 때까지 더 읽지 않는다.
pub const READ_AHEAD_BYTES: usize = 16 * 1024 * 1024;

/// 행 하나의 크기.
struct RowSize {
    /// 묶음 한도에 세는 크기.
    wire: usize,
    /// 메모리 어림.
    memory: usize,
}

pub(crate) struct ReadAhead {
    width: usize,
    /// 행 우선으로 펼친 값.
    values: VecDeque<Value>,
    rows: VecDeque<RowSize>,
    /// `rows`의 합.
    total: RowSize,
}

impl ReadAhead {
    /// `width`는 열 수이고 1 이상이다.
    pub(crate) fn new(width: usize) -> Self {
        Self {
            width,
            values: VecDeque::new(),
            rows: VecDeque::new(),
            total: RowSize { wire: 0, memory: 0 },
        }
    }

    /// 행 하나를 뒤에 붙인다. `row`의 값은 열 수만큼이다.
    pub(crate) fn push(&mut self, row: impl Iterator<Item = Value>) {
        let start = self.values.len();
        self.values.extend(row);
        debug_assert_eq!(self.values.len(), start + self.width);
        let mut size = RowSize {
            wire: 0,
            memory: self.width * size_of::<Value>(),
        };
        for value in self.values.range(start..) {
            size.wire += wire_bytes(value);
            size.memory += heap_bytes(value);
        }
        self.total.wire += size.wire;
        self.total.memory += size.memory;
        self.rows.push_back(size);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// 한도만큼 쌓였는지.
    pub(crate) fn is_full(&self) -> bool {
        self.total.memory >= READ_AHEAD_BYTES
    }

    /// 더 읽지 않아도 `limit`에 닿는 묶음을 낼 수 있는지.
    pub(crate) fn fills(&self, limit: ChunkLimit) -> bool {
        self.rows.len() >= limit.rows.max(1) || (!self.is_empty() && self.total.wire >= limit.bytes)
    }

    /// 앞에서 `limit`까지 꺼낸다. 적어도 한 행이고, 쌓인 행이 없으면 `None`이다.
    pub(crate) fn take(&mut self, limit: ChunkLimit) -> Option<ResultChunk> {
        let mut count = 0;
        let mut taken = RowSize { wire: 0, memory: 0 };
        for row in self.rows.iter().take(limit.rows.max(1)) {
            count += 1;
            taken.wire += row.wire;
            taken.memory += row.memory;
            if taken.wire >= limit.bytes {
                break;
            }
        }
        if count == 0 {
            return None;
        }
        self.rows.drain(..count);
        self.total.wire -= taken.wire;
        self.total.memory -= taken.memory;
        let values = self.values.drain(..count * self.width).collect();
        Some(ResultChunk::new(self.width, values).expect("행마다 열 수만큼 넣었다"))
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{ChunkLimit, Value};

    use super::{READ_AHEAD_BYTES, ReadAhead};

    fn limit(rows: usize, bytes: usize) -> ChunkLimit {
        ChunkLimit { rows, bytes }
    }

    fn numbered(count: i64) -> ReadAhead {
        let mut ahead = ReadAhead::new(2);
        for i in 0..count {
            ahead.push([Value::Int(i), Value::Text("ab".into())].into_iter());
        }
        ahead
    }

    #[test]
    fn takes_rows_in_order_up_to_the_row_limit() {
        let mut ahead = numbered(5);

        let chunk = ahead.take(limit(2, usize::MAX)).unwrap();
        assert_eq!(chunk.row_count(), 2);
        assert_eq!(chunk.row(1).unwrap()[0], Value::Int(1));
        let chunk = ahead.take(limit(10, usize::MAX)).unwrap();
        assert_eq!(chunk.row_count(), 3);
        assert_eq!(chunk.row(0).unwrap()[0], Value::Int(2));
        assert!(ahead.is_empty());
        assert_eq!(ahead.take(limit(10, usize::MAX)), None);
    }

    #[test]
    fn byte_limit_includes_the_row_that_reaches_it() {
        // 한 행이 10바이트다.
        let mut ahead = numbered(5);
        assert_eq!(ahead.take(limit(10, 11)).unwrap().row_count(), 2);
        assert_eq!(ahead.take(limit(0, 0)).unwrap().row_count(), 1);
    }

    #[test]
    fn fills_when_either_limit_is_reached() {
        let ahead = numbered(3);
        assert!(ahead.fills(limit(3, usize::MAX)));
        assert!(!ahead.fills(limit(4, usize::MAX)));
        assert!(ahead.fills(limit(4, 30)));
        assert!(!ahead.fills(limit(4, 31)));
        assert!(
            !numbered(0).fills(limit(0, 0)),
            "행이 없으면 낼 묶음이 없다"
        );
    }

    #[test]
    fn full_counts_memory_and_empties_when_taken() {
        let mut ahead = ReadAhead::new(1);
        let half = READ_AHEAD_BYTES / 2;
        ahead.push(std::iter::once(Value::Bytes(vec![0; half].into())));
        assert!(!ahead.is_full());
        ahead.push(std::iter::once(Value::Bytes(vec![0; half].into())));
        assert!(ahead.is_full());

        ahead.take(limit(1, usize::MAX));

        assert!(!ahead.is_full());
    }
}
