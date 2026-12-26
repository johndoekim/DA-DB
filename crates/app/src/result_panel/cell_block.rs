//! 고른 열이나 범위의 셀 묶음. 복사와 통계(#160)가 함께 쓴다. 받은 행은 나눠 가져 값을 복사하지 않고, 백그라운드로 보낼 수
//! 있다.

use std::ops::Range;

use dadb_core::{ResultRows, Value};
use gpui_kit::component::table::TableSelection;

use super::ResultTableDelegate;
use super::edit::overlaid;
use crate::cell_edit::{EditBuffer, EditColumns};
use crate::row_view::RowView;

/// 보이는 행의 구간 × 결과 열.
pub(super) struct CellBlock {
    rows: ResultRows,
    view: RowView,
    /// 보이는 행. 받은 행을 넘지 않는다(아직 저장하지 않은 새 행은 빠진다).
    shown: Range<usize>,
    /// 결과 열 번호(보이는 순서).
    cols: Vec<usize>,
    /// 저장하지 않은 변경(#71). 보이는 값을 읽는다.
    edits: Option<(EditBuffer, EditColumns)>,
}

impl CellBlock {
    /// 보이는 행 번호.
    pub fn shown_rows(&self) -> Range<usize> {
        self.shown.clone()
    }

    pub fn width(&self) -> usize {
        self.cols.len()
    }

    /// 결과 열 번호(보이는 순서).
    pub fn cols(&self) -> &[usize] {
        &self.cols
    }

    /// 셀 수.
    pub fn len(&self) -> usize {
        self.shown.len() * self.cols.len()
    }

    /// 보이는 `row`행의 값(고친 값까지). 값이 없는 칸은 `None`이다.
    pub fn row(&self, row: usize) -> impl Iterator<Item = Option<&Value>> {
        let received = self.received(row);
        self.cols
            .iter()
            .map(move |&col| received.and_then(|row| self.at(row, col)))
    }

    /// 보이는 `row`행, 결과 `col`열의 값(고친 값까지).
    pub fn value(&self, row: usize, col: usize) -> Option<&Value> {
        self.at(self.received(row)?, col)
    }

    /// 보이는 `row`행의 받은 값(결과 열 순서). 저장하지 않은 변경은 빠진다.
    pub fn received_row(&self, row: usize) -> Option<&[Value]> {
        self.rows.row(self.received(row)?)
    }

    /// 보이는 `row`행, 결과 `col`열에 저장하지 않은 변경이 있는지.
    pub fn is_edited(&self, row: usize, col: usize) -> bool {
        self.received(row)
            .is_some_and(|row| overlaid(self.edits.as_ref(), row, col).is_some())
    }

    fn received(&self, row: usize) -> Option<usize> {
        self.view.received(row, self.rows.row_count())
    }

    /// 받은 `row`행의 보이는 값.
    fn at(&self, row: usize, col: usize) -> Option<&Value> {
        overlaid(self.edits.as_ref(), row, col).or_else(|| self.rows.cell(row, col))
    }
}

impl ResultTableDelegate {
    /// 고른 열이나 범위의 셀. 셀 하나나 행을 골랐거나 표 밖이면 `None`.
    pub(super) fn selected_block(&self, selection: TableSelection) -> Option<CellBlock> {
        match selection {
            TableSelection::Cell(..) => {
                let range = self.range.range()?;
                self.cell_block(range.rows(), range.cols())
            }
            TableSelection::Column(col) => self.cell_block(0..self.visible_rows(), col..col + 1),
            TableSelection::Row(_) | TableSelection::None => None,
        }
    }

    /// 보이는 `rows`행 × `cols`열. 열이 표 밖이면 `None`.
    pub(super) fn cell_block(&self, rows: Range<usize>, cols: Range<usize>) -> Option<CellBlock> {
        let cols = cols
            .map(|col| self.col_order.get(col).copied())
            .collect::<Option<Vec<_>>>()?;
        let end = rows.end.min(self.visible_rows());
        Some(CellBlock {
            rows: self.rows.clone(),
            view: self.view.clone(),
            shown: rows.start.min(end)..end,
            cols,
            edits: self.edit_overlay(),
        })
    }
}
