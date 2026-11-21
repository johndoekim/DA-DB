//! 결과 표와 적재 상태.
//!
//! 셀 값은 `dadb_core::Value` 그대로 두고, `DataTable`이 화면에 그리는 셀만 [`Value::display_text`]로
//! 문자열로 바꾼다.

use std::sync::Arc;

use dadb_core::{ResultChunk, ResultRows, Value};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Task, Window, div, px,
};

use crate::fake_result::{FAKE_CHUNK_ROWS, FAKE_ROWS, fake_chunk, fake_columns};

/// 셀에 보여 줄 최대 글자 수. 넘으면 자르고 `…`를 붙인다.
pub const CELL_TEXT_MAX_CHARS: usize = 200;

/// `DataTable`에 결과 저장소를 잇는 delegate.
pub struct ResultTableDelegate {
    rows: ResultRows,
    /// 셀 값을 문자열로 바꾼 횟수. 보이는 셀만 바꾸는지 테스트와 측정이 확인한다.
    converted_cells: u64,
}

impl ResultTableDelegate {
    fn new() -> Self {
        Self {
            rows: ResultRows::new(Arc::from([])),
            converted_cells: 0,
        }
    }

    /// 셀 값을 문자열로 바꾼 횟수.
    #[cfg(test)]
    pub fn converted_cells(&self) -> u64 {
        self.converted_cells
    }

    /// 변환 횟수를 0으로 돌린다.
    #[cfg(test)]
    pub fn reset_converted_cells(&mut self) {
        self.converted_cells = 0;
    }

    /// `row`행 `col`열 셀에 보여 줄 문자열. 범위 밖이면 `None`.
    pub fn cell_text(&self, row: usize, col: usize) -> Option<String> {
        self.rows
            .cell(row, col)
            .map(|value| value.display_text(CELL_TEXT_MAX_CHARS))
    }
}

/// DB 타입 이름으로 열 너비를 정한다.
fn column_width(db_type: &str) -> f32 {
    match db_type {
        "bool" | "int4" => 90.,
        "int8" | "float8" | "numeric" | "date" | "time" | "interval" => 130.,
        "timestamp" | "timestamptz" => 240.,
        "uuid" => 300.,
        _ => 200.,
    }
}

fn is_numeric(db_type: &str) -> bool {
    matches!(db_type, "int4" | "int8" | "float8" | "numeric")
}

impl TableDelegate for ResultTableDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.rows.columns().len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.row_count()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let Some(info) = self.rows.columns().get(col_ix) else {
            return Column::new(format!("col-{col_ix}"), "");
        };
        Column::new(format!("col-{col_ix}"), info.name.to_string())
            .width(px(column_width(&info.db_type)))
            .when(is_numeric(&info.db_type), Column::text_right)
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let is_null = matches!(self.rows.cell(row_ix, col_ix), Some(Value::Null));
        let text = self.cell_text(row_ix, col_ix).unwrap_or_default();
        self.converted_cells += 1;
        div()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .when(is_null, |cell| cell.text_color(cx.theme().muted_foreground))
            .child(text)
    }
}

/// 결과 적재 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadStatus {
    /// 아직 실행하지 않았다.
    Empty,
    /// 받는 중이다.
    Loading {
        /// 지금까지 받은 행 수.
        received: usize,
    },
    /// 다 받았다.
    Done {
        /// 받은 행 수.
        rows: usize,
    },
}

/// 결과 표와 적재 상태 줄.
pub struct ResultPanel {
    table: Entity<TableState<ResultTableDelegate>>,
    status: LoadStatus,
    /// 진행 중인 적재 작업. 다시 실행하면 버려서 멈춘다.
    load: Option<Task<()>>,
}

impl ResultPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = cx.new(|cx| TableState::new(ResultTableDelegate::new(), window, cx));
        Self {
            table,
            status: LoadStatus::Empty,
            load: None,
        }
    }

    /// 가짜 결과를 처음부터 다시 받는다. 받는 중이던 적재는 멈춘다.
    ///
    /// 묶음은 백그라운드에서 만들고, 메인 스레드에서는 붙이기만 한다.
    pub fn start_fake_load(&mut self, cx: &mut Context<Self>) {
        self.load = None;
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows = ResultRows::new(fake_columns());
            table.refresh(cx);
            cx.notify();
        });
        self.status = LoadStatus::Loading { received: 0 };
        cx.notify();

        self.load = Some(cx.spawn(async move |this, cx| {
            let mut start_row = 0;
            while start_row < FAKE_ROWS {
                let rows = FAKE_CHUNK_ROWS.min(FAKE_ROWS - start_row);
                let chunk = cx
                    .background_executor()
                    .spawn(async move { fake_chunk(start_row, rows) })
                    .await;
                let appended = this.update(cx, |panel, cx| panel.append_chunk(chunk, cx));
                if appended.is_err() {
                    return;
                }
                start_row += rows;
            }
            this.update(cx, |panel, cx| {
                panel.status = LoadStatus::Done {
                    rows: panel.row_count(cx),
                };
                cx.notify();
            })
            .ok();
        }));
    }

    fn append_chunk(&mut self, chunk: ResultChunk, cx: &mut Context<Self>) {
        let received = self.table.update(cx, |table, cx| {
            let rows = &mut table.delegate_mut().rows;
            rows.push_chunk(chunk)
                .expect("가짜 묶음은 가짜 열과 열 수가 같다");
            cx.notify();
            rows.row_count()
        });
        self.status = LoadStatus::Loading { received };
        cx.notify();
    }

    /// 지금까지 받은 행 수.
    pub fn row_count(&self, cx: &App) -> usize {
        self.table.read(cx).delegate().rows.row_count()
    }

    #[cfg(any(test, feature = "frame-probe"))]
    pub fn table(&self) -> &Entity<TableState<ResultTableDelegate>> {
        &self.table
    }

    #[cfg(any(test, feature = "frame-probe"))]
    pub fn status(&self) -> &LoadStatus {
        &self.status
    }

    fn status_text(&self, cx: &App) -> String {
        match self.status {
            LoadStatus::Empty => "결과 없음. Ctrl+Enter로 실행한다".to_owned(),
            LoadStatus::Loading { received } => {
                format!("가짜 데이터 받는 중: {}행", with_commas(received))
            }
            LoadStatus::Done { rows } => format!(
                "가짜 데이터 {}행 × {}열",
                with_commas(rows),
                self.table.read(cx).delegate().rows.columns().len()
            ),
        }
    }
}

/// 세 자리마다 쉼표를 넣는다: 100000 → "100,000".
fn with_commas(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

impl Render for ResultPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.status_text(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(DataTable::new(&self.table).stripe(true)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::with_commas;

    #[test]
    fn with_commas_groups_thousands() {
        assert_eq!(with_commas(0), "0");
        assert_eq!(with_commas(999), "999");
        assert_eq!(with_commas(1_000), "1,000");
        assert_eq!(with_commas(100_000), "100,000");
        assert_eq!(with_commas(1_234_567), "1,234,567");
    }
}
