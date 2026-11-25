//! 쿼리 결과의 열 정보, 결과 묶음, 묶음을 모은 행 저장소.
//!
//! 드라이버는 결과를 몇백~천 행씩 [`ResultChunk`]로 넘기고, 결과 표는 [`ResultRows`]만 본다.

use std::sync::Arc;

use crate::value::Value;

/// 열의 값이 주로 오는 [`Value`] 변형. DB와 상관없이 화면이 열 너비와 정렬을 정할 때 쓴다.
///
/// NULL은 어느 열에서나 [`Value::Null`]로 온다. 특수 값은 다른 변형으로 올 수 있다(예:
/// PostgreSQL `date` 열의 `infinity`는 [`Value::Other`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    /// [`Value::Bool`]
    Bool,
    /// [`Value::Int`]
    Int,
    /// [`Value::Float`]
    Float,
    /// [`Value::Decimal`]
    Decimal,
    /// [`Value::Text`]
    Text,
    /// [`Value::Json`]
    Json,
    /// [`Value::Bytes`]
    Bytes,
    /// [`Value::Uuid`]
    Uuid,
    /// [`Value::Date`]
    Date,
    /// [`Value::Time`]
    Time,
    /// [`Value::Timestamp`]
    Timestamp,
    /// [`Value::TimestampTz`]
    TimestampTz,
    /// [`Value::TimeTz`]
    TimeTz,
    /// [`Value::Interval`]
    Interval,
    /// [`Value::Inet`]
    Inet,
    /// [`Value::Array`]
    Array,
    /// [`Value::Range`]
    Range,
    /// [`Value::Multirange`]
    Multirange,
    /// [`Value::Composite`]
    Composite,
    /// [`Value::Other`]
    Other,
}

/// 결과의 열 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnInfo {
    /// 열 이름.
    pub name: Box<str>,
    /// DB가 알려 준 타입 이름(예: `int8`, `timestamptz`). 머리글에 보여 줄 때 쓴다.
    pub db_type: Box<str>,
    /// 값 종류. 드라이버가 DB 타입에서 정한다.
    pub kind: ColumnKind,
}

impl ColumnInfo {
    /// 열 이름, DB 타입 이름, 값 종류로 만든다.
    pub fn new(name: impl Into<Box<str>>, db_type: impl Into<Box<str>>, kind: ColumnKind) -> Self {
        Self {
            name: name.into(),
            db_type: db_type.into(),
            kind,
        }
    }
}

/// 결과 묶음이나 저장소를 만들 때 생기는 오류. 모두 드라이버가 값을 잘못 넘긴 경우다.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ResultError {
    /// 열이 하나도 없다.
    #[error("열이 하나도 없는 결과 묶음은 만들 수 없다")]
    ZeroWidth,
    /// 값 개수가 열 수의 배수가 아니다.
    #[error("값 {len}개는 열 {width}개로 나누어떨어지지 않는다")]
    RaggedChunk {
        /// 열 수.
        width: usize,
        /// 값 개수.
        len: usize,
    },
    /// 묶음의 열 수가 결과의 열 수와 다르다.
    #[error("결과의 열은 {expected}개인데 묶음의 열은 {actual}개다")]
    WidthMismatch {
        /// 결과의 열 수.
        expected: usize,
        /// 묶음의 열 수.
        actual: usize,
    },
}

/// 결과 행 몇백~천 개를 행 우선으로 펼쳐 담은 묶음. 묶음마다 할당이 한 번이다.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultChunk {
    width: usize,
    values: Vec<Value>,
}

impl ResultChunk {
    /// 열 수와 행 우선으로 펼친 값으로 만든다.
    ///
    /// # Errors
    ///
    /// 열 수가 0이면 [`ResultError::ZeroWidth`], 값 개수가 열 수의 배수가 아니면
    /// [`ResultError::RaggedChunk`].
    pub fn new(width: usize, values: Vec<Value>) -> Result<Self, ResultError> {
        if width == 0 {
            return Err(ResultError::ZeroWidth);
        }
        if !values.len().is_multiple_of(width) {
            return Err(ResultError::RaggedChunk {
                width,
                len: values.len(),
            });
        }
        Ok(Self { width, values })
    }

    /// 열 수.
    #[must_use]
    pub const fn width(&self) -> usize {
        self.width
    }

    /// 행 수.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.values.len() / self.width
    }

    /// `ix`번째 행의 값들. 범위 밖이면 `None`.
    #[must_use]
    pub fn row(&self, ix: usize) -> Option<&[Value]> {
        let start = ix.checked_mul(self.width)?;
        self.values.get(start..start.checked_add(self.width)?)
    }
}

/// 열 정보와 받은 결과 묶음을 모아 두고, 행 번호로 셀을 찾는 저장소.
///
/// 묶음마다 크기가 달라도 된다. 셀을 찾을 때는 묶음 시작 행 번호를 이진 탐색한다.
#[derive(Debug, Clone)]
pub struct ResultRows {
    columns: Arc<[ColumnInfo]>,
    chunks: Vec<ResultChunk>,
    /// `chunks[i]`의 첫 행 번호. 오름차순.
    chunk_starts: Vec<usize>,
    row_count: usize,
}

impl ResultRows {
    /// 열 정보만 있는 빈 저장소를 만든다.
    #[must_use]
    pub fn new(columns: Arc<[ColumnInfo]>) -> Self {
        Self {
            columns,
            chunks: Vec::new(),
            chunk_starts: Vec::new(),
            row_count: 0,
        }
    }

    /// 묶음을 뒤에 붙인다. 행이 없는 묶음은 붙이지 않고 성공으로 본다.
    ///
    /// # Errors
    ///
    /// 묶음의 열 수가 결과의 열 수와 다르면 [`ResultError::WidthMismatch`]. 이때 저장소는 바뀌지 않는다.
    pub fn push_chunk(&mut self, chunk: ResultChunk) -> Result<(), ResultError> {
        if chunk.width() != self.columns.len() {
            return Err(ResultError::WidthMismatch {
                expected: self.columns.len(),
                actual: chunk.width(),
            });
        }
        if chunk.row_count() == 0 {
            return Ok(());
        }
        self.chunk_starts.push(self.row_count);
        self.row_count += chunk.row_count();
        self.chunks.push(chunk);
        Ok(())
    }

    /// 열 정보.
    #[must_use]
    pub fn columns(&self) -> &[ColumnInfo] {
        &self.columns
    }

    /// 지금까지 받은 행 수.
    #[must_use]
    pub const fn row_count(&self) -> usize {
        self.row_count
    }

    /// `row`행 `col`열의 값. 범위 밖이면 `None`.
    #[must_use]
    pub fn cell(&self, row: usize, col: usize) -> Option<&Value> {
        if row >= self.row_count {
            return None;
        }
        let chunk_ix = self
            .chunk_starts
            .partition_point(|&start| start <= row)
            .checked_sub(1)?;
        let start = *self.chunk_starts.get(chunk_ix)?;
        self.chunks.get(chunk_ix)?.row(row - start)?.get(col)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{ColumnInfo, ColumnKind, ResultChunk, ResultError, ResultRows};
    use crate::value::Value;

    fn ints(values: impl IntoIterator<Item = i64>) -> Vec<Value> {
        values.into_iter().map(Value::Int).collect()
    }

    fn two_columns() -> Arc<[ColumnInfo]> {
        Arc::from([
            ColumnInfo::new("a", "int8", ColumnKind::Int),
            ColumnInfo::new("b", "int8", ColumnKind::Int),
        ])
    }

    #[test]
    fn chunk_rejects_zero_width() {
        assert_eq!(ResultChunk::new(0, vec![]), Err(ResultError::ZeroWidth));
    }

    #[test]
    fn chunk_rejects_ragged_values() {
        assert_eq!(
            ResultChunk::new(3, ints(1..=4)),
            Err(ResultError::RaggedChunk { width: 3, len: 4 })
        );
    }

    #[test]
    fn chunk_splits_rows_by_width() {
        let chunk = ResultChunk::new(2, ints(1..=4)).unwrap();

        assert_eq!(chunk.row_count(), 2);
        assert_eq!(chunk.row(1), Some(&ints([3, 4])[..]));
        assert_eq!(chunk.row(2), None);
    }

    #[test]
    fn rows_find_cells_across_chunks_of_different_sizes() {
        let mut rows = ResultRows::new(two_columns());
        rows.push_chunk(ResultChunk::new(2, ints(0..6)).unwrap())
            .unwrap();
        rows.push_chunk(ResultChunk::new(2, ints(100..104)).unwrap())
            .unwrap();

        assert_eq!(rows.row_count(), 5);
        assert_eq!(rows.cell(3, 1), Some(&Value::Int(101)));
        assert_eq!(rows.cell(2, 0), Some(&Value::Int(4)));
        assert_eq!(rows.cell(5, 0), None);
        assert_eq!(rows.cell(0, 2), None);
    }

    #[test]
    fn rows_reject_chunk_with_other_width() {
        let mut rows = ResultRows::new(two_columns());

        let result = rows.push_chunk(ResultChunk::new(3, ints(0..3)).unwrap());

        assert_eq!(
            result,
            Err(ResultError::WidthMismatch {
                expected: 2,
                actual: 3
            })
        );
        assert_eq!(rows.row_count(), 0);
    }

    #[test]
    fn rows_accept_empty_chunk() {
        let mut rows = ResultRows::new(two_columns());

        let result = rows.push_chunk(ResultChunk::new(2, vec![]).unwrap());

        assert_eq!(result, Ok(()));
        assert_eq!(rows.row_count(), 0);
        assert_eq!(rows.cell(0, 0), None);
    }
}
