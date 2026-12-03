//! 미리 읽어 둔 행. I/O가 없는 자료 구조다.
//!
//! SQLite 기본 저널 모드에서는 끝까지 읽지 않은 결과가 파일의 공유 잠금을 쥐어 다른 프로그램의 쓰기를 막는다. 그래서 화면이
//! 달라고 하지 않아도 한도까지 읽어 여기에 둔다. 끝까지 읽으면 잠금이 바로 풀린다.

use std::collections::VecDeque;
use std::vec;

use dadb_core::{ChunkLimit, ResultChunk, Value};

use crate::value::{heap_bytes, wire_bytes};

/// 미리 읽어 두는 행이 쓰는 메모리의 한도. 이만큼 쌓이면 화면이 가져갈 때까지 더 읽지 않는다.
pub const READ_AHEAD_BYTES: usize = 16 * 1024 * 1024;

/// 값을 담는 블록 하나의 크기. 블록을 미리 잡은 크기만큼만 채우고 다 꺼내면 바로 돌려준다. 하나의 큰 배열로 두면
/// 늘릴 때마다 두 배가 되어 쓰는 메모리가 한도를 크게 넘는다.
const BLOCK_BYTES: usize = 64 * 1024;

/// 글자와 바이트열은 값마다 따로 할당한다. 할당기는 이 크기 단위로 잡고 이만큼을 더 쓴다(Windows 힙 기준 어림).
const ALLOCATION_UNIT: usize = 16;

pub(crate) struct ReadAhead {
    width: usize,
    /// 앞에서부터 꺼내는 중인 블록과 그 크기.
    front: vec::IntoIter<Value>,
    front_bytes: usize,
    /// 그 뒤의 블록. 행 우선으로 펼친 값이고, 한 행이 두 블록에 걸치지 않는다.
    queued: VecDeque<Vec<Value>>,
    rows: usize,
    /// 묶음 한도에 세는 크기의 합.
    wire: usize,
    /// 쓰는 메모리의 어림: 블록의 크기와 따로 할당한 글자·바이트열.
    memory: usize,
}

impl ReadAhead {
    /// `width`는 열 수이고 1 이상이다.
    pub(crate) fn new(width: usize) -> Self {
        Self {
            width,
            front: Vec::new().into_iter(),
            front_bytes: 0,
            queued: VecDeque::new(),
            rows: 0,
            wire: 0,
            memory: 0,
        }
    }

    /// 행 하나를 뒤에 붙인다. `row`의 값은 열 수만큼이다.
    pub(crate) fn push(&mut self, row: impl Iterator<Item = Value>) {
        let block_values = (BLOCK_BYTES / (self.width * size_of::<Value>())).max(1) * self.width;
        let block = match self.queued.back_mut() {
            Some(block) if block.len() < block_values => block,
            _ => {
                self.memory += block_values * size_of::<Value>();
                self.queued.push_back_mut(Vec::with_capacity(block_values))
            }
        };
        let start = block.len();
        for value in row {
            self.wire += wire_bytes(&value);
            self.memory += allocated_bytes(&value);
            block.push(value);
        }
        debug_assert_eq!(block.len(), start + self.width);
        self.rows += 1;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// 한도만큼 쌓였는지.
    pub(crate) fn is_full(&self) -> bool {
        self.memory >= READ_AHEAD_BYTES
    }

    /// 쌓아 둔 행을 모두 버린다.
    pub(crate) fn clear(&mut self) {
        *self = Self::new(self.width);
    }

    /// 더 읽지 않아도 `limit`에 닿는 묶음을 낼 수 있는지.
    pub(crate) fn fills(&self, limit: ChunkLimit) -> bool {
        self.rows >= limit.rows.max(1) || (!self.is_empty() && self.wire >= limit.bytes)
    }

    /// 앞에서 `limit`까지 꺼낸다. 적어도 한 행이고, 쌓인 행이 없으면 `None`이다.
    pub(crate) fn take(&mut self, limit: ChunkLimit) -> Option<ResultChunk> {
        let most = self.rows.min(limit.rows.max(1));
        if most == 0 {
            return None;
        }
        let mut values = Vec::with_capacity(most * self.width);
        let mut wire = 0;
        for _ in 0..most {
            let start = values.len();
            self.take_row(&mut values);
            for value in &values[start..] {
                wire += wire_bytes(value);
                self.memory -= allocated_bytes(value);
            }
            self.rows -= 1;
            if wire >= limit.bytes {
                break;
            }
        }
        self.wire -= wire;
        Some(ResultChunk::new(self.width, values).expect("행마다 열 수만큼 넣었다"))
    }

    /// 맨 앞 행의 값을 옮긴다. 쌓인 행이 있을 때만 부른다.
    fn take_row(&mut self, values: &mut Vec<Value>) {
        if self.front.len() == 0
            && let Some(block) = self.queued.pop_front()
        {
            self.memory -= self.front_bytes;
            self.front_bytes = block.capacity() * size_of::<Value>();
            self.front = block.into_iter();
        }
        values.extend(self.front.by_ref().take(self.width));
    }
}

/// 값 바깥에 따로 할당한 메모리의 어림.
fn allocated_bytes(value: &Value) -> usize {
    match heap_bytes(value) {
        0 => 0,
        bytes => bytes.next_multiple_of(ALLOCATION_UNIT) + ALLOCATION_UNIT,
    }
}

#[cfg(test)]
mod tests {
    use std::iter;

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

    /// 블록 여러 개에 걸친 행을 꺼내는 사이에 더 붙여도 순서가 맞는다.
    #[test]
    fn order_holds_across_blocks() {
        let mut ahead = ReadAhead::new(3);
        let (mut pushed, mut taken) = (0_i64, 0_i64);
        while pushed < 20_000 {
            for _ in 0..700 {
                ahead.push((0..3).map(|col| Value::Int(pushed * 3 + col)));
                pushed += 1;
            }
            let chunk = ahead.take(limit(650, usize::MAX)).unwrap();
            for row in 0..chunk.row_count() {
                assert_eq!(chunk.row(row).unwrap()[2], Value::Int(taken * 3 + 2));
                taken += 1;
            }
        }
        while let Some(chunk) = ahead.take(limit(1_000, usize::MAX)) {
            taken += i64::try_from(chunk.row_count()).unwrap();
        }
        assert_eq!(taken, pushed);
        assert_eq!((ahead.rows, ahead.wire), (0, 0));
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

    /// 값 하나가 실제로 쓰는 메모리(값 24바이트, 글자는 따로 할당한 32바이트)로 센다.
    #[test]
    fn full_counts_the_memory_small_values_really_use() {
        for (value, bytes) in [
            (Value::Int(1), 24),
            (Value::Null, 24),
            (Value::Text("a".into()), 24 + 32),
        ] {
            let mut ahead = ReadAhead::new(1);
            while !ahead.is_full() {
                ahead.push(iter::once(value.clone()));
            }

            let used = ahead.rows * bytes;
            assert!(
                (READ_AHEAD_BYTES * 9 / 10..=READ_AHEAD_BYTES).contains(&used),
                "{value:?}: {used}"
            );
        }
    }

    #[test]
    fn taking_rows_makes_room() {
        let mut ahead = ReadAhead::new(1);
        while !ahead.is_full() {
            ahead.push(iter::once(Value::Bytes(vec![0; 1_000].into())));
        }

        ahead.take(limit(1_000, usize::MAX));

        assert!(!ahead.is_full());
        while ahead.take(limit(1_000, usize::MAX)).is_some() {}
        // 마지막에 꺼낸 블록만 남는다.
        assert!(ahead.memory <= super::BLOCK_BYTES, "{}", ahead.memory);
    }
}
