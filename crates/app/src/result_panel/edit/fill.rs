//! 여러 칸을 한 번에 바꾸기(#157): 행 복제, 표 붙여넣기, 여러 셀을 NULL로.
//!
//! 모두 바꾸거나 하나도 바꾸지 않는다. 바꿀 것([`Filling`])을 다 만들어 보고, 걸리는 것이 없을 때만 변경 목록에 넣는다.

use std::collections::BTreeMap;

use dadb_core::{
    ColumnKind, EditValueError, SqlDialect, Value, edit_kind, edit_value, read_pasted_table,
    shows_type_only, tr_format,
};
use gpui_kit::component::table::TableSelection;
use gpui_kit::{Context, SharedString, Window};

use super::{AfterClose, CellRef, EditIntent, RowRef, TargetState};
use crate::cell_edit::{NewCell, SAVE_LIMIT};
use crate::query_state::{
    DUPLICATE_PICK_TEXT, EDIT_DELETED_ROW_TEXT, EDIT_FETCHING_TEXT, EDIT_LIMIT_TEXT,
    EDIT_NOT_TABLE_COLUMN_TEXT, PASTE_COLUMNS_TEXT, PASTE_NOTHING_TEXT, PASTE_PICK_TEXT,
    PASTE_ROWS_TEXT, not_duplicated_text, pasted_text,
};
use crate::result_panel::{ResultPanel, ResultTableDelegate, reveal_cell};

/// 붙여넣을 글과 자리. 고칠 대상을 묻는 동안 정렬하거나 거를 수 있어, 누른 때의 자리를 받은 행과 결과 열로 든다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::result_panel) struct Paste {
    text: SharedString,
    /// 시작하는 행부터 아래로 보이는 행들([`SAVE_LIMIT`]까지).
    rows: Vec<RowRef>,
    /// 시작하는 열부터 오른쪽으로 보이는 결과 열들.
    cols: Vec<usize>,
    /// 고른 범위의 크기(행, 열).
    picked: (usize, usize),
    /// 시작하는 보이는 칸.
    at: (usize, usize),
}

/// 바꿀 것. 만들었으면 모두 바꿀 수 있다.
struct Filling {
    /// 칸과 새 값. `None`이면 새 행의 칸을 기본값으로 둔다.
    cells: Vec<(CellRef, Option<Value>)>,
    /// 더할 새 행들(쌓는 열 → 값).
    added: Vec<BTreeMap<usize, Value>>,
    /// 붙여넣은 크기(행, 열).
    size: (usize, usize),
}

impl ResultTableDelegate {
    /// 보이는 `row`행. 표 밖이면 `None`.
    fn row_ref(&self, row: usize) -> Option<RowRef> {
        self.received_row(row)
            .map(RowRef::Received)
            .or_else(|| self.new_row_at(row).map(RowRef::New))
    }

    /// 고른 행들(범위면 걸친 행). 보이는 차례이고, 한도를 넘는 것을 알 수 있게 하나 더까지만 센다.
    fn picked_rows(&self, selection: TableSelection) -> Vec<RowRef> {
        let rows = match selection {
            TableSelection::Cell(..) if let Some(range) = self.range.range() => range.rows(),
            TableSelection::Cell(row, _) | TableSelection::Row(row) => row..row + 1,
            TableSelection::Column(_) | TableSelection::None => 0..0,
        };
        rows.filter_map(|row| self.row_ref(row))
            .take(SAVE_LIMIT + 1)
            .collect()
    }

    /// 고른 셀들(범위면 그 셀들)의 결과 열.
    fn picked_cols(&self, selection: TableSelection) -> Vec<usize> {
        let cols = match selection {
            TableSelection::Cell(..) if let Some(range) = self.range.range() => range.cols(),
            TableSelection::Cell(_, col) => col..col + 1,
            TableSelection::Row(_) | TableSelection::Column(_) | TableSelection::None => 0..0,
        };
        cols.filter_map(|col| self.col_order.get(col).copied())
            .collect()
    }

    /// 고른 셀 가운데 바꾼 칸들.
    pub(super) fn changed_cells(
        &self,
        selection: TableSelection,
    ) -> impl Iterator<Item = CellRef> + '_ {
        let rows = if self.edit.buffer.is_empty() {
            Vec::new()
        } else {
            match (selection, self.range.range()) {
                (TableSelection::Cell(..), Some(range)) => range
                    .rows()
                    .filter_map(|row| self.row_ref(row))
                    .filter(|&row| match row {
                        RowRef::Received(row) => self.edit.buffer.has_cells(row),
                        RowRef::New(_) => true,
                    })
                    .collect(),
                (TableSelection::Cell(row, _), None) => self.row_ref(row).into_iter().collect(),
                _ => Vec::new(),
            }
        };
        let cols = self.picked_cols(selection);
        rows.into_iter()
            .flat_map(move |row| cols.clone().into_iter().map(move |col| (row, col)))
            .filter(|&(row, col)| match row {
                RowRef::Received(row) => self.edit.edited(row, col).is_some(),
                RowRef::New(ix) => matches!(self.new_cell(ix, col), Some(NewCell::Given(_))),
            })
    }

    /// `rows`의 보이는 값을 옮긴 새 행들과, 값을 옮기지 못해 기본값으로 둔 칸 수.
    fn duplicated(&self, rows: &[RowRef]) -> (Vec<BTreeMap<usize, Value>>, usize) {
        let TargetState::Ready {
            target, columns, ..
        } = &self.edit.target
        else {
            return (Vec::new(), 0);
        };
        let copied: Vec<usize> = (0..self.rows.columns().len())
            .filter(|&col| columns.canonical(col) == Some(col) && target.duplicates(col))
            .collect();
        let mut hidden = 0;
        let mut filled = Vec::with_capacity(rows.len());
        for &row in rows {
            let mut cells = BTreeMap::new();
            for &col in &copied {
                let value = match row {
                    RowRef::Received(row) => self
                        .edit
                        .edited(row, col)
                        .or_else(|| self.rows.cell(row, col)),
                    RowRef::New(ix) => match self.new_cell(ix, col) {
                        Some(NewCell::Given(value)) => Some(value),
                        Some(NewCell::Default) | None => None,
                    },
                };
                match value {
                    // 값 대신 타입 이름만 받은 칸이다. 그 글을 넣으면 틀린 값이 된다.
                    Some(value) if shows_type_only(value) => hidden += 1,
                    Some(value) => {
                        cells.insert(col, value.clone());
                    }
                    None => {}
                }
            }
            filled.push(cells);
        }
        (filled, hidden)
    }

    /// 복제한 새 행에서 고를 보이는 열. 한 열로 된 키는 옮기지 않았으므로 그 칸이고, 아니면 첫 고칠 수 있는 칸이다.
    fn duplicate_focus(&self) -> Option<usize> {
        let TargetState::Ready {
            target, columns, ..
        } = &self.edit.target
        else {
            return None;
        };
        let shown = |wanted: &dyn Fn(usize) -> bool| self.col_order.iter().position(|&c| wanted(c));
        match *target.key() {
            [key] => shown(&|col| columns.canonical(col) == Some(key)),
            _ => shown(&|col| columns.canonical(col).is_some()),
        }
    }

    /// 누른 때의 자리에 붙여넣을 것.
    fn paste_at(&self, selection: TableSelection, text: SharedString) -> Option<Paste> {
        let (at, picked) = match (selection, self.range.range()) {
            (TableSelection::Cell(..), Some(range)) => (
                (range.rows().start, range.cols().start),
                (range.rows().len(), range.cols().len()),
            ),
            (TableSelection::Cell(row, col), None) => ((row, col), (1, 1)),
            (TableSelection::Row(row), _) => ((row, 0), (1, 1)),
            (TableSelection::Column(_) | TableSelection::None, _) => return None,
        };
        let end = self.visible_rows() + self.new_rows();
        Some(Paste {
            text,
            rows: (at.0..end)
                .take(SAVE_LIMIT)
                .filter_map(|row| self.row_ref(row))
                .collect(),
            cols: self.col_order.get(at.1..)?.to_vec(),
            picked,
            at,
        })
    }

    /// 붙여넣으면 바뀔 것. 하나라도 넣을 수 없으면 그 까닭이다.
    fn plan_paste(&self, paste: &Paste) -> Result<Filling, SharedString> {
        let TargetState::Ready {
            columns, dialect, ..
        } = &self.edit.target
        else {
            return Err(EDIT_NOT_TABLE_COLUMN_TEXT.get().into());
        };
        let table = read_pasted_table(&paste.text, SAVE_LIMIT)
            .map_err(|error| SharedString::from(error.to_string()))?;
        let (height, width) = (table.row_count(), table.columns());
        // 고른 범위가 복사한 표의 배수면 되풀이해 채운다(엑셀과 같다). 셀 하나를 여러 셀에 넣는 것도 이 경우다.
        let repeats = paste.picked.0.is_multiple_of(height) && paste.picked.1.is_multiple_of(width);
        let size = if repeats {
            paste.picked
        } else {
            (height, width)
        };
        if size.0 > SAVE_LIMIT {
            return Err(EDIT_LIMIT_TEXT.get().into());
        }
        let cols = paste
            .cols
            .get(..size.1)
            .ok_or_else(|| SharedString::from(PASTE_COLUMNS_TEXT.get()))?;
        let starts_new = matches!(paste.rows.first(), Some(RowRef::New(_)));
        if size.0 > paste.rows.len() && !starts_new {
            return Err(PASTE_ROWS_TEXT.get().into());
        }
        let source: Vec<_> = table.rows().collect();
        let mut filling = Filling {
            cells: Vec::with_capacity(size.0 * size.1),
            added: Vec::new(),
            size,
        };
        for line in 0..size.0 {
            let row = paste.rows.get(line).copied();
            let mut fresh = BTreeMap::new();
            for (at, &col) in cols.iter().enumerate() {
                let info = &self.rows.columns()[col];
                let refuse = |reason: &str| -> SharedString {
                    let (line, name) = (line + 1, &info.name);
                    tr_format!(
                        "붙여넣지 않았습니다. {line}번째 줄 {name}: {reason}",
                        "Nothing was pasted. Line {line}, {name}: {reason}"
                    )
                    .into()
                };
                let Some(canonical) = columns.canonical(col) else {
                    return Err(refuse(EDIT_NOT_TABLE_COLUMN_TEXT.get()));
                };
                let original = match row {
                    Some(RowRef::Received(row)) if self.edit.buffer.is_deleted(row) => {
                        return Err(refuse(EDIT_DELETED_ROW_TEXT.get()));
                    }
                    Some(RowRef::Received(row)) => self.rows.cell(row, col),
                    Some(RowRef::New(_)) | None => None,
                };
                let value = pasted_value(
                    &source[line % height][at % width],
                    original,
                    info.kind,
                    *dialect,
                )
                .map_err(|error| refuse(&error.to_string()))?;
                match (row, value) {
                    (Some(row), value) => filling.cells.push(((row, col), value)),
                    (None, Some(value)) => {
                        fresh.insert(canonical, value);
                    }
                    (None, None) => {}
                }
            }
            if row.is_none() {
                filling.added.push(fresh);
            }
        }
        self.fits(filling)
    }

    /// 칸들을 NULL로 바꿀 것. 하나라도 바꿀 수 없으면 그 까닭이다.
    fn plan_null(&self, rows: &[RowRef], cols: &[usize]) -> Result<Filling, SharedString> {
        let Some(columns) = self.edit.columns() else {
            return Err(EDIT_NOT_TABLE_COLUMN_TEXT.get().into());
        };
        if cols.iter().any(|&col| columns.canonical(col).is_none()) {
            return Err(EDIT_NOT_TABLE_COLUMN_TEXT.get().into());
        }
        let deleted = |row: &RowRef| matches!(*row, RowRef::Received(row) if self.edit.buffer.is_deleted(row));
        if rows.iter().any(deleted) {
            return Err(EDIT_DELETED_ROW_TEXT.get().into());
        }
        self.fits(Filling {
            cells: rows
                .iter()
                .flat_map(|&row| cols.iter().map(move |&col| ((row, col), Some(Value::Null))))
                .collect(),
            added: Vec::new(),
            size: (rows.len(), cols.len()),
        })
    }

    /// 바꿔도 변경 건수가 한도 안이면 그대로 돌려준다.
    fn fits(&self, filling: Filling) -> Result<Filling, SharedString> {
        let received = filling.cells.iter().filter_map(|&((row, _), _)| match row {
            RowRef::Received(row) => Some(row),
            RowRef::New(_) => None,
        });
        if self
            .edit
            .buffer
            .fits_with_new(received, filling.added.len())
        {
            Ok(filling)
        } else {
            Err(EDIT_LIMIT_TEXT.get().into())
        }
    }

    /// 변경 목록에 넣는다.
    fn fill(&mut self, filling: Filling) {
        let edit = &mut self.edit;
        let TargetState::Ready { columns, .. } = &edit.target else {
            return;
        };
        for ((row, col), value) in filling.cells {
            match (row, value) {
                (RowRef::Received(row), Some(value)) => {
                    if let Some(original) = self.rows.cell(row, col) {
                        edit.buffer.set((row, col), value, original, columns);
                    }
                }
                (RowRef::New(ix), Some(value)) => {
                    edit.buffer.set_new((ix, col), value, columns);
                }
                (RowRef::New(ix), None) => edit.buffer.revert_new(ix, col, columns),
                (RowRef::Received(_), None) => {}
            }
        }
        edit.buffer.add_filled(filling.added);
    }
}

/// 붙여넣은 글 `text`의 값. `original`은 받은 행의 값이고, 새 행이면 `None`이다.
///
/// 복사한 표에서는 NULL도 빈 글도 빈 칸이다. 새 행의 빈 칸은 기본값(`None`)이다. 받은 행의 빈 칸은 글자 열이면 빈 글인데,
/// 이미 NULL이던 칸은 NULL로 둔다. 다른 열은 NULL이다.
fn pasted_value(
    text: &str,
    original: Option<&Value>,
    column: ColumnKind,
    dialect: SqlDialect,
) -> Result<Option<Value>, EditValueError> {
    let kind = edit_kind(original.unwrap_or(&Value::Null), column);
    if text.is_empty() {
        return Ok(original.map(|original| {
            if kind == ColumnKind::Text && !matches!(original, Value::Null) {
                Value::Text(String::new().into())
            } else {
                Value::Null
            }
        }));
    }
    edit_value(text, kind, dialect).map(Some)
}

impl ResultPanel {
    /// 고른 행들을 복제해 새 행으로 더한다(메뉴 `행 복제`, Ctrl+Alt+Insert).
    pub(in crate::result_panel) fn duplicate_requested(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing_live(cx) {
            return;
        }
        let rows = {
            let table = self.live.read(cx);
            table.delegate().picked_rows(table.selection())
        };
        if rows.is_empty() {
            self.set_notice(DUPLICATE_PICK_TEXT.get(), cx);
            return;
        }
        self.begin_edit(EditIntent::Duplicate(rows), window, cx);
    }

    /// 새 행들을 더하고 첫 새 행의 칸을 고른다. 열린 편집기는 먼저 적용한다.
    pub(super) fn duplicate_rows(
        &mut self,
        rows: &[RowRef],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.live.read(cx).delegate().state.chunk_pending() {
            self.set_notice(EDIT_FETCHING_TEXT.get(), cx);
            return;
        }
        if !self.apply_open_editor(window, cx) {
            return;
        }
        let (filled, hidden) = self.live.read(cx).delegate().duplicated(rows);
        let added = self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            let first = delegate.edit.buffer.add_filled(filled)?;
            let row = delegate.visible_rows() + first;
            let col = delegate.duplicate_focus();
            delegate.range.clear();
            table.refresh(cx);
            match col {
                Some(col) => reveal_cell(table, row, col, cx),
                None => table.scroll_to_row(row, cx),
            }
            cx.notify();
            Some(())
        });
        if added.is_none() {
            self.set_problem(EDIT_LIMIT_TEXT.get(), cx);
        } else if hidden > 0 {
            self.set_notice(not_duplicated_text(hidden), cx);
        }
        cx.notify();
    }

    /// 클립보드의 표를 고른 자리부터 붙여넣는다(Ctrl+V, 메뉴 `붙여넣기`).
    pub(in crate::result_panel) fn paste_requested(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing_live(cx) {
            return;
        }
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| !text.is_empty())
        else {
            self.set_notice(PASTE_NOTHING_TEXT.get(), cx);
            return;
        };
        let paste = {
            let table = self.live.read(cx);
            table.delegate().paste_at(table.selection(), text.into())
        };
        match paste {
            Some(paste) => self.begin_edit(EditIntent::Paste(paste), window, cx),
            None => self.set_notice(PASTE_PICK_TEXT.get(), cx),
        }
    }

    /// 붙여넣고 그 칸들을 고른다. 열린 편집기는 먼저 적용한다.
    pub(super) fn paste(&mut self, paste: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if !self.apply_open_editor(window, cx) {
            return;
        }
        let planned = self.live.read(cx).delegate().plan_paste(paste);
        let filling = match planned {
            Ok(filling) => filling,
            Err(text) => {
                self.set_problem(text, cx);
                return;
            }
        };
        if !filling.added.is_empty() && self.live.read(cx).delegate().state.chunk_pending() {
            self.set_notice(EDIT_FETCHING_TEXT.get(), cx);
            return;
        }
        let (row, col) = paste.at;
        let (rows, cols) = filling.size;
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.fill(filling);
            delegate.range.clear();
            if rows * cols > 1 {
                // 끝 칸을 붙잡고 첫 칸을 골라, 지금 셀은 첫 칸이고 범위는 붙여넣은 칸 모두다.
                delegate.range.extend_from((row + rows - 1, col + cols - 1));
            }
            table.refresh(cx);
            table.set_selected_cell(row, col, cx);
            cx.notify();
        });
        self.set_notice(pasted_text(rows * cols), cx);
        cx.notify();
    }

    /// 고른 셀들을 NULL로 바꾼다(메뉴).
    pub(in crate::result_panel) fn null_selected(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing_live(cx) {
            return;
        }
        let (rows, cols) = {
            let table = self.live.read(cx);
            let (delegate, selection) = (table.delegate(), table.selection());
            (
                delegate.picked_rows(selection),
                delegate.picked_cols(selection),
            )
        };
        if !rows.is_empty() && !cols.is_empty() {
            self.begin_edit(EditIntent::Null { rows, cols }, window, cx);
        }
    }

    /// 칸들을 NULL로 바꾼다. 그 가운데 편집기가 열려 있으면 적용하지 않고 닫는다.
    pub(super) fn set_null(
        &mut self,
        rows: &[RowRef],
        cols: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .live
            .read(cx)
            .delegate()
            .edit
            .editor
            .as_ref()
            .map(|editor| editor.cell);
        match open {
            Some((row, col)) if rows.contains(&row) && cols.contains(&col) => {
                self.close_editor(AfterClose::FocusTable, window, cx);
            }
            Some(_) if !self.apply_editor(AfterClose::FocusTable, window, cx) => return,
            Some(_) | None => {}
        }
        let refused = self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            let filling = delegate.plan_null(rows, cols);
            cx.notify();
            filling.map(|filling| delegate.fill(filling)).err()
        });
        if let Some(text) = refused {
            self.set_problem(text, cx);
        }
        cx.notify();
    }

    /// 열린 편집기를 적용한다. 적용하지 못하면 `false`.
    fn apply_open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.live.read(cx).delegate().edit.editor.is_none()
            || self.apply_editor(AfterClose::FocusTable, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{ColumnKind, EditValueError, SqlDialect, Value};

    use super::pasted_value;

    const PG: SqlDialect = SqlDialect::Postgres;

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    /// 표를 복사해 그 자리에 붙이면 아무것도 바뀌지 않아야 한다. 빈 칸은 NULL이던 칸이면 NULL이다.
    #[test]
    fn empty_cell_keeps_null_and_clears_text() {
        let pasted = |original: &Value, kind| pasted_value("", Some(original), kind, PG);
        assert_eq!(
            pasted(&Value::Null, ColumnKind::Text),
            Ok(Some(Value::Null))
        );
        assert_eq!(pasted(&text("a"), ColumnKind::Text), Ok(Some(text(""))));
        assert_eq!(pasted(&text(""), ColumnKind::Text), Ok(Some(text(""))));
        assert_eq!(
            pasted(&Value::Int(1), ColumnKind::Int),
            Ok(Some(Value::Null))
        );
    }

    #[test]
    fn empty_cell_on_a_new_row_is_the_default() {
        assert_eq!(pasted_value("", None, ColumnKind::Text, PG), Ok(None));
        assert_eq!(pasted_value("", None, ColumnKind::Int, PG), Ok(None));
    }

    #[test]
    fn text_is_read_as_the_column_kind() {
        assert_eq!(
            pasted_value("7", None, ColumnKind::Int, PG),
            Ok(Some(Value::Int(7)))
        );
        assert_eq!(
            pasted_value("x", None, ColumnKind::Int, PG),
            Err(EditValueError::Int)
        );
    }
}
