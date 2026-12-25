//! 쿼리 결과의 열 정보, 결과 묶음, 묶음을 모은 행 저장소.
//!
//! 드라이버는 결과를 몇백~천 행씩 [`ResultChunk`]로 넘기고, 결과 표는 [`ResultRows`]만 본다.

use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

use crate::value::{FixedOffset, Value, compare_values, order_text};
use crate::{tr, tr_format};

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
    /// 이 열이 온 테이블 열(#70). 식·집계·상수처럼 테이블 열에서 오지 않았거나 드라이버가 모르면 `None`이다.
    pub origin: Option<ColumnOrigin>,
}

impl ColumnInfo {
    /// 열 이름, DB 타입 이름, 값 종류로 만든다. 출처는 없다([`ColumnInfo::with_origin`]).
    pub fn new(name: impl Into<Box<str>>, db_type: impl Into<Box<str>>, kind: ColumnKind) -> Self {
        Self {
            name: name.into(),
            db_type: db_type.into(),
            kind,
            origin: None,
        }
    }

    /// 출처를 붙인다.
    #[must_use]
    pub fn with_origin(self, origin: Option<ColumnOrigin>) -> Self {
        Self { origin, ..self }
    }
}

/// 결과 열이 온 테이블 열. 드라이버는 프로토콜이 바로 주는 만큼 채운다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnOrigin {
    /// 이름을 안다(MySQL 드라이버는 열 정의, SQLite 드라이버는 열 메타데이터).
    Named(OriginName),
    /// DB 안 번호만 안다(PostgreSQL 드라이버: 테이블 OID와 열 번호). 이름은
    /// [`Connection::column_origins`](crate::Connection::column_origins)로 찾는다.
    Numbered {
        /// 테이블 번호(`pg_class.oid`).
        relation: u32,
        /// 열 번호(`pg_attribute.attnum`). 시스템 열은 음수다.
        column: i16,
    },
    /// 어느 문장의 몇 번째 열인지만 안다(SQL Server 드라이버). 테이블에서 온 열인지도 아직 모른다.
    /// [`Connection::column_origins`](crate::Connection::column_origins)가 서버에 문장을 물어 찾는다.
    Described {
        /// 결과를 낸 문장. 결과의 열들이 나눠 든다.
        statement: Arc<DescribedStatement>,
        /// 결과의 열 번호(0부터).
        column: usize,
    },
}

/// 서버에 열의 출처를 물을 문장.
#[derive(Clone, PartialEq, Eq)]
pub struct DescribedStatement {
    /// 문장을 실행한 DB. 이름이 같은 다른 DB의 테이블을 가리키지 않게 견준다.
    pub database: Box<str>,
    /// 보낸 글.
    pub sql: Box<str>,
}

/// 글에는 비밀값이 들 수 있어 찍지 않는다.
impl fmt::Debug for DescribedStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DescribedStatement")
            .field("database", &self.database)
            .finish_non_exhaustive()
    }
}

impl ColumnOrigin {
    /// 이름을 아는 출처면 그 이름.
    #[must_use]
    pub fn name(&self) -> Option<&OriginName> {
        match self {
            Self::Named(name) => Some(name),
            Self::Numbered { .. } | Self::Described { .. } => None,
        }
    }
}

/// 테이블 열의 이름. DB가 준 원래 이름이고 따옴표를 붙이지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OriginName {
    /// 테이블이 있는 DB. 연결 하나가 DB를 바꿀 수 있고(`USE`) 스키마가 DB 이름이 아닌 서버(SQL Server)만 준다. 그 밖은 `None`이다.
    pub database: Option<Box<str>>,
    /// 스키마. MySQL 서버는 데이터베이스, SQLite 엔진은 `main`·`temp`·붙인 DB 이름이다.
    pub schema: Box<str>,
    /// 테이블(뷰를 읽으면 서버에 따라 뷰나 그 아래 테이블).
    pub relation: Box<str>,
    /// 열.
    pub column: Box<str>,
}

impl OriginName {
    /// 스키마, 테이블, 열 이름으로 만든다.
    pub fn new(
        schema: impl Into<Box<str>>,
        relation: impl Into<Box<str>>,
        column: impl Into<Box<str>>,
    ) -> Self {
        Self {
            database: None,
            schema: schema.into(),
            relation: relation.into(),
            column: column.into(),
        }
    }

    /// 테이블이 있는 DB를 적는다.
    #[must_use]
    pub fn in_database(mut self, database: impl Into<Box<str>>) -> Self {
        self.database = Some(database.into());
        self
    }
}

/// 결과 묶음이나 저장소를 만들 때 생기는 오류. 모두 드라이버가 값을 잘못 넘긴 경우다.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ResultError {
    /// 열이 하나도 없다.
    #[error("{}", tr!(
        "열이 하나도 없는 결과 묶음은 만들 수 없습니다",
        "A result chunk must have at least one column"
    ))]
    ZeroWidth,
    /// 값 개수가 열 수의 배수가 아니다.
    #[error("{}", tr_format!(
        "값 {len}개는 열 {width}개로 나누어떨어지지 않습니다",
        "{len} values cannot be divided evenly into {width} columns"
    ))]
    RaggedChunk {
        /// 열 수.
        width: usize,
        /// 값 개수.
        len: usize,
    },
    /// 묶음의 열 수가 결과의 열 수와 다르다.
    #[error("{}", tr_format!(
        "결과의 열은 {expected}개인데 묶음의 열은 {actual}개입니다",
        "The result has {expected} columns but the chunk has {actual}"
    ))]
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

    /// 이 묶음이 메모리에서 차지하는 대략의 바이트(값마다 [`Value::approx_bytes`]의 합). 결과 전체 메모리 상한을
    /// 셀 때 쓴다. 받을 때 한 번 센다.
    #[must_use]
    pub fn approx_bytes(&self) -> usize {
        self.values.iter().map(Value::approx_bytes).sum()
    }
}

/// 정렬 방향.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    /// 작은 값부터. NULL은 맨 뒤다.
    Ascending,
    /// 큰 값부터. NULL은 맨 앞이다.
    Descending,
}

/// 열 정보와 받은 결과 묶음을 모아 두고, 행 번호로 셀을 찾는 저장소.
///
/// 묶음마다 크기가 달라도 된다. 셀을 찾을 때는 묶음 시작 행 번호를 이진 탐색한다.
///
/// 묶음은 `Arc`로 들고 있어 `clone`이 값을 복사하지 않는다. 받아 둔 행을 다른 스레드(CSV 쓰기)에 넘길
/// 때 쓴다.
#[derive(Debug, Clone)]
pub struct ResultRows {
    columns: Arc<[ColumnInfo]>,
    chunks: Vec<Arc<ResultChunk>>,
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
        self.chunks.push(Arc::new(chunk));
        Ok(())
    }

    /// 열 정보.
    #[must_use]
    pub fn columns(&self) -> &[ColumnInfo] {
        &self.columns
    }

    /// 열 정보를 나눠 갖는다(복사하지 않는다). 다른 작업에 열 정보를 넘길 때 쓴다.
    #[must_use]
    pub fn shared_columns(&self) -> &Arc<[ColumnInfo]> {
        &self.columns
    }

    /// 지금까지 받은 행 수.
    #[must_use]
    pub const fn row_count(&self) -> usize {
        self.row_count
    }

    /// 받은 묶음의 대략 크기(바이트) 합계([`ResultChunk::approx_bytes`]). 결과 하나를 통째로 셀 때 쓴다(고정 탭).
    #[must_use]
    pub fn approx_bytes(&self) -> usize {
        self.chunks.iter().map(|chunk| chunk.approx_bytes()).sum()
    }

    /// `row`행 `col`열의 값. 범위 밖이면 `None`.
    #[must_use]
    pub fn cell(&self, row: usize, col: usize) -> Option<&Value> {
        self.row(row)?.get(col)
    }

    /// `row`행의 값(열 순서). 범위 밖이면 `None`. 한 행의 여러 칸을 읽을 때 묶음을 한 번만 찾는다.
    #[must_use]
    pub fn row(&self, row: usize) -> Option<&[Value]> {
        if row >= self.row_count {
            return None;
        }
        let chunk_ix = self
            .chunk_starts
            .partition_point(|&start| start <= row)
            .checked_sub(1)?;
        let start = *self.chunk_starts.get(chunk_ix)?;
        self.chunks.get(chunk_ix)?.row(row - start)
    }

    /// `col`열로 정렬한 행 순서. `i`번째 값은 정렬했을 때 `i`번째에 올 행의 번호(받은 순서)다.
    ///
    /// 비교는 [`compare_values`]이고, 값이 같은 행은 받은 순서를 지킨다. `col`이 범위 밖이면 받은 순서다.
    ///
    /// # Panics
    ///
    /// 행 수가 `u32` 범위를 넘으면 패닉한다. 메모리에 둘 수 있는 행 수보다 훨씬 크다.
    #[must_use]
    pub fn sorted_order(&self, col: usize, direction: SortDirection) -> Vec<u32> {
        let total = u32::try_from(self.row_count).expect("결과 행 수는 u32 범위 안이다");
        if col >= self.columns.len() {
            return (0..total).collect();
        }
        // 셀을 찾는 이진 탐색을 비교마다 하지 않도록 열의 값 참조를 한 번 모은다.
        let values = self.column_values(col);
        // 출력 글자로 비교하는 값(배열 등)은 비교마다 글자를 만들지 않도록 행마다 한 번 만들어 둔다.
        // 그런 값이 없는 열(대부분)은 만들지 않는다.
        let texts: Vec<Option<String>> = if values.iter().any(|value| {
            matches!(
                value,
                Value::Array(_) | Value::Range(_) | Value::Multirange(_) | Value::Composite(_)
            )
        }) {
            values
                .iter()
                .map(|value| order_text(value, &FixedOffset::UTC))
                .collect()
        } else {
            Vec::new()
        };
        let compare = |a: u32, b: u32| -> Ordering {
            let (a, b) = (a as usize, b as usize);
            match (texts.get(a), texts.get(b)) {
                (Some(Some(left)), Some(Some(right))) if same_variant(values[a], values[b]) => {
                    left.cmp(right)
                }
                _ => compare_values(values[a], values[b]),
            }
        };
        let mut order: Vec<u32> = (0..total).collect();
        match direction {
            SortDirection::Ascending => order.sort_by(|&a, &b| compare(a, b)),
            SortDirection::Descending => order.sort_by(|&a, &b| compare(b, a)),
        }
        order
    }

    /// 저장한 편집(#71)을 반영한 새 저장소. `cells`는 (받은 행, 열, 새 값)이고, `removed`는 지운 받은 행 번호(오름차순)다.
    /// 번호는 반영하기 전의 받은 행 번호다.
    ///
    /// 바뀐 칸이나 지운 행이 든 묶음만 새로 만들고, 나머지 묶음은 이 저장소와 나눠 가진다. 이 저장소(고정 탭, 쓰는 작업이
    /// 든 사본)는 바뀌지 않는다. 범위 밖의 행·열은 건너뛴다. 행이 모두 지워진 묶음은 남기지 않는다.
    #[must_use]
    pub fn with_saved_edits(
        &self,
        mut cells: Vec<(usize, usize, Value)>,
        removed: &[usize],
    ) -> Self {
        cells.sort_by_key(|&(row, col, _)| (row, col));
        let mut cells = cells.into_iter().peekable();
        let mut saved = Self::new(Arc::clone(&self.columns));
        for (chunk, &start) in self.chunks.iter().zip(&self.chunk_starts) {
            let end = start + chunk.row_count();
            let gone = &removed[removed.partition_point(|&row| row < start)
                ..removed.partition_point(|&row| row < end)];
            let mut changed = Vec::new();
            while let Some((row, col, value)) = cells.next_if(|&(row, _, _)| row < end) {
                if row >= start && col < chunk.width() {
                    changed.push((row - start, col, value));
                }
            }
            if gone.is_empty() && changed.is_empty() {
                saved.chunk_starts.push(saved.row_count);
                saved.row_count += chunk.row_count();
                saved.chunks.push(Arc::clone(chunk));
                continue;
            }
            // 남는 행만 한 번 복사하고 바뀐 칸을 덮는다(#71 최종 검토: 묶음을 통째로 복사한 뒤 다시 거르면 두 번 복사한다).
            let mut changed = changed.into_iter().peekable();
            let mut values =
                Vec::with_capacity(chunk.row_count().saturating_sub(gone.len()) * chunk.width);
            for (row, cells_of_row) in chunk.values.chunks(chunk.width).enumerate() {
                let kept = gone.binary_search(&(start + row)).is_err();
                let base = values.len();
                if kept {
                    values.extend(cells_of_row.iter().cloned());
                }
                while let Some((_, col, value)) =
                    changed.next_if(|&(changed_row, _, _)| changed_row == row)
                {
                    if kept {
                        values[base + col] = value;
                    }
                }
            }
            if values.is_empty() {
                continue;
            }
            let rebuilt = ResultChunk {
                width: chunk.width,
                values,
            };
            saved.chunk_starts.push(saved.row_count);
            saved.row_count += rebuilt.row_count();
            saved.chunks.push(Arc::new(rebuilt));
        }
        saved
    }

    /// `col`열 값의 참조를 받은 순서로 모은다. 행마다 셀을 찾는 이진 탐색을 하지 않으려고 쓴다(정렬, 거르기).
    /// `col`이 범위 밖이면 빈 배열이다.
    pub(crate) fn column_values(&self, col: usize) -> Vec<&Value> {
        if col >= self.columns.len() {
            return Vec::new();
        }
        let mut values = Vec::with_capacity(self.row_count);
        for chunk in &self.chunks {
            values.extend((0..chunk.row_count()).filter_map(|row| chunk.row(row)?.get(col)));
        }
        values
    }
}

fn same_variant(a: &Value, b: &Value) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        ColumnInfo, ColumnKind, ColumnOrigin, DescribedStatement, OriginName, ResultChunk,
        ResultError, ResultRows,
    };
    use crate::value::Value;

    fn ints(values: impl IntoIterator<Item = i64>) -> Vec<Value> {
        values.into_iter().map(Value::Int).collect()
    }

    /// 출처는 드라이버가 따로 붙인다. 이름 출처만 이름을 바로 안다.
    #[test]
    fn origin_is_added_separately_and_named_only_when_known() {
        let plain = ColumnInfo::new("id", "int4", ColumnKind::Int);
        assert_eq!(plain.origin, None);

        let name = OriginName::new("public", "users", "id");
        let named = plain
            .clone()
            .with_origin(Some(ColumnOrigin::Named(name.clone())));
        assert_eq!(
            named.origin.as_ref().and_then(ColumnOrigin::name),
            Some(&name)
        );
        assert_eq!((&*named.name, named.kind), ("id", ColumnKind::Int));

        let numbered = plain.with_origin(Some(ColumnOrigin::Numbered {
            relation: 16_384,
            column: 1,
        }));
        assert_eq!(numbered.origin.as_ref().and_then(ColumnOrigin::name), None);
    }

    /// 문장에 적은 비밀값이 로그에 남지 않는다.
    #[test]
    fn described_origin_hides_the_statement() {
        let origin = ColumnOrigin::Described {
            statement: Arc::new(DescribedStatement {
                database: "app".into(),
                sql: "SELECT * FROM t WHERE token = 'hunter2'".into(),
            }),
            column: 0,
        };
        assert_eq!(origin.name(), None);
        let shown = format!("{origin:?}");
        assert!(shown.contains("app"), "{shown}");
        assert!(!shown.contains("hunter2"), "{shown}");
    }

    /// 묶음 크기는 값 자리와 문자열·바이트열 길이, 중첩 값을 더한다.
    #[test]
    fn chunk_approx_bytes_counts_text_and_nested_values() {
        let slot = size_of::<Value>();
        let chunk = ResultChunk::new(
            2,
            vec![
                Value::Int(1),
                Value::Text("가나".into()),
                Value::Null,
                Value::Bytes(vec![0; 10].into()),
            ],
        )
        .unwrap();
        // "가나"는 6바이트다.
        assert_eq!(chunk.approx_bytes(), 4 * slot + 6 + 10);

        let nested = Value::Composite(vec![Value::Text("abc".into()), Value::Int(2)].into());
        assert_eq!(nested.approx_bytes(), slot + (slot + 3) + slot);
    }

    /// 결과 크기는 붙인 묶음 크기의 합이다.
    #[test]
    fn rows_approx_bytes_sums_chunks() {
        let mut rows = ResultRows::new(two_columns());
        assert_eq!(rows.approx_bytes(), 0);
        let first = ResultChunk::new(2, ints([1, 2, 3, 4])).unwrap();
        let second = ResultChunk::new(2, vec![Value::Int(5), Value::Text("abc".into())]).unwrap();
        let expected = first.approx_bytes() + second.approx_bytes();

        rows.push_chunk(first).unwrap();
        rows.push_chunk(second).unwrap();

        assert_eq!(rows.approx_bytes(), expected);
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
        assert_eq!(
            rows.row(3),
            Some([Value::Int(100), Value::Int(101)].as_slice())
        );
        assert_eq!(rows.row(5), None);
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
    fn clone_shares_chunks() {
        let mut rows = ResultRows::new(two_columns());
        rows.push_chunk(ResultChunk::new(2, ints(0..2000)).unwrap())
            .unwrap();
        rows.push_chunk(ResultChunk::new(2, ints(0..2000)).unwrap())
            .unwrap();

        let copy = rows.clone();

        assert!(std::ptr::eq(
            rows.cell(1500, 0).unwrap(),
            copy.cell(1500, 0).unwrap()
        ));
    }

    /// 두 열, 묶음 셋(2행, 3행, 1행). 첫 열은 받은 행 번호다.
    fn three_chunks() -> ResultRows {
        let mut rows = ResultRows::new(two_columns());
        for range in [0..2, 2..5, 5..6] {
            let values = range.flat_map(|row| [Value::Int(row), Value::Int(row * 10)]);
            rows.push_chunk(ResultChunk::new(2, values.collect()).unwrap())
                .unwrap();
        }
        rows
    }

    fn first_column(rows: &ResultRows) -> Vec<Value> {
        (0..rows.row_count())
            .map(|row| rows.cell(row, 0).unwrap().clone())
            .collect()
    }

    #[test]
    fn rows_with_saved_edits_share_untouched_chunks() {
        let rows = three_chunks();

        let saved = rows.with_saved_edits(
            vec![(3, 1, Value::Text("x".into())), (2, 0, Value::Null)],
            &[],
        );

        assert_eq!(saved.row_count(), 6);
        assert_eq!(saved.cell(3, 1), Some(&Value::Text("x".into())));
        assert_eq!(saved.cell(2, 0), Some(&Value::Null));
        assert_eq!(saved.cell(4, 1), Some(&Value::Int(40)));
        assert!(Arc::ptr_eq(&saved.chunks[0], &rows.chunks[0]));
        assert!(!Arc::ptr_eq(&saved.chunks[1], &rows.chunks[1]));
        assert!(Arc::ptr_eq(&saved.chunks[2], &rows.chunks[2]));
        // 원래 저장소는 그대로다.
        assert_eq!(rows.cell(3, 1), Some(&Value::Int(30)));
        assert_eq!(rows.cell(2, 0), Some(&Value::Int(2)));
    }

    #[test]
    fn rows_with_saved_edits_remove_rows() {
        let rows = three_chunks();

        let saved = rows.with_saved_edits(vec![(4, 1, Value::Int(-4))], &[0, 1, 3, 5]);

        assert_eq!(saved.row_count(), 2);
        assert_eq!(first_column(&saved), [Value::Int(2), Value::Int(4)]);
        assert_eq!(saved.cell(1, 1), Some(&Value::Int(-4)));
        // 행이 모두 지워진 묶음(첫째, 셋째)은 남지 않는다.
        assert_eq!(saved.chunks.len(), 1);
        assert_eq!(saved.chunk_starts, [0]);
        assert_eq!(rows.row_count(), 6);
    }

    #[test]
    fn rows_with_saved_edits_skip_cells_out_of_range() {
        let rows = three_chunks();

        let saved = rows.with_saved_edits(
            vec![
                (6, 0, Value::Null),
                (1, 2, Value::Null),
                (1, 0, Value::Int(-1)),
            ],
            &[9],
        );

        assert_eq!(saved.row_count(), 6);
        assert_eq!(saved.cell(1, 0), Some(&Value::Int(-1)));
        assert!(Arc::ptr_eq(&saved.chunks[1], &rows.chunks[1]));
    }

    #[test]
    fn rows_accept_empty_chunk() {
        let mut rows = ResultRows::new(two_columns());

        let result = rows.push_chunk(ResultChunk::new(2, vec![]).unwrap());

        assert_eq!(result, Ok(()));
        assert_eq!(rows.row_count(), 0);
        assert_eq!(rows.cell(0, 0), None);
    }

    /// 10만 행(1,000행 묶음 100개)을 열 종류마다 정렬하는 시간. 수행계획서 4.6절: 한 프레임(16.7 ms)을
    /// 넘으면 백그라운드 정렬을 제안한다.
    /// `cargo test -p dadb-core --release -- --ignored sort_100k_rows_time --nocapture`
    #[test]
    #[ignore = "측정용: 10만 행 정렬 시간(release로 돌린다)"]
    fn sort_100k_rows_time() {
        use std::time::Instant;

        use super::SortDirection;

        const NAMES: [&str; 8] = [
            "김민준",
            "이서연",
            "박도윤",
            "최하은",
            "정지호",
            "강수아",
            "조예준",
            "윤지우",
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let columns: Arc<[ColumnInfo]> = Arc::from([
            ColumnInfo::new("id", "int8", ColumnKind::Int),
            ColumnInfo::new("name", "text", ColumnKind::Text),
            ColumnInfo::new("price", "numeric", ColumnKind::Decimal),
        ]);
        let mut rows = ResultRows::new(columns);
        for _ in 0..100 {
            let mut values = Vec::with_capacity(3_000);
            for _ in 0..1_000 {
                let n = next();
                values.push(Value::Int(i64::try_from(n % 1_000_000).unwrap()));
                values.push(Value::Text(
                    format!("{}{}", NAMES[usize::try_from(n % 8).unwrap()], n % 10_000).into(),
                ));
                values.push(Value::Decimal(
                    format!("{}.{:02}", n % 100_000, (n >> 20) % 100).into(),
                ));
            }
            rows.push_chunk(ResultChunk::new(3, values).unwrap())
                .unwrap();
        }

        for (col, name) in [(0, "정수"), (1, "글자"), (2, "numeric")] {
            let mut times = Vec::new();
            for _ in 0..5 {
                let start = Instant::now();
                let order = rows.sorted_order(col, SortDirection::Descending);
                times.push(start.elapsed());
                assert_eq!(order.len(), 100_000);
            }
            times.sort();
            println!(
                "{name} 열 10만 행 정렬: 중앙값 {:?}, 최대 {:?}",
                times[2], times[4]
            );
        }
    }
}
