//! 받은 결과를 열 조건으로 거른다. 결과 표가 보일 행 번호 배열을 만들 때 쓴다.
//!
//! 값은 옮기지 않고 행 번호만 고른다([`ResultRows::sorted_order`]와 같은 방식). 조건은 화면에 보이는 값 글자
//! ([`Value::write_plain`], 복사·CSV와 같은 글자)로 판정한다. 수끼리는 수로 비교한다.

use std::cmp::Ordering;
use std::fmt::Write as _;

use crate::result::{ColumnKind, ResultRows};
use crate::tr;
use crate::value::{
    UtcOffsetSource, Value, compare_decimal_text, compare_float, is_finite_decimal,
};

/// 거르기 조건의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOp {
    /// 같다. 수끼리는 수로(`1`과 `1.00`이 같다), 그 밖은 글자로(대소문자를 가린다) 비교한다.
    Equal,
    /// 같지 않다. NULL은 맞지 않는다.
    NotEqual,
    /// 글자를 포함한다. 대소문자를 가리지 않는다.
    Contains,
    /// 글자를 포함하지 않는다. 대소문자를 가리지 않는다. NULL은 맞지 않는다.
    NotContains,
    /// 작다.
    Less,
    /// 작거나 같다.
    LessOrEqual,
    /// 크다.
    Greater,
    /// 크거나 같다.
    GreaterOrEqual,
    /// NULL이다.
    IsNull,
    /// NULL이 아니다.
    IsNotNull,
}

impl FilterOp {
    /// 모든 종류. 화면의 조건 고르기 순서다.
    pub const ALL: [Self; 10] = [
        Self::Equal,
        Self::NotEqual,
        Self::Contains,
        Self::NotContains,
        Self::Less,
        Self::LessOrEqual,
        Self::Greater,
        Self::GreaterOrEqual,
        Self::IsNull,
        Self::IsNotNull,
    ];

    /// 화면에 보일 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Equal => "=",
            Self::NotEqual => "≠",
            Self::Contains => tr!("포함", "contains"),
            Self::NotContains => tr!("포함 안 함", "does not contain"),
            Self::Less => "<",
            Self::LessOrEqual => "≤",
            Self::Greater => ">",
            Self::GreaterOrEqual => "≥",
            Self::IsNull => "NULL",
            Self::IsNotNull => tr!("NULL 아님", "is not NULL"),
        }
    }

    /// 견줄 값이 필요한지. `NULL`, `NULL 아님`만 필요 없다.
    #[must_use]
    pub const fn needs_operand(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
    }

    /// 크기를 견주는 조건(`<`, `≤`, `>`, `≥`)인지.
    const fn is_comparison(self) -> bool {
        matches!(
            self,
            Self::Less | Self::LessOrEqual | Self::Greater | Self::GreaterOrEqual
        )
    }
}

/// 거르기 조건을 만들 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FilterError {
    /// 값이 필요한 조건인데 비어 있다.
    #[error("{}", tr!("필터할 값을 입력하세요", "Enter a value to filter by"))]
    Empty,
    /// 수 열을 크기로 견주는데 값이 수가 아니다.
    #[error("{}", tr!(
        "숫자 열은 숫자로 비교하세요(예: 10, -2.5)",
        "Compare a number column with a number (for example, 10 or -2.5)"
    ))]
    NotNumber,
}

/// 열 하나에 거는 조건 하나. 넣은 값은 만들 때 한 번 읽어 둔다(수, 소문자).
#[derive(Debug, Clone, PartialEq)]
pub struct RowFilter {
    col: usize,
    op: FilterOp,
    operand: Box<str>,
    /// `operand`를 소문자로 바꾼 것. `포함`·`포함 안 함`이 쓴다.
    folded: Box<str>,
    /// `operand`가 십진수로 읽히면 수 값과 견줄 때 쓴다.
    number: Option<Number>,
}

/// 수로 읽힌 넣은 값.
#[derive(Debug, Clone, PartialEq)]
struct Number {
    /// 앞뒤 공백을 뺀 십진수 글자. 정수·`Decimal`과 근삿값 없이 견준다.
    decimal: Box<str>,
    /// 실수 값과 견줄 때 쓴다.
    float: f64,
}

impl RowFilter {
    /// 결과 열 `col`에 `op operand` 조건을 만든다. `kind`는 그 열의 값 종류다. 값이 필요 없는 조건(`NULL`)은
    /// `operand`를 버린다.
    ///
    /// # Errors
    ///
    /// 값이 필요한 조건에 `operand`가 비었으면 [`FilterError::Empty`]. 다만 `=`·`≠`는 빈 글자와 견준다(빈 글자
    /// 셀로 거를 수 있다). 수 열(`Int`, `Float`, `Decimal`)을 크기로 견주는데(`<` 등) `operand`가 십진수가
    /// 아니면 [`FilterError::NotNumber`].
    pub fn new(
        col: usize,
        op: FilterOp,
        operand: &str,
        kind: ColumnKind,
    ) -> Result<Self, FilterError> {
        if !op.needs_operand() {
            return Ok(Self {
                col,
                op,
                operand: "".into(),
                folded: "".into(),
                number: None,
            });
        }
        if operand.is_empty() && !matches!(op, FilterOp::Equal | FilterOp::NotEqual) {
            return Err(FilterError::Empty);
        }
        let trimmed = operand.trim();
        let number = is_finite_decimal(trimmed).then(|| Number {
            decimal: trimmed.into(),
            float: trimmed.parse().unwrap_or(f64::NAN),
        });
        let numeric_column = matches!(
            kind,
            ColumnKind::Int | ColumnKind::Float | ColumnKind::Decimal
        );
        if op.is_comparison() && numeric_column && number.is_none() {
            return Err(FilterError::NotNumber);
        }
        Ok(Self {
            col,
            op,
            operand: operand.into(),
            folded: fold(operand).into(),
            number,
        })
    }

    /// 거는 결과 열 번호.
    #[must_use]
    pub const fn col(&self) -> usize {
        self.col
    }

    /// 조건 종류.
    #[must_use]
    pub const fn op(&self) -> FilterOp {
        self.op
    }

    /// 넣은 값. 값이 필요 없는 조건이면 빈 글자다.
    #[must_use]
    pub fn operand(&self) -> &str {
        &self.operand
    }

    /// 넣은 값이 십진수로 읽히면 그 글자(`-2.5`). 부호, 숫자, 점뿐이다.
    pub(crate) fn number(&self) -> Option<&str> {
        self.number.as_ref().map(|number| &*number.decimal)
    }

    /// `value`가 이 조건에 맞는지. NULL은 `NULL` 조건에만 맞는다(SQL처럼 `≠`에도 맞지 않는다). 값 글자는
    /// `zone`(PC 시간대)으로 쓴다. `scratch`는 행마다 할당하지 않으려고 되쓰는 버퍼다.
    pub fn matches(
        &self,
        value: &Value,
        scratch: &mut FilterScratch,
        zone: &dyn UtcOffsetSource,
    ) -> bool {
        let null = matches!(value, Value::Null);
        match self.op {
            FilterOp::IsNull => null,
            FilterOp::IsNotNull => !null,
            _ if null => false,
            FilterOp::Equal => self.order(value, scratch, zone) == Ordering::Equal,
            FilterOp::NotEqual => self.order(value, scratch, zone) != Ordering::Equal,
            FilterOp::Less => self.order(value, scratch, zone) == Ordering::Less,
            FilterOp::LessOrEqual => self.order(value, scratch, zone) != Ordering::Greater,
            FilterOp::Greater => self.order(value, scratch, zone) == Ordering::Greater,
            FilterOp::GreaterOrEqual => self.order(value, scratch, zone) != Ordering::Less,
            FilterOp::Contains => self.contains(value, scratch, zone),
            FilterOp::NotContains => !self.contains(value, scratch, zone),
        }
    }

    /// `value`와 넣은 값의 순서. 둘 다 수면 수로, 아니면 보이는 글자를 코드 포인트 순서로 견준다.
    fn order(
        &self,
        value: &Value,
        scratch: &mut FilterScratch,
        zone: &dyn UtcOffsetSource,
    ) -> Ordering {
        if let Some(number) = &self.number {
            match value {
                Value::Int(int) => {
                    scratch.text.clear();
                    // String에 쓰기는 실패하지 않는다.
                    let _ = write!(scratch.text, "{int}");
                    return compare_decimal_text(&scratch.text, &number.decimal);
                }
                Value::Float(float) => return compare_float(*float, number.float),
                Value::Decimal(text) => return compare_decimal_text(text, &number.decimal),
                _ => {}
            }
        }
        plain_text(value, &mut scratch.text, zone).cmp(&self.operand)
    }

    /// 보이는 글자가 넣은 값을 대소문자 없이 포함하는지.
    fn contains(
        &self,
        value: &Value,
        scratch: &mut FilterScratch,
        zone: &dyn UtcOffsetSource,
    ) -> bool {
        let FilterScratch { text, folded } = scratch;
        fold_into(folded, plain_text(value, text, zone));
        folded.contains(&*self.folded)
    }
}

/// 거르기가 행마다 되쓰는 글자 버퍼. 행마다 할당하지 않으려고 둔다.
#[derive(Debug, Default)]
pub struct FilterScratch {
    /// 값 글자.
    text: String,
    /// 소문자로 바꾼 값 글자.
    folded: String,
}

/// 값의 보이는 글자(복사·CSV와 같은 [`Value::write_plain`]). 글자 값은 복사하지 않고 그대로 빌린다.
fn plain_text<'a>(value: &'a Value, buf: &'a mut String, zone: &dyn UtcOffsetSource) -> &'a str {
    match value {
        Value::Text(text) | Value::Json(text) | Value::Decimal(text) | Value::Other(text) => text,
        _ => {
            buf.clear();
            value.write_plain(buf, zone);
            buf
        }
    }
}

/// 대소문자 없이 견주려고 소문자로 바꾼다.
fn fold(text: &str) -> String {
    let mut out = String::new();
    fold_into(&mut out, text);
    out
}

/// `text`를 소문자로 바꿔 `out`에 쓴다(앞 내용은 지운다). 결과는 `char::to_lowercase`를 글자마다 이은 것과
/// 같다. ASCII 구간은 한꺼번에 바꾼다. 글자마다 바꾸면 긴 영문 값에서 서너 배 느리다(1단계 보고서).
fn fold_into(out: &mut String, text: &str) {
    out.clear();
    out.reserve(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let ascii = rest
            .bytes()
            .position(|byte| !byte.is_ascii())
            .unwrap_or(rest.len());
        let start = out.len();
        out.push_str(&rest[..ascii]);
        out[start..].make_ascii_lowercase();
        rest = &rest[ascii..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.extend(ch.to_lowercase());
        rest = &rest[ch.len_utf8()..];
    }
}

/// 한 행(`row[결과 열]`)이 `filters`를 모두 맞는지. 조건이 없으면 맞다. 결과 열이 없는 조건은 맞지 않는다.
pub fn row_matches(
    filters: &[RowFilter],
    row: &[Value],
    scratch: &mut FilterScratch,
    zone: &dyn UtcOffsetSource,
) -> bool {
    filters.iter().all(|filter| {
        row.get(filter.col)
            .is_some_and(|value| filter.matches(value, scratch, zone))
    })
}

/// `filters`를 모두 맞는 행의 번호를 `order`(보이는 순서의 받은 행 번호, 없으면 받은 순서) 순서대로 모은다.
/// 조건이 없으면 순서 그대로다. 결과 열이 없는 조건은 어느 행에도 맞지 않는다.
///
/// # Panics
///
/// `order`가 없고 행 수가 `u32` 범위를 넘으면 패닉한다. 메모리에 둘 수 있는 행 수보다 훨씬 크다.
#[must_use]
pub fn filter_order(
    rows: &ResultRows,
    filters: &[RowFilter],
    order: Option<&[u32]>,
    zone: &dyn UtcOffsetSource,
) -> Vec<u32> {
    let total = u32::try_from(rows.row_count()).expect("결과 행 수는 u32 범위 안이다");
    if filters.is_empty() {
        return order.map_or_else(|| (0..total).collect(), <[u32]>::to_vec);
    }
    // 맞는지는 받은 순서로 한 번씩 본다. 정렬 순서를 따라 값을 읽으면 메모리 접근이 흩어져 세 배쯤 느리다
    // (10만 행 글자 `포함` 14 ms → 46 ms, 1단계 보고서). 셀을 찾는 이진 탐색도 하지 않도록 열의 값 참조를 모은다.
    let mut scratch = FilterScratch::default();
    let mut kept = vec![true; rows.row_count()];
    for filter in filters {
        let values = rows.column_values(filter.col);
        for (row, keep) in kept.iter_mut().enumerate() {
            *keep = *keep
                && values
                    .get(row)
                    .is_some_and(|value| filter.matches(value, &mut scratch, zone));
        }
    }
    let keep = |row: &u32| kept.get(*row as usize).copied().unwrap_or(false);
    match order {
        Some(order) => order.iter().copied().filter(keep).collect(),
        None => (0..total).filter(keep).collect(),
    }
}

#[cfg(test)]
mod tests;
