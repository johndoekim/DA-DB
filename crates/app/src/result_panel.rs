//! 결과 표와 적재 상태.
//!
//! 셀 값은 `dadb_core::Value` 그대로 두고, `DataTable`이 화면에 그리는 셀만 [`Value::display_text`]로
//! 문자열로 바꾼다.
//!
//! 여러 문장을 실행하면 열 있는 결과를 낸 문장마다 탭을 둔다. 앞 문장의 탭은 첫 묶음까지만 들고, 마지막
//! 문장의 결과(`live`)만 열어 두고 스크롤로 이어 받는다.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dadb_core::{ColumnInfo, ColumnKind, ResultChunk, ResultRows, Value};
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Stateful, Styled as _, Subscription, Task,
    Window, div, px,
};

use crate::local_zone::{PcTimeZone, pc_time_zone};
use crate::query_state::{
    CHUNK, CHUNK_ROWS, EARLIER_TABS, Elapsed, Progress, QueryState, dropped_text, earlier_tab_text,
    tab_label,
};
use crate::session::{EarlierResult, RunId, SessionEvent, SessionHandle};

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

/// 첫 응답을 기다리는 동안 상태 줄을 다시 그리는 간격. 경과 시간을 초 단위로 보인다.
const TICK: Duration = Duration::from_secs(1);

/// `DataTable`에 결과 저장소를 잇는 delegate.
pub struct ResultTableDelegate {
    rows: ResultRows,
    /// 열마다 셀에 만들 최대 글자 수. 열 너비에서 정한다.
    char_limits: Vec<usize>,
    /// 셀 값을 문자열로 바꾼 횟수. 보이는 셀만 바꾸는지 테스트와 측정이 확인한다.
    converted_cells: u64,
    /// `timestamptz`를 보일 PC 시간대. 결과마다 새로 만든다.
    zone: PcTimeZone,
    /// 지금 실행의 상태. 다음 묶음 요청(`load_more`)이 표 안에서 불리므로 여기에 둔다.
    state: QueryState,
    /// 지금 실행이 몇 번째 문장을 실행 중인지.
    progress: Progress,
    /// 마지막으로 받은 묶음의 행 수. 다음 묶음을 요청할 때를 정한다.
    last_chunk_rows: usize,
    /// 지금 실행을 보낸 시각(GPUI 실행기 시계). 첫 응답을 기다리는 동안 상태 줄에 센다.
    started: Option<Instant>,
    /// 세션이 잰, 첫 응답까지 걸린 시간.
    took: Option<Duration>,
    /// 다음 묶음을 요청할 세션.
    session: Option<SessionHandle>,
    mode: FetchMode,
}

impl ResultTableDelegate {
    fn new() -> Self {
        Self {
            rows: ResultRows::new(Arc::from([])),
            char_limits: Vec::new(),
            converted_cells: 0,
            zone: pc_time_zone(),
            state: QueryState::Idle,
            progress: Progress::ONE,
            last_chunk_rows: CHUNK_ROWS,
            started: None,
            took: None,
            session: None,
            mode: FetchMode::OnScroll,
        }
    }

    /// 지금 실행이 아직 실행 중이거나 결과를 받는 중이면 취소하고 닫는다. 다 받지 않은 결과를 그냥
    /// 버리면 서버 쿼리가 계속 돌고 남은 행을 모두 받아서 버리기 때문이다.
    fn cancel_active_run(&self) {
        if let (Some(previous), Some(old)) = (self.state.active_run(), self.session.as_ref()) {
            old.cancel(previous);
            old.close(previous);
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
        // 오프셋 캐시를 비운다. PC 시간대를 바꾸면 다음 결과부터 반영된다.
        self.zone = pc_time_zone();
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

    /// 첫 응답을 기다리는 중인지. 이 동안 상태 줄이 기다린 시간을 센다.
    fn waiting(&self) -> bool {
        self.took.is_none()
            && matches!(
                self.state,
                QueryState::Running { .. } | QueryState::Cancelling { .. }
            )
    }

    /// 다음 묶음을 요청한다. 요청 중이거나 더 받을 것이 없으면 아무 일도 하지 않는다.
    fn request_more(&mut self) {
        if !self.state.wants_more() {
            return;
        }
        if let (Some(session), Some(run)) = (self.session.as_ref(), self.state.active_run()) {
            session.next_chunk(run, CHUNK);
            self.state = std::mem::replace(&mut self.state, QueryState::Idle).fetch_requested();
        }
    }

    /// `row`행 `col`열 셀에 보여 줄 문자열. 범위 밖이면 `None`.
    pub fn display_cell(&self, row: usize, col: usize) -> Option<String> {
        let max_chars = self
            .char_limits
            .get(col)
            .copied()
            .unwrap_or(CELL_TEXT_MAX_CHARS);
        self.rows
            .cell(row, col)
            .map(|value| value.display_text(max_chars, &self.zone))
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
        | ColumnKind::Time
        | ColumnKind::TimeTz => 130.,
        ColumnKind::Timestamp | ColumnKind::TimestampTz => 240.,
        ColumnKind::Uuid => 300.,
        ColumnKind::Text
        | ColumnKind::Json
        | ColumnKind::Bytes
        | ColumnKind::Interval
        | ColumnKind::Inet
        | ColumnKind::Array
        | ColumnKind::Range
        | ColumnKind::Multirange
        | ColumnKind::Composite
        | ColumnKind::Other => 200.,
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
        | ColumnKind::TimeTz
        | ColumnKind::Interval
        | ColumnKind::Inet
        | ColumnKind::Array
        | ColumnKind::Range
        | ColumnKind::Multirange
        | ColumnKind::Composite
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
        let text = self.display_cell(row_ix, col_ix).unwrap_or_default();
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

    fn has_more(&self, _: &App) -> bool {
        self.mode == FetchMode::OnScroll && self.state.wants_more()
    }

    fn load_more_threshold(&self) -> usize {
        crate::query_state::load_more_threshold(self.last_chunk_rows)
    }

    fn load_more(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.request_more();
        cx.notify();
    }
}

/// 결과를 받는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchMode {
    /// 첫 묶음을 받고, 표 끝에 가까워지면 다음 묶음을 받는다.
    OnScroll,
    /// 끝까지 받는다. 측정 모드가 쓴다.
    All,
}

/// 앞 문장의 결과 탭. 첫 묶음까지만 들고, 세션과 이어져 있지 않다.
struct ResultTab {
    table: Entity<TableState<ResultTableDelegate>>,
    label: SharedString,
    /// 첫 묶음 뒤에 행이 더 있었다(받아서 버렸다).
    truncated: bool,
    _subscriptions: Vec<Subscription>,
}

/// 보이는 결과 탭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShownTab {
    /// `n`번째 앞 문장 탭.
    Earlier(usize),
    /// 마지막 문장의 결과.
    Live,
}

/// 결과 표와 상태 줄.
pub struct ResultPanel {
    /// 마지막 문장의 결과. 실행 상태, 진행, 시간, 세션도 이 표의 delegate가 든다.
    live: Entity<TableState<ResultTableDelegate>>,
    /// 앞 문장의 결과 탭. 새로 실행하면 버린다.
    earlier: Vec<ResultTab>,
    shown: ShownTab,
    /// 탭 상한을 넘어 버린 앞 결과 수.
    dropped: usize,
    /// 지금 실행의 문장마다 탭 이름.
    labels: Vec<SharedString>,
    /// 첫 응답을 기다리는 동안 1초마다 상태 줄을 다시 그리는 작업. 새 실행이 오면 바꾼다.
    ticker: Option<Task<()>>,
    /// 창을 닫으려고 취소를 보내는 중이다.
    closing: bool,
    _subscriptions: Vec<Subscription>,
}

/// 결과 표 하나와, 그 표를 지켜보는 구독(열 너비, 다시 그리기)을 만든다.
fn new_table(
    window: &mut Window,
    cx: &mut Context<ResultPanel>,
) -> (Entity<TableState<ResultTableDelegate>>, Vec<Subscription>) {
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
    // 다음 묶음 요청(load_more)은 표 안에서 상태를 바꾸므로, 표가 바뀌면 상태 줄도 다시 그린다.
    let redraw = cx.observe(&table, |_, _, cx| cx.notify());
    (table, vec![widths, redraw])
}

impl ResultPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (live, subscriptions) = new_table(window, cx);
        Self {
            live,
            earlier: Vec::new(),
            shown: ShownTab::Live,
            dropped: 0,
            labels: Vec::new(),
            ticker: None,
            closing: false,
            _subscriptions: subscriptions,
        }
    }

    /// 새로 실행한다. 이전 실행이 아직 받는 중이면 먼저 취소하고 닫는다. 다 받지 않은 결과를 그냥
    /// 버리면 서버 쿼리가 계속 돌고 남은 행을 모두 받아서 버리기 때문이다. 앞 문장 탭은 모두 버린다.
    pub fn run(
        &mut self,
        run: RunId,
        statements: Vec<String>,
        session: SessionHandle,
        mode: FetchMode,
        cx: &mut Context<Self>,
    ) {
        self.earlier.clear();
        self.dropped = 0;
        self.shown = ShownTab::Live;
        self.labels = statements
            .iter()
            .enumerate()
            .map(|(index, sql)| tab_label(index, sql).into())
            .collect();
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.cancel_active_run();
            delegate.set_rows(ResultRows::new(Arc::from([])));
            delegate.state = QueryState::Running { run };
            delegate.progress = Progress {
                index: 0,
                count: statements.len(),
            };
            delegate.last_chunk_rows = CHUNK_ROWS;
            delegate.started = Some(cx.background_executor().now());
            delegate.took = None;
            delegate.mode = mode;
            // 이전 실행의 취소·닫기 명령 뒤에 새 실행이 줄을 선다.
            session.execute(run, statements, CHUNK, EARLIER_TABS);
            delegate.session = Some(session);
            // 새 결과는 맨 위부터 보여 준다.
            table.scroll_to_row(0, cx);
            table.refresh(cx);
            cx.notify();
        });
        self.start_ticker(cx);
    }

    /// 첫 응답을 기다리는 동안 1초마다 상태 줄을 다시 그린다. 응답이 오거나 실행이 끝나면 멈춘다.
    fn start_ticker(&mut self, cx: &mut Context<Self>) {
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let waiting = this.update(cx, |panel, cx| {
                    cx.notify();
                    panel.live.read(cx).delegate().waiting()
                });
                if !matches!(waiting, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// 취소 버튼을 눌렀다. 같은 처리 안에서 상태를 "취소 중"으로 바꾸고 다시 그리기를 요청한다.
    /// 그래서 다음 프레임에 바뀐다. 처음 누르면 취소를 보내고 결과를 닫는다. 취소 중에 다시 누르면
    /// 취소만 다시 보낸다(실행 직전에 보낸 취소는 서버가 쉬고 있어 무시될 수 있다).
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            if !delegate.state.can_cancel() {
                return;
            }
            let first = !matches!(delegate.state, QueryState::Cancelling { .. });
            let run = delegate.state.active_run();
            delegate.state =
                std::mem::replace(&mut delegate.state, QueryState::Idle).request_cancel();
            if let (Some(session), Some(run)) = (delegate.session.as_ref(), run) {
                session.cancel(run);
                if first {
                    session.close(run);
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    /// 세션을 버렸다(다시 연결, 연결 끊김). 지금 실행에는 이벤트가 더 오지 않으므로 끝낸다.
    pub fn detach_session(&mut self, cx: &mut Context<Self>) {
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.state =
                std::mem::replace(&mut delegate.state, QueryState::Idle).session_dropped();
            delegate.session = None;
            cx.notify();
        });
    }

    /// 세션 작업이 예기치 않게 끝났다. 실행 중인 실행을 `message`로 실패시키고 세션을 놓는다.
    pub fn session_failed(&mut self, message: &str, cx: &mut Context<Self>) {
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            if delegate.state.active_run().is_some() {
                delegate.state = QueryState::Failed {
                    message: message.to_owned(),
                    position: None,
                };
            }
            delegate.session = None;
            cx.notify();
        });
    }

    /// 커서나 선택 영역에 실행할 문장이 없었다. 보낸 것이 없으므로, 실행 중인 실행이 있으면 그대로 둔다
    /// (그 실행을 취소하려면 실행 중인 쓰기 확인을 거쳐야 한다).
    pub fn show_nothing_to_run(&mut self, cx: &mut Context<Self>) {
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            if delegate.state.active_run().is_none() {
                delegate.state = QueryState::NothingToRun;
                delegate.progress = Progress::ONE;
                cx.notify();
            }
        });
    }

    /// 창을 닫으려고 실행 중인 쿼리에 취소를 보냈다. 서버에 닿을 때까지 창이 잠깐 남는다.
    pub fn show_closing(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        cx.notify();
    }

    /// 연결 없이 실행하려 했다.
    pub fn show_not_connected(&mut self, cx: &mut Context<Self>) {
        self.live.update(cx, |table, cx| {
            table.delegate_mut().state = QueryState::NotConnected;
            cx.notify();
        });
    }

    /// 읽기 전용 연결에서 읽기 전용을 푸는 문장을 보내지 않았다. 새로 실행하려 한 것이므로 이전 실행이
    /// 아직 받는 중이면 `run`처럼 먼저 취소하고 닫는다. 상태만 바꾸면 그 실행을 더는 취소할 수 없다.
    pub fn show_read_only_blocked(&mut self, cx: &mut Context<Self>) {
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.cancel_active_run();
            delegate.state = QueryState::ReadOnlyBlocked;
            cx.notify();
        });
    }

    /// 세션 이벤트를 받는다. 지금 실행이 아닌 이벤트는 버린다. 앞 문장의 결과는 탭을 만든다(창이 필요하다).
    pub fn handle_event(
        &mut self,
        event: SessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.live.read(cx).delegate().state.active_run() != Some(event.run()) {
            return;
        }
        if let SessionEvent::Earlier { index, result, .. } = event {
            self.add_earlier(index, result, window, cx);
            return;
        }
        let columns_arrived = matches!(event, SessionEvent::Columns { .. });
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.state =
                std::mem::replace(&mut delegate.state, QueryState::Idle).on_event(&event);
            // 받는 중이거나 취소 중에 온 열과 행은 붙인다. 취소를 보냈어도 쿼리가 먼저 끝나면 정상
            // 결과로 끝난다.
            let receiving = matches!(
                delegate.state,
                QueryState::Streaming { .. } | QueryState::Cancelling { .. }
            );
            let mut columns_changed = false;
            match event {
                SessionEvent::Statement { index, count, .. } => {
                    delegate.progress = Progress { index, count };
                }
                SessionEvent::Timing { elapsed, .. } => delegate.took = Some(elapsed),
                SessionEvent::Columns { columns, .. } if receiving => {
                    delegate.set_rows(ResultRows::new(columns));
                    columns_changed = true;
                }
                SessionEvent::Chunk { chunk, .. } if receiving => {
                    delegate.last_chunk_rows = chunk.row_count();
                    if delegate.rows.push_chunk(chunk).is_err() {
                        // 드라이버가 열 정보와 다른 묶음을 보냈다. 드라이버 버그다.
                        delegate.state = QueryState::Failed {
                            message: "결과 묶음의 열 수가 열 정보와 다릅니다".to_owned(),
                            position: None,
                        };
                    } else if delegate.mode == FetchMode::All {
                        delegate.request_more();
                    }
                }
                SessionEvent::Columns { .. }
                | SessionEvent::Chunk { .. }
                | SessionEvent::End { .. }
                | SessionEvent::Command { .. }
                | SessionEvent::Failed { .. }
                | SessionEvent::Closed { .. }
                | SessionEvent::IdleClosed { .. }
                | SessionEvent::Earlier { .. } => {}
            }
            // 열이 바뀌면 표가 열 정의(머리글, 너비)를 다시 만들어야 셀을 그린다.
            if columns_changed {
                table.refresh(cx);
            }
            cx.notify();
        });
        // 마지막 문장의 결과가 열리면 그 탭을 보인다(취소 중에 온 열은 붙이지 않았으므로 열이 있을 때만).
        if columns_arrived && self.live_has_columns(cx) {
            self.shown = ShownTab::Live;
            cx.notify();
        }
    }

    /// 앞 문장의 결과로 탭을 만들고 그 탭을 보인다. 탭 상한을 넘어 버린 결과는 수만 센다.
    fn add_earlier(
        &mut self,
        index: usize,
        result: EarlierResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let EarlierResult::Rows {
            columns,
            chunk,
            truncated,
        } = result
        else {
            self.dropped += 1;
            cx.notify();
            return;
        };
        let (table, subscriptions) = new_table(window, cx);
        table.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.set_rows(earlier_rows(columns, chunk));
            delegate.state = QueryState::Done {
                rows: delegate.rows.row_count(),
            };
            table.refresh(cx);
        });
        let label = self
            .labels
            .get(index)
            .cloned()
            .unwrap_or_else(|| tab_label(index, "").into());
        self.earlier.push(ResultTab {
            table,
            label,
            truncated,
            _subscriptions: subscriptions,
        });
        self.shown = ShownTab::Earlier(self.earlier.len() - 1);
        cx.notify();
    }

    /// 마지막 문장의 결과에 열이 있는지(탭으로 보일지).
    fn live_has_columns(&self, cx: &App) -> bool {
        !self.live.read(cx).delegate().rows.columns().is_empty()
    }

    /// 탭 이름들. 앞 문장 탭, 그다음 마지막 문장의 결과(열이 있으면) 순서다.
    pub fn tab_labels(&self, cx: &App) -> Vec<SharedString> {
        let live = self
            .live_has_columns(cx)
            .then(|| self.labels.last().cloned().unwrap_or_default());
        self.earlier
            .iter()
            .map(|tab| tab.label.clone())
            .chain(live)
            .collect()
    }

    /// 탭 줄에서 `ix`번째 탭을 골랐다.
    fn select_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.shown = if ix < self.earlier.len() {
            ShownTab::Earlier(ix)
        } else {
            ShownTab::Live
        };
        cx.notify();
    }

    /// 보이는 탭의 앞 문장 탭. 마지막 문장의 결과를 보고 있으면 `None`.
    fn shown_earlier(&self) -> Option<&ResultTab> {
        match self.shown {
            ShownTab::Earlier(ix) => self.earlier.get(ix),
            ShownTab::Live => None,
        }
    }

    /// 보이는 탭의 표.
    pub fn shown_table(&self) -> &Entity<TableState<ResultTableDelegate>> {
        self.shown_earlier().map_or(&self.live, |tab| &tab.table)
    }

    #[cfg(test)]
    pub fn shown_tab(&self) -> ShownTab {
        self.shown
    }

    /// 지금까지 받은 행 수.
    #[cfg(any(test, feature = "frame-probe"))]
    pub fn row_count(&self, cx: &App) -> usize {
        self.live.read(cx).delegate().rows.row_count()
    }

    pub fn state(&self, cx: &App) -> QueryState {
        self.live.read(cx).delegate().state.clone()
    }

    #[cfg(any(test, feature = "frame-probe"))]
    pub fn table(&self) -> &Entity<TableState<ResultTableDelegate>> {
        &self.live
    }
}

/// 앞 문장 탭의 행. 드라이버가 열 정보와 다른 묶음을 보냈으면(드라이버 버그) 행 없이 열만 보인다.
fn earlier_rows(columns: Arc<[ColumnInfo]>, chunk: Option<ResultChunk>) -> ResultRows {
    let mut rows = ResultRows::new(columns);
    if let Some(chunk) = chunk {
        let _ = rows.push_chunk(chunk);
    }
    rows
}

impl Render for ResultPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let delegate = self.live.read(cx).delegate();
        // Label은 글자를 접근성 값으로 남겨 화면 테스트가 상태 줄을 읽을 수 있다.
        let elapsed = match (delegate.took, delegate.started) {
            (Some(took), _) => Elapsed::Took(took),
            (None, Some(started)) if delegate.waiting() => Elapsed::Waiting(
                cx.background_executor()
                    .now()
                    .saturating_duration_since(started),
            ),
            _ => Elapsed::Unknown,
        };
        let status = if self.closing {
            "취소를 보내는 중…".to_owned()
        } else {
            let mut status = delegate.state.status_text(
                delegate.rows.columns().len(),
                delegate.progress,
                elapsed,
            );
            if let Some(dropped) = dropped_text(self.dropped) {
                status.push_str(&dropped);
            }
            status
        };
        let can_cancel = delegate.state.can_cancel();
        let tab_status = self.shown_earlier().map(|tab| {
            let rows = &tab.table.read(cx).delegate().rows;
            earlier_tab_text(rows.row_count(), rows.columns().len(), tab.truncated)
        });
        let labels = self.tab_labels(cx);
        let selected = match self.shown {
            ShownTab::Earlier(ix) => ix,
            ShownTab::Live => self.earlier.len(),
        };
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_3()
                    .items_center()
                    .text_sm()
                    .child(
                        Label::new(status)
                            .id("query-status")
                            .text_color(cx.theme().muted_foreground),
                    )
                    .when_some(tab_status, |this, text| {
                        this.child(
                            Label::new(text)
                                .id("tab-status")
                                .text_color(cx.theme().muted_foreground),
                        )
                    })
                    .when(can_cancel, |this| {
                        this.child(
                            Button::new("cancel-query")
                                .label("취소")
                                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                        )
                    }),
            )
            // 결과가 하나면 탭 줄을 그리지 않는다. 문장 하나를 실행하는 흔한 경우의 화면과 비용이 같다.
            .when(labels.len() > 1, |this| {
                this.child(
                    TabBar::new("result-tabs")
                        .selected_index(selected)
                        .children(labels.into_iter().map(|label| Tab::new().label(label)))
                        .on_click(cx.listener(|this, ix: &usize, _, cx| this.select_tab(*ix, cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when_some(TABLE_FONT, gpui_kit::Styled::font_family)
                    .child(DataTable::new(self.shown_table()).stripe(true)),
            )
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::ResultRows;
    use gpui_kit::px;

    use super::{CELL_TEXT_MAX_CHARS, ResultTableDelegate, chars_for_width};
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

        let memo = delegate.display_cell(0, MEMO).unwrap();

        // 메모 열(200px)은 약 300자라 34자에서 자르고 `…`를 붙인다.
        assert_eq!(memo.chars().count(), 35);
        assert!(memo.ends_with('…'));
    }

    #[test]
    fn wider_column_shows_more_text() {
        let mut delegate = loaded_delegate();
        let widths = vec![px(1_200.); fake_columns().len()];

        delegate.set_column_widths(&widths);

        let memo = delegate.display_cell(0, MEMO).unwrap();
        assert_eq!(memo.chars().count(), CELL_TEXT_MAX_CHARS + 1);
    }
}
