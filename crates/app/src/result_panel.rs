//! 결과 표와 적재 상태.
//!
//! 셀 값은 `dadb_core::Value` 그대로 두고, `DataTable`이 화면에 그리는 셀만 [`Value::display_text`]로
//! 문자열로 바꾼다.

use std::sync::Arc;

use dadb_core::{ColumnKind, ResultChunk, ResultRows, Value};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Stateful, Styled as _, Subscription, Task, Window, div, px,
};

use crate::fake_result::{FAKE_CHUNK_ROWS, FAKE_ROWS, fake_chunk, fake_columns};

/// 셀에 보여 줄 최대 글자 수. 넘으면 자르고 `…`를 붙인다.
pub const CELL_TEXT_MAX_CHARS: usize = 200;
/// 셀 글자 하나에 잡는 너비(px). 라틴 글자 평균보다 조금 좁게 잡아 열에 보이는 것보다 조금 더 만든다.
const CHAR_WIDTH_PX: f32 = 6.0;
/// 아주 좁은 열에도 만드는 최소 글자 수.
const MIN_CELL_CHARS: usize = 8;
/// 결과 표 글꼴. 기본 UI 글꼴에는 한글이 없어 한글은 대체 글꼴로 그려진다.
/// 한글과 영문이 모두 있는 글꼴로 맞춰 보이게 한다. 스크롤 성능 효과는 확인되지 않았다.
#[cfg(target_os = "windows")]
const TABLE_FONT: Option<&str> = Some("Malgun Gothic");
#[cfg(not(target_os = "windows"))]
const TABLE_FONT: Option<&str> = None;

/// 열 너비에 보일 만큼의 글자 수. 보이지 않는 글자까지 문자열과 글자 모양을 만들지 않으려고 쓴다.
fn chars_for_width(width: Pixels) -> usize {
    let chars = (f32::from(width) / CHAR_WIDTH_PX).ceil().max(0.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 이상으로 자른 열 너비 ÷ 6이라 usize에 들어간다"
    )]
    let chars = chars as usize;
    chars.clamp(MIN_CELL_CHARS, CELL_TEXT_MAX_CHARS)
}

/// `DataTable`에 결과 저장소를 잇는 delegate.
pub struct ResultTableDelegate {
    rows: ResultRows,
    /// 열마다 셀에 만들 최대 글자 수. 열 너비에서 정한다.
    char_limits: Vec<usize>,
    /// 셀 값을 문자열로 바꾼 횟수. 보이는 셀만 바꾸는지 테스트와 측정이 확인한다.
    converted_cells: u64,
}

impl ResultTableDelegate {
    fn new() -> Self {
        Self {
            rows: ResultRows::new(Arc::from([])),
            char_limits: Vec::new(),
            converted_cells: 0,
        }
    }

    /// 새 결과로 바꾼다. 열마다 처음 너비로 글자 수를 정한다.
    pub fn set_rows(&mut self, rows: ResultRows) {
        self.char_limits = rows
            .columns()
            .iter()
            .map(|info| chars_for_width(px(column_width(info.kind))))
            .collect();
        self.rows = rows;
    }

    /// 사용자가 열 너비를 바꾸면 그 너비에 맞춰 글자 수를 다시 정한다.
    pub fn set_column_widths(&mut self, widths: &[Pixels]) {
        self.char_limits = widths.iter().map(|&width| chars_for_width(width)).collect();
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
        let max_chars = self
            .char_limits
            .get(col)
            .copied()
            .unwrap_or(CELL_TEXT_MAX_CHARS);
        self.rows
            .cell(row, col)
            .map(|value| value.display_text(max_chars))
    }
}

/// 값 종류로 열 너비를 정한다. 종류가 늘면 여기서 컴파일 에러가 나도록 `_` 갈래를 두지 않는다.
fn column_width(kind: ColumnKind) -> f32 {
    match kind {
        ColumnKind::Bool => 90.,
        ColumnKind::Int
        | ColumnKind::Float
        | ColumnKind::Decimal
        | ColumnKind::Date
        | ColumnKind::Time => 130.,
        ColumnKind::Timestamp | ColumnKind::TimestampTz => 240.,
        ColumnKind::Uuid => 300.,
        ColumnKind::Text | ColumnKind::Json | ColumnKind::Bytes | ColumnKind::Other => 200.,
    }
}

fn is_numeric(kind: ColumnKind) -> bool {
    match kind {
        ColumnKind::Int | ColumnKind::Float | ColumnKind::Decimal => true,
        ColumnKind::Bool
        | ColumnKind::Text
        | ColumnKind::Json
        | ColumnKind::Bytes
        | ColumnKind::Uuid
        | ColumnKind::Date
        | ColumnKind::Time
        | ColumnKind::Timestamp
        | ColumnKind::TimestampTz
        | ColumnKind::Other => false,
    }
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
            .width(px(column_width(info.kind)))
            .when(is_numeric(info.kind), Column::text_right)
    }

    /// 행에 말줄임 글자 스타일을 준다. 셀은 이 스타일을 물려받으므로 셀마다 감싸는 요소를 만들지 않는다.
    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        div().id(("row", row_ix)).text_ellipsis()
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
        // 셀 컨테이너(GPUI Kit)가 이미 넘침을 자르고 줄을 바꾸지 않는다. NULL만 색을 바꾸려고 감싼다.
        let cell: AnyElement = if is_null {
            div()
                .text_color(cx.theme().muted_foreground)
                .child(text)
                .into_any_element()
        } else {
            text.into_any_element()
        };
        cell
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
    _subscriptions: Vec<Subscription>,
}

impl ResultPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // 열 옮기기는 GPUI Kit이 머리글만 옮기고 셀은 delegate가 원래 순서로 그려 어긋난다.
        // 열 옮기기는 Phase 1 기능이라 그때 delegate에 열 순서를 두고 켠다.
        let table =
            cx.new(|cx| TableState::new(ResultTableDelegate::new(), window, cx).col_movable(false));
        let widths = cx.subscribe(&table, |_, table, event: &TableEvent, cx| {
            if let TableEvent::ColumnWidthsChanged(widths) = event {
                table.update(cx, |table, cx| {
                    table.delegate_mut().set_column_widths(widths);
                    cx.notify();
                });
            }
        });
        Self {
            table,
            status: LoadStatus::Empty,
            load: None,
            _subscriptions: vec![widths],
        }
    }

    /// 가짜 결과를 처음부터 다시 받는다. 받는 중이던 적재는 멈춘다.
    ///
    /// 묶음은 백그라운드에서 만들고, 메인 스레드에서는 붙이기만 한다.
    pub fn start_fake_load(&mut self, cx: &mut Context<Self>) {
        self.load = None;
        self.table.update(cx, |table, cx| {
            table
                .delegate_mut()
                .set_rows(ResultRows::new(fake_columns()));
            // 새 결과는 맨 위부터 보여 준다.
            table.scroll_to_row(0, cx);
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
                    .when_some(TABLE_FONT, gpui_kit::Styled::font_family)
                    .child(DataTable::new(&self.table).stripe(true)),
            )
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::ResultRows;
    use gpui_kit::px;

    use super::{CELL_TEXT_MAX_CHARS, ResultTableDelegate, chars_for_width, with_commas};
    use crate::fake_result::{fake_chunk, fake_columns};

    const MEMO: usize = 15;

    fn loaded_delegate() -> ResultTableDelegate {
        let mut rows = ResultRows::new(fake_columns());
        rows.push_chunk(fake_chunk(0, 10)).unwrap();
        let mut delegate = ResultTableDelegate::new();
        delegate.set_rows(rows);
        delegate
    }

    #[test]
    fn chars_for_width_covers_visible_text() {
        assert_eq!(chars_for_width(px(200.)), 34);
        assert_eq!(chars_for_width(px(10.)), 8);
        assert_eq!(chars_for_width(px(5_000.)), CELL_TEXT_MAX_CHARS);
    }

    #[test]
    fn cell_text_fits_column_width() {
        let delegate = loaded_delegate();

        let memo = delegate.cell_text(0, MEMO).unwrap();

        // 메모 열(200px)은 약 300자라 34자에서 자르고 `…`를 붙인다.
        assert_eq!(memo.chars().count(), 35);
        assert!(memo.ends_with('…'));
    }

    #[test]
    fn wider_column_shows_more_text() {
        let mut delegate = loaded_delegate();
        let widths = vec![px(1_200.); fake_columns().len()];

        delegate.set_column_widths(&widths);

        let memo = delegate.cell_text(0, MEMO).unwrap();
        assert_eq!(memo.chars().count(), CELL_TEXT_MAX_CHARS + 1);
    }

    #[test]
    fn with_commas_groups_thousands() {
        assert_eq!(with_commas(0), "0");
        assert_eq!(with_commas(999), "999");
        assert_eq!(with_commas(1_000), "1,000");
        assert_eq!(with_commas(100_000), "100,000");
        assert_eq!(with_commas(1_234_567), "1,234,567");
    }
}
