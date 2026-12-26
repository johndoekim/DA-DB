//! 결과 열 숨기기(#166). 숨긴 열은 표의 열 목록([`ColumnLayout`])에서 빠지므로 복사, 내보내기, 레코드 보기에서도 빠진다.
//! 정렬, 필터, 저장하지 않은 변경은 그대로 남는다.
//!
//! [`ColumnLayout`]: crate::column_layout::ColumnLayout

use std::sync::Arc;

use dadb_core::{ColumnInfo, ResultRows, Text, Value, plural, tr, tr_format};
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::table::{TableSelection, TableState};
use gpui_kit::{Anchor, App, Context, IntoElement, Pixels, SharedString, Window};

use super::edit::overlaid;
use super::{ResultPanel, ResultTableDelegate};
use crate::cell_edit::{EditBuffer, EditColumns, NewCell};
use crate::column_layout::ColumnLayout;
use crate::query_state::with_commas;

/// 메뉴의 `열 숨기기`.
pub(super) const HIDE_COLUMNS_LABEL: Text = Text::new("열 숨기기", "Hide columns");

/// 메뉴의 `모두 NULL인 열 숨기기`.
pub(super) const HIDE_NULL_COLUMNS_LABEL: Text =
    Text::new("모두 NULL인 열 숨기기", "Hide all-NULL columns");

const PICK_COLUMN_TEXT: Text = Text::new(
    "숨길 열의 셀이나 머리글을 먼저 선택하세요",
    "Select a cell or header of the column to hide first",
);

const LAST_COLUMN_TEXT: Text = Text::new(
    "모든 열을 숨길 수는 없습니다",
    "At least one column must stay visible",
);

const NO_NULL_COLUMN_TEXT: Text = Text::new(
    "받은 행에 모두 NULL인 열이 없습니다",
    "No column is all NULL in the fetched rows",
);

/// 열의 순서, 숨김, 너비. 같은 결과를 서버에서 다시 정렬·필터하면 이어받는다.
#[derive(Debug, Clone)]
pub(super) struct KeptLayout {
    columns: Arc<[ColumnInfo]>,
    layout: ColumnLayout,
    widths: Vec<Pixels>,
}

impl ResultTableDelegate {
    /// 같은 문장을 다시 실행하기 전에 열 배치를 남긴다. 앞의 실행이 실패해 열이 없으면 그 전에 남긴 것을 둔다.
    pub(super) fn keep_layout(&mut self) {
        if !self.rows.columns().is_empty() {
            self.kept = Some(KeptLayout {
                columns: Arc::clone(self.rows.shared_columns()),
                layout: self.layout.clone(),
                widths: self.widths.clone(),
            });
        }
    }

    /// 새로 온 열이 남긴 배치의 열과 같으면 그 배치로 보인다.
    pub(super) fn restore_layout(&mut self) {
        let Some(kept) = &self.kept else {
            return;
        };
        let names = kept.columns.iter().map(|info| &info.name);
        if names.eq(self.rows.columns().iter().map(|info| &info.name)) {
            self.layout.clone_from(&kept.layout);
            self.widths.clone_from(&kept.widths);
            self.fit_limits();
        }
    }

    /// 숨긴 열 수.
    pub(super) fn hidden_columns(&self) -> usize {
        self.layout.hidden_count()
    }

    /// 숨길 열: 고른 셀, 범위, 열의 결과 열.
    fn columns_to_hide(&self, selection: TableSelection) -> Vec<usize> {
        let cols = match selection {
            TableSelection::Cell(..) if let Some(range) = self.range.range() => range.cols(),
            TableSelection::Cell(_, col) | TableSelection::Column(col) => col..col + 1,
            TableSelection::Row(_) | TableSelection::None => return Vec::new(),
        };
        cols.filter_map(|col| self.layout.at(col)).collect()
    }

    /// 새 행(#104)에서 값을 준 열은 받은 행이 모두 NULL이어도 숨기지 않는다.
    fn given_in_new_rows(&self, col: usize) -> bool {
        (0..self.new_rows()).any(|ix| {
            matches!(self.new_cell(ix, col), Some(NewCell::Given(value)) if !matches!(value, Value::Null))
        })
    }
}

/// `cols` 중 받은 행의 값이 모두 NULL인 열. 저장하지 않은 변경은 바꾼 값으로 본다.
fn all_null(
    rows: &ResultRows,
    edits: Option<&(EditBuffer, EditColumns)>,
    mut cols: Vec<usize>,
) -> Vec<usize> {
    for row in 0..rows.row_count() {
        let Some(values) = rows.row(row) else {
            break;
        };
        cols.retain(|&col| {
            let value = overlaid(edits, row, col).or_else(|| values.get(col));
            matches!(value, Some(Value::Null))
        });
        if cols.is_empty() {
            break;
        }
    }
    cols
}

/// 열 배치를 바꾸고 고른 것을 맞춘다. 고른 열이 그대로 보이면 그 열을 따라가고, 숨었으면 같은 자리에 온 열을 고른다.
fn change_layout(
    table: &mut TableState<ResultTableDelegate>,
    change: impl FnOnce(&mut ColumnLayout),
    cx: &mut Context<TableState<ResultTableDelegate>>,
) {
    let selection = table.selection();
    let delegate = table.delegate_mut();
    let first = match (selection, delegate.range.range()) {
        (TableSelection::Cell(..), Some(range)) => Some(range.cols().start),
        (TableSelection::Cell(_, col) | TableSelection::Column(col), _) => Some(col),
        (TableSelection::Row(_) | TableSelection::None, _) => None,
    };
    let picked = match selection {
        TableSelection::Cell(_, col) | TableSelection::Column(col) => delegate.layout.at(col),
        TableSelection::Row(_) | TableSelection::None => None,
    };
    change(&mut delegate.layout);
    delegate.fit_limits();
    delegate.col_moves += 1;
    delegate.range.clear();
    let last = delegate.layout.shown().len().saturating_sub(1);
    let to = picked
        .and_then(|col| delegate.layout.position(col))
        .or_else(|| first.map(|col| col.min(last)));
    table.refresh(cx);
    match (selection, to) {
        (TableSelection::Cell(row, _), Some(col)) => table.set_selected_cell(row, col, cx),
        (TableSelection::Column(_), Some(col)) => table.set_selected_col(col, cx),
        _ => {}
    }
    cx.notify();
}

impl ResultPanel {
    /// 메뉴에 `열 숨기기`를 둘지: 고른 열이 있고, 숨겨도 보이는 열이 남는다.
    pub(super) fn can_hide_columns(&self, cx: &App) -> bool {
        let table = self.shown_table().read(cx);
        let delegate = table.delegate();
        let cols = delegate.columns_to_hide(table.selection());
        !cols.is_empty() && cols.len() < delegate.layout.shown().len()
    }

    /// 메뉴에 `모두 NULL인 열 숨기기`를 둘지: 받은 행이 있고 보이는 열이 둘 이상이다.
    pub(super) fn can_hide_null_columns(&self, cx: &App) -> bool {
        let delegate = self.shown_table().read(cx).delegate();
        delegate.rows.row_count() > 0 && delegate.layout.shown().len() > 1
    }

    /// 고른 열을 숨긴다(메뉴, Alt+Shift+H). 칸을 고치던 중이면 먼저 적용한다.
    pub(super) fn hide_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finish_editing(window, cx) {
            return;
        }
        let table = self.shown_table().clone();
        let (cols, shown) = {
            let table = table.read(cx);
            let delegate = table.delegate();
            (
                delegate.columns_to_hide(table.selection()),
                delegate.layout.shown().len(),
            )
        };
        if cols.is_empty() {
            self.set_notice(PICK_COLUMN_TEXT.get(), cx);
            return;
        }
        if cols.len() >= shown {
            self.set_notice(LAST_COLUMN_TEXT.get(), cx);
            return;
        }
        table.update(cx, |table, cx| {
            change_layout(table, |layout| _ = layout.hide(&cols), cx);
        });
        cx.notify();
    }

    /// 받은 행의 값이 모두 NULL인 열을 숨긴다(메뉴). 백그라운드에서 찾고, 그새 결과가 바뀌면 그만둔다.
    pub(super) fn hide_null_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finish_editing(window, cx) {
            return;
        }
        let table = self.shown_table().clone();
        let delegate = table.read(cx).delegate();
        let cols: Vec<usize> = delegate
            .layout
            .shown()
            .iter()
            .copied()
            .filter(|&col| !delegate.given_in_new_rows(col))
            .collect();
        let (rows, edits) = (delegate.rows.clone(), delegate.edit_overlay());
        let generation = delegate.rows_generation;
        let received = rows.row_count();
        let partial = delegate.more_to_fetch().then_some(received);
        let found = cx
            .background_executor()
            .spawn(async move { all_null(&rows, edits.as_ref(), cols) });
        self.hiding = Some(cx.spawn(async move |panel, cx| {
            let cols = found.await;
            // 패널이 없어졌으면 할 일이 없다.
            let _ = panel.update(cx, |panel, cx| {
                panel.hiding = None;
                if table.read(cx).delegate().rows_generation != generation {
                    return;
                }
                let mut hidden = 0;
                if !cols.is_empty() {
                    table.update(cx, |table, cx| {
                        change_layout(table, |layout| hidden = layout.hide(&cols), cx);
                    });
                }
                panel.set_notice(null_columns_hidden_text(hidden, partial), cx);
            });
        }));
    }

    /// 숨긴 `col`열을 다시 보인다. `None`이면 모두 다시 보인다.
    fn show_hidden(&mut self, col: Option<usize>, cx: &mut Context<Self>) {
        self.shown_table().clone().update(cx, |table, cx| {
            change_layout(
                table,
                |layout| match col {
                    Some(col) => _ = layout.show(col),
                    None => layout.show_all(),
                },
                cx,
            );
        });
        cx.notify();
    }

    /// `숨긴 열 N개` 단추. 누르면 다시 보일 열을 고른다. 숨긴 열이 없으면 `None`.
    pub(super) fn hidden_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.table_hidden(cx) {
            return None;
        }
        let count = self.shown_table().read(cx).delegate().hidden_columns();
        if count == 0 {
            return None;
        }
        let panel = cx.entity().downgrade();
        let button = Button::new("hidden-columns")
            .label(hidden_columns_text(count))
            .tooltip(tr!(
                "숨긴 열을 다시 표시합니다",
                "Shows hidden columns again"
            ))
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                let item = |label: SharedString, col: Option<usize>| {
                    let panel = panel.clone();
                    PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        panel
                            .update(cx, |panel, cx| panel.show_hidden(col, cx))
                            .ok();
                    })
                };
                let names = panel
                    .read_with(cx, ResultPanel::hidden_names)
                    .unwrap_or_default();
                let menu = menu
                    .scrollable(true)
                    .item(item(tr!("모두 표시", "Show all").into(), None))
                    .separator();
                names
                    .into_iter()
                    .fold(menu, |menu, (col, name)| menu.item(item(name, Some(col))))
            });
        Some(button)
    }

    /// 보이는 표의 숨긴 열(결과 열, 이름).
    fn hidden_names(&self, cx: &App) -> Vec<(usize, SharedString)> {
        let delegate = self.shown_table().read(cx).delegate();
        let columns = delegate.rows.columns();
        delegate
            .layout
            .hidden()
            .filter_map(|col| Some((col, columns.get(col)?.name.to_string().into())))
            .collect()
    }
}

fn hidden_columns_text(count: usize) -> String {
    let columns_en = plural(count, "column", "columns");
    tr_format!("숨긴 열 {count}개", "{count} hidden {columns_en}")
}

/// 모두 NULL인 열을 숨긴 뒤의 알림. `partial`은 더 받을 행이 남은 결과에서 받은 행 수다.
fn null_columns_hidden_text(count: usize, partial: Option<usize>) -> String {
    if count == 0 {
        return NO_NULL_COLUMN_TEXT.get().to_owned();
    }
    let columns_en = plural(count, "column", "columns");
    match partial {
        Some(rows) => {
            let rows_en = plural(rows, "row", "rows");
            let rows = with_commas(rows);
            tr_format!(
                "받은 {rows}행에서 모두 NULL인 열 {count}개를 숨겼습니다",
                "Hid {count} {columns_en} that are NULL in all {rows} fetched {rows_en}"
            )
        }
        None => tr_format!(
            "모두 NULL인 열 {count}개를 숨겼습니다",
            "Hid {count} all-NULL {columns_en}"
        ),
    }
}
