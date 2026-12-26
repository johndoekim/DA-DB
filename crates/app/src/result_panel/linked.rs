//! 고른 셀에서 외래 키로 연결된 행 찾기(#158)를 청한다. 결과 패널은 연결을 모르므로 셀이 든 행만 넘기고, 화면(`MainView`)이
//! 트리 연결에 묻고 목록 창을 띄운다.

use std::sync::Arc;

use dadb_core::{ColumnInfo, Value};
use gpui_kit::component::table::TableSelection;
use gpui_kit::{App, Context};

use super::{ResultPanel, ResultTableDelegate, ShownTab};
use crate::cell_edit::NewCell;
use crate::query_state::{
    LINKED_PICK_TEXT, LINKED_PINNED_TEXT, LINKED_SEARCHING_TEXT, NOT_LINKED_COLUMN_TEXT,
};

/// 연결된 행을 찾아 달라고 했다.
#[derive(Debug, Clone)]
pub struct LinkedRowsRequested {
    /// 결과의 열.
    pub columns: Arc<[ColumnInfo]>,
    /// 고른 셀의 결과 열.
    pub col: usize,
    /// 고른 행의 보이는 값. 결과 열 순서이고, 새 행에서 값을 주지 않은 칸은 `None`이다.
    pub values: Arc<[Option<Value>]>,
}

impl ResultTableDelegate {
    /// 보이는 `row`행의 값(고친 값까지). 결과 열 순서다.
    fn row_values(&self, row: usize) -> Option<Arc<[Option<Value>]>> {
        let cols = 0..self.rows.columns().len();
        if let Some(received) = self.received_row(row) {
            return Some(
                cols.map(|col| {
                    self.edited_value(received, col)
                        .or_else(|| self.rows.cell(received, col).cloned())
                })
                .collect(),
            );
        }
        let new = self.new_row_at(row)?;
        Some(
            cols.map(|col| match self.new_cell(new, col) {
                Some(NewCell::Given(value)) => Some(value.clone()),
                Some(NewCell::Default) | None => None,
            })
            .collect(),
        )
    }
}

impl ResultPanel {
    /// 메뉴에 `연결된 행 열기…`를 둘지: 고정하지 않은 결과에서 테이블 열에서 온 셀을 골랐다.
    pub(super) fn can_open_linked(&self, cx: &App) -> bool {
        if matches!(self.shown, ShownTab::Pinned(_)) {
            return false;
        }
        let table = self.shown_table().read(cx);
        match table.selection() {
            TableSelection::Cell(_, col) => table
                .delegate()
                .column_info(col)
                .is_some_and(|column| column.origin.is_some()),
            TableSelection::Row(_) | TableSelection::Column(_) | TableSelection::None => false,
        }
    }

    /// 고른 셀의 행과 외래 키로 연결된 행을 찾는다(메뉴, F4).
    pub(super) fn linked_requested(&mut self, cx: &mut Context<Self>) {
        // 고정한 결과는 다른 연결에서 받은 것일 수 있다.
        if matches!(self.shown, ShownTab::Pinned(_)) {
            self.set_notice(LINKED_PINNED_TEXT.get(), cx);
            return;
        }
        // 메시지(#155)나 실행 계획(#163)을 보는 중이면 표가 가려져 있어 고른 셀이 보이지 않는다.
        let request = if self.table_hidden(cx) {
            None
        } else {
            let table = self.shown_table().read(cx);
            let delegate = table.delegate();
            match table.selection() {
                TableSelection::Cell(row, col) => delegate
                    .col_order
                    .get(col)
                    .copied()
                    .zip(delegate.row_values(row))
                    .map(|(col, values)| LinkedRowsRequested {
                        columns: Arc::clone(delegate.rows.shared_columns()),
                        col,
                        values,
                    }),
                TableSelection::Row(_) | TableSelection::Column(_) | TableSelection::None => None,
            }
        };
        let Some(request) = request else {
            self.set_notice(LINKED_PICK_TEXT.get(), cx);
            return;
        };
        if request.columns[request.col].origin.is_none() {
            self.set_notice(NOT_LINKED_COLUMN_TEXT.get(), cx);
            return;
        }
        self.set_notice(LINKED_SEARCHING_TEXT.get(), cx);
        cx.emit(request);
    }

    /// 찾는 중이라는 알림을 지운다. 그새 다른 알림으로 바뀌었으면 둔다.
    pub fn linked_found(&mut self, cx: &mut Context<Self>) {
        if self
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text == LINKED_SEARCHING_TEXT.get())
        {
            self.notice = None;
            cx.notify();
        }
    }
}
