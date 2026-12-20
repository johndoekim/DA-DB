//! 결과 표의 범위 선택(#82). 붙잡은 셀(anchor)에서 지금 셀(focus)까지의 사각형이다. 번호는 모두 보이는 행·열
//! 번호다(정렬·거르기·열 옮기기를 거친 뒤). 그래서 보이는 순서가 바뀌면 범위를 푼다.

use std::ops::Range;

/// 셀 하나의 자리(보이는 행, 보이는 열).
pub type CellAt = (usize, usize);

/// 붙잡은 셀에서 지금 셀까지의 사각형. 두 셀이 다를 때만 만든다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRange {
    anchor: CellAt,
    focus: CellAt,
}

impl CellRange {
    /// 덮는 보이는 행.
    pub fn rows(self) -> Range<usize> {
        span(self.anchor.0, self.focus.0)
    }

    /// 덮는 보이는 열.
    pub fn cols(self) -> Range<usize> {
        span(self.anchor.1, self.focus.1)
    }

    /// 셀이 범위 안인지.
    pub fn contains(self, (row, col): CellAt) -> bool {
        self.rows().contains(&row) && self.cols().contains(&col)
    }

    /// 덮개를 그릴 셀인지: 범위 안이고 지금 셀이 아니다. 지금 셀은 표가 고른 셀로 그린다.
    pub fn shades(self, cell: CellAt) -> bool {
        cell != self.focus && self.contains(cell)
    }
}

/// `a`와 `b`를 모두 넣는 구간.
fn span(a: usize, b: usize) -> Range<usize> {
    a.min(b)..a.max(b) + 1
}

/// 붙잡은 셀과 범위. 표가 셀을 고를 때마다 [`RangeSelection::select`]로 알린다.
#[derive(Debug, Default)]
pub struct RangeSelection {
    anchor: Option<CellAt>,
    range: Option<CellRange>,
    /// 다음 셀 고르기를 범위로 넓힌다. Shift+방향키가 셀을 고르기 전에 켠다.
    extend_next: bool,
}

impl RangeSelection {
    /// 표가 `cell`을 골랐다. `shift`이거나 넓히기로 했으면 붙잡은 셀에서 `cell`까지 범위로 하고, 아니면 `cell`을
    /// 붙잡고 범위를 푼다. 붙잡은 셀이 없으면 `cell`을 붙잡는다.
    pub fn select(&mut self, cell: CellAt, shift: bool) {
        let extend = std::mem::take(&mut self.extend_next) || shift;
        match self.anchor {
            Some(anchor) if extend => {
                self.range = (anchor != cell).then_some(CellRange {
                    anchor,
                    focus: cell,
                });
            }
            _ => {
                self.anchor = Some(cell);
                self.range = None;
            }
        }
    }

    /// 다음 셀 고르기를 넓히기로 한다. 붙잡은 셀이 없으면 지금 셀 `current`를 붙잡는다.
    pub fn extend_from(&mut self, current: CellAt) {
        self.anchor.get_or_insert(current);
        self.extend_next = true;
    }

    /// 범위와 붙잡은 셀을 푼다.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// 고른 범위. 붙잡은 셀만 있으면 `None`.
    pub fn range(&self) -> Option<CellRange> {
        self.range
    }
}

/// 범위의 움직이는 끝(지금 셀)을 옮기는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeStep {
    Up,
    Down,
    Left,
    Right,
    /// 같은 열의 첫 행.
    FirstRow,
    /// 같은 열의 마지막 행.
    LastRow,
}

impl RangeStep {
    /// `from`에서 옮긴 셀. 보이는 행이 `rows`개, 열이 `cols`개인 표 안으로 자른다. 표가 비었으면 `None`.
    pub fn apply(self, (row, col): CellAt, rows: usize, cols: usize) -> Option<CellAt> {
        let (last_row, last_col) = (rows.checked_sub(1)?, cols.checked_sub(1)?);
        let (row, col) = (row.min(last_row), col.min(last_col));
        Some(match self {
            Self::Up => (row.saturating_sub(1), col),
            Self::Down => ((row + 1).min(last_row), col),
            Self::Left => (row, col.saturating_sub(1)),
            Self::Right => (row, (col + 1).min(last_col)),
            Self::FirstRow => (0, col),
            Self::LastRow => (last_row, col),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{RangeSelection, RangeStep};

    #[test]
    fn shift_select_makes_rectangle_from_anchor() {
        let mut selection = RangeSelection::default();
        selection.select((3, 4), false);
        selection.select((1, 2), true);

        let range = selection.range().expect("범위");
        assert_eq!((range.rows(), range.cols()), (1..4, 2..5));
        assert!(range.contains((2, 3)));
        assert!(!range.contains((4, 3)));
        assert!(range.shades((3, 4)), "붙잡은 셀에도 덮개");
        assert!(!range.shades((1, 2)), "지금 셀은 표가 그린다");
    }

    #[test]
    fn plain_select_moves_anchor_and_clears_range() {
        let mut selection = RangeSelection::default();
        selection.select((0, 0), false);
        selection.select((2, 2), true);
        selection.select((5, 1), false);
        assert_eq!(selection.range(), None);

        selection.select((6, 1), true);
        let range = selection.range().expect("새로 붙잡은 셀에서 넓힌다");
        assert_eq!((range.rows(), range.cols()), (5..7, 1..2));
    }

    #[test]
    fn back_to_anchor_has_no_range() {
        let mut selection = RangeSelection::default();
        selection.select((1, 1), false);
        selection.select((2, 1), true);
        selection.select((1, 1), true);

        assert_eq!(selection.range(), None);
    }

    #[test]
    fn extend_from_holds_current_cell_once() {
        let mut selection = RangeSelection::default();
        selection.extend_from((4, 0));
        selection.select((5, 0), false);
        selection.select((6, 0), false);

        assert_eq!(selection.range(), None, "넓히기는 다음 한 번만이다");
        selection.extend_from((6, 0));
        selection.select((7, 0), false);
        let range = selection.range().expect("범위");
        assert_eq!(range.rows(), 6..8, "붙잡은 셀이 있으면 그대로 둔다");
    }

    #[test]
    fn steps_stay_inside_table() {
        assert_eq!(RangeStep::Up.apply((0, 2), 10, 3), Some((0, 2)));
        assert_eq!(RangeStep::Down.apply((9, 0), 10, 3), Some((9, 0)));
        assert_eq!(RangeStep::Right.apply((1, 2), 10, 3), Some((1, 2)));
        assert_eq!(RangeStep::Left.apply((1, 0), 10, 3), Some((1, 0)));
        assert_eq!(RangeStep::LastRow.apply((1, 1), 10, 3), Some((9, 1)));
        assert_eq!(RangeStep::FirstRow.apply((8, 1), 10, 3), Some((0, 1)));
        assert_eq!(
            RangeStep::Down.apply((12, 5), 10, 3),
            Some((9, 2)),
            "줄어든 표"
        );
        assert_eq!(RangeStep::Down.apply((0, 0), 0, 3), None);
    }
}
