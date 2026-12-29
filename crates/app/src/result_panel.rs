//! 결과 표와 적재 상태.
//!
//! 셀 값은 `dadb_core::Value` 그대로 두고, `DataTable`이 화면에 그리는 셀만 [`Value::display_text`]로
//! 문자열로 바꾼다.
//!
//! 여러 문장을 실행하면 열 있는 결과를 낸 문장마다 탭을 둔다. 앞 문장의 탭은 첫 묶음까지만 들고, 마지막
//! 문장의 결과(`live`)만 열어 두고 스크롤로 이어 받는다.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dadb_config::ExportSettings;
use dadb_core::{
    ColumnInfo, ColumnKind, DisplayFormat, FilterError, FilterOp, ResultChunk, ResultRows,
    RowFilter, SortDirection, SqlDialect, TextTable, UtcOffsetSource, Value, filter_order,
    is_read_only_sql, source_relation, tr, write_field, write_name,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::table::{
    Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableSelection, TableState,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, DismissEvent, Div, Entity,
    EntityId, EventEmitter, Focusable as _, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Pixels, Point, Render, ScrollStrategy, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TextAlign, Window, anchored,
    canvas, deferred, div, fill, point, px, size,
};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::cell_edit::ADD_ROW_LABEL;
use crate::cell_range::{RangeSelection, RangeStep};
use crate::column_layout::ColumnLayout;
use crate::export::{
    self, ExportFormat, ExportSpec, FromWriter, ToWriter, WriteNotes, Writer, check_target,
    default_file_name,
};
use crate::export_dialog::{
    ExportChoice, ExportForm, ExportScope, RerunChoice, open_export_dialog,
};
use crate::fonts::{self, RESULTS_SIZE};
use crate::live::{
    RerunExport, RerunExportRequested, RunOrigin, SaveExportRequested, ServerRun,
    ServerRunRequested,
};
use crate::local_zone::{PcTimeZone, pc_time_zone};
use crate::query_state::{
    CHUNK, CHUNK_ROWS, COPY_TO_LABEL, COPYING_TEXT, Copied, EARLIER_TABS, EDIT_PANEL_DROPPED_TEXT,
    EXPORT_REST_CLOSED_TEXT, Elapsed, FILTERING_TEXT, FetchHeld, FileFilter, FileRows, FileSort,
    FileSource, LINKED_ROWS_LABEL, NOTHING_TO_COPY_TEXT, PIN_LIMIT_TEXT, PIN_MEMORY_TEXT,
    PINNED_TABS, Progress, QUEUED_TEXT, QueryState, SORTING_TEXT, VIEW_PENDING_TEXT,
    closed_export_text, connection_switched_text, copied_text, dropped_text, earlier_tab_text,
    export_cancelled_text, export_failed_text, filtered_text, finished_export_text,
    partial_sort_text, pinned_label, pinned_tab_text, rerun_columns_changed_text,
    rerun_not_exported_text, result_changed_text, result_label, tab_label, written_to_text,
};
use crate::result_budget::{BUDGET_HELD_TEXT, BudgetShare, PinnedShare, ResultBudget};
use crate::result_filter::{ColumnChoice, ColumnItem, FilterBar, FilterBarEvent, chip_text};
use crate::row_view::RowView;
use crate::session::{EarlierResult, RunId, SessionEvent, SessionHandle};
use crate::settings::AppSettings;
use crate::shortcuts::{Command, with_key};
use crate::skim::{SKIM_SETTLE, SkimDetector, SkimState};
use crate::sql_editor::RunRequested;
use crate::tab_item::tab_item;
use crate::value_panel::{
    CellEditing, CellSource, PanelEvent, PanelTab, RecordSource, RowStep, VALUE_PANEL_MAX_WIDTH,
    VALUE_PANEL_MIN_WIDTH, ValuePanel, ValuePanelState,
};
use crate::view_reuse::reuse_unchanged;

use self::cell_block::CellBlock;
use self::copy_as::{KeyCopy, copy_as_menu};
use self::hidden::{HIDE_COLUMNS_LABEL, HIDE_NULL_COLUMNS_LABEL, KeptLayout};
use self::messages::Messages;
use self::plan::{PlanTab, RAW_PLAN_LABEL};
use self::server::ResultBase;
use self::stats::SelectionStats;
use self::total::Total;

mod cell_block;
mod copy_as;
mod copy_to;
mod edit;
mod hidden;
mod linked;
mod messages;
mod plan;
mod server;
mod stats;
mod total;

pub use copy_as::{CopyKeyNeeded, KEY_NO_CATALOG_TEXT, KEY_NOT_CONNECTED_TEXT};
pub use copy_to::CopyResultRequested;
pub use edit::{EditAccess, EditSaveRequested, EditTargetNeeded, SavePlan};
pub use linked::LinkedRowsRequested;
pub use total::{
    COUNT_NO_CATALOG_TEXT, COUNT_NOT_CONNECTED_TEXT, COUNT_SESSION_CHANGED_TEXT, TotalAccess,
    TotalNeeded,
};

gpui_kit::actions!(
    result_panel,
    [
        /// 결과 표에서 Ctrl+Enter: 에디터의 커서·선택 영역으로 실행한다.
        RunFromResults,
        /// 고른 셀·행·열을 복사한다.
        CopySelection,
        /// 고른 셀·행·열을 열 이름과 함께 복사한다.
        CopyWithHeaders,
        /// 내보내기 창을 띄워 보이는 탭을 파일로 내보낸다(#83).
        ExportResult,
        /// 값 패널이 열려 있으면 고른 셀(행)을 한 행 위로 옮긴다(#66).
        PreviousRow,
        /// 값 패널이 열려 있으면 고른 셀(행)을 한 행 아래로 옮긴다(#66).
        NextRow,
        /// 고른 셀(행)을 같은 열의 첫 행으로 옮긴다.
        FirstRow,
        /// 고른 셀(행)을 같은 열의 마지막 행으로 옮긴다. 표 끝이 보이므로 더 받을 행이 있으면 받는다.
        LastRow,
        /// 거르기 줄을 열고 값 칸으로 간다(#67).
        OpenFilter,
        /// 고른 셀의 값과 같은 행만 보인다(NULL이면 NULL인 행).
        FilterByValue,
        /// 고른 셀의 값과 다른 행만 보인다(NULL이면 NULL이 아닌 행).
        ExcludeValue,
        /// 보이는 탭의 거르기를 모두 푼다.
        ClearFilters,
        /// 고른 셀의 행과 외래 키로 연결된 행을 찾는다(F4, #158).
        OpenLinkedRows,
        /// 보이는 결과를 다른 연결로 복사한다(#170).
        CopyToConnection,
        /// 고른 열을 숨긴다(Alt+Shift+H, #166).
        HideColumns,
        /// 받은 행이 모두 NULL인 열을 숨긴다.
        HideNullColumns,
        /// 범위의 지금 셀을 한 칸 위로 옮긴다(Shift+↑, #82).
        ExtendUp,
        /// 범위의 지금 셀을 한 칸 아래로 옮긴다(Shift+↓).
        ExtendDown,
        /// 범위의 지금 셀을 한 칸 왼쪽으로 옮긴다(Shift+←).
        ExtendLeft,
        /// 범위의 지금 셀을 한 칸 오른쪽으로 옮긴다(Shift+→).
        ExtendRight,
        /// 범위를 같은 열의 첫 행까지 넓힌다.
        ExtendToFirstRow,
        /// 범위를 같은 열의 마지막 행까지 넓힌다. 표 끝이 보이므로 더 받을 행이 있으면 받는다.
        ExtendToLastRow,
        /// 고른 셀을 칸 안 입력란으로 고친다(F2, #71).
        EditCell,
        /// 고른 셀(범위면 그 셀들)을 NULL로 바꾼다.
        SetCellNull,
        /// 새 행의 고른 글자 열 칸을 빈 글(`''`)로 바꾼다(#124). 빈 입력란은 DB 기본값이라 따로 둔다.
        SetCellEmpty,
        /// 고른 셀(범위면 그 셀들)의 변경을 되돌린다.
        RevertCell,
        /// 고른 행(범위가 걸친 행)에 지울 표시를 한다. 모두 지울 행이면 푼다(Delete). 새 행은 바로 뺀다.
        MarkRowsDeleted,
        /// 표 끝에 새 행을 더한다(Alt+Insert, #104).
        AddRow,
        /// 고른 행들을 복제해 표 끝에 새 행으로 더한다(Ctrl+Alt+Insert, #157).
        DuplicateRows,
        /// 클립보드의 표를 고른 자리부터 붙여넣는다(Ctrl+V, #157).
        PasteCells,
        /// 저장하지 않은 변경을 모두 되돌린다.
        RevertEdits,
        /// 칸 안 입력란을 적용하지 않고 닫는다(Esc).
        CancelCellEdit,
        /// 칸 안 입력란을 적용하고 한 행 위 셀을 고른다(↑).
        ApplyCellEditUp,
        /// 칸 안 입력란을 적용하고 한 행 아래 셀을 고른다(↓).
        ApplyCellEditDown,
        /// 저장하지 않은 변경을 저장한다(Ctrl+S). 변경이 없으면 SQL 파일 저장으로 넘긴다.
        SaveEdits,
    ]
);

/// 셀에 보여 줄 최대 글자 수. 넘으면 자르고 `…`를 붙인다.
pub const CELL_TEXT_MAX_CHARS: usize = 200;
/// 기본 크기에서 셀 글자 하나에 잡는 너비(px). 라틴 글자 평균보다 조금 좁게 잡아 열에 보이는 것보다 조금 더 만든다.
const CHAR_WIDTH_PX: f32 = 6.0;
/// 기본 크기에서 행의 높이. GPUI Kit `DataTable`의 보통 크기와 같다.
const ROW_HEIGHT_PX: f32 = 32.0;
/// 열에서 글자 크기와 상관없이 같은 자리: 셀의 양쪽 여백과 열 머리의 정렬 표시.
const COLUMN_FIXED: Pixels = px(32.);
/// 기본 크기에서, 빨리 넘기는 동안 글자 대신 그리는 막대의 윗자리와 높이. 셀 글줄의 가운데에 온다.
const SKIM_BAR_TOP: Pixels = px(6.);
const SKIM_BAR_HEIGHT: Pixels = px(10.);
/// 아주 좁은 열에도 만드는 최소 글자 수.
const MIN_CELL_CHARS: usize = 8;
/// 결과 표 글꼴. 기본 UI 글꼴에는 한글이 없어 한글은 대체 글꼴로 그려진다.
/// 한글과 영문이 모두 있는 글꼴로 맞춰 보이게 한다. 스크롤 성능 효과는 확인되지 않았다.
#[cfg(target_os = "windows")]
pub const TABLE_FONT: Option<&str> = Some("Malgun Gothic");
#[cfg(not(target_os = "windows"))]
pub const TABLE_FONT: Option<&str> = None;

/// 결과 표의 글자 크기를 기본 크기로 나눈 값(#189). 행 높이, 열 너비, 셀에 만들 글자 수가 이만큼 커지고 작아진다.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TextScale(f32);

impl TextScale {
    const DEFAULT: Self = Self(1.0);

    fn of(size: Pixels) -> Self {
        Self(f32::from(size) / f32::from(RESULTS_SIZE))
    }

    /// 표의 크기. 기본이면 컴포넌트의 보통 크기를 그대로 쓴다.
    fn table_size(self) -> Size {
        if self == Self::DEFAULT {
            Size::Medium
        } else {
            Size::Size(px((ROW_HEIGHT_PX * self.0).round()))
        }
    }

    /// `from`에서 너비가 `width`이던 열의 너비. 글자가 놓이는 자리만 커지고 작아진다.
    fn column_width(self, width: Pixels, from: Self) -> Pixels {
        let fixed = width.min(COLUMN_FIXED);
        fixed + (width - fixed) * (self.0 / from.0)
    }
}

/// 열 너비에 보일 만큼의 글자 수. 보이지 않는 글자까지 문자열과 글자 모양을 만들지 않으려고 쓴다.
fn chars_for_width(width: Pixels, scale: TextScale) -> usize {
    let chars = (f32::from(width) / (CHAR_WIDTH_PX * scale.0))
        .ceil()
        .max(0.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 이상으로 자른 열 너비 ÷ 글자 너비라 usize에 들어간다"
    )]
    let chars = chars as usize;
    chars.clamp(MIN_CELL_CHARS, CELL_TEXT_MAX_CHARS)
}

/// 첫 응답을 기다리는 동안 상태 줄을 다시 그리는 간격. 경과 시간을 초 단위로 보인다.
const TICK: Duration = Duration::from_secs(1);

/// `DataTable`에 결과 저장소를 잇는 delegate.
pub struct ResultTableDelegate {
    rows: ResultRows,
    /// 결과를 바꿀 때마다 는다. 값 패널이 같은 셀을 보이는지 가린다.
    rows_generation: u64,
    /// 열을 옮기거나 숨기거나 다시 보일 때마다 는다. 레코드 보기가 같은 열을 보이는지 가린다.
    col_moves: u64,
    /// 보이는 행 → 받은 행 번호(정렬, 거르기). 값을 옮기지 않으려고 둔다.
    view: RowView,
    /// 보이는 열 → 결과 열 번호. 열을 옮기거나 숨기면(#166) 바뀐다.
    layout: ColumnLayout,
    /// 결과 열마다 너비. 열을 숨기거나 다시 보이면 표가 열 정의를 다시 만드므로, 바꾼 너비를 여기서 되찾는다.
    widths: Vec<Pixels>,
    /// 서버에서 다시 정렬·필터하기 전의 열 배치. 같은 열이 오면 이어받는다.
    kept: Option<KeptLayout>,
    /// 정렬한 결과 열과 방향.
    sort: Option<(usize, SortDirection)>,
    /// 건 거르기 조건(결과 열 번호로 건다). 모두 맞는 행만 보인다.
    filters: Arc<[RowFilter]>,
    /// 보일 순서를 만드는 작업의 번호. 정렬·거르기를 바꿀 때마다 늘어, 늦게 끝난 앞 작업의 결과를 가려낸다.
    view_generation: u64,
    /// 보일 순서를 만드는 작업의 상태.
    work: ViewWork,
    /// 마지막으로 띄운 보일 순서 작업. 버리면 작업도 멈춘다.
    view_task: Option<Task<()>>,
    /// 보이는 열마다 셀에 만들 최대 글자 수. 열 너비에서 정한다.
    char_limits: Vec<usize>,
    /// 글자 크기(#189).
    scale: TextScale,
    /// 날짜와 숫자를 보일 형식(#189). 복사와 편집에는 쓰지 않는다.
    format: DisplayFormat,
    /// 셀 값을 문자열로 바꾼 횟수. 보이는 셀만 바꾸는지 테스트와 측정이 확인한다.
    converted_cells: u64,
    /// 읽을 수 없을 만큼 빨리 넘기는지(#30). 그동안 셀 글자 대신 자리만 그린다.
    skim: SkimDetector,
    /// 크게 움직인 뒤 멈췄는지 볼 타이머. 다시 움직이면 새로 건다.
    skim_settle: Option<Task<()>>,
    /// 빨리 넘겨도 늘 글자를 그린다(측정용). 글자 그리는 비용을 따로 잰다.
    #[cfg(feature = "frame-probe")]
    never_skim: bool,
    /// `timestamptz`를 보일 PC 시간대. 결과마다 새로 만든다.
    zone: PcTimeZone,
    /// 지금 실행의 상태. 다음 묶음 요청(`load_more`)이 표 안에서 불리므로 여기에 둔다.
    state: QueryState,
    /// 지금 실행이 몇 번째 문장을 실행 중인지.
    progress: Progress,
    /// 마지막으로 받은 묶음의 행 수. 다음 묶음을 요청할 때를 정한다.
    last_chunk_rows: usize,
    /// 지금 결과에서 받은 묶음 수. 둘 이상이면 사용자가 스크롤해 더 받았다.
    chunks: usize,
    /// 지금 실행을 보낸 시각(GPUI 실행기 시계). 첫 응답을 기다리는 동안 상태 줄에 센다.
    started: Option<Instant>,
    /// 세션이 잰, 첫 응답까지 걸린 시간.
    took: Option<Duration>,
    /// 다음 묶음을 요청할 세션.
    session: Option<SessionHandle>,
    mode: FetchMode,
    /// 이 결과의 남은 행을 CSV로 이어 받아 파일에 썼다(쓰는 중 포함). 그 뒤에 오는 행은 표에 붙이지
    /// 않는다. 붙이면 파일로 간 행만큼 표가 빈다.
    rows_to_file: bool,
    /// 받은 묶음이 결과 메모리 셈(22-10)에 더한 몫. 마지막 문장의 결과 표만 든다(앞 문장 탭은 첫 묶음 하나라 세지
    /// 않는다).
    share: Option<BudgetShare>,
    /// 붙잡은 셀과 고른 범위(#82). 보이는 번호라 보이는 순서가 바뀌면 푼다.
    range: RangeSelection,
    /// 셀 편집(#71). 지금 결과의 표만 쓴다.
    edit: edit::EditState,
}

impl ResultTableDelegate {
    fn new() -> Self {
        Self {
            rows: ResultRows::new(Arc::from([])),
            rows_generation: 0,
            col_moves: 0,
            view: RowView::Received,
            layout: ColumnLayout::default(),
            widths: Vec::new(),
            kept: None,
            sort: None,
            filters: Arc::from([]),
            view_generation: 0,
            work: ViewWork::Idle,
            view_task: None,
            char_limits: Vec::new(),
            scale: TextScale::DEFAULT,
            format: DisplayFormat::default(),
            converted_cells: 0,
            skim: SkimDetector::default(),
            skim_settle: None,
            #[cfg(feature = "frame-probe")]
            never_skim: false,
            zone: pc_time_zone(),
            state: QueryState::Idle,
            progress: Progress::ONE,
            last_chunk_rows: CHUNK_ROWS,
            chunks: 0,
            started: None,
            took: None,
            session: None,
            mode: FetchMode::OnScroll,
            rows_to_file: false,
            share: None,
            range: RangeSelection::default(),
            edit: edit::EditState::default(),
        }
    }

    /// 지금 실행을 끝낸다. 실행 중(첫 응답 대기, 취소 중, CSV로 이어 받는 중)이면 취소하고 닫는다. 더 받을 행이 남은
    /// 결과면 닫기만 한다. 세션이 열린 결과 닫기 규칙으로 취소하거나(트랜잭션 밖의 읽기) 남은 행을 받아서 버린다
    /// (쓰기, PostgreSQL 트랜잭션 안의 읽기, #63). 다 받지 않은 결과를 그냥 버리면 서버 쿼리가 계속 돌고 남은 행을 모두
    /// 받아서 버리기 때문이다.
    fn stop_active_run(&self) {
        if let (Some(previous), Some(old)) = (self.state.active_run(), self.session.as_ref()) {
            if self.state.is_busy() {
                old.cancel(previous);
            }
            old.close(previous);
        }
    }

    /// 새 결과로 바꾼다. 열마다 처음 너비로 글자 수를 정하고, 정렬·거르기와 열 순서를 처음으로 돌린다.
    pub fn set_rows(&mut self, rows: ResultRows) {
        self.widths = rows
            .columns()
            .iter()
            .map(|info| self.first_width(info.kind))
            .collect();
        self.layout = ColumnLayout::new(rows.columns().len());
        self.fit_limits();
        self.forget_view();
        self.rows = rows;
        self.rows_generation += 1;
        if let Some(share) = &mut self.share {
            share.clear();
        }
        self.rows_to_file = false;
        self.chunks = 0;
        self.skim = SkimDetector::default();
        self.skim_settle = None;
        // 오프셋 캐시를 비운다. PC 시간대를 바꾸면 다음 결과부터 반영된다.
        self.zone = pc_time_zone();
    }

    /// 보이는 열의 너비로 셀 글자 수를 정한다.
    fn fit_limits(&mut self) {
        self.char_limits = self
            .layout
            .shown()
            .iter()
            .filter_map(|&col| self.widths.get(col))
            .map(|&width| chars_for_width(width, self.scale))
            .collect();
    }

    /// 열의 처음 너비.
    fn first_width(&self, kind: ColumnKind) -> Pixels {
        self.scale
            .column_width(px(column_width(kind)), TextScale::DEFAULT)
    }

    /// 글자 크기를 바꾼다. 열도 넓히거나 좁혀 보이던 만큼 보이게 한다. 같은 크기면 `false`다.
    fn set_scale(&mut self, scale: TextScale) -> bool {
        if self.scale == scale {
            return false;
        }
        for width in &mut self.widths {
            *width = scale.column_width(*width, self.scale);
        }
        self.scale = scale;
        self.fit_limits();
        true
    }

    /// 고정 탭(#82): `source`의 받은 행을 나눠 갖고(묶음 `Arc`, 값을 복사하지 않는다) 열의 순서·너비·숨김과 정렬·거르기를
    /// 이어받는다. 닫힌 결과로 두어 더 받지 않는다. 보일 순서를 만들 작업을 돌려준다(정렬도 거르기도 없으면 `None`).
    fn pin_from(&mut self, source: &Self) -> Option<ViewJob> {
        self.set_rows(source.rows.clone());
        self.layout.clone_from(&source.layout);
        self.widths.clone_from(&source.widths);
        self.fit_limits();
        self.sort = source.sort;
        self.filters = Arc::clone(&source.filters);
        self.state = QueryState::Done {
            rows: self.rows.row_count(),
        };
        self.next_view_job()
    }

    /// 이 표를 앞 결과 탭으로 옮긴다(#76). 실행의 상태는 새 표(`live`)가 잇는다. 받지 못한 행이 있는지(행을 파일로
    /// 보내다 그만뒀다)와, 스크롤해 더 받았는지를 돌려준다.
    fn hand_over(&mut self, live: &mut Self) -> (bool, bool) {
        let done = QueryState::Done {
            rows: self.rows.row_count(),
        };
        live.state = std::mem::replace(&mut self.state, done);
        live.progress = self.progress;
        live.started = self.started.take();
        live.took = self.took.take();
        live.session = self.session.take();
        live.mode = self.mode;
        (self.rows_to_file, self.chunks > 1)
    }

    /// 보이는 열의 너비(보이는 순서)로 셀 글자 수를 다시 정한다. 바뀌었으면 `true`. 열 수가 다르면(표가
    /// 열 정의를 아직 다시 만들지 않음) 아무것도 하지 않는다.
    pub fn sync_widths(&mut self, widths: &[Pixels]) -> bool {
        if widths.len() != self.char_limits.len() {
            return false;
        }
        for (&col, &width) in self.layout.shown().iter().zip(widths) {
            if let Some(kept) = self.widths.get_mut(col) {
                *kept = width;
            }
        }
        let limits: Vec<usize> = widths
            .iter()
            .map(|&width| chars_for_width(width, self.scale))
            .collect();
        if limits == self.char_limits {
            return false;
        }
        self.char_limits = limits;
        true
    }

    /// 보이는 `col_ix`열을 `to_ix` 자리로 옮긴다. 글자 수도 함께 옮긴다.
    pub fn reorder_column(&mut self, col_ix: usize, to_ix: usize) {
        if self.char_limits.len() != self.layout.shown().len()
            || !self.layout.move_shown(col_ix, to_ix)
        {
            return;
        }
        let limit = self.char_limits.remove(col_ix);
        self.char_limits.insert(to_ix, limit);
        self.col_moves += 1;
        self.range.clear();
    }

    /// 보이는 `col_ix`열로 정렬을 시작하거나(`Ascending`, `Descending`) 풀고(`Default`) 보일 순서를 만들 작업을
    /// 돌려준다. 정렬도 거르기도 없으면 받은 순서로 바로 돌리고 `None`. 앞서 시작한 작업은 버려진다.
    fn begin_sort(&mut self, col_ix: usize, sort: ColumnSort) -> Option<ViewJob> {
        let direction = match sort {
            ColumnSort::Ascending => Some(SortDirection::Ascending),
            ColumnSort::Descending => Some(SortDirection::Descending),
            ColumnSort::Default => None,
        };
        self.sort = match direction {
            Some(direction) => Some((self.layout.at(col_ix)?, direction)),
            None => None,
        };
        self.next_view_job()
    }

    /// 거르기 조건을 `filters`로 바꾸고 보일 순서를 만들 작업을 돌려준다. 정렬도 거르기도 없으면 받은 순서로
    /// 바로 돌리고 `None`.
    pub fn set_filters(&mut self, filters: Arc<[RowFilter]>) -> Option<ViewJob> {
        self.filters = filters;
        self.next_view_job()
    }

    /// 건 거르기 조건.
    pub fn filters(&self) -> &Arc<[RowFilter]> {
        &self.filters
    }

    /// 지금 정렬·거르기로 보일 순서를 만들 작업. 둘 다 없으면 받은 순서로 바로 돌리고 `None`. 보이는 순서가
    /// 바뀌므로 범위를 푼다.
    fn next_view_job(&mut self) -> Option<ViewJob> {
        self.view_generation += 1;
        self.range.clear();
        if self.sort.is_none() && self.filters.is_empty() {
            self.view = RowView::Received;
            self.work = ViewWork::Idle;
            self.view_task = None;
            return None;
        }
        self.work = ViewWork::Pending {
            generation: self.view_generation,
        };
        Some(ViewJob {
            rows: self.rows.clone(),
            sort: self.sort,
            filters: Arc::clone(&self.filters),
            generation: self.view_generation,
        })
    }

    /// 작업이 만든 보일 순서를 넣는다. 그 뒤에 정렬·거르기를 바꿨으면(`generation`이 다르면) 버리고 `false`.
    /// 작업이 도는 동안(앞 순서가 보임) 고른 범위는 보이는 행이 바뀌므로 푼다.
    fn finish_view(&mut self, generation: u64, order: Vec<u32>) -> bool {
        if self.work != (ViewWork::Pending { generation }) {
            return false;
        }
        self.range.clear();
        self.view = if self.filters.is_empty() {
            RowView::Sorted(order.into())
        } else {
            RowView::Filtered(order.into())
        };
        self.work = ViewWork::Idle;
        true
    }

    /// 정렬과 거르기를 풀고 받은 순서로 돌린다. 돌고 있는 작업의 결과는 버려진다.
    fn forget_view(&mut self) {
        self.sort = None;
        self.filters = Arc::from([]);
        self.next_view_job();
    }

    /// 보일 순서를 만드는 작업이 돌고 있는지.
    fn view_pending(&self) -> bool {
        matches!(self.work, ViewWork::Pending { .. })
    }

    /// `job`을 백그라운드에서 돌리고, 끝나면 표에 넣는다. 받은 행은 `Arc`로 나눠 가져 값을 복사하지 않는다.
    /// 10만 행이면 수십~수백 ms가 걸려 UI 스레드에서 하면 화면이 멈춘다.
    pub fn run_view_job(&mut self, job: ViewJob, cx: &mut Context<TableState<Self>>) {
        self.view_task = Some(cx.spawn(async move |table, cx| {
            let generation = job.generation;
            let order = cx
                .background_executor()
                .spawn(async move { job.order() })
                .await;
            // 표가 없어졌으면 할 일이 없다.
            let _ = table.update(cx, |table, cx| {
                if table.delegate_mut().finish_view(generation, order) {
                    cx.notify();
                }
            });
        }));
    }

    /// 정렬했거나 걸렀으면 받은 행 전체로 보일 순서를 다시 만든다. 묶음이 붙었을 때 쓴다.
    fn refresh_view(&mut self, cx: &mut Context<TableState<Self>>) {
        if self.sort.is_none() && self.filters.is_empty() {
            return;
        }
        if let Some(job) = self.next_view_job() {
            self.run_view_job(job, cx);
        }
    }

    /// 보이는 `col_ix`열로 바로 정렬한다(테스트용, 백그라운드를 거치지 않는다).
    #[cfg(test)]
    pub fn apply_sort(&mut self, col_ix: usize, sort: ColumnSort) {
        if let Some(job) = self.begin_sort(col_ix, sort) {
            self.finish_view(job.generation, job.order());
        }
    }

    /// 거르기 조건을 바로 건다(테스트용, 백그라운드를 거치지 않는다).
    #[cfg(test)]
    pub fn apply_filters(&mut self, filters: Vec<RowFilter>) {
        if let Some(job) = self.set_filters(filters.into()) {
            self.finish_view(job.generation, job.order());
        }
    }

    /// 더 받을 행이 남은 결과를 받은 행만 정렬했는지(거르지 않고).
    fn sorted_partially(&self) -> bool {
        self.sort.is_some() && self.filters.is_empty() && self.more_to_fetch()
    }

    /// 더 받을 행이 남은 결과인지.
    fn more_to_fetch(&self) -> bool {
        matches!(self.state, QueryState::Streaming { more: true, .. })
    }

    /// 걸렀으면 탭 안내 문구(받은 행 중 맞는 행). 거르는 작업이 처음 끝나기 전에는 `None`.
    fn filter_status(&self) -> Option<String> {
        (!self.filters.is_empty() && self.view.is_filtered()).then(|| {
            let held = self.more_to_fetch().then_some(if self.sort.is_some() {
                FetchHeld::SortAndFilter
            } else {
                FetchHeld::Filter
            });
            filtered_text(self.visible_rows(), self.rows.row_count(), held)
        })
    }

    /// 보이는 행 수(걸렀으면 맞는 행 수).
    pub fn visible_rows(&self) -> usize {
        self.view.len(self.rows.row_count())
    }

    /// 고른 것(보이는 번호)을 복사할 것. 값은 자르지 않은 전체 값이다. 행·열·범위는 칸을 탭 구분 규칙으로
    /// 감싸고, 보이는 행 순서(정렬, 거르기)와 보이는 열 순서다. 끝에 줄 끝을 붙이지 않는다. 셀과 행은 바로 글자를
    /// 만들고, 열과 범위는 행이 많을 수 있어 백그라운드에서 만들 작업을 돌려준다. 범위를 골랐으면(셀 선택) 범위를
    /// 복사한다. 고른 것이 없거나 표 밖이면 `None`.
    fn copy_text(&self, selection: TableSelection, headers: bool) -> Option<CopyWork> {
        let table = TextTable::Tsv;
        let zone: &dyn UtcOffsetSource = &self.zone;
        let mut out = String::new();
        match selection {
            TableSelection::None => None,
            TableSelection::Cell(..) if let Some(range) = self.range.range() => {
                self.block_copy(range.rows(), range.cols(), headers, BlockKind::Range)
            }
            TableSelection::Cell(row, col) => {
                let value = self.shown_at(row, col)?;
                if headers {
                    out.push_str(&self.column_info(col)?.name);
                    out.push('\n');
                }
                value.write_plain(&mut out, zone);
                Some(CopyWork::Ready(out, Copied::Cell))
            }
            TableSelection::Row(row) => {
                if headers {
                    self.write_names(&mut out, table);
                    out.push_str(table.line_end());
                }
                for col in 0..self.layout.shown().len() {
                    if col > 0 {
                        out.push(table.separator());
                    }
                    write_field(&mut out, self.shown_at(row, col)?, table, zone);
                }
                Some(CopyWork::Ready(out, Copied::Row))
            }
            TableSelection::Column(col) => self.block_copy(
                0..self.visible_rows(),
                col..col + 1,
                headers,
                BlockKind::Column,
            ),
        }
    }

    /// 보이는 `rows`행 × `cols`열을 백그라운드에서 복사할 작업. 열이 표 밖이면 `None`.
    fn block_copy(
        &self,
        rows: Range<usize>,
        cols: Range<usize>,
        headers: bool,
        kind: BlockKind,
    ) -> Option<CopyWork> {
        let cells = self.cell_block(rows, cols.clone())?;
        let names = if headers {
            Some(
                cols.map(|col| Some(self.column_info(col)?.name.clone()))
                    .collect::<Option<Vec<_>>>()?,
            )
        } else {
            None
        };
        Some(CopyWork::Block(Box::new(BlockCopy { cells, names, kind })))
    }

    /// 보이는 열 순서로 열 이름 줄을 쓴다(줄 끝은 붙이지 않는다).
    fn write_names(&self, out: &mut String, table: TextTable) {
        for col in 0..self.layout.shown().len() {
            if col > 0 {
                out.push(table.separator());
            }
            if let Some(info) = self.column_info(col) {
                write_name(out, &info.name, table);
            }
        }
    }

    /// 보이는 `col_ix`열의 열 정보.
    pub fn column_info(&self, col_ix: usize) -> Option<&ColumnInfo> {
        self.rows.columns().get(self.layout.at(col_ix)?)
    }

    /// 거르기 줄의 열 고르기 항목(보이는 열 순서). 숨긴 열은 뒤에 온다.
    fn column_items(&self) -> Vec<ColumnItem> {
        self.layout
            .shown()
            .iter()
            .copied()
            .chain(self.layout.hidden())
            .filter_map(|col| {
                let info = self.rows.columns().get(col)?;
                Some(ColumnItem {
                    name: info.name.to_string().into(),
                    choice: ColumnChoice {
                        col,
                        kind: info.kind,
                    },
                })
            })
            .collect()
    }

    /// 고른 셀이나 열의 결과 열 번호. 행을 골랐거나 고른 것이 없으면 `None`.
    fn selected_result_col(&self, selection: TableSelection) -> Option<usize> {
        match selection {
            TableSelection::Cell(_, col) | TableSelection::Column(col) => self.layout.at(col),
            TableSelection::Row(_) | TableSelection::None => None,
        }
    }

    /// 보이는 `row`행 `col`열 셀의 값으로 거르는 조건. NULL이면 `NULL`·`NULL 아님`, 아니면 보이는 글자(복사와
    /// 같은 글자)와 `=`·`≠`. 셀이 없으면 `None`.
    fn cell_filter(
        &self,
        row: usize,
        col: usize,
        keep: CellMatch,
    ) -> Option<Result<RowFilter, FilterError>> {
        let value = self.value_at(row, col)?;
        let kind = self.column_info(col)?.kind;
        let result_col = self.layout.at(col)?;
        let (op, operand) = match (value, keep) {
            (Value::Null, CellMatch::Same) => (FilterOp::IsNull, String::new()),
            (Value::Null, CellMatch::Except) => (FilterOp::IsNotNull, String::new()),
            (value, keep) => {
                let mut text = String::new();
                value.write_plain(&mut text, &self.zone);
                let op = match keep {
                    CellMatch::Same => FilterOp::Equal,
                    CellMatch::Except => FilterOp::NotEqual,
                };
                (op, text)
            }
        };
        Some(RowFilter::new(result_col, op, &operand, kind))
    }

    /// 보이는 `row`행의 받은 행 번호. 보이는 행 수 밖이면 `None`. 정렬한 순서를 만든 뒤에 붙은 행(다시 정렬하는
    /// 중)은 맨 뒤에 받은 순서로 보이고, 거른 순서를 만든 뒤에 붙은 행은 다시 거를 때까지 보이지 않는다.
    fn received_row(&self, row: usize) -> Option<usize> {
        self.view.received(row, self.rows.row_count())
    }

    /// 보이는 `row`행 `col`열의 값.
    fn value_at(&self, row: usize, col: usize) -> Option<&Value> {
        self.rows
            .cell(self.received_row(row)?, self.layout.at(col)?)
    }

    /// 보이는 `row`행 `col`열 셀의 자리(받은 행, 결과 열). 범위 밖이면 `None`.
    fn cell_key(&self, row: usize, col: usize) -> Option<(usize, usize)> {
        let (row, col) = (self.received_row(row)?, self.layout.at(col)?);
        self.rows.cell(row, col).map(|_| (row, col))
    }

    /// 고른 범위의 크기(행, 열). 범위가 없으면 `None`.
    #[cfg(test)]
    pub fn range_size(&self) -> Option<(usize, usize)> {
        self.range
            .range()
            .map(|range| (range.rows().len(), range.cols().len()))
    }

    /// 셀 값을 문자열로 바꾼 횟수.
    #[cfg(test)]
    pub fn converted_cells(&self) -> u64 {
        self.converted_cells
    }

    /// 이제부터 빨리 넘겨도 글자를 그린다.
    #[cfg(feature = "frame-probe")]
    pub fn never_skim(&mut self) {
        self.never_skim = true;
    }

    /// 변환 횟수를 0으로 돌린다.
    #[cfg(test)]
    pub fn reset_converted_cells(&mut self) {
        self.converted_cells = 0;
    }

    /// 더 받을 행이 있는데 결과 메모리 한도(22-10)에 닿아 받지 않는다. 다른 결과가 메모리를 놓으면 다음 요청에서
    /// 이어 받는다.
    fn budget_held(&self) -> bool {
        self.state.wants_more() && self.share.as_ref().is_some_and(BudgetShare::exhausted)
    }

    /// 행이 없을 때 표 자리에 보일 글(#146). 상태 줄이 이미 까닭을 말하는 상태(실행 중, 오류, 취소)에는 없다.
    fn empty_text(&self, cx: &App) -> Option<String> {
        if !self.filters.is_empty() && self.rows.row_count() > 0 {
            return Some(
                tr!("필터 조건에 맞는 행이 없습니다", "No rows match the filter").to_owned(),
            );
        }
        match self.state {
            QueryState::Idle => Some(with_key(
                tr!(
                    "SQL을 쓰고 실행하면 결과가 여기에 나옵니다",
                    "Write SQL and run it to see results here"
                ),
                Command::Run,
                cx,
            )),
            QueryState::Done { .. } => {
                Some(tr!("조회한 행이 없습니다", "The query returned no rows").to_owned())
            }
            QueryState::CommandDone { .. } => Some(
                tr!(
                    "결과 행이 없는 문장입니다",
                    "This statement does not return rows"
                )
                .to_owned(),
            ),
            _ => None,
        }
    }

    /// 첫 응답을 기다리는 중인지. 이 동안 상태 줄이 기다린 시간을 센다.
    fn waiting(&self) -> bool {
        self.took.is_none()
            && matches!(
                self.state,
                QueryState::Running { .. } | QueryState::Cancelling { .. }
            )
    }

    /// 받은 행의 셀 글자. 셀은 한 번만 찾는다(정렬·열 순서를 거친다). 고친 값이 있으면 그것을 보인다.
    fn value_cell(&mut self, row_ix: usize, col_ix: usize, cx: &App) -> AnyElement {
        let max_chars = self.char_limit(col_ix);
        let value = self.shown_at(row_ix, col_ix);
        let is_null = matches!(value, Some(Value::Null));
        let text = value.map_or_else(String::new, |value| {
            value.display_with(max_chars, &self.zone, self.format)
        });
        self.converted_cells += 1;
        // 셀 컨테이너(GPUI Kit)가 이미 넘침을 자르고 줄을 바꾸지 않는다. NULL만 색을 바꾸려고 감싼다.
        if is_null {
            div()
                .text_color(cx.theme().muted_foreground)
                .child(text)
                .into_any_element()
        } else {
            text.into_any_element()
        }
    }

    /// 빨리 넘기는 동안 셀 글자 대신 그리는 막대(#30). 글자가 놓이는 쪽에 그린다. 프레임마다 셀 수만큼 만드므로
    /// `div`보다 가벼운 `canvas`로 사각형만 칠한다.
    fn skimmed_cell(&self, col_ix: usize, cx: &App) -> AnyElement {
        let align = match self.column_info(col_ix) {
            Some(info) if is_numeric(info.kind) => TextAlign::Right,
            _ => TextAlign::Left,
        };
        let color = cx.theme().skeleton;
        let scale = self.scale;
        canvas(
            |_, _, _| (),
            move |cell, (), window, _| {
                window.paint_quad(fill(skim_bar(cell, align, scale), color).corner_radii(px(3.)));
            },
        )
        .w_full()
        .h((SKIM_BAR_TOP + SKIM_BAR_HEIGHT) * scale.0)
        .into_any_element()
    }

    /// 다음 묶음을 요청한다. 요청 중이거나 더 받을 것이 없거나 결과 메모리 한도에 닿았으면 아무 일도 하지 않는다.
    fn request_more(&mut self) {
        if !self.state.wants_more() || self.budget_held() {
            return;
        }
        if let (Some(session), Some(run)) = (self.session.as_ref(), self.state.active_run()) {
            session.next_chunk(run, CHUNK);
            self.state = std::mem::replace(&mut self.state, QueryState::Idle).fetch_requested();
        }
    }

    /// 보이는 `col`열의 셀에 만들 최대 글자 수.
    fn char_limit(&self, col: usize) -> usize {
        self.char_limits
            .get(col)
            .copied()
            .unwrap_or(CELL_TEXT_MAX_CHARS)
    }

    /// 보이는 `row`행 `col`열 셀에 보여 줄 문자열. 범위 밖이면 `None`.
    #[cfg(test)]
    pub fn display_cell(&self, row: usize, col: usize) -> Option<String> {
        self.shown_at(row, col)
            .map(|value| value.display_with(self.char_limit(col), &self.zone, self.format))
    }
}

/// 보일 순서(정렬·거르기)를 만드는 작업의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewWork {
    /// 보이는 순서가 지금 정렬·거르기와 맞다.
    Idle,
    /// 새 순서를 만드는 중이다. 그동안 앞 순서를 보인다. `generation`은 그 작업의 번호다.
    Pending { generation: u64 },
}

/// 백그라운드에서 돌릴 보일 순서 하나. 받은 행은 `Arc`로 나눠 가진 것이라 값을 복사하지 않는다.
pub struct ViewJob {
    rows: ResultRows,
    /// 정렬할 결과 열과 방향.
    sort: Option<(usize, SortDirection)>,
    filters: Arc<[RowFilter]>,
    /// 시작할 때의 작업 번호.
    generation: u64,
}

impl ViewJob {
    /// 보일 순서(받은 행 번호)를 만든다. 정렬한 뒤 거른다. 오래 걸릴 수 있어 백그라운드에서 부른다. 시간대는
    /// 화면과 같은 PC 시간대를 새로 만든다.
    fn order(&self) -> Vec<u32> {
        let sorted = self
            .sort
            .map(|(col, direction)| self.rows.sorted_order(col, direction));
        if self.filters.is_empty() {
            sorted.unwrap_or_default()
        } else {
            filter_order(
                &self.rows,
                &self.filters,
                sorted.as_deref(),
                &pc_time_zone(),
            )
        }
    }
}

/// 복사할 것.
enum CopyWork {
    /// 다 만든 글자(셀, 행).
    Ready(String, Copied),
    /// 백그라운드에서 만들 열이나 범위.
    Block(Box<BlockCopy>),
}

/// 백그라운드에서 만드는 복사가 열인지 범위인지(알림 문구).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Column,
    Range,
}

/// 백그라운드에서 만들 열·범위 복사. 받은 행과 보일 순서는 `Arc`로 나눠 가져 복사하지 않는다.
struct BlockCopy {
    cells: CellBlock,
    /// 머리글과 함께 복사하면 열 이름(보이는 순서).
    names: Option<Vec<Box<str>>>,
    kind: BlockKind,
}

impl BlockCopy {
    /// 보이는 행·열 순서로 글자를 만든다. 만든 글자와 알림에 쓸 복사한 것을 돌려준다. 10만 행이면 UI 스레드를
    /// 100 ms 넘게 멈추므로(23-10) 백그라운드에서 부른다.
    fn text(&self) -> (String, Copied) {
        let table = TextTable::Tsv;
        let zone = pc_time_zone();
        let mut out = String::new();
        if let Some(names) = &self.names {
            for (ix, name) in names.iter().enumerate() {
                if ix > 0 {
                    out.push(table.separator());
                }
                write_name(&mut out, name, table);
            }
        }
        let shown = self.cells.shown_rows();
        for row in shown.clone() {
            if row > shown.start || self.names.is_some() {
                out.push_str(table.line_end());
            }
            for (ix, value) in self.cells.row(row).enumerate() {
                if ix > 0 {
                    out.push(table.separator());
                }
                if let Some(value) = value {
                    write_field(&mut out, value, table, &zone);
                }
            }
        }
        let rows = shown.len();
        let copied = match self.kind {
            BlockKind::Column => Copied::Column { rows },
            BlockKind::Range => Copied::Range {
                rows,
                cols: self.cells.width(),
            },
        };
        (out, copied)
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
        // `12:34:56.123456+05:30`(21글자)이 들어가게 둔다(21-7).
        ColumnKind::TimeTz => 180.,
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

/// 셀 자리 `cell`에서 막대가 놓일 자리. `align`은 그 열의 글자가 붙는 쪽이다.
fn skim_bar(cell: Bounds<Pixels>, align: TextAlign, scale: TextScale) -> Bounds<Pixels> {
    let width = cell.size.width * 0.6;
    let left = match align {
        TextAlign::Right => cell.right() - width,
        TextAlign::Left | TextAlign::Center => cell.left(),
    };
    Bounds::new(
        point(left, cell.top() + SKIM_BAR_TOP * scale.0),
        size(width, SKIM_BAR_HEIGHT * scale.0),
    )
}

impl TableDelegate for ResultTableDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.layout.shown().len()
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_4()
            .text_sm()
            .children(self.empty_text(cx).map(|text| {
                Label::new(text)
                    .id("result-empty")
                    .text_center()
                    .text_color(muted)
            }))
    }

    /// 보이는 받은 행 뒤에 새 행(#104)이 붙는다.
    fn rows_count(&self, _: &App) -> usize {
        self.visible_rows() + self.new_rows()
    }

    /// 보이는 `col_ix`열의 정의. 키는 결과 열 번호라 열을 옮겨도 같다.
    fn column(&self, col_ix: usize, _: &App) -> Column {
        let Some((col, info)) = self
            .layout
            .at(col_ix)
            .and_then(|col| Some((col, self.rows.columns().get(col)?)))
        else {
            return Column::new(format!("col-{col_ix}"), "");
        };
        // 정렬 아이콘은 표가 열 정의를 다시 만들 때(`refresh`) 여기서 읽는다. 정렬을 이어받은 고정 탭(#82)이 그
        // 정렬을 보이도록 delegate의 정렬을 따른다.
        let sort = match self.sort {
            Some((sorted, SortDirection::Ascending)) if sorted == col => ColumnSort::Ascending,
            Some((sorted, SortDirection::Descending)) if sorted == col => ColumnSort::Descending,
            _ => ColumnSort::Default,
        };
        let width = self.widths.get(col).copied();
        Column::new(format!("col-{col}"), info.name.to_string())
            .width(width.unwrap_or_else(|| self.first_width(info.kind)))
            .when(is_numeric(info.kind), Column::text_right)
            .sortable()
            .sort(sort)
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        if let Some(job) = self.begin_sort(col_ix, sort) {
            self.run_view_job(job, cx);
        }
    }

    fn move_column(
        &mut self,
        col_ix: usize,
        to_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        self.reorder_column(col_ix, to_ix);
    }

    /// 행에 말줄임 글자 스타일을 준다. 셀은 이 스타일을 물려받으므로 셀마다 감싸는 요소를 만들지 않는다. 지울 행(#71)은
    /// 칠하고 글자에 줄을 긋는다.
    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        div()
            .id(("row", row_ix))
            .text_ellipsis()
            .when(self.is_marked_deleted(row_ix), |row| {
                row.line_through().bg(edit::deleted_tint(cx))
            })
            .when(self.new_row_at(row_ix).is_some(), |row| {
                row.bg(edit::new_tint(cx))
            })
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        // 편집 중인 칸(#71)은 입력란을 그린다. 편집기가 없으면 비교 하나다.
        if let Some(editor) = self.render_editor(row_ix, col_ix) {
            return editor;
        }
        // 새 행(#104)은 보이는 받은 행 뒤다. 받은 행이면 뺄셈 하나다.
        if let Some(ix) = self.new_row_at(row_ix) {
            let (text, muted) = self.new_cell_text(ix, col_ix);
            let shaded = self
                .range
                .range()
                .is_some_and(|range| range.shades((row_ix, col_ix)));
            return div()
                .when(muted, |this| this.text_color(cx.theme().muted_foreground))
                .child(text)
                .when(shaded, |this| {
                    this.child(div().absolute().inset_0().bg(cx.theme().table_active))
                })
                .into_any_element();
        }
        let cell = match self.skim.state() {
            SkimState::Reading => self.value_cell(row_ix, col_ix, cx),
            SkimState::Skimming => self.skimmed_cell(col_ix, cx),
        };
        // 고른 범위의 셀과 바꾼 칸(#71)은 칸을 채우는 덮개를 얹는다(셀 컨테이너가 `relative`다). 범위도 변경도
        // 없으면 비교 둘이다.
        let shaded = self
            .range
            .range()
            .is_some_and(|range| range.shades((row_ix, col_ix)));
        let edited = self.is_edited(row_ix, col_ix);
        if shaded || edited {
            div()
                .child(cell)
                .when(edited, |this| {
                    this.child(div().absolute().inset_0().bg(edit::edited_tint(cx)))
                })
                .when(shaded, |this| {
                    this.child(div().absolute().inset_0().bg(cx.theme().table_active))
                })
                .into_any_element()
        } else {
            cell
        }
    }

    /// 빨리 넘기는지 본다(#30). 표는 보이는 행이 바뀐 프레임에서 셀을 그리기 전에 부르므로 그 프레임부터 반영된다.
    fn visible_rows_changed(
        &mut self,
        visible: Range<usize>,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        #[cfg(feature = "frame-probe")]
        if self.never_skim {
            return;
        }
        self.skim.observe(&visible);
        // 스크롤 막대를 잡은 채 멈추면 표를 움직이는 이벤트가 더 오지 않는다. 타이머가 글자를 되돌린다.
        self.skim_settle = self.skim.is_moving().then(|| {
            cx.spawn(async move |table, cx| {
                cx.background_executor().timer(SKIM_SETTLE).await;
                // 표가 사라졌으면 되돌릴 글자도 없다.
                let _ = table.update(cx, |table, cx| {
                    if table.delegate_mut().skim.settle() {
                        cx.notify();
                    }
                });
            })
        });
    }

    /// 정렬하거나 거른 동안에는 더 받지 않는다. 새 행이 정렬된 행 사이에 끼어들면 보던 자리가 흔들리고, 거른 채
    /// 이어 받으면 맞는 행이 적을 때 표 끝이 늘 가까워 결과 전체를 받기 때문이다. 결과 메모리 한도에 닿은 동안에도
    /// 더 받지 않는다(표가 그릴 때마다 `load_more`를 다시 부르지 않게 여기서 막는다).
    ///
    /// 새 행(#104)이 있는 동안에도 더 받지 않는다. 새 행은 표 끝에 있어, 받으면 새 행까지 스크롤할 때마다 밀려난다.
    fn has_more(&self, _: &App) -> bool {
        self.mode == FetchMode::OnScroll
            && self.sort.is_none()
            && self.filters.is_empty()
            && self.state.wants_more()
            && !self.budget_held()
            && self.new_rows() == 0
    }

    fn load_more_threshold(&self) -> usize {
        crate::query_state::load_more_threshold(self.last_chunk_rows)
    }

    fn load_more(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.request_more();
        cx.notify();
    }

    /// 화면 낭독기가 읽을 셀 글자. 화면에 그린 글자와 같다(NULL은 "NULL"). GPUI Kit은 보조 기술이 연결되어
    /// 있을 때만 부르므로 평소 스크롤 비용은 늘지 않는다.
    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        if let Some(ix) = self.new_row_at(row_ix) {
            return Some(self.new_cell_text(ix, col_ix).0.into());
        }
        self.shown_at(row_ix, col_ix).map(|value| {
            value
                .display_with(self.char_limit(col_ix), &self.zone, self.format)
                .into()
        })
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

/// 앞 결과의 탭: 앞 문장의 결과(첫 묶음까지만 든다)이거나, 마지막 문장이 낸 여러 결과 가운데 마지막이 아닌 것(받은
/// 행을 모두 든다, #76). 세션과 이어져 있지 않다.
struct ResultTab {
    table: Entity<TableState<ResultTableDelegate>>,
    /// 결과를 낸 문장의 이름. 탭 줄에는 [`ResultPanel::result_label`]로 보인다.
    label: SharedString,
    /// 결과를 낸 문장 번호와, 그 문장의 몇 번째 결과인지(둘 다 0부터). 고정 탭은 쓰지 않는다.
    statement: usize,
    part: usize,
    /// 첫 묶음 뒤에 행이 더 있었다(받아서 버렸다).
    truncated: bool,
    /// 결과를 낸 문장. 모르면(실행한 문장이 없다) `None`.
    source: Option<ResultSource>,
    _subscriptions: Vec<Subscription>,
}

/// 결과를 낸 문장의 방언과, 그 문장이 읽은 관계(#83). SQL `INSERT` 내보내기가 값을 쓸 방언과 테이블 이름의 처음
/// 값이다. 고정 탭은 고정할 때의 것을 든다.
#[derive(Debug, Clone)]
struct ResultSource {
    dialect: SqlDialect,
    /// 문장이 관계 하나만 읽으면 그 이름 글자([`source_relation`]).
    relation: Option<Box<str>>,
}

impl ResultSource {
    fn of(statement: &str, dialect: SqlDialect) -> Self {
        Self {
            dialect,
            relation: source_relation(statement, dialect).map(Into::into),
        }
    }
}

/// 고정 탭(#82). 다시 실행해도, 연결을 바꿔도 남는다. `tab.label`은 탭 줄 이름(`고정 n: 글 머리`)이고,
/// `tab.truncated`는 더 받을 행이 남은 결과를 받은 행까지 고정했는지다.
struct PinnedTab {
    tab: ResultTab,
    /// 고정한 결과 탭의 이름. 고정을 풀어 번호가 바뀌면 이것으로 탭 줄 이름을 다시 만든다.
    source_label: SharedString,
    /// 고정한 때의 연결 이름.
    connection: SharedString,
    /// 서버가 정렬하거나 필터한 결과면 그 안내(#159).
    on_server: Option<String>,
    /// 결과 메모리 셈에 든 몫. 고정을 풀면(버리면) 뺀다.
    _share: PinnedShare,
}

/// 보이는 결과 탭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShownTab {
    /// `n`번째 고정 탭(#82).
    Pinned(usize),
    /// `n`번째 앞 문장 탭.
    Earlier(usize),
    /// 읽은 실행 계획(#163). 서버가 준 결과는 `Live`다.
    Plan,
    /// 마지막 문장의 결과.
    Live,
    /// 서버가 보낸 메시지(#155).
    Messages,
}

/// 결과 표와 상태 줄.
pub struct ResultPanel {
    /// 마지막 문장의 결과. 실행 상태, 진행, 시간, 세션도 이 표의 delegate가 든다.
    live: Entity<TableState<ResultTableDelegate>>,
    /// `live`가 마지막 문장의 몇 번째(0부터) 결과인지(#76).
    live_part: usize,
    /// 앞 문장의 결과 탭. 새로 실행하면 버린다.
    earlier: Vec<ResultTab>,
    /// 고정 탭(#82). 탭 줄 맨 앞에 있다. `고정 풀기`로 닫거나 결과 패널이 없어질 때 버린다.
    pinned: Vec<PinnedTab>,
    /// 지금 실행의 연결 이름. 고정 탭 안내에 남긴다.
    run_connection: SharedString,
    shown: ShownTab,
    /// 지금 실행에서 서버가 보낸 메시지(#155).
    messages: Messages,
    /// 지금 실행이 묻는 실행 계획(#163).
    plan: PlanTab,
    /// 탭 상한을 넘어 버린 앞 결과 수.
    dropped: usize,
    /// 지금 실행의 문장마다 탭 이름.
    labels: Vec<SharedString>,
    /// 첫 응답을 기다리는 동안 1초마다 상태 줄을 다시 그리는 작업. 새 실행이 오면 바꾼다.
    ticker: Option<Task<()>>,
    /// 창을 닫으려고 취소를 보내는 중이다.
    closing: bool,
    /// 복사 같은 동작의 결과 알림. 새로 실행하면 지운다.
    notice: Option<Notice>,
    /// 열려 있는 우클릭 메뉴.
    menu: Option<OpenMenu>,
    /// 새로 실행할 때마다 늘어난다. 저장 창이 떠 있는 동안 결과가 바뀌었는지 가린다.
    generation: u64,
    /// 열린 결과를 내보내며 이어 받는 중인 내보내기.
    export: Option<LiveExport>,
    /// 지금까지 시작한 내보내기 수. 내보내기 번호로 쓴다.
    exports: u64,
    /// 이번 실행 중 마지막으로 내보낸 폴더. 저장 창이 여기서 열린다.
    export_dir: Option<PathBuf>,
    /// 쓰는 중인 `.part`(내보내기 번호, 경로). 닫힌 결과를 쓰는 것과 끝내는 중인 것도 든다. 창을 닫으면 쓰는
    /// 작업을 기다리지 않고 모두 지운다(23-1). 쓰는 작업이 끝나면(진행 채널이 닫히면) 뺀다.
    parts: Vec<(u64, PathBuf)>,
    /// 다시 실행하거나 연결을 바꿀 때 파일을 끝내는 중이던 내보내기(36-1).
    finishing: Vec<FinishingExport>,
    /// 내보내기 창에서 마지막으로 넣은 SQL `INSERT`의 테이블 이름(#83). 형식 같은 나머지는 앱 설정에 있다(#123).
    export_table: String,
    /// 지금 실행의 문장들. 세션과 나눠 가진다. 앞 문장 탭이 결과를 낸 문장을 찾는다(#83).
    run_statements: Arc<[String]>,
    /// 다시 실행해 내보내는 실행과 쓸 파일(#83). 열 정보가 오면 파일에 쓰기 시작하고 비운다.
    pending_rerun: Option<(RunId, Arc<RerunFile>)>,
    /// 이 패널이 마지막으로 시작한 실행(셀 편집 저장 포함). 실행이 끝난 뒤에 오는 알림을 보일지 가린다(#75). 결과를
    /// 비우면 없다.
    started: Option<RunId>,
    /// 마지막으로 띄운 내보내기 창의 내용. 테스트가 창에서 고른다.
    #[cfg(test)]
    export_form: Option<gpui_kit::WeakEntity<ExportForm>>,
    /// 값 패널(#66). 처음 열 때 만든다.
    value_panel: Option<Entity<ValuePanel>>,
    /// 값 패널이 보이는(만드는 중 포함) 셀이나 행. 닫혀 있거나 안내를 보이면 `None`.
    panel_cell: Option<PanelKey>,
    /// 글자를 만드는 중인 열 복사. 버리면 멈춘다(새로 실행할 때).
    copying: Option<Task<()>>,
    /// 모두 NULL인 열을 찾는 작업(#166).
    hiding: Option<Task<()>>,
    /// 행의 키를 묻는 중인 복사(#164). 답이 오면 `copying`으로 넘어간다.
    key_copy: KeyCopy,
    /// 거르기 줄(#67). 처음 열 때 만든다.
    filter_bar: Option<FilterBarView>,
    /// 거르기 줄을 열었는지. 보이는 탭에 조건이 있으면 닫혀 있어도 보인다.
    filter_state: FilterBarState,
    /// 거르기 줄의 열 고르기를 채운 때의 표. 바뀌면 다시 채운다.
    filter_columns: Option<ColumnsKey>,
    /// 결과를 낸 문장과 서버가 건 정렬·필터(#82, #159). 마지막 실행의 마지막 문장이고, 감싼 글로 받은 결과면 원래 문장이다.
    result_base: Option<ResultBase>,
    /// 마지막 결과의 문장을 감쌀 수 있는지와, 그렇게 판단한 결과 번호(`rows_generation`). 그릴 때마다 문장을 다시 읽지
    /// 않으려고 둔다.
    wraps_on_server: Option<(u64, bool)>,
    /// 고른 범위나 열의 통계(#160).
    stats: SelectionStats,
    /// 다 받지 않은 결과의 전체 행 수(#160).
    total: Total,
    /// `live` 표의 구독. 표를 앞 결과 탭으로 옮기면 함께 옮긴다.
    live_subscriptions: Vec<Subscription>,
    _subscriptions: Vec<Subscription>,
}

/// 알림의 무게(#146).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tone {
    /// 했거나 하는 중인 일. 한 줄로 보이고 넘치면 줄인다.
    Plain,
    /// 시킨 일이 되지 않았거나 무언가를 잃었다. 눈에 띄게, 줄이지 않고 보인다.
    Problem,
}

/// 도구 줄의 알림.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Notice {
    text: SharedString,
    tone: Tone,
}

impl Notice {
    fn problem(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Problem,
        }
    }

    /// `before` 뒤에 이어 붙인다. 하나라도 문제면 문제다.
    fn after(self, before: Option<Self>) -> Self {
        match before {
            Some(before) => Self {
                text: format!("{} · {}", before.text, self.text).into(),
                tone: before.tone.max(self.tone),
            },
            None => self,
        }
    }
}

/// 무게를 정하지 않은 글은 보통 알림이다.
impl<T: Into<SharedString>> From<T> for Notice {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Plain,
        }
    }
}

/// 거르기 줄과, 줄이 더하라는 조건을 받는 구독.
struct FilterBarView {
    bar: Entity<FilterBar>,
    _events: Subscription,
}

/// 거르기 줄을 열었는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilterBarState {
    Closed,
    Open,
}

/// 거르기 줄의 열 고르기를 채운 때의 표. 표(탭), 결과, 열 순서 가운데 하나라도 바뀌면 열 목록이 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ColumnsKey {
    table: EntityId,
    generation: u64,
    col_moves: u64,
}

/// 셀 값으로 거를 때 그 값의 행을 남길지 뺄지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellMatch {
    Same,
    Except,
}

/// 표의 처음과 끝.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    First,
    Last,
}

/// 값 패널이 보이는 것. 그릴 때마다 지금 고른 것과 견주어, 같으면 다시 만들지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PanelKey {
    /// 표. 결과 탭마다 다르다.
    table: EntityId,
    /// 그 표의 결과 번호(`rows_generation`). 새로 실행하면 바뀐다.
    generation: u64,
    target: PanelTarget,
    /// 그 표의 변경 목록을 바꾼 횟수(#71). 고친 값을 다시 보인다.
    edits: u64,
    /// `값` 탭의 셀을 고칠 수 있는지(#71). `행` 탭은 늘 읽기 전용이다.
    editing: CellEditing,
}

/// 값 패널이 보이는 셀이나 행.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelTarget {
    /// `값` 탭의 셀: 받은 행, 결과 열.
    Cell { row: usize, col: usize },
    /// `행` 탭의 행: 받은 행, 보이는 행, 고른 셀의 보이는 열, 열 옮긴 수(`col_moves`, 열 순서가 바뀌면 다시 만든다).
    Record {
        row: usize,
        shown_row: usize,
        current: Option<usize>,
        col_moves: u64,
    },
}

/// 값 패널에 새로 보일 것.
enum PanelShow {
    Cell(CellSource),
    Record(RecordSource),
}

/// `tab`에 보일 셀이나 행. 고른 것이 없으면(`값` 탭은 셀, `행` 탭은 셀이나 행) `None`. 그릴 때마다 부르므로 값을
/// 복사하지 않고 자리만 정한다.
fn panel_target(
    tab: PanelTab,
    selection: TableSelection,
    delegate: &ResultTableDelegate,
) -> Option<PanelTarget> {
    match tab {
        PanelTab::Value => {
            let TableSelection::Cell(row, col) = selection else {
                return None;
            };
            let (row, col) = delegate.cell_key(row, col)?;
            Some(PanelTarget::Cell { row, col })
        }
        PanelTab::Record => {
            let (shown_row, current) = match selection {
                TableSelection::Cell(row, col) => (row, Some(col)),
                TableSelection::Row(row) => (row, None),
                TableSelection::Column(_) | TableSelection::None => return None,
            };
            let row = delegate.received_row(shown_row)?;
            Some(PanelTarget::Record {
                row,
                shown_row,
                current,
                col_moves: delegate.col_moves,
            })
        }
    }
}

/// `target`을 보일 것. 자리가 바뀌었을 때만 만든다. 고친 값은 그 셀(행)의 것만 복사한다.
fn panel_show(
    target: PanelTarget,
    editing: CellEditing,
    delegate: &ResultTableDelegate,
) -> PanelShow {
    match target {
        PanelTarget::Cell { row, col } => PanelShow::Cell(CellSource {
            rows: delegate.rows.clone(),
            row,
            col,
            edited: delegate.edited_value(row, col),
            editing,
        }),
        PanelTarget::Record {
            row,
            shown_row,
            current,
            col_moves: _,
        } => PanelShow::Record(RecordSource {
            rows: delegate.rows.clone(),
            row,
            shown_row,
            cols: delegate.layout.shown().to_vec(),
            current,
            edited: delegate.edited_row(row),
        }),
    }
}

/// 열린 결과를 CSV로 내보내며 남은 행을 이어 받는 중이다. 이어 받은 묶음은 표에 붙이지 않고 쓰는 작업에
/// 넘긴다. 묶음 하나를 다 쓴 뒤에 다음 묶음을 요청해, 메모리가 묶음 하나보다 늘지 않는다. 결과를 끝까지
/// 받았는지는 실행 상태(`ExportFinishing`)가 든다.
struct LiveExport {
    /// 내보내기 번호. 그만둔 내보내기의 늦은 진행을 가려낸다.
    id: u64,
    run: RunId,
    to: UnboundedSender<ToWriter>,
    /// 다음 묶음을 요청해 두었는지.
    next: NextChunk,
    /// 파일이 표와 다른 점(정렬을 반영하지 않음, 맞는 행만 씀).
    file: FileRows,
}

/// 다시 실행하거나 연결을 바꿀 때 파일을 끝내는 중이던 이어 받기 내보내기(36-1). 결과는 끝까지 받았으므로
/// 그만두지 않고, 끝나면 알린다.
struct FinishingExport {
    id: u64,
    file: FileRows,
}

/// 다시 실행해 내보낼 파일과 방법(#83). 저장 위치를 고른 때의 열과 거르기다(그새 결과가 바뀌었으면 내보내지 않는다).
#[derive(Debug, PartialEq)]
pub struct RerunFile {
    path: PathBuf,
    spec: ExportSpec,
    /// 표에서 보던 대로 쓸 것. 저장한 작업(#179)은 표가 없으므로 없고, 모든 열과 행을 받은 순서로 쓴다.
    layout: Option<FileLayout>,
}

/// 파일에 반영할 표의 모양.
#[derive(Debug, PartialEq)]
struct FileLayout {
    /// 저장 위치를 고른 때의 열 이름. 다시 실행한 결과의 열 이름이 다르면 열 순서와 거르기가 맞지 않으므로 쓰지 않는다.
    names: Box<[Box<str>]>,
    col_order: Vec<usize>,
    filters: Arc<[RowFilter]>,
    /// 표를 정렬했으면 파일에는 반영하지 않는다고 알린다.
    sort: FileSort,
}

impl RerunFile {
    /// 결과의 모든 열과 행을 받은 순서로 쓴다.
    pub fn whole(path: PathBuf, spec: ExportSpec) -> Self {
        Self {
            path,
            spec,
            layout: None,
        }
    }
}

impl FileLayout {
    /// 이 열들의 결과에 그대로 쓸 수 있는지.
    fn fits(&self, columns: &[ColumnInfo]) -> bool {
        columns.len() == self.names.len()
            && columns
                .iter()
                .zip(&self.names)
                .all(|(column, name)| column.name == *name)
    }
}

/// 이어 받으며 내보내는 결과의 다음 묶음.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NextChunk {
    /// 요청해 두었다. 오면 쓰는 작업에 넘긴다.
    Requested,
    /// 요청하지 않았다. 쓰는 작업이 묶음 하나를 다 쓰면 요청한다.
    Idle,
}

/// 쓰는 작업의 진행을 받을 곳.
#[derive(Debug, Clone, Copy)]
enum ExportKind {
    /// 열린 결과를 이어 받으며 쓴다.
    Live,
    /// 닫힌 결과(받은 행만)를 쓴다. `complete`이면 결과를 끝까지 받았다. `file`은 형식과 거른 표를 썼는지다.
    Closed { complete: bool, file: FileRows },
}

/// 마지막 문장의 결과를 이어 받으며 내보내는 중인지(남은 행을 받는 중이거나 파일을 끝내는 중).
fn live_exporting(state: &QueryState) -> bool {
    matches!(
        state,
        QueryState::Exporting { .. } | QueryState::ExportFinishing { .. }
    )
}

/// 셀을 우클릭해 연 메뉴. 닫히면(`DismissEvent`) 버린다.
struct OpenMenu {
    menu: Entity<PopupMenu>,
    position: Point<Pixels>,
    _dismiss: Subscription,
}

/// 결과 패널의 키 문맥. 결과 표와 탭 줄이 이 안에 있다.
pub const KEY_CONTEXT: &str = "ResultPanel";

/// 고정한 키. `secondary-`는 키맵 파일에서만 OS를 알아 풀리므로 직접 나눈다(GPUI Kit과 같다).
#[cfg(target_os = "macos")]
const COPY_KEY: &str = "cmd-c";
#[cfg(target_os = "macos")]
const PASTE_KEY: &str = "cmd-v";
#[cfg(target_os = "macos")]
const FIRST_ROW_KEY: &str = "cmd-up";
#[cfg(target_os = "macos")]
const LAST_ROW_KEY: &str = "cmd-down";
#[cfg(target_os = "macos")]
const EXTEND_FIRST_KEY: &str = "cmd-shift-up";
#[cfg(target_os = "macos")]
const EXTEND_LAST_KEY: &str = "cmd-shift-down";
#[cfg(not(target_os = "macos"))]
const COPY_KEY: &str = "ctrl-c";
#[cfg(not(target_os = "macos"))]
const PASTE_KEY: &str = "ctrl-v";
#[cfg(not(target_os = "macos"))]
const FIRST_ROW_KEY: &str = "ctrl-home";
#[cfg(not(target_os = "macos"))]
const LAST_ROW_KEY: &str = "ctrl-end";
#[cfg(not(target_os = "macos"))]
const EXTEND_FIRST_KEY: &str = "ctrl-shift-home";
#[cfg(not(target_os = "macos"))]
const EXTEND_LAST_KEY: &str = "ctrl-shift-end";

/// 결과 패널의 고정한 키를 묶는다. Ctrl+C는 고른 것을 복사한다. Ctrl+Home·Ctrl+End는 같은 열의 첫·마지막 행으로 간다.
/// End·Home은 GPUI Kit이 셀 선택에서 그 행의 끝·첫 열로 묶었다(표 계산기와 같다). Shift+방향키와 Ctrl+Shift+End·Home은
/// 범위를 넓히고 줄인다(#82). 명령의 키(실행, 필터, 셀 편집 등)는 바꿀 수 있어 [`crate::shortcuts`]가 묶는다.
pub fn bind_keys(cx: &mut App) {
    crate::shortcuts::install(cx);
    cx.bind_keys([
        KeyBinding::new(COPY_KEY, CopySelection, Some(KEY_CONTEXT)),
        KeyBinding::new(FIRST_ROW_KEY, FirstRow, Some(KEY_CONTEXT)),
        KeyBinding::new(LAST_ROW_KEY, LastRow, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-up", ExtendUp, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-down", ExtendDown, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-left", ExtendLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-right", ExtendRight, Some(KEY_CONTEXT)),
        KeyBinding::new(EXTEND_FIRST_KEY, ExtendToFirstRow, Some(KEY_CONTEXT)),
        KeyBinding::new(EXTEND_LAST_KEY, ExtendToLastRow, Some(KEY_CONTEXT)),
        KeyBinding::new(PASTE_KEY, PasteCells, Some(KEY_CONTEXT)),
        // 칸 안 입력란의 Esc는 입력란이 받아 넘기고, 위·아래는 한 줄 입력란이 처리하지 않아 표가 받는다. 여기서 먼저
        // 받아 Esc는 취소, 위·아래는 적용한 뒤 옮긴다(적용하지 못하면 옮기지 않는다). 같은 깊이의 묶음은 나중에 묶은
        // 것이 먼저라 입력란보다 먼저 받는다.
        KeyBinding::new("escape", CancelCellEdit, Some(edit::EDITOR_KEYS)),
        KeyBinding::new("up", ApplyCellEditUp, Some(edit::EDITOR_KEYS)),
        KeyBinding::new("down", ApplyCellEditDown, Some(edit::EDITOR_KEYS)),
    ]);
}

impl EventEmitter<RunRequested> for ResultPanel {}

impl EventEmitter<ServerRunRequested> for ResultPanel {}

impl EventEmitter<RerunExportRequested> for ResultPanel {}

impl EventEmitter<SaveExportRequested> for ResultPanel {}

impl EventEmitter<EditTargetNeeded> for ResultPanel {}

impl EventEmitter<CopyKeyNeeded> for ResultPanel {}

impl EventEmitter<LinkedRowsRequested> for ResultPanel {}
impl EventEmitter<CopyResultRequested> for ResultPanel {}

impl EventEmitter<TotalNeeded> for ResultPanel {}

impl EventEmitter<EditSaveRequested> for ResultPanel {}

/// 내보내기 창에서 형식, 구분자, 인코딩을 골라 내보냈다(#123). `MainView`가 앱 설정에 남긴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportChosen(pub ExportSettings);

impl EventEmitter<ExportChosen> for ResultPanel {}

/// 결과를 비울 때 이전 실행을 어떻게 끝내는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviousRun {
    /// 세션을 버리므로 세션이 취소한다(그 연결을 다시 맺음).
    DroppedWithSession,
    /// 이전 연결은 열린 채라 취소를 보내고 닫는다(탭이 다른 연결로 옮김).
    Cancel,
}

/// 결과 표 하나와, 그 표를 지켜보는 구독(열 너비, 다시 그리기, 우클릭)을 만든다.
fn new_table(
    window: &mut Window,
    cx: &mut Context<ResultPanel>,
) -> (Entity<TableState<ResultTableDelegate>>, Vec<Subscription>) {
    // 열 옮기기: GPUI Kit은 머리글을 옮기고 delegate의 `move_column`을 부른다. delegate가 열 순서를 들고
    // 셀을 그 순서로 그린다. 셀 선택: 셀, 행(행 머리), 열(머리글)을 고를 수 있다.
    let table =
        cx.new(|cx| TableState::new(ResultTableDelegate::new(), window, cx).cell_selectable(true));
    // 표가 바뀔 때마다(끄는 중의 열 너비 포함) 다시 그린다. 다음 묶음 요청(load_more)도 표 안에서 상태를
    // 바꾸므로 상태 줄을 다시 그려야 한다.
    let redraw = cx.observe(&table, |_, table, cx| {
        sync_column_widths(&table, cx);
        cx.notify();
    });
    // 셀을 고르면 범위를 맞춘다(Shift면 넓힌다, #82). 행·열을 고르거나 선택을 풀면 범위도 푼다. 셀 선택을 켜면
    // GPUI Kit은 셀 우클릭에 delegate의 메뉴를 부르지 않고 이벤트만 낸다. 고른 범위, 행, 열의 밖이면 그 셀을 고르고
    // 메뉴를 직접 연다. 안이면 고른 것을 두고 메뉴만 연다. 행 머리를 우클릭하면 그 행을 고르고 연다(#164).
    let events = cx.subscribe_in(
        &table,
        window,
        |panel, table, event: &TableEvent, window, cx| match *event {
            TableEvent::SelectCell(row, col) => {
                let shift = window.modifiers().shift;
                table.update(cx, |table, cx| {
                    table.delegate_mut().range.select((row, col), shift);
                    cx.notify();
                });
                panel.cell_selected(table.entity_id(), (row, col), window, cx);
            }
            TableEvent::DoubleClickedCell(row, col) => {
                panel.double_clicked(table.entity_id(), (row, col), window, cx);
            }
            TableEvent::SelectRow(_) | TableEvent::SelectColumn(_) | TableEvent::ClearSelection => {
                table.update(cx, |table, cx| {
                    table.delegate_mut().range.clear();
                    cx.notify();
                });
            }
            TableEvent::RightClickedCell(row, col) => {
                let inside = match table.read(cx).selection() {
                    TableSelection::Cell(..) => table
                        .read(cx)
                        .delegate()
                        .range
                        .range()
                        .is_some_and(|range| range.contains((row, col))),
                    TableSelection::Row(selected) => selected == row,
                    TableSelection::Column(selected) => selected == col,
                    TableSelection::None => false,
                };
                if !inside {
                    table.update(cx, |table, cx| table.set_selected_cell(row, col, cx));
                }
                panel.open_menu(window, cx);
            }
            TableEvent::RightClickedRow(Some(row)) => {
                if table.read(cx).selection() != TableSelection::Row(row) {
                    table.update(cx, |table, cx| table.set_selected_row(row, cx));
                }
                panel.open_menu(window, cx);
            }
            _ => {}
        },
    );
    let release = release_on_drop(&table, window, cx);
    (table, vec![redraw, events, release])
}

/// 표를 버릴 때 GPUI Kit 1.1.0의 순환 참조를 끊는 구독이다. 표의 다른 구독과 함께 들고 함께 버린다(#129).
///
/// `TableState`는 그릴 때 우클릭 메뉴를 여는 자리를 들고, 그 자리의 메뉴 함수가 다시 표를 붙잡는다. 그래서 한 번이라도
/// 그린 표는 아무도 들지 않아도 풀리지 않고, 결과의 행과 결과 메모리 셈([`BudgetShare`])이 앱을 끌 때까지 남는다.
/// 버릴 때 표의 상태를 그린 적 없는 새 상태로 바꿔 순환을 끊는다. GPUI Kit이 고치면 지운다
/// (`main_view/tests/release.rs`가 지킨다).
fn release_on_drop(
    table: &Entity<TableState<ResultTableDelegate>>,
    window: &Window,
    cx: &mut Context<ResultPanel>,
) -> Subscription {
    let table = table.clone();
    let owner = cx.new(|cx| {
        cx.on_release_in(window, move |_, window, cx| {
            table.update(cx, |table, cx| {
                *table = TableState::new(ResultTableDelegate::new(), window, cx);
            });
        })
        .detach();
        TableOwner
    });
    Subscription::new(move || drop(owner))
}

/// 표를 든 쪽이 버렸는지 GPUI에게 듣는 엔티티([`release_on_drop`]).
struct TableOwner;

/// 셀을 고르고 화면에 보이게 스크롤한다. 키보드나 코드로 셀을 옮길 때 쓴다. GPUI Kit의 `set_selected_cell`은 고르기만
/// 한다(#129).
fn reveal_cell(
    table: &mut TableState<ResultTableDelegate>,
    row: usize,
    col: usize,
    cx: &mut Context<TableState<ResultTableDelegate>>,
) {
    table.set_selected_cell(row, col, cx);
    table
        .vertical_scroll_handle
        .scroll_to_item(row, ScrollStrategy::Center);
    table.scroll_to_col(col, cx);
}

/// 행을 고르고 화면에 보이게 스크롤한다. 내려가면 화면 아래에, 올라가면 위에 둔다.
fn reveal_row(
    table: &mut TableState<ResultTableDelegate>,
    row: usize,
    cx: &mut Context<TableState<ResultTableDelegate>>,
) {
    let edge = match table.selection() {
        TableSelection::Row(from) if row <= from => ScrollStrategy::Top,
        _ => ScrollStrategy::Bottom,
    };
    table.set_selected_row(row, cx);
    table.vertical_scroll_handle.scroll_to_item(row, edge);
}

/// 표의 지금 열 너비로 셀 글자 수를 맞춘다. `ColumnWidthsChanged`는 마우스를 놓을 때만 오지만,
/// `col_width`는 끄는 동안의 너비를 준다. 바뀌었을 때만 표를 다시 그리게 해 되풀이되지 않는다.
fn sync_column_widths(table: &Entity<TableState<ResultTableDelegate>>, cx: &mut App) {
    let widths: Vec<Pixels> = {
        let state = table.read(cx);
        (0..state.delegate().layout.shown().len())
            .filter_map(|ix| state.col_width(ix))
            .collect()
    };
    table.update(cx, |table, cx| {
        if table.delegate_mut().sync_widths(&widths) {
            cx.notify();
        }
    });
}

impl ResultPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_keys(cx);
        total::withdraw_on_release(cx);
        copy_as::withdraw_on_release(cx);
        let (live, live_subscriptions) = new_table(window, cx);
        // 값 패널을 열고 닫으면(창 전체에 하나) 다시 그려 패널을 맞춘다. 닫으면 가려진 SQL 탭의 패널도 바로 값을
        // 놓는다(그리지 않는 결과 패널은 그릴 때 맞추지 못한다).
        let value_panel_changed = cx.observe_global::<ValuePanelState>(|this, cx| {
            if ValuePanelState::open(cx).is_none() {
                this.release_value_panel(cx);
            }
            cx.notify();
        });
        let settings_changed = cx.observe_global::<AppSettings>(|_, cx| cx.notify());
        // 마지막 문장의 결과 표가 받는 묶음을 앱 전체의 결과 메모리 셈에 더한다(22-10).
        let budget = ResultBudget::global(cx);
        live.update(cx, |table, _| {
            table.delegate_mut().share = Some(BudgetShare::new(budget));
        });
        Self {
            live,
            live_part: 0,
            earlier: Vec::new(),
            pinned: Vec::new(),
            run_connection: SharedString::default(),
            shown: ShownTab::Live,
            messages: Messages::default(),
            plan: PlanTab::None,
            dropped: 0,
            labels: Vec::new(),
            ticker: None,
            closing: false,
            notice: None,
            menu: None,
            generation: 0,
            export: None,
            exports: 0,
            export_dir: None,
            parts: Vec::new(),
            finishing: Vec::new(),
            export_table: String::new(),
            run_statements: Arc::from([]),
            pending_rerun: None,
            started: None,
            #[cfg(test)]
            export_form: None,
            value_panel: None,
            panel_cell: None,
            copying: None,
            hiding: None,
            key_copy: KeyCopy::default(),
            filter_bar: None,
            filter_state: FilterBarState::Closed,
            filter_columns: None,
            result_base: None,
            wraps_on_server: None,
            stats: SelectionStats::default(),
            total: Total::default(),
            live_subscriptions,
            _subscriptions: vec![value_panel_changed, settings_changed],
        }
    }

    /// 보이는 탭에서 고른 것을 클립보드에 복사하고 알림을 남긴다. 글자는 들고 있지 않는다.
    fn copy(&mut self, headers: bool, cx: &mut Context<Self>) {
        // 앞서 시작한 복사가 늦게 끝나 이번 복사를 덮지 않게 버린다.
        self.drop_copy(cx);
        let table = self.shown_table().read(cx);
        let work = table.delegate().copy_text(table.selection(), headers);
        self.notice = Some(match work {
            Some(CopyWork::Ready(text, what)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                copied_text(what).into()
            }
            Some(CopyWork::Block(job)) => {
                self.copy_block(*job, cx);
                COPYING_TEXT.get().into()
            }
            None => NOTHING_TO_COPY_TEXT.get().into(),
        });
        cx.notify();
    }

    /// 열·범위 글자를 백그라운드에서 만들고 끝나면 클립보드에 넣는다. 앞서 시작한 복사는 버린다.
    fn copy_block(&mut self, job: BlockCopy, cx: &mut Context<Self>) {
        let text = cx.background_executor().spawn(async move { job.text() });
        self.copying = Some(cx.spawn(async move |panel, cx| {
            let (text, copied) = text.await;
            // 패널이 없어졌으면 할 일이 없다.
            let _ = panel.update(cx, |panel, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                panel.notice = Some(copied_text(copied).into());
                panel.copying = None;
                cx.notify();
            });
        }));
    }

    /// 고른 셀 위에 우클릭 메뉴를 연다. 메뉴의 동작은 보이는 표에 보내져 이 패널이 받는다.
    fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.shown_table().read(cx).focus_handle(cx);
        let (can_export, can_copy_to) = (self.can_export(cx), self.can_rerun());
        // 고른 셀이 NULL인지(셀을 골랐을 때만), 걸렀는지.
        let (cell_null, filtered) = {
            let table = self.shown_table().read(cx);
            let delegate = table.delegate();
            let cell_null = match table.selection() {
                TableSelection::Cell(row, col) => delegate
                    .value_at(row, col)
                    .map(|value| matches!(value, Value::Null)),
                TableSelection::Row(_) | TableSelection::Column(_) | TableSelection::None => None,
            };
            (cell_null, !delegate.filters().is_empty())
        };
        let edit = self.edit_menu(cx);
        let linked = self.can_open_linked(cx);
        let (hide, hide_null) = (self.can_hide_columns(cx), self.can_hide_null_columns(cx));
        let (panel, forms) = (cx.entity().downgrade(), self.copy_forms(cx));
        let (same, except) = if cell_null == Some(true) {
            (tr!("NULL만", "Only NULL"), tr!("NULL 빼고", "Exclude NULL"))
        } else {
            (
                tr!("이 값으로 필터", "Filter by this value"),
                tr!("이 값 빼고", "Exclude this value"),
            )
        };
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            let menu = menu
                .action_context(focus)
                .menu(tr!("복사", "Copy"), Box::new(CopySelection))
                .menu(
                    tr!("머리글과 함께 복사", "Copy with headers"),
                    Box::new(CopyWithHeaders),
                );
            let menu = copy_as_menu(menu, panel, forms, window, cx)
                .when(can_export, |menu| {
                    menu.menu(tr!("내보내기…", "Export…"), Box::new(ExportResult))
                })
                .when(can_copy_to, |menu| {
                    menu.menu(COPY_TO_LABEL.get(), Box::new(CopyToConnection))
                })
                .when(cell_null.is_some() || filtered, PopupMenu::separator)
                .when(cell_null.is_some(), |menu| {
                    menu.menu(same, Box::new(FilterByValue))
                        .menu(except, Box::new(ExcludeValue))
                })
                .when(filtered, |menu| {
                    menu.menu(tr!("필터 해제", "Clear filters"), Box::new(ClearFilters))
                })
                .when(linked, |menu| {
                    menu.separator()
                        .menu(LINKED_ROWS_LABEL.get(), Box::new(OpenLinkedRows))
                })
                .when(hide || hide_null, PopupMenu::separator)
                .when(hide, |menu| {
                    menu.menu(HIDE_COLUMNS_LABEL.get(), Box::new(HideColumns))
                })
                .when(hide_null, |menu| {
                    menu.menu(HIDE_NULL_COLUMNS_LABEL.get(), Box::new(HideNullColumns))
                });
            edit.add_to(menu)
        });
        menu.read(cx).focus_handle(cx).focus(window, cx);
        let dismiss = cx.subscribe_in(&menu, window, |panel, _, _: &DismissEvent, _, cx| {
            panel.menu = None;
            cx.notify();
        });
        self.menu = Some(OpenMenu {
            menu,
            position: window.mouse_position(),
            _dismiss: dismiss,
        });
        cx.notify();
    }

    /// 보이는 탭을 내보낼 수 있는지: 열이 있고, 그 탭이 이미 내보내며 이어 받는 중이 아니다.
    fn can_export(&self, cx: &App) -> bool {
        let delegate = self.shown_table().read(cx).delegate();
        let live_exporting = self.shown == ShownTab::Live && live_exporting(&delegate.state);
        !delegate.rows.columns().is_empty() && !live_exporting && !self.table_hidden(cx)
    }

    /// 내보내기 창(#83)을 띄운다. 처음 값은 지난번에 고른 것이고, SQL `INSERT`의 방언과 테이블 이름은 보이는 탭의
    /// 결과를 낸 문장에서 정한다. `저장 위치 고르기…`를 누르면 저장 창을 띄운다.
    fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_export(cx) {
            return;
        }
        let (generation, shown) = (self.generation, self.shown);
        let source = self.shown_source();
        let dialect = source.as_ref().map(|source| source.dialect);
        let relation = source
            .as_ref()
            .and_then(|source| source.relation.as_deref());
        let rerun = if self.can_rerun() {
            RerunChoice::Available
        } else {
            RerunChoice::Unavailable
        };
        let remembered =
            ExportChoice::remembered(AppSettings::export(cx), self.export_table.clone());
        let hidden = self.shown_table().read(cx).delegate().hidden_columns();
        let form = cx.new(|cx| {
            ExportForm::new(&remembered, relation, dialect, rerun, window, cx)
                .hidden_columns(hidden)
        });
        #[cfg(test)]
        {
            self.export_form = Some(form.downgrade());
        }
        let panel = cx.entity().downgrade();
        let saving = panel.clone();
        open_export_dialog(
            window,
            cx,
            &form,
            Rc::new(move |choice, _, cx| {
                panel
                    .update(cx, |panel, cx| {
                        panel.chose_export(choice, dialect, generation, shown, cx);
                    })
                    .ok();
            }),
            Rc::new(move |choice, _, cx| {
                saving
                    .update(cx, |panel, cx| {
                        panel.save_export_task(choice, generation, cx);
                    })
                    .ok();
            }),
        );
        self.menu = None;
        cx.notify();
    }

    /// 내보내기 창에서 `작업으로 저장…`을 눌렀다(#179). 결과를 낸 글과 고른 것을 화면에 넘긴다. 서버에서 정렬하고 필터했으면 감싼
    /// 글을, 비밀번호 이름의 매개변수가 있었으면 값 대신 이름을 둔 글을 저장한다.
    fn save_export_task(&mut self, choice: ExportChoice, generation: u64, cx: &mut Context<Self>) {
        let base = self
            .result_base
            .as_ref()
            .filter(|_| generation == self.generation && self.can_rerun());
        let sql = base.and_then(ResultBase::rerun_sql);
        let Some(sql) = sql else {
            self.notice = Some(Notice::problem(result_changed_text(choice.format)));
            cx.notify();
            return;
        };
        cx.emit(SaveExportRequested {
            sql,
            choice,
            folder: self.export_folder(),
        });
    }

    /// 저장 창이 열릴 폴더: 이번 실행 중 마지막으로 내보낸 폴더, 없으면 홈 폴더.
    fn export_folder(&self) -> PathBuf {
        self.export_dir
            .clone()
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// 내보내기 창에서 `저장 위치 고르기…`를 눌렀다. 고른 것을 기억하고(범위는 빼고, 형식·구분자·인코딩은
    /// `MainView`가 앱 설정에 남긴다) 저장 창을 띄운다.
    fn chose_export(
        &mut self,
        choice: ExportChoice,
        dialect: Option<SqlDialect>,
        generation: u64,
        shown: ShownTab,
        cx: &mut Context<Self>,
    ) {
        let spec = choice.spec(dialect);
        let scope = choice.scope;
        cx.emit(ExportChosen(choice.settings()));
        self.export_table = choice.table;
        if let Some(spec) = spec {
            self.choose_export_path(spec, scope, generation, shown, cx);
        }
    }

    /// 보이는 결과를 다시 실행해 내보낼 수 있는지(#83): 마지막 문장의 결과이고 그 문장이 읽기다. 여러 문장을 실행했으면
    /// 마지막 문장만 다시 실행한다.
    fn can_rerun(&self) -> bool {
        // 다시 실행하면 첫 결과를 내보낸다. 같은 문장의 뒤 결과를 보고 있으면 다른 결과가 된다(#76).
        self.shown == ShownTab::Live
            && self.live_part == 0
            && !self.run_statements.is_empty()
            && self
                .result_base
                .as_ref()
                .is_some_and(|base| is_read_only_sql(&base.run.statement, base.dialect))
    }

    /// 저장 창을 띄워 보이는 탭을 `spec`으로 내보낸다. 창은 이번 실행 중 마지막으로 내보낸 폴더, 없으면 홈
    /// 폴더에서 열린다. 기본 이름의 확장자는 형식을 따른다. `generation`과 `shown`은 내보내기 창을 연 때의
    /// 결과와 탭이다. 그새 바뀌었으면 저장 창을 띄우지 않고 알린다.
    fn choose_export_path(
        &mut self,
        spec: ExportSpec,
        scope: ExportScope,
        generation: u64,
        shown: ShownTab,
        cx: &mut Context<Self>,
    ) {
        let format = spec.format();
        if generation != self.generation
            || shown != self.shown
            || !self.can_export(cx)
            || (scope == ExportScope::Rerun && !self.can_rerun())
        {
            self.notice = Some(Notice::problem(result_changed_text(format)));
            cx.notify();
            return;
        }
        let folder = self.export_folder();
        let name = default_file_name(chrono::Local::now().naive_local(), format);
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |panel, cx| {
            // 고르지 않았거나 창이 없어졌으면 할 일이 없다.
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            // 끝에 바꿀 수 없는 파일이면 행을 받기 전에 알린다. 열린 결과는 그대로 둔다.
            let checked = cx
                .background_executor()
                .spawn(async move { check_target(&path).map(|()| path) })
                .await;
            panel
                .update(cx, |panel, cx| match (checked, scope) {
                    (Ok(path), ExportScope::Result) => {
                        panel.export_to(path, spec, generation, shown, cx);
                    }
                    (Ok(path), ExportScope::Rerun) => {
                        panel.rerun_export_to(path, spec, generation, cx);
                    }
                    (Err(err), _) => {
                        panel.notice = Some(export_failed_text(&err.to_string(), format).into());
                        cx.notify();
                    }
                })
                .ok();
        })
        .detach();
    }

    /// 저장 창에서 고른 `path`로 마지막 문장을 다시 실행해 내보내 달라고 한다(#83). 창이 떠 있는 동안 결과가
    /// 바뀌었으면 알리기만 한다. 실행 전 확인은 화면이 에디터 실행과 같게 한다. 열 정보가 오면
    /// [`Self::start_rerun_export`]가 쓰기 시작한다. 그 전에는 `.part`를 만들지 않는다.
    fn rerun_export_to(
        &mut self,
        path: PathBuf,
        spec: ExportSpec,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let format = spec.format();
        let request = (generation == self.generation
            && self.shown == ShownTab::Live
            && self.can_export(cx)
            && self.can_rerun())
        .then(|| {
            let base = self.result_base.as_ref()?;
            // 서버에서 정렬·필터한 결과면 감싼 글이다. 다시 실행해도 같은 행을 같은 순서로 받는다.
            let sql = self.run_statements.last()?.clone();
            let delegate = self.live.read(cx).delegate();
            let layout = FileLayout {
                names: delegate
                    .rows
                    .columns()
                    .iter()
                    .map(|column| column.name.clone())
                    .collect(),
                col_order: delegate.layout.shown().to_vec(),
                filters: Arc::clone(delegate.filters()),
                sort: if delegate.sort.is_some() {
                    FileSort::Ignored
                } else {
                    FileSort::Unsorted
                },
            };
            Some(RerunExportRequested {
                sql,
                export: RerunExport {
                    source: base.run.clone(),
                    file: Arc::new(RerunFile {
                        path,
                        spec,
                        layout: Some(layout),
                    }),
                },
            })
        })
        .flatten();
        if let Some(request) = request {
            cx.emit(request);
        } else {
            self.notice = Some(Notice::problem(result_changed_text(format)));
            cx.notify();
        }
    }

    /// 다시 실행한 결과의 열 정보가 왔다(#83). 열 이름이 저장 위치를 고른 때와 같으면 표에 받지 않고 파일에 쓰기
    /// 시작한다. 다르면 열 순서와 거르기가 맞지 않으므로 쓰지 않고 알린다. 결과는 표에 받는다.
    fn start_rerun_export(&mut self, cx: &mut Context<Self>) {
        let Some((run, file)) = self.pending_rerun.take() else {
            return;
        };
        let format = file.spec.format();
        let delegate = self.live.read(cx).delegate();
        // 취소 중에 온 열이면 실행이 곧 끝난다. 끝나면 [`Self::stop_export_if_ended`]가 알린다.
        let fetching = match delegate.state {
            QueryState::Streaming {
                run: streaming,
                more: true,
                fetching,
                ..
            } if streaming == run => fetching,
            _ => {
                self.pending_rerun = Some((run, file));
                return;
            }
        };
        let columns = delegate.rows.columns();
        if file
            .layout
            .as_ref()
            .is_some_and(|layout| !layout.fits(columns))
        {
            self.notice = Some(Notice::problem(rerun_columns_changed_text(format)));
            cx.notify();
            return;
        }
        let (col_order, filters, sort, source) = match &file.layout {
            Some(layout) => (
                layout.col_order.clone(),
                Arc::clone(&layout.filters),
                layout.sort,
                FileSource::Rerun,
            ),
            None => (
                (0..columns.len()).collect(),
                Arc::from([]),
                FileSort::Unsorted,
                FileSource::Task,
            ),
        };
        let filter = if filters.is_empty() {
            FileFilter::All
        } else {
            FileFilter::Matching
        };
        let Writer { to, from, part } = export::start(
            file.path.clone(),
            file.spec.clone(),
            Arc::from(columns),
            col_order,
            filters,
            cx.background_executor(),
        );
        self.exports += 1;
        let id = self.exports;
        self.parts.push((id, part));
        self.export = Some(LiveExport {
            id,
            run,
            to,
            next: NextChunk::Requested,
            file: FileRows {
                format,
                source,
                sort,
                filter,
                notes: WriteNotes::default(),
            },
        });
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.state =
                std::mem::replace(&mut delegate.state, QueryState::Idle).start_export(format);
            delegate.rows_to_file = true;
            // 세션은 열 정보 뒤에 첫 묶음을 받아 온다. 아직 요청하지 않았으면 여기서 요청한다. 쓰는 작업은 받아 둔
            // 행이 없어 묶음을 받기 전에는 진행을 보내지 않는다.
            if let (false, Some(session)) = (fetching, delegate.session.as_ref()) {
                session.next_chunk(run, CHUNK);
            }
            cx.notify();
        });
        Self::watch_export(id, ExportKind::Live, from, cx);
        cx.notify();
    }

    /// 저장 창에서 고른 `path`로 내보낸다. 창이 떠 있는 동안 결과나 보이는 탭이 바뀌었으면 알리기만 한다.
    ///
    /// 열린 결과(더 받을 행이 남음)는 받아 둔 행을 받은 순서로 쓰고 남은 행을 이어 받아 쓴다. 그 밖은 받아
    /// 둔 행을 보이는 순서로 쓴다.
    fn export_to(
        &mut self,
        path: PathBuf,
        spec: ExportSpec,
        generation: u64,
        shown: ShownTab,
        cx: &mut Context<Self>,
    ) {
        let format = spec.format();
        if generation != self.generation || shown != self.shown || !self.can_export(cx) {
            self.notice = Some(Notice::problem(result_changed_text(format)));
            cx.notify();
            return;
        }
        let earlier_complete = self.shown_closed().map(|tab| !tab.truncated);
        let delegate = self.shown_table().read(cx).delegate();
        // 열린 결과(마지막 문장의 결과에 더 받을 행이 남음)면 그 실행과, 다음 묶음을 이미 요청했는지.
        let open = match delegate.state {
            QueryState::Streaming {
                run,
                more: true,
                fetching,
                ..
            } if shown == ShownTab::Live => Some((run, fetching)),
            _ => None,
        };
        // 닫힌 결과는 보이는 순서로 쓰는데, 정렬·거르기 작업이 끝나기 전이면 그 순서가 아직 없다.
        if open.is_none() && delegate.view_pending() {
            self.notice = Some(VIEW_PENDING_TEXT.get().into());
            cx.notify();
            return;
        }
        let filter = if delegate.filters().is_empty() {
            FileFilter::All
        } else {
            FileFilter::Matching
        };
        // 열린 결과는 받은 순서로 쓰므로 쓰는 작업이 거른다(받아 둔 행과 이어 받을 묶음 모두). 닫힌 결과는 이미
        // 거른 보이는 순서를 쓴다.
        let filters = if open.is_some() {
            Arc::clone(delegate.filters())
        } else {
            Arc::from([])
        };
        let Writer { to, from, part } = export::start(
            path,
            spec,
            Arc::from(delegate.rows.columns()),
            delegate.layout.shown().to_vec(),
            filters,
            cx.background_executor(),
        );
        self.exports += 1;
        let id = self.exports;
        self.parts.push((id, part));
        let rows = delegate.rows.clone();
        let kind = if let Some((run, fetching)) = open {
            // 이어 받을 행이 뒤에 오도록 받은 순서로 쓴다. 정렬은 반영하지 않는다.
            let _ = to.send(ToWriter::Rows {
                rows,
                view: RowView::Received,
            });
            self.export = Some(LiveExport {
                id,
                run,
                to,
                next: if fetching {
                    NextChunk::Requested
                } else {
                    NextChunk::Idle
                },
                file: FileRows {
                    format,
                    source: FileSource::Table,
                    sort: if delegate.sort.is_some() {
                        FileSort::Ignored
                    } else {
                        FileSort::Unsorted
                    },
                    filter,
                    notes: WriteNotes::default(),
                },
            });
            self.live.update(cx, |table, cx| {
                let delegate = table.delegate_mut();
                delegate.state =
                    std::mem::replace(&mut delegate.state, QueryState::Idle).start_export(format);
                delegate.rows_to_file = true;
                cx.notify();
            });
            ExportKind::Live
        } else {
            let complete = earlier_complete.unwrap_or(delegate.state.received_all());
            let view = delegate.view.clone();
            let _ = to.send(ToWriter::Rows { rows, view });
            let _ = to.send(ToWriter::Finish);
            ExportKind::Closed {
                complete,
                file: FileRows {
                    format,
                    source: FileSource::Table,
                    sort: FileSort::Unsorted,
                    filter,
                    notes: WriteNotes::default(),
                },
            }
        };
        Self::watch_export(id, kind, from, cx);
        cx.notify();
    }

    /// 쓰는 작업의 진행을 받아 패널에 넘긴다. 작업이 끝나면(진행 채널이 닫히면) 쓰던 `.part`를 목록에서 빼고
    /// 멈춘다. 그때는 작업이 `.part`를 고른 이름으로 바꿨거나 지웠다.
    fn watch_export(
        id: u64,
        kind: ExportKind,
        mut from: UnboundedReceiver<FromWriter>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |panel, cx| {
            while let Some(message) = from.recv().await {
                let handled = panel.update(cx, |panel, cx| match kind {
                    ExportKind::Live => panel.on_live_export(id, message, cx),
                    ExportKind::Closed { complete, file } => {
                        panel.on_closed_export(message, complete, file, cx);
                    }
                });
                if handled.is_err() {
                    return;
                }
            }
            // 패널이 없어졌으면 지울 목록도 없다.
            let _ = panel.update(cx, |panel, _| {
                panel.parts.retain(|&(part_id, _)| part_id != id);
            });
        })
        .detach();
    }

    /// 이어 받으며 쓰는 내보내기의 진행. 묶음 하나를 다 썼으면 다음 묶음을 요청한다.
    fn on_live_export(&mut self, id: u64, message: FromWriter, cx: &mut Context<Self>) {
        let Some(export) = self.export.as_mut().filter(|export| export.id == id) else {
            self.on_finishing_export(id, message, cx);
            return;
        };
        let run = export.run;
        match message {
            FromWriter::Wrote { rows } => {
                // 결과를 끝까지 받았으면(`ExportFinishing`) 더 요청할 것이 없다.
                let open = matches!(
                    self.live.read(cx).delegate().state,
                    QueryState::Exporting { .. }
                );
                let request = open && export.next == NextChunk::Idle;
                if request {
                    export.next = NextChunk::Requested;
                }
                self.live.update(cx, |table, cx| {
                    let delegate = table.delegate_mut();
                    delegate.state =
                        std::mem::replace(&mut delegate.state, QueryState::Idle).export_wrote(rows);
                    if let (true, Some(session)) = (request, delegate.session.as_ref()) {
                        session.next_chunk(run, CHUNK);
                    }
                    cx.notify();
                });
            }
            FromWriter::Done { path, rows, notes } => {
                let file = FileRows {
                    notes,
                    ..export.file
                };
                self.export = None;
                self.export_dir = path.parent().map(Path::to_owned);
                if file.source == FileSource::Task {
                    // 저장 창에서 고른 파일이 아니므로 어디에 썼는지 알린다.
                    self.notice = Some(written_to_text(&path).into());
                }
                self.live.update(cx, |table, cx| {
                    let delegate = table.delegate_mut();
                    delegate.state = std::mem::replace(&mut delegate.state, QueryState::Idle)
                        .export_done(rows, file);
                    cx.notify();
                });
            }
            // 사용자가 고르지 않은 이유로 멈췄다. 결과가 아직 열려 있으면 닫는다. 취소할지는 세션이 열린 결과 닫기
            // 규칙으로 정한다(#63: 취소하면 쓰기나 트랜잭션을 잃는 결과는 취소하지 않고 남은 행을 받아서 버린다).
            FromWriter::Failed(reason) => {
                self.export = None;
                self.live.update(cx, |table, cx| {
                    let delegate = table.delegate_mut();
                    if let (QueryState::Exporting { .. }, Some(session)) =
                        (&delegate.state, delegate.session.as_ref())
                    {
                        session.close(run);
                    }
                    delegate.state = std::mem::replace(&mut delegate.state, QueryState::Idle)
                        .export_failed(reason);
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    /// 닫힌 결과를 쓰는 내보내기의 진행. 끝나면 알림으로 보인다.
    fn on_closed_export(
        &mut self,
        message: FromWriter,
        complete: bool,
        file: FileRows,
        cx: &mut Context<Self>,
    ) {
        self.notice = Some(match message {
            FromWriter::Wrote { .. } => return,
            FromWriter::Done { path, rows, notes } => {
                self.export_dir = path.parent().map(Path::to_owned);
                closed_export_text(rows, complete, FileRows { notes, ..file }).into()
            }
            FromWriter::Failed(reason) => Notice::problem(export_failed_text(&reason, file.format)),
        });
        cx.notify();
    }

    /// 다시 실행하거나 연결을 바꾼 뒤에 앞 결과의 내보내기가 보낸 진행(36-1). 파일을 끝냈거나 실패했으면 알림에
    /// 더한다. 새 실행의 알림은 지우지 않는다.
    fn on_finishing_export(&mut self, id: u64, message: FromWriter, cx: &mut Context<Self>) {
        let Some(ix) = self.finishing.iter().position(|export| export.id == id) else {
            return;
        };
        if matches!(message, FromWriter::Wrote { .. }) {
            return;
        }
        let file = self.finishing.remove(ix).file;
        let notice = match message {
            FromWriter::Done { path, rows, notes } => {
                self.export_dir = path.parent().map(Path::to_owned);
                Notice::from(finished_export_text(rows, FileRows { notes, ..file }))
            }
            FromWriter::Failed(reason) => Notice::problem(export_failed_text(&reason, file.format)),
            FromWriter::Wrote { .. } => return,
        };
        self.notice = Some(notice.after(self.notice.take()));
        cx.notify();
    }

    /// 이어 받으며 쓰는 내보내기를 그만둔다. 쓰는 작업이 `.part`를 지운다. 그만둔 내보내기 번호와 형식을
    /// 돌려준다.
    fn abort_export(&mut self) -> Option<(u64, ExportFormat)> {
        let export = self.export.take()?;
        let _ = export.to.send(ToWriter::Abort);
        Some((export.id, export.file.format))
    }

    /// 결과를 끝까지 받아 파일만 끝내던 내보내기를 지금 결과에서 떼어 끝까지 쓰게 둔다. 끝나면 알린다(36-1).
    /// 지금 결과를 바꾸거나 버리기 전에 부른다. 떼지 않으면 그만두는 쪽([`Self::abort_export`])이 다 받은
    /// 파일을 지운다.
    fn detach_finishing_export(&mut self, cx: &App) {
        if !matches!(
            self.live.read(cx).delegate().state,
            QueryState::ExportFinishing { .. }
        ) {
            return;
        }
        if let Some(export) = self.export.take() {
            self.finishing.push(FinishingExport {
                id: export.id,
                file: export.file,
            });
        }
    }

    /// 탭을 닫는다. 이어 받으며 쓰던 내보내기를 그만두고, 쓰는 작업을 기다리지 않고 그 `.part`를 바로 지운다.
    /// 닫힌 결과를 쓰는 작업과 파일만 끝내던 내보내기는 받아 둔 행만 쓰므로 탭이 없어도 끝까지 쓴다. 그
    /// `.part` 경로를 돌려준다. 끝나기 전에 창을 닫으면 화면이 지운다(23-1).
    pub fn discard_export(&mut self, cx: &App) -> Vec<PathBuf> {
        self.detach_finishing_export(cx);
        if let Some((id, _)) = self.abort_export()
            && let Some(ix) = self.parts.iter().position(|&(part_id, _)| part_id == id)
        {
            let (_, part) = self.parts.swap_remove(ix);
            let _ = std::fs::remove_file(part);
        }
        self.finishing.clear();
        self.parts.drain(..).map(|(_, part)| part).collect()
    }

    /// 창이 닫힌다. 이어 받으며 쓰던 내보내기를 그만두고, 쓰는 중인 모든 `.part`(닫힌 결과, 끝내는 중인 것
    /// 포함)를 쓰는 작업을 기다리지 않고 바로 지운다(23-1). 창이 닫히면 앱이 끝나 작업이 끝까지 돌지 않을 수 있다.
    pub fn discard_all_exports(&mut self) {
        self.abort_export();
        self.finishing.clear();
        for (_, part) in self.parts.drain(..) {
            let _ = std::fs::remove_file(part);
        }
    }

    /// 열린 결과가 더는 내보내는 중이 아닌데(취소, 실패, 연결 끊김, 닫힘) 내보내기가 남아 있으면 그만두고
    /// 알린다.
    ///
    /// 다시 실행해 내보내려던 실행이 열 정보 없이 끝났으면(실패, 취소, 열 없는 문장) 파일을 만들지 않았다고 알린다.
    fn stop_export_if_ended(&mut self, cx: &mut Context<Self>) {
        let state = &self.live.read(cx).delegate().state;
        if let Some((run, file)) = &self.pending_rerun
            && state.active_run() != Some(*run)
        {
            self.notice = Some(Notice::problem(rerun_not_exported_text(file.spec.format())));
            self.pending_rerun = None;
            cx.notify();
        }
        if live_exporting(&self.live.read(cx).delegate().state) {
            return;
        }
        let Some((_, format)) = self.abort_export() else {
            return;
        };
        self.notice = Some(export_cancelled_text(format).into());
        cx.notify();
    }

    /// 내보내며 이어 받는 결과의 묶음과 끝은 표에 붙이지 않고 쓰는 작업에 넘긴다. 다룬 이벤트면 `None`.
    fn route_to_file(
        &mut self,
        event: SessionEvent,
        cx: &mut Context<Self>,
    ) -> Option<SessionEvent> {
        if !self.live.read(cx).delegate().rows_to_file {
            return Some(event);
        }
        match event {
            SessionEvent::Chunk { chunk, .. } => {
                // 내보내기를 그만둔 뒤(취소 중)에 온 묶음은 버린다.
                if let Some(export) = self.export.as_mut() {
                    export.next = NextChunk::Idle;
                    let _ = export.to.send(ToWriter::Chunk(chunk));
                }
                None
            }
            SessionEvent::End { .. } | SessionEvent::ResultEnd { .. } => {
                if let Some(export) = self.export.as_ref() {
                    let _ = export.to.send(ToWriter::Finish);
                    // 문장에 남은 것이 있으면(#76) 닫는다. 파일에는 이 결과만 쓰고, 뒤 결과를 받을 표가 없다.
                    let unfinished = matches!(event, SessionEvent::ResultEnd { .. });
                    if unfinished {
                        self.notice = Some(EXPORT_REST_CLOSED_TEXT.get().into());
                    }
                    // 서버 쪽 실행은 끝났다. 취소할 것이 없고, 쓰는 작업이 파일을 끝내기만 기다린다.
                    let run = export.run;
                    self.live.update(cx, |table, cx| {
                        let delegate = table.delegate_mut();
                        delegate.state = std::mem::replace(&mut delegate.state, QueryState::Idle)
                            .export_received_all();
                        if let (true, Some(session)) = (unfinished, delegate.session.as_ref()) {
                            session.close(run);
                        }
                        cx.notify();
                    });
                } else if matches!(event, SessionEvent::End { .. }) {
                    // 취소를 보냈는데 결과가 먼저 끝났다. 표에는 파일로 간 행이 빠져 있으므로 다 받은
                    // 것으로 보이지 않고 취소됨으로 끝낸다.
                    self.live.update(cx, |table, cx| {
                        let delegate = table.delegate_mut();
                        if let QueryState::Cancelling { received, .. } = delegate.state {
                            delegate.state = QueryState::Cancelled { received };
                        }
                        cx.notify();
                    });
                }
                None
            }
            other => Some(other),
        }
    }

    /// 새로 실행한다. 이전 실행이 아직 실행 중이면 취소하고 닫고, 더 받을 행이 남은 결과는 닫기 규칙으로 닫는다
    /// ([`ResultDelegate::stop_active_run`]). 앞 문장 탭은 모두 버린다.
    pub fn run(
        &mut self,
        run: RunId,
        statements: Vec<String>,
        session: SessionHandle,
        mode: FetchMode,
        origin: RunOrigin,
        cx: &mut Context<Self>,
    ) {
        // 보낼 문장이 없으면 시작하지 않는다. 세션이 끝을 알리지 않아 "실행 중"에 머문다(22-7).
        if statements.is_empty() {
            return;
        }
        // 내보내며 이어 받던 결과는 아래에서 취소하고 닫는다. 쓰던 `.part`는 쓰는 작업이 지운다.
        self.forget_previous(cx);
        self.started = Some(run);
        // 세션과 나눠 가져 문장 글을 복사하지 않는다.
        let statements: Arc<[String]> = statements.into();
        self.run_statements = Arc::clone(&statements);
        let dialect = session.dialect();
        // 서버에서 정렬·필터하거나 다시 실행해 내보내는 실행은 에디터 글이 아니라 결과를 낸 글을 다시 보낸다.
        let rerun = matches!(origin, RunOrigin::Server(_) | RunOrigin::Export(_));
        let mut plan = None;
        let source = match origin {
            RunOrigin::Editor => statements.last().cloned().map(ServerRun::plain),
            RunOrigin::File(file) => {
                self.pending_rerun = Some((run, file));
                statements.last().cloned().map(ServerRun::plain)
            }
            RunOrigin::Server(source) => Some(source),
            RunOrigin::Export(RerunExport { source, file }) => {
                self.pending_rerun = Some((run, file));
                Some(source)
            }
            // 받는 것은 문장의 결과가 아니라 계획이다. 고치거나 서버에서 정렬하거나 다시 실행해 내보낼 수 없다.
            RunOrigin::Plan(mode) => {
                plan = Some(mode);
                self.plan = PlanTab::Waiting(mode, dialect);
                self.shown = ShownTab::Plan;
                None
            }
        };
        self.result_base = source.map(|run| ResultBase { run, dialect });
        self.reset_edit(cx);
        self.drop_total(cx);
        self.drop_copy(cx);
        self.labels = statements
            .iter()
            .enumerate()
            .map(|(index, sql)| {
                if plan.is_some() {
                    return RAW_PLAN_LABEL.get().into();
                }
                // 서버에서 정렬·필터한 실행은 감싼 글 대신 원래 문장으로 이름을 짓는다. 감싼 머리(`SELECT * FROM (`)가
                // 이름 글자를 거의 다 차지해 고정 탭끼리 가릴 수 없다. 다시 실행해 내보내는 실행도 같다.
                let sql = match &self.result_base {
                    Some(base) if rerun => base.run.statement.as_str(),
                    _ => sql.as_str(),
                };
                tab_label(index, sql).into()
            })
            .collect();
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.stop_active_run();
            if rerun {
                delegate.keep_layout();
            } else {
                delegate.kept = None;
            }
            delegate.set_rows(ResultRows::new(Arc::from([])));
            delegate.state = QueryState::Running { run };
            delegate.progress = Progress {
                index: 0,
                count: statements.len(),
            };
            delegate.last_chunk_rows = CHUNK_ROWS;
            delegate.started = Some(cx.background_executor().now());
            delegate.took = None;
            // 계획은 다 받아야 읽는다.
            delegate.mode = if plan.is_some() { FetchMode::All } else { mode };
            // 이전 실행의 취소·닫기 명령 뒤에 새 실행이 줄을 선다.
            match plan {
                Some(plan) => session.explain(run, statements, plan, CHUNK),
                None => session.execute(run, statements, CHUNK, EARLIER_TABS),
            }
            delegate.session = Some(session);
            // 새 결과는 맨 위부터, 고른 것 없이 보여 준다(값 패널도 안내로 돌아간다).
            table.clear_selection(cx);
            table.scroll_to_row(0, cx);
            table.refresh(cx);
            cx.notify();
        });
        self.start_ticker(cx);
    }

    /// 이전 결과에 묶인 것(이어 받으며 쓰던 내보내기, 앞 문장 탭, 알림, 우클릭 메뉴)을 버린다. 떠 있는 저장
    /// 창은 `generation`이 바뀌어 이전 결과를 내보내지 않는다. 새로 실행할 때와 연결을 바꿀 때 쓴다.
    ///
    /// 결과를 끝까지 받아 파일만 끝내던 내보내기는 그만두지 않는다. 끝나면 알린다(36-1).
    fn forget_previous(&mut self, cx: &App) {
        self.detach_finishing_export(cx);
        self.abort_export();
        self.copying = None;
        self.generation += 1;
        self.earlier.clear();
        self.live_part = 0;
        self.dropped = 0;
        self.shown = ShownTab::Live;
        self.messages = Messages::default();
        self.plan = PlanTab::None;
        self.notice = None;
        self.menu = None;
        self.result_base = None;
        self.wraps_on_server = None;
        self.run_statements = Arc::from([]);
        self.pending_rerun = None;
        self.started = None;
    }

    /// 새 연결을 시작한다. 이전 연결의 결과를 비우고, 버린 일이 있으면 알림 줄에 남긴다. 세션을 버리기 전에
    /// 부른다(끊는 실행을 알아야 한다). 세션은 화면이 버리면서 취소하므로 여기서 취소를 보내지 않는다.
    ///
    /// 이미 비어 있으면(실행한 적이 없거나 앞서 비웠다) 아무것도 하지 않는다. 한 번 고른 연결로도 연결을 다시
    /// 시작하는 일(처음 보는 SSH 서버를 믿은 뒤, 실패한 뒤 다시, 연결 중에 다른 연결)이 있는데, 그때 앞서 남긴
    /// 알림(여러 문장 실행이 몇 번째에서 멈췄는지)이 지워지면 안 된다.
    pub fn clear_for_new_connection(&mut self, previous: &str, cx: &mut Context<Self>) {
        self.clear_for_connection(previous, PreviousRun::DroppedWithSession, cx);
    }

    /// 탭이 다른 연결을 쓰게 됐다(#62). 이전 연결은 그대로 열려 있으므로 실행 중이면 취소하고 닫고, 열린 결과는
    /// 닫기 규칙으로 닫은 뒤(#63) [`Self::clear_for_new_connection`]처럼 비운다. 알림 줄에 이전 연결 이름으로 끊은
    /// 일을 남긴다.
    pub fn switch_connection(&mut self, previous: &str, cx: &mut Context<Self>) {
        self.clear_for_connection(previous, PreviousRun::Cancel, cx);
    }

    fn clear_for_connection(
        &mut self,
        previous: &str,
        previous_run: PreviousRun,
        cx: &mut Context<Self>,
    ) {
        let notice = {
            let delegate = self.live.read(cx).delegate();
            if matches!(delegate.state, QueryState::Idle) {
                return;
            }
            connection_switched_text(previous, &delegate.state, delegate.progress)
        };
        if previous_run == PreviousRun::Cancel {
            self.live.read(cx).delegate().stop_active_run();
        }
        self.forget_previous(cx);
        self.reset_edit(cx);
        self.drop_total(cx);
        self.drop_copy(cx);
        self.labels.clear();
        self.ticker = None;
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.set_rows(ResultRows::new(Arc::from([])));
            delegate.state = QueryState::Idle;
            delegate.progress = Progress::ONE;
            delegate.started = None;
            delegate.took = None;
            delegate.session = None;
            table.clear_selection(cx);
            table.scroll_to_row(0, cx);
            table.refresh(cx);
            cx.notify();
        });
        self.notice = notice.map(Into::into);
        cx.notify();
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

    /// 같은 연결의 다른 탭이 실행하거나(#61) 탭을 닫아 이 탭의 결과를 끝낸다. 실행 중이면 [`Self::cancel`]처럼
    /// 취소한다. 더 받을 행이 남은 결과는 닫기만 한다. 취소할지는 세션이 열린 결과 닫기 규칙으로 정한다(#63). 받은
    /// 행은 남는다.
    pub fn close_open(&mut self, cx: &mut Context<Self>) {
        if self.state(cx).is_busy() {
            self.cancel(cx);
            return;
        }
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            if !delegate.state.can_cancel() {
                return;
            }
            delegate.stop_active_run();
            let received = delegate.rows.row_count();
            delegate.state = QueryState::Closed { received };
            cx.notify();
        });
        self.follow_plan(cx);
        self.stop_export_if_ended(cx);
        cx.notify();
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
        self.stop_export_if_ended(cx);
        cx.notify();
    }

    /// 세션을 버렸다(연결 끊김, 세션 종료, 쓰고 있는 연결 삭제). 지금 실행에는 이벤트가 더 오지 않으므로
    /// 끝낸다. 새 연결을 시작할 때는 먼저 비우므로(`clear_for_new_connection`) 여기서 할 일이 없다.
    pub fn detach_session(&mut self, cx: &mut Context<Self>) {
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.state =
                std::mem::replace(&mut delegate.state, QueryState::Idle).session_dropped();
            delegate.session = None;
            cx.notify();
        });
        self.follow_plan(cx);
        self.edit_session_dropped(cx);
        self.stop_export_if_ended(cx);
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
        self.follow_plan(cx);
        self.stop_export_if_ended(cx);
    }

    /// 커서나 선택 영역에 실행할 문장이 없었다. 보낸 것이 없으므로, 실행 중인 실행이 있으면 그대로 둔다
    /// (그 실행을 취소하려면 실행 중인 쓰기 확인을 거쳐야 한다).
    pub fn show_nothing_to_run(&mut self, cx: &mut Context<Self>) {
        // 파일만 끝내던 내보내기는 상태가 바뀌어도 끝까지 쓰고 알린다.
        self.detach_finishing_export(cx);
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            if delegate.state.active_run().is_none() {
                delegate.state = QueryState::NothingToRun;
                delegate.progress = Progress::ONE;
                cx.notify();
            }
        });
    }

    /// 창을 닫으려고 실행 중인 쿼리에 취소를 보냈다. 서버에 닿을 때까지 창이 잠깐 남는다. 내보내며 이어
    /// 받던 `.part`는 쓰는 작업을 기다리지 않고 바로 지운다. 창이 닫히면 앱이 끝나 작업이 돌지 않을 수 있다.
    pub fn show_closing(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        self.discard_all_exports();
        cx.notify();
    }

    /// 알림 줄에 `text`를 보인다. 다음 실행에서 지운다.
    pub fn set_notice(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.set_toned_notice(text, Tone::Plain, cx);
    }

    /// 시킨 일이 되지 않았음을 알림 줄에 눈에 띄게 보인다. 다음 실행에서 지운다.
    pub fn set_problem(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.set_toned_notice(text, Tone::Problem, cx);
    }

    pub fn set_toned_notice(
        &mut self,
        text: impl Into<SharedString>,
        tone: Tone,
        cx: &mut Context<Self>,
    ) {
        self.notice = Some(Notice {
            text: text.into(),
            tone,
        });
        cx.notify();
    }

    /// `run`이 이 패널이 마지막으로 시작한 실행이면 알림 줄에 `text`를 더하고 `true`를 돌려준다. 실행이 끝난
    /// 뒤에 오는 알림(느리거나 실패한 취소, #75)에 쓴다. 그 뒤에 다른 실행을 시작했으면 보이지 않는다.
    pub fn add_run_notice(&mut self, run: RunId, text: &str, cx: &mut Context<Self>) -> bool {
        if self.started != Some(run) {
            return false;
        }
        // 취소가 느리거나 실패했다는 글만 온다.
        self.notice = Some(Notice::problem(text.to_owned()).after(self.notice.take()));
        cx.notify();
        true
    }

    /// 연결 없이 실행하려 했다.
    pub fn show_not_connected(&mut self, connection: Option<String>, cx: &mut Context<Self>) {
        self.detach_finishing_export(cx);
        self.live.update(cx, |table, cx| {
            table.delegate_mut().state = QueryState::NotConnected { connection };
            cx.notify();
        });
    }

    /// 읽기 전용 연결에서 읽기 전용을 푸는 문장을 보내지 않았다. 새로 실행하려 한 것이므로 이전 실행을 `run`처럼
    /// 먼저 끝낸다. 상태만 바꾸면 그 실행을 더는 취소할 수 없다.
    pub fn show_read_only_blocked(&mut self, cx: &mut Context<Self>) {
        self.detach_finishing_export(cx);
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.stop_active_run();
            delegate.state = QueryState::ReadOnlyBlocked;
            cx.notify();
        });
        self.follow_plan(cx);
        self.stop_export_if_ended(cx);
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
        if let SessionEvent::Earlier {
            index,
            part,
            result,
            ..
        } = event
        {
            self.add_earlier((index, part), result, window, cx);
            return;
        }
        // 앞 결과의 남은 행을 받아서 버린 뒤 실행한다(#63, 22-1·54-1).
        if let SessionEvent::Queued { .. } = event {
            self.notice = Some(QUEUED_TEXT.get().into());
            cx.notify();
            return;
        }
        let Some(event) = self.route_to_file(event, cx) else {
            return;
        };
        let columns_arrived = matches!(event, SessionEvent::Columns { .. });
        // 열이 이미 있으면 같은 문장의 다음 결과다(#76). 새로 실행하면 표를 비운다.
        let stay = columns_arrived && self.live_has_columns(cx) && self.keep_live(window, cx);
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
                    delegate.restore_layout();
                    columns_changed = true;
                }
                SessionEvent::Chunk { chunk, .. } if receiving => {
                    delegate.last_chunk_rows = chunk.row_count();
                    delegate.chunks += 1;
                    let bytes = chunk.approx_bytes();
                    if delegate.rows.push_chunk(chunk).is_err() {
                        // 드라이버가 열 정보와 다른 묶음을 보냈다. 드라이버 버그다.
                        delegate.state = QueryState::Failed {
                            message: tr!(
                                "결과 묶음의 열 수가 열 정보와 다릅니다",
                                "The number of columns in a batch of rows does not match the \
                                 column information"
                            )
                            .to_owned(),
                            position: None,
                        };
                    } else {
                        if let Some(share) = &mut delegate.share {
                            share.add(bytes);
                        }
                        // 정렬하기 전에 요청해 둔 묶음이 정렬한 뒤에 오면 붙이고 다시 정렬한다.
                        delegate.refresh_view(cx);
                        if delegate.mode == FetchMode::All {
                            delegate.request_more();
                        }
                    }
                }
                SessionEvent::Columns { .. }
                | SessionEvent::Chunk { .. }
                | SessionEvent::ResultEnd { .. }
                | SessionEvent::End { .. }
                | SessionEvent::Command { .. }
                | SessionEvent::Failed { .. }
                | SessionEvent::Closed { .. }
                | SessionEvent::IdleClosed { .. }
                | SessionEvent::Queued { .. }
                | SessionEvent::CommitModeSet { .. }
                | SessionEvent::Finished { .. }
                | SessionEvent::Earlier { .. }
                | SessionEvent::Saved { .. }
                | SessionEvent::Importing { .. }
                | SessionEvent::Imported { .. }
                | SessionEvent::Altered { .. }
                | SessionEvent::ReadOut { .. }
                | SessionEvent::CancelNotice { .. }
                | SessionEvent::Messages { .. } => {}
            }
            // 열이 바뀌면 표가 열 정의(머리글, 너비)를 다시 만들어야 셀을 그린다.
            if columns_changed {
                table.refresh(cx);
            }
            cx.notify();
        });
        // 마지막 문장의 결과가 열리면 그 탭을 보인다(취소 중에 온 열은 붙이지 않았으므로 열이 있을 때만).
        if columns_arrived && self.live_has_columns(cx) {
            if !stay && !self.plan.is_waiting() {
                self.shown = ShownTab::Live;
            }
            // 다시 실행해 내보내는 실행이면 행을 표에 받지 않고 파일에 쓴다(#83).
            self.start_rerun_export(cx);
            cx.notify();
        }
        self.follow_plan(cx);
        self.stop_export_if_ended(cx);
    }

    /// 같은 문장의 다음 결과가 왔다(#76). 지금 결과의 표를 앞 결과 탭으로 옮기고 새 표로 다음 결과를 받는다. 표를
    /// 통째로 옮겨 스크롤 자리, 열 너비, 정렬, 거르기가 그대로다. 탭 상한을 넘으면 지금 결과를 버린다.
    ///
    /// 사용자가 스크롤해 더 받다가 다음 결과에 닿았으면 보던 표에 머문다(`true`). 그 밖은 새 결과를 보인다.
    fn keep_live(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // 고칠 수 있는 결과는 테이블 하나만 읽는 `SELECT`의 것뿐이고 그 문장은 결과를 하나만 낸다. 그래서 잃을 편집은
        // 없고, 고칠 수 있는지 묻던 것만 거둔다.
        self.reset_edit(cx);
        self.drop_total(cx);
        let part = self.live_part;
        self.live_part += 1;
        let statement = self.labels.len().saturating_sub(1);
        let source = self.live_source();
        let (table, subscriptions) = new_table(window, cx);
        let budget = ResultBudget::global(cx);
        let kept = std::mem::replace(&mut self.live, table);
        let kept_subscriptions = std::mem::replace(&mut self.live_subscriptions, subscriptions);
        let (truncated, scrolled) = self.live.update(cx, |live, cx| {
            let live = live.delegate_mut();
            live.share = Some(BudgetShare::new(budget));
            kept.update(cx, |kept, cx| {
                cx.notify();
                kept.delegate_mut().hand_over(live)
            })
        });
        // 버리는 결과의 표도 새 표로 바꾼다. 그대로 쓰면 앞 결과의 선택과 스크롤 자리가 새 결과에 남는다.
        if self.earlier.len() >= EARLIER_TABS {
            self.dropped += 1;
            return false;
        }
        let stay = scrolled && self.shown == ShownTab::Live;
        if stay {
            self.shown = ShownTab::Earlier(self.earlier.len());
        }
        self.earlier.push(ResultTab {
            table: kept,
            label: self.labels.last().cloned().unwrap_or_default(),
            statement,
            part,
            truncated,
            source,
            _subscriptions: kept_subscriptions,
        });
        stay
    }

    /// 앞 문장의 결과로 탭을 만들고 그 탭을 보인다. 탭 상한을 넘어 버린 결과는 수만 센다. `index`는 문장 번호, `part`는
    /// 그 문장의 몇 번째 결과인지다.
    fn add_earlier(
        &mut self,
        (index, part): (usize, usize),
        result: EarlierResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (columns, chunk, truncated) = match result {
            EarlierResult::Rows {
                columns,
                chunk,
                truncated,
            } => (columns, chunk, truncated),
            EarlierResult::Dropped { count } => {
                self.dropped += count;
                // 마지막 문장이 건너뛴 결과면 지금 결과의 번호도 그만큼 뒤다.
                if index + 1 == self.labels.len() {
                    self.live_part += count;
                }
                cx.notify();
                return;
            }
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
        let source = self
            .result_base
            .as_ref()
            .zip(self.run_statements.get(index))
            .map(|(base, statement)| ResultSource::of(statement, base.dialect));
        self.earlier.push(ResultTab {
            table,
            label,
            statement: index,
            part,
            truncated,
            source,
            _subscriptions: subscriptions,
        });
        self.shown = ShownTab::Earlier(self.earlier.len() - 1);
        cx.notify();
    }

    /// 마지막 문장의 결과에 열이 있는지(탭으로 보일지).
    fn live_has_columns(&self, cx: &App) -> bool {
        !self.live.read(cx).delegate().rows.columns().is_empty()
    }

    /// 탭 줄의 탭과 이름. 고정 탭(`고정 n: 글 머리`), 앞 결과 탭, 실행 계획(있으면), 마지막 문장의 결과(열이 있으면), 서버
    /// 메시지(있으면) 순서다.
    fn tabs(&self, cx: &App) -> Vec<(ShownTab, SharedString)> {
        let pinned = self.pinned.iter().enumerate();
        let earlier = self.earlier.iter().enumerate();
        let live = self.live_has_columns(cx).then(|| self.live_label());
        pinned
            .map(|(ix, pinned)| (ShownTab::Pinned(ix), pinned.tab.label.clone()))
            .chain(earlier.map(|(ix, tab)| (ShownTab::Earlier(ix), self.earlier_label(tab))))
            .chain(self.plan_label().map(|label| (ShownTab::Plan, label)))
            .chain(live.map(|label| (ShownTab::Live, label)))
            .chain(
                self.messages_label()
                    .map(|label| (ShownTab::Messages, label)),
            )
            .collect()
    }

    /// 탭 이름들.
    #[cfg(test)]
    pub fn tab_labels(&self, cx: &App) -> Vec<SharedString> {
        self.tabs(cx).into_iter().map(|(_, label)| label).collect()
    }

    /// 앞 결과 탭의 이름. 문장이 결과를 여럿 냈으면 번호가 `문장-결과`다(#76).
    fn earlier_label(&self, tab: &ResultTab) -> SharedString {
        let live = tab.statement + 1 == self.labels.len() && self.live_part > 0;
        let several = live
            || self
                .earlier
                .iter()
                .any(|other| other.statement == tab.statement && other.part > 0);
        result_label(&tab.label, several.then_some(tab.part)).into()
    }

    /// 마지막 문장의 결과의 이름.
    fn live_label(&self) -> SharedString {
        let label = self.labels.last().cloned().unwrap_or_default();
        result_label(&label, (self.live_part > 0).then_some(self.live_part)).into()
    }

    /// 탭 줄에서 `ix`번째 탭을 골랐다.
    fn select_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some((tab, _)) = self.tabs(cx).get(ix) {
            self.shown = *tab;
            cx.notify();
        }
    }

    /// 실행할 연결의 이름을 정한다. 고정 탭 안내에 남긴다(#82). 화면이 실행하기 전에 부른다.
    pub fn set_run_connection(&mut self, name: SharedString) {
        self.run_connection = name;
    }

    /// 방금 시작한 실행의 결과를 다시 실행할 때 실행 기록에 `recorded`를 남긴다(비밀번호 이름의 매개변수가 든 문장,
    /// #165).
    pub fn record_reruns_as(&mut self, recorded: Option<String>) {
        if let Some(base) = &mut self.result_base {
            base.run.recorded = recorded;
        }
    }

    /// 보이는 결과를 고정할 수 있는지: 고정 탭이 아니고 열이 있다.
    fn can_pin(&self, cx: &App) -> bool {
        !matches!(self.shown, ShownTab::Pinned(_))
            && !self.table_hidden(cx)
            && !self
                .shown_table()
                .read(cx)
                .delegate()
                .rows
                .columns()
                .is_empty()
    }

    /// `고정`(#82): 보이는 결과(마지막 문장의 결과나 앞 문장 탭)를 고정 탭으로 남기고 그 탭을 보인다. 받은 행을
    /// 나눠 갖고 열 순서와 정렬·거르기를 이어받는다. 더 받을 행이 남은 결과면 받은 행까지다. 고정 탭이
    /// [`PINNED_TABS`]개이거나 고정 탭 합계가 메모리 상한을 넘으면 고정하지 않고 알린다.
    fn pin_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_pin(cx) {
            return;
        }
        if self.pinned.len() >= PINNED_TABS {
            self.notice = Some(Notice::problem(PIN_LIMIT_TEXT.get()));
            cx.notify();
            return;
        }
        let source = self.shown_table().clone();
        let (label, truncated) = match self.shown_closed() {
            Some(tab) => (self.earlier_label(tab), tab.truncated),
            None => (
                self.live_label(),
                !source.read(cx).delegate().state.received_all(),
            ),
        };
        let bytes = source.read(cx).delegate().rows.approx_bytes();
        let result_source = self.shown_source();
        let on_server = match &self.result_base {
            Some(base) if self.shown == ShownTab::Live => {
                let resorted = source.read(cx).delegate().sort.is_some();
                base.run.notice(resorted)
            }
            _ => None,
        };
        let Some(share) = ResultBudget::global(cx).pin(bytes) else {
            self.notice = Some(Notice::problem(PIN_MEMORY_TEXT.get()));
            cx.notify();
            return;
        };
        let (table, subscriptions) = new_table(window, cx);
        table.update(cx, |table, cx| {
            let job = table.delegate_mut().pin_from(source.read(cx).delegate());
            table.refresh(cx);
            if let Some(job) = job {
                table.delegate_mut().run_view_job(job, cx);
            }
        });
        self.pinned.push(PinnedTab {
            tab: ResultTab {
                table,
                label: pinned_label(self.pinned.len() + 1, &label).into(),
                statement: 0,
                part: 0,
                truncated,
                source: result_source,
                _subscriptions: subscriptions,
            },
            source_label: label,
            connection: self.run_connection.clone(),
            on_server,
            _share: share,
        });
        self.shown = ShownTab::Pinned(self.pinned.len() - 1);
        self.menu = None;
        cx.notify();
    }

    /// `고정 풀기`(#82): 보이는 고정 탭을 닫고 마지막 문장의 결과를 보인다. 결과 메모리 셈에서 뺀다. 탭 번호가
    /// 바뀌므로 떠 있는 저장 창은 내보내지 않는다.
    fn unpin_shown(&mut self, cx: &mut Context<Self>) {
        let ShownTab::Pinned(ix) = self.shown else {
            return;
        };
        if ix < self.pinned.len() {
            self.pinned.remove(ix);
        }
        for (ix, pinned) in self.pinned.iter_mut().enumerate() {
            pinned.tab.label = pinned_label(ix + 1, &pinned.source_label).into();
        }
        self.shown = ShownTab::Live;
        self.generation += 1;
        self.menu = None;
        cx.notify();
    }

    /// 상태 줄의 `고정`·`고정 풀기` 단추(#82). 고정 탭을 보이면 `고정 풀기`, 고정할 수 있으면 `고정`이다.
    fn pin_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        if matches!(self.shown, ShownTab::Pinned(_)) {
            return Some(
                Button::new("unpin-tab")
                    .label(tr!("고정 해제", "Unpin"))
                    .tooltip(tr!("이 고정 탭을 닫습니다", "Closes this pinned tab"))
                    .on_click(cx.listener(|this, _, _, cx| this.unpin_shown(cx))),
            );
        }
        self.can_pin(cx).then(|| {
            Button::new("pin-tab")
                .label(tr!("고정", "Pin"))
                .tooltip(tr!(
                    "다시 실행해도 이 결과를 탭으로 남깁니다",
                    "Keeps this result in a tab when you run again"
                ))
                .on_click(cx.listener(|this, _, window, cx| this.pin_shown(window, cx)))
        })
    }

    /// 보이는 닫힌 탭(고정 탭, 앞 문장 탭). 마지막 문장의 결과를 보고 있으면 `None`.
    fn shown_closed(&self) -> Option<&ResultTab> {
        match self.shown {
            ShownTab::Pinned(ix) => self.pinned.get(ix).map(|pinned| &pinned.tab),
            ShownTab::Earlier(ix) => self.earlier.get(ix),
            ShownTab::Plan | ShownTab::Live | ShownTab::Messages => None,
        }
    }

    /// 보이는 표의 글자 크기와 형식을 설정에 맞춘다(#189). 가려진 탭의 표는 보일 때 맞춘다.
    fn sync_look(&self, cx: &mut Context<Self>) {
        let (scale, format) = (
            TextScale::of(fonts::results_size(cx)),
            AppSettings::display_format(cx),
        );
        let now = self.shown_table().read(cx).delegate();
        if now.scale == scale && now.format == format {
            return;
        }
        self.shown_table().update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.format = format;
            if delegate.set_scale(scale) {
                table.refresh(cx);
            }
            cx.notify();
        });
    }

    /// 보이는 탭의 표. 실행 계획이나 메시지를 보이는 중이면 가려진 마지막 문장의 표다.
    pub fn shown_table(&self) -> &Entity<TableState<ResultTableDelegate>> {
        self.shown_closed().map_or(&self.live, |tab| &tab.table)
    }

    /// 보이는 탭의 결과를 낸 문장(#83). 마지막 문장의 결과는 서버에서 정렬했어도 원래 문장이다.
    fn shown_source(&self) -> Option<ResultSource> {
        match self.shown_closed() {
            Some(tab) => tab.source.clone(),
            None => self.live_source(),
        }
    }

    fn live_source(&self) -> Option<ResultSource> {
        self.result_base
            .as_ref()
            .map(|base| ResultSource::of(&base.run.statement, base.dialect))
    }

    #[cfg(test)]
    pub fn shown_tab(&self) -> ShownTab {
        self.shown
    }

    /// 떠 있는(또는 마지막으로 띄운) 내보내기 창의 내용.
    #[cfg(test)]
    pub fn export_form(&self) -> Option<Entity<ExportForm>> {
        self.export_form.as_ref()?.upgrade()
    }

    #[cfg(test)]
    pub fn filter_bar(&self) -> Option<&Entity<FilterBar>> {
        self.filter_bar.as_ref().map(|view| &view.bar)
    }

    #[cfg(test)]
    pub fn value_panel(&self) -> Option<&Entity<ValuePanel>> {
        self.value_panel.as_ref()
    }

    /// 값 패널 에디터의 글. 패널이 없거나 값 글자를 보이지 않으면 `None`.
    #[cfg(test)]
    pub fn value_panel_text(&self, cx: &App) -> Option<String> {
        self.value_panel.as_ref()?.read(cx).text(cx)
    }

    /// 지금까지 받은 행 수.
    #[cfg(any(test, feature = "frame-probe"))]
    pub fn row_count(&self, cx: &App) -> usize {
        self.live.read(cx).delegate().rows.row_count()
    }

    /// 이 탭에서 아직 아무것도 실행하지 않았고 알릴 것도 없다.
    pub fn is_untouched(&self, cx: &App) -> bool {
        self.notice.is_none()
            && self.pinned.is_empty()
            && matches!(self.live.read(cx).delegate().state, QueryState::Idle)
    }

    pub fn state(&self, cx: &App) -> QueryState {
        self.live.read(cx).delegate().state.clone()
    }

    /// 든 표 모두. 테스트가 버린 표가 풀리는지 본다.
    #[cfg(test)]
    pub fn tables(&self) -> Vec<gpui_kit::WeakEntity<TableState<ResultTableDelegate>>> {
        self.pinned
            .iter()
            .map(|pinned| &pinned.tab.table)
            .chain(self.earlier.iter().map(|tab| &tab.table))
            .chain([&self.live])
            .map(Entity::downgrade)
            .collect()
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

impl ResultPanel {
    /// 상태 줄(`query-status`) 글자: 실행 전체의 상태, 넘친 결과.
    fn status_text(&self, cx: &App) -> String {
        if self.closing {
            return tr!("취소를 보내는 중…", "Sending the cancel request…").to_owned();
        }
        if let Some(status) = self.plan_status(cx) {
            return status;
        }
        let delegate = self.live.read(cx).delegate();
        let elapsed = match (delegate.took, delegate.started) {
            (Some(took), _) => Elapsed::Took(took),
            (None, Some(started)) if delegate.waiting() => Elapsed::Waiting(
                cx.background_executor()
                    .now()
                    .saturating_duration_since(started),
            ),
            _ => Elapsed::Unknown,
        };
        let mut status =
            delegate
                .state
                .status_text(delegate.rows.columns().len(), delegate.progress, elapsed);
        if let Some(dropped) = dropped_text(self.dropped) {
            status.push_str(&dropped);
        }
        if delegate.budget_held() {
            status.push_str(" · ");
            status.push_str(BUDGET_HELD_TEXT.get());
        }
        status
    }

    /// 탭 안내(`tab-status`) 글자: 고정 탭의 연결과 행 수, 앞 탭의 행 수, 받은 행만 정렬, 정렬 중.
    fn tab_status_text(&self, cx: &App) -> Option<String> {
        if self.showing_messages(cx) {
            return self.dropped_messages_text();
        }
        if self.showing_plan() {
            return self.share_text();
        }
        let shown = self.shown_table().read(cx).delegate();
        let mut parts: Vec<String> = Vec::new();
        if let ShownTab::Pinned(ix) = self.shown
            && let Some(pinned) = self.pinned.get(ix)
        {
            parts.push(pinned_tab_text(
                &pinned.connection,
                shown.rows.row_count(),
                shown.rows.columns().len(),
                pinned.tab.truncated,
            ));
            parts.extend(pinned.on_server.clone());
        } else if let Some(tab) = self.shown_closed() {
            parts.push(earlier_tab_text(
                shown.rows.row_count(),
                shown.rows.columns().len(),
                tab.truncated,
            ));
        } else {
            if shown.sorted_partially() {
                parts.push(partial_sort_text(shown.rows.row_count()));
            }
            parts.extend(
                self.result_base
                    .as_ref()
                    .and_then(|base| base.run.notice(shown.sort.is_some())),
            );
            parts.extend(self.total_status());
        }
        parts.extend(shown.filter_status());
        // 보이는 표가 정렬·거르기 중이면 알린다. 그동안은 앞 행 순서가 보인다.
        if shown.view_pending() {
            parts.push(
                if shown.filters.is_empty() {
                    SORTING_TEXT.get()
                } else {
                    FILTERING_TEXT.get()
                }
                .to_owned(),
            );
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

impl ResultPanel {
    /// 값 패널을 보이는 탭에서 고른 것에 맞추고, 열려 있으면 패널을 돌려준다. 그릴 때마다 부른다. 셀 고르기,
    /// 정렬, 열 옮기기, 탭 바꾸기, 새 결과가 모두 다시 그리기를 거치기 때문이다. 고른 것이 그대로면 자리만 견주고
    /// 끝난다(스크롤마다 불려도 값을 복사하지 않는다).
    fn sync_value_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ValuePanel>> {
        let tab = ValuePanelState::open(cx)?;
        let panel = match &self.value_panel {
            Some(panel) => panel.clone(),
            None => self.create_value_panel(window, cx),
        };
        let shown = self.shown_table().clone();
        let live = self.shown == ShownTab::Live;
        let show = {
            let table = shown.read(cx);
            let delegate = table.delegate();
            let key = panel_target(tab, table.selection(), delegate).map(|target| PanelKey {
                table: shown.entity_id(),
                generation: delegate.rows_generation,
                target,
                edits: delegate.edit_revision(),
                editing: match target {
                    PanelTarget::Cell { row, col } => delegate.cell_editing(live, (row, col)),
                    PanelTarget::Record { .. } => CellEditing::ReadOnly,
                },
            });
            if key == self.panel_cell {
                return Some(panel);
            }
            self.panel_cell = key;
            key.map(|key| panel_show(key.target, key.editing, delegate))
        };
        // 패널은 캐시해 그린다. 이 패널을 그리는 동안 패널에 알리면 GPUI가 그 알림으로 프레임을 부르지 않아, 패널이
        // 앞 것을 그린 채 남는다(#66 최종 검토). 이 프레임을 마친 뒤에 바꾸면 다음 프레임에 그린다. 적용하지 않은
        // 글을 버렸으면 알린다.
        let target = panel.clone();
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let dropped = target.update(cx, |panel, cx| {
                let dirty = panel.is_dirty();
                match show {
                    Some(PanelShow::Cell(source)) => panel.show(source, cx),
                    Some(PanelShow::Record(source)) => panel.show_record(source, cx),
                    None => panel.clear(cx),
                }
                dirty
            });
            if dropped {
                let _ = this.update(cx, |this, cx| {
                    this.set_notice(EDIT_PANEL_DROPPED_TEXT.get(), cx);
                });
            }
        });
        Some(panel)
    }

    /// 값 패널이 든 값(글자, 에디터)을 놓는다. 패널을 닫았거나 이 결과 패널의 SQL 탭이 가려졌을 때 부른다. 다시
    /// 그릴 때 패널이 열려 있으면 고른 것을 다시 만든다.
    pub fn release_value_panel(&mut self, cx: &mut Context<Self>) {
        self.panel_cell = None;
        let Some(panel) = self.value_panel.clone() else {
            return;
        };
        let dropped = panel.read(cx).is_dirty();
        panel.update(cx, ValuePanel::clear);
        if dropped {
            self.set_notice(EDIT_PANEL_DROPPED_TEXT.get(), cx);
        }
    }

    /// 값 패널을 만들고 패널이 바라는 일을 받는다.
    fn create_value_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ValuePanel> {
        let panel = cx.new(|cx| ValuePanel::new(window, cx));
        // 패널이 바라는 일(앞뒤 행, 레코드 보기의 열 고르기, 고치기)을 받는다. 패널은 이 결과 패널만 들고 있어
        // 함께 사라지고, 구독도 그때 끝난다.
        cx.subscribe_in(
            &panel,
            window,
            |this, _, event: &PanelEvent, window, cx| match *event {
                PanelEvent::PickColumn(col) => this.pick_column(col, cx),
                PanelEvent::MoveRow(step) => this.move_row(step, cx),
                PanelEvent::BeginEdit => this.panel_begin_edit(window, cx),
                PanelEvent::Apply => {
                    this.apply_panel(window, cx);
                }
            },
        )
        .detach();
        self.value_panel = Some(panel.clone());
        panel
    }

    /// 보이는 탭에서 고른 셀(행)을 한 행 옮긴다. 값 패널이 닫혀 있거나 고른 것이 없거나 끝 행이면 그대로다.
    fn move_row(&mut self, step: RowStep, cx: &mut Context<Self>) {
        if ValuePanelState::open(cx).is_none() {
            return;
        }
        self.shown_table().clone().update(cx, |table, cx| {
            let (row, col) = match table.selection() {
                TableSelection::Cell(row, col) => (row, Some(col)),
                TableSelection::Row(row) => (row, None),
                TableSelection::Column(_) | TableSelection::None => return,
            };
            let next = match step {
                RowStep::Previous => row.checked_sub(1),
                RowStep::Next => {
                    Some(row + 1).filter(|&next| next < table.delegate().visible_rows())
                }
            };
            match (next, col) {
                (Some(next), Some(col)) => reveal_cell(table, next, col, cx),
                (Some(next), None) => reveal_row(table, next, cx),
                (None, _) => {}
            }
        });
    }

    /// 보이는 탭의 거르기 조건을 `filters`로 바꾼다. 보이는 행이 바뀌므로 고른 것을 풀고 맨 위로 스크롤한다.
    /// 맞는 행은 백그라운드에서 찾고, 그동안 탭 안내가 `거르는 중…`을 보인다.
    pub fn set_filters(&mut self, filters: Vec<RowFilter>, cx: &mut Context<Self>) {
        self.shown_table().clone().update(cx, |table, cx| {
            table.clear_selection(cx);
            table.scroll_to_row(0, cx);
            if let Some(job) = table.delegate_mut().set_filters(filters.into()) {
                table.delegate_mut().run_view_job(job, cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    /// 거르기 줄을 만든다(처음 한 번). 줄이 더하라는 조건을 보이는 탭에 건다.
    fn ensure_filter_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<FilterBar> {
        if let Some(view) = &self.filter_bar {
            return view.bar.clone();
        }
        let bar = cx.new(|cx| FilterBar::new(window, cx));
        let events = cx.subscribe(&bar, |panel, _, event: &FilterBarEvent, cx| match event {
            FilterBarEvent::Add(filter) => panel.add_filter(filter.clone(), cx),
        });
        self.filter_bar = Some(FilterBarView {
            bar: bar.clone(),
            _events: events,
        });
        bar
    }

    /// 거르기 줄을 연다.
    fn show_filter_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<FilterBar> {
        self.filter_state = FilterBarState::Open;
        cx.notify();
        self.ensure_filter_bar(window, cx)
    }

    /// Ctrl+F·`거르기` 단추: 줄을 열고, 고른 셀(열)의 열을 고르고, 값 칸으로 간다.
    fn open_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bar = self.show_filter_bar(window, cx);
        self.sync_filter_columns(&bar, window, cx);
        let picked = {
            let table = self.shown_table().read(cx);
            table.delegate().selected_result_col(table.selection())
        };
        bar.update(cx, |bar, cx| {
            if let Some(col) = picked {
                bar.pick_column(col, window, cx);
            }
            bar.focus_value(window, cx);
        });
    }

    /// 거르기 줄의 열 고르기를 보이는 탭의 열(보이는 순서)로 맞춘다. 표·결과·열 순서가 그대로면 아무것도 하지
    /// 않는다(그릴 때마다 부른다).
    fn sync_filter_columns(
        &mut self,
        bar: &Entity<FilterBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.shown_table();
        let delegate = shown.read(cx).delegate();
        let key = ColumnsKey {
            table: shown.entity_id(),
            generation: delegate.rows_generation,
            col_moves: delegate.col_moves,
        };
        if self.filter_columns == Some(key) {
            return;
        }
        let items = delegate.column_items();
        self.filter_columns = Some(key);
        bar.update(cx, |bar, cx| bar.set_columns(items, window, cx));
    }

    /// 보이는 탭에 조건을 더한다. 같은 조건이 이미 있으면 그대로다.
    fn add_filter(&mut self, filter: RowFilter, cx: &mut Context<Self>) {
        let mut filters = self.shown_table().read(cx).delegate().filters().to_vec();
        if filters.contains(&filter) {
            return;
        }
        filters.push(filter);
        self.set_filters(filters, cx);
    }

    /// 보이는 탭의 `ix`번째 조건을 뺀다.
    fn remove_filter(&mut self, ix: usize, cx: &mut Context<Self>) {
        let mut filters = self.shown_table().read(cx).delegate().filters().to_vec();
        if ix < filters.len() {
            filters.remove(ix);
            self.set_filters(filters, cx);
        }
    }

    /// 보이는 탭의 조건을 모두 푼다. 조건이 없으면 그대로다.
    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        if !self.shown_table().read(cx).delegate().filters().is_empty() {
            self.set_filters(Vec::new(), cx);
        }
    }

    /// `닫기`: 보이는 탭의 조건을 모두 풀고 줄을 닫는다. 포커스는 표로 돌아간다.
    fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_state = FilterBarState::Closed;
        self.clear_filters(cx);
        let focus = self.shown_table().read(cx).focus_handle(cx);
        focus.focus(window, cx);
        cx.notify();
    }

    /// 우클릭 메뉴: 고른 셀의 값으로 거른다. 줄을 열어 칩을 보인다. 조건을 만들 수 없으면 알린다.
    fn filter_by_cell(&mut self, keep: CellMatch, window: &mut Window, cx: &mut Context<Self>) {
        let built = {
            let table = self.shown_table().read(cx);
            let TableSelection::Cell(row, col) = table.selection() else {
                return;
            };
            table.delegate().cell_filter(row, col, keep)
        };
        match built {
            Some(Ok(filter)) => {
                self.show_filter_bar(window, cx);
                self.add_filter(filter, cx);
            }
            Some(Err(error)) => {
                self.notice = Some(Notice::problem(error.to_string()));
                cx.notify();
            }
            None => {}
        }
    }

    /// 거르기 줄을 보이는지: 줄을 열었거나 보이는 탭의 받은 행에 조건을 걸었다.
    fn shows_filter_bar(&self, cx: &App) -> bool {
        self.filter_state == FilterBarState::Open
            || !self.shown_table().read(cx).delegate().filters().is_empty()
    }

    /// 거르기 줄과 칩. 줄을 보이거나 서버에 건 조건(#159)이 있을 때만 그린다(없으면 아무것도 만들지 않는다). 서버에 건
    /// 조건만 있으면 칩만 그린다.
    fn render_filter_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let chips: Vec<String> = {
            let delegate = self.shown_table().read(cx).delegate();
            let columns = delegate.rows.columns();
            delegate
                .filters()
                .iter()
                .map(|filter| match columns.get(filter.col()) {
                    Some(info) => chip_text(&info.name, filter, info.kind),
                    None => chip_text("", filter, ColumnKind::Other),
                })
                .collect()
        };
        let server_chips = self.server_chips(cx);
        let bar = self.shows_filter_bar(cx).then(|| {
            let bar = self.ensure_filter_bar(window, cx);
            self.sync_filter_columns(&bar, window, cx);
            bar
        });
        if bar.is_none() && server_chips.is_empty() {
            return None;
        }
        let close = bar.is_some();
        Some(
            h_flex()
                .id("filter-row")
                .px_2()
                .py_1()
                .gap_2()
                .flex_wrap()
                .items_center()
                .text_sm()
                .children(bar)
                .children(server_chips)
                .children(chips.into_iter().enumerate().map(|(ix, text)| {
                    h_flex()
                        .id(("filter-chip", ix))
                        .gap_1()
                        .pl_2()
                        .items_center()
                        .rounded_md()
                        .bg(cx.theme().secondary)
                        .child(Label::new(text).id(("filter-chip-text", ix)))
                        .child(
                            Button::new(("filter-chip-remove", ix))
                                .label("×")
                                .ghost()
                                .xsmall()
                                .tooltip(tr!("이 조건을 뺍니다", "Removes this condition"))
                                .on_click(
                                    cx.listener(move |panel, _, _, cx| panel.remove_filter(ix, cx)),
                                ),
                        )
                }))
                .when(close, |row| {
                    row.child(
                        Button::new("filter-close")
                            .label(tr!("닫기", "Close"))
                            .ghost()
                            .xsmall()
                            .tooltip(tr!(
                                "필터를 모두 해제하고 줄을 닫습니다",
                                "Clears all filters and closes this bar"
                            ))
                            .on_click(
                                cx.listener(|panel, _, window, cx| panel.close_filter(window, cx)),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    /// 고른 셀(행)을 같은 열의 첫·마지막 행으로 옮긴다. 고른 것이 없으면 첫 열의 셀을 고른다. 그 행으로 스크롤하므로,
    /// 마지막 행이면 표 끝이 보여 더 받을 행을 받는다(23-6).
    fn jump_row(&mut self, edge: Edge, cx: &mut Context<Self>) {
        self.shown_table().clone().update(cx, |table, cx| {
            let rows = table.delegate().visible_rows();
            if rows == 0 {
                return;
            }
            let row = match edge {
                Edge::First => 0,
                Edge::Last => rows - 1,
            };
            match table.selection() {
                TableSelection::Row(_) => reveal_row(table, row, cx),
                TableSelection::Cell(_, col) | TableSelection::Column(col) => {
                    reveal_cell(table, row, col, cx);
                }
                TableSelection::None => reveal_cell(table, row, 0, cx),
            }
        });
    }

    /// Shift+방향키, Ctrl+Shift+End·Home: 범위의 지금 셀을 옮긴다(#82). 셀을 고르지 않았으면 그대로다. 그 셀로
    /// 스크롤하므로, 마지막 행까지 넓히면 표 끝이 보여 더 받을 행을 받는다.
    fn extend_range(&mut self, step: RangeStep, cx: &mut Context<Self>) {
        self.shown_table().clone().update(cx, |table, cx| {
            let TableSelection::Cell(row, col) = table.selection() else {
                return;
            };
            let delegate = table.delegate();
            // 범위는 새 행(#104)까지 넓힌다(새 행을 함께 지울 수 있게). 복사는 받은 행만 쓴다.
            let Some((to_row, to_col)) = step.apply(
                (row, col),
                delegate.visible_rows() + delegate.new_rows(),
                delegate.layout.shown().len(),
            ) else {
                return;
            };
            table.delegate_mut().range.extend_from((row, col));
            reveal_cell(table, to_row, to_col, cx);
        });
    }

    /// 레코드 보기에서 보이는 `col`열 줄을 눌렀다: 고른 행의 그 셀을 고르고 `값` 탭을 보인다.
    fn pick_column(&mut self, col: usize, cx: &mut Context<Self>) {
        self.shown_table().clone().update(cx, |table, cx| {
            let row = match table.selection() {
                TableSelection::Cell(row, _) | TableSelection::Row(row) => row,
                TableSelection::Column(_) | TableSelection::None => return,
            };
            reveal_cell(table, row, col, cx);
        });
        ValuePanelState::show(PanelTab::Value, cx);
    }

    /// 결과 표와, 열려 있으면 그 오른쪽의 값 패널. 패널을 닫았으면 표만 그린다(#66 전과 같은 화면과 비용).
    ///
    /// GPUI Kit은 그리지 않은 나눔의 너비를 잊는다. 패널을 닫았다 열거나 다른 SQL 탭으로 가면 창 전체의 너비
    /// ([`ValuePanelState::width`])로 다시 시작한다(#123).
    fn render_results(
        &self,
        value_panel: Option<Entity<ValuePanel>>,
        window: &Window,
        cx: &App,
    ) -> Div {
        let table = DataTable::new(self.shown_table())
            .stripe(true)
            .with_size(self.shown_table().read(cx).delegate().scale.table_size())
            .accessibility_label(tr!("쿼리 결과", "Query results"));
        let area = div()
            .flex_1()
            .min_h_0()
            .text_size(fonts::results_size(cx))
            .when_some(fonts::results_family(cx), gpui_kit::Styled::font_family);
        match value_panel {
            None => area.child(table),
            Some(panel) => area.child(
                h_resizable("result-split")
                    .on_resize(|split, _, cx| {
                        if let Some(width) = split.read(cx).sizes().get(1).copied() {
                            ValuePanelState::set_width(width, cx);
                        }
                    })
                    .child(resizable_panel().child(table))
                    .child(
                        resizable_panel()
                            .size(ValuePanelState::width(cx))
                            .size_range(VALUE_PANEL_MIN_WIDTH..VALUE_PANEL_MAX_WIDTH)
                            .child(reuse_unchanged(panel, window)),
                    ),
            ),
        }
    }
}

/// 표의 동작(단축키, 우클릭 메뉴)을 받는다. 실행 계획이나 메시지를 보는 동안에는 받지 않는다. 가려진 표가
/// 바뀌면 안 된다(#155, #163).
fn with_table_actions(root: Div, cx: &mut Context<ResultPanel>) -> Div {
    root.on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy(false, cx)))
        .on_action(cx.listener(|this, _: &CopyWithHeaders, _, cx| this.copy(true, cx)))
        .on_action(cx.listener(|this, _: &ExportResult, window, cx| {
            this.open_export(window, cx);
        }))
        .on_action(cx.listener(|this, _: &PreviousRow, _, cx| {
            this.move_row(RowStep::Previous, cx);
        }))
        .on_action(cx.listener(|this, _: &NextRow, _, cx| this.move_row(RowStep::Next, cx)))
        .on_action(cx.listener(|this, _: &FirstRow, _, cx| this.jump_row(Edge::First, cx)))
        .on_action(cx.listener(|this, _: &LastRow, _, cx| this.jump_row(Edge::Last, cx)))
        .on_action(cx.listener(|this, _: &OpenFilter, window, cx| this.open_filter(window, cx)))
        .on_action(cx.listener(|this, _: &FilterByValue, window, cx| {
            this.filter_by_cell(CellMatch::Same, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ExcludeValue, window, cx| {
            this.filter_by_cell(CellMatch::Except, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ClearFilters, _, cx| this.clear_filters(cx)))
        .on_action(cx.listener(|this, _: &OpenLinkedRows, _, cx| this.linked_requested(cx)))
        .on_action(cx.listener(|this, _: &CopyToConnection, _, cx| this.copy_to_requested(cx)))
        .on_action(cx.listener(|this, _: &HideColumns, window, cx| {
            this.hide_selected(window, cx);
        }))
        .on_action(cx.listener(|this, _: &HideNullColumns, window, cx| {
            this.hide_null_columns(window, cx);
        }))
        .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.extend_range(RangeStep::Up, cx)))
        .on_action(cx.listener(|this, _: &ExtendDown, _, cx| {
            this.extend_range(RangeStep::Down, cx);
        }))
        .on_action(cx.listener(|this, _: &ExtendLeft, _, cx| {
            this.extend_range(RangeStep::Left, cx);
        }))
        .on_action(cx.listener(|this, _: &ExtendRight, _, cx| {
            this.extend_range(RangeStep::Right, cx);
        }))
        .on_action(cx.listener(|this, _: &ExtendToFirstRow, _, cx| {
            this.extend_range(RangeStep::FirstRow, cx);
        }))
        .on_action(cx.listener(|this, _: &ExtendToLastRow, _, cx| {
            this.extend_range(RangeStep::LastRow, cx);
        }))
        .on_action(cx.listener(|this, _: &EditCell, window, cx| this.edit_selected(window, cx)))
        .on_action(cx.listener(|this, _: &SetCellNull, window, cx| {
            this.null_selected(window, cx);
        }))
        .on_action(cx.listener(|this, _: &SetCellEmpty, window, cx| {
            this.empty_selected(window, cx);
        }))
        .on_action(cx.listener(|this, _: &RevertCell, _, cx| this.revert_selected(cx)))
        .on_action(cx.listener(|this, _: &MarkRowsDeleted, window, cx| {
            this.delete_selected(window, cx);
        }))
        .on_action(cx.listener(|this, _: &AddRow, window, cx| {
            this.add_row_requested(window, cx);
        }))
        .on_action(cx.listener(|this, _: &DuplicateRows, window, cx| {
            this.duplicate_requested(window, cx);
        }))
        .on_action(cx.listener(|this, _: &PasteCells, window, cx| {
            this.paste_requested(window, cx);
        }))
        .on_action(cx.listener(|this, _: &RevertEdits, window, cx| this.revert_edits(window, cx)))
        .on_action(cx.listener(|this, _: &CancelCellEdit, window, cx| {
            this.cancel_editor(window, cx);
        }))
        .on_action(cx.listener(|this, _: &ApplyCellEditUp, window, cx| {
            this.apply_and_step(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ApplyCellEditDown, window, cx| {
            this.apply_and_step(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SaveEdits, window, cx| this.save_key(window, cx)))
}

/// 도구 막대의 `행 추가` 단추(#104).
fn add_row_button(cx: &mut Context<ResultPanel>) -> Button {
    Button::new("edit-add-row")
        .label(ADD_ROW_LABEL.get())
        .tooltip(with_key(
            tr!(
                "표 끝에 새 행을 추가합니다",
                "Adds a new row at the end of the grid"
            ),
            Command::AddRow,
            cx,
        ))
        .on_click(cx.listener(|this, _, window, cx| {
            this.add_row_requested(window, cx);
        }))
}

/// 도구 줄의 문제 글이 차지하는 가장 큰 높이. 넘으면 그 안에서 스크롤한다.
const PROBLEM_MAX_HEIGHT: Pixels = px(120.);
/// 도구 줄 단추의 높이. 글이 한 줄이면 단추와 가운데를 맞춘다.
const TOOL_HEIGHT: Pixels = px(32.);
/// 단추가 많아도 글에 남기는 폭. 모자라면 단추가 다음 줄로 넘어간다.
const MESSAGE_MIN_WIDTH: Pixels = px(160.);

/// 도구 줄의 보통 글. 넘치면 끝을 줄이고, 올려 두면 전체를 보인다.
fn plain_message(id: &'static str, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    let text = text.into();
    let tip = text.clone();
    div()
        .id((id, 0_usize))
        .min_w_0()
        .overflow_hidden()
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(Label::new(text).id(id).text_color(color).truncate())
}

/// 도구 줄의 문제 글(#146). 줄이지 않고 여러 줄로 보이고, 긁어서 복사할 수 있다.
fn problem_message(
    id: &'static str,
    text: impl Into<SharedString>,
    color: Hsla,
) -> impl IntoElement {
    h_flex()
        .id((id, 0_usize))
        .items_start()
        .gap_2()
        .max_h(PROBLEM_MAX_HEIGHT)
        .overflow_y_scroll()
        .text_color(color)
        .child(
            Icon::new(IconName::CircleAlert)
                .small()
                .flex_none()
                .mt_0p5(),
        )
        .child(
            Label::new(text)
                .id(id)
                .text_color(color)
                .selectable(true)
                .flex_1()
                .min_w_0(),
        )
}

impl ResultPanel {
    /// 도구 줄 왼쪽의 글: 실행 상태, 보이는 탭의 상태, 알림. 문제가 아닌 것은 한 줄에 잇고 문제는 저마다 줄을 쓴다.
    fn render_messages(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let failed = !self.closing && self.live.read(cx).delegate().state.is_problem();
        let status = self.status_text(cx);
        let (status, failure) = if failed {
            (None, Some(status))
        } else {
            (Some(status), None)
        };
        let (note, problem) = match self.notice.clone() {
            Some(Notice {
                text,
                tone: Tone::Plain,
            }) => (Some(text), None),
            Some(Notice {
                text,
                tone: Tone::Problem,
            }) => (None, Some(text)),
            None => (None, None),
        };
        let tab_status = self.tab_status_text(cx);
        let selected = self.render_stats(cx);
        let line = status.is_some() || tab_status.is_some() || selected.is_some() || note.is_some();
        v_flex()
            .flex_1()
            .min_w(MESSAGE_MIN_WIDTH)
            .min_h(TOOL_HEIGHT)
            .justify_center()
            .gap_1()
            .children(failure.map(|text| problem_message("query-status", text, danger)))
            .when(line, |column| {
                column.child(
                    h_flex()
                        .min_w_0()
                        .gap_3()
                        .children(status.map(|text| plain_message("query-status", text, muted)))
                        .children(tab_status.map(|text| plain_message("tab-status", text, muted)))
                        .children(selected)
                        .children(note.map(|text| plain_message("result-notice", text, muted))),
                )
            })
            .children(problem.map(|text| problem_message("result-notice", text, danger)))
    }

    /// 도구 줄 오른쪽의 단추. 늘 있는 것을 오른쪽 끝에 두어, 실행 중에만 있는 `취소`나 고친 뒤에 생기는 단추가 나와도
    /// 자리가 바뀌지 않는다.
    fn render_tools(&mut self, can_filter: bool, cx: &mut Context<Self>) -> Div {
        let can_cancel = self.live.read(cx).delegate().state.can_cancel();
        let can_export = self.can_export(cx);
        let can_add_row = self.can_add_row(cx);
        let total_button = self.total_button(cx);
        let server_button = self.server_button(cx);
        h_flex()
            .min_w_0()
            .flex_shrink_1()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .when(can_cancel, |tools| {
                tools.child(
                    Button::new("cancel-query")
                        .label(tr!("취소", "Cancel"))
                        .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                )
            })
            .children(self.edit_bar(cx))
            .children(total_button)
            .children(server_button)
            .when(can_add_row, |tools| tools.child(add_row_button(cx)))
            .children(self.pin_button(cx))
            .children(self.hidden_button(cx))
            .when(can_filter, |tools| {
                tools.child(
                    Button::new("filter-open")
                        .label(tr!("필터", "Filter"))
                        .tooltip(with_key(
                            tr!("받은 행에 필터를 적용합니다", "Filters the fetched rows"),
                            Command::Filter,
                            cx,
                        ))
                        .on_click(cx.listener(|this, _, window, cx| this.open_filter(window, cx))),
                )
            })
            .when(can_export, |tools| {
                tools.child(
                    Button::new("export-open")
                        .label(tr!("내보내기", "Export"))
                        .on_click(cx.listener(|this, _, window, cx| this.open_export(window, cx))),
                )
            })
    }
}

impl Render for ResultPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_stats(cx);
        self.sync_look(cx);
        let hidden = self.table_hidden(cx);
        let showing_messages = self.showing_messages(cx);
        let (body, filter_row) = if showing_messages {
            (self.render_message_tab(window, cx), None)
        } else if hidden {
            (self.render_plan_tab(window, cx), None)
        } else {
            let value_panel = self.sync_value_panel(window, cx);
            let filter_row = self.render_filter_row(window, cx);
            let table = self.render_results(value_panel, window, cx);
            (table.into_any_element(), filter_row)
        };
        let can_filter = !hidden
            && !self.shows_filter_bar(cx)
            && !self
                .shown_table()
                .read(cx)
                .delegate()
                .rows
                .columns()
                .is_empty();
        let messages = self.render_messages(cx);
        let tools = self.render_tools(can_filter, cx);
        let tabs = self.tabs(cx);
        let shown = if showing_messages {
            ShownTab::Messages
        } else {
            self.shown
        };
        // 첫 응답 앞처럼 보이는 결과의 탭이 아직 없으면 아무 탭도 고르지 않는다.
        let selected = tabs
            .iter()
            .position(|(tab, _)| *tab == shown)
            .unwrap_or(tabs.len());
        // 고정 탭이 있으면 마지막 결과가 없어도(연결을 바꿈) 탭 줄을 그린다. 메시지만 있어도 무엇을 보는지 알린다.
        let tab_bar = tabs.len() > 1 || !self.pinned.is_empty() || showing_messages;
        v_flex()
            .size_full()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|_, _: &RunFromResults, _, cx| cx.emit(RunRequested)))
            .when(!hidden, |root| with_table_actions(root, cx))
            .child(
                h_flex()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .gap_3()
                    .items_start()
                    .text_sm()
                    .child(messages)
                    .child(tools),
            )
            // 결과가 하나면 탭 줄을 그리지 않는다. 문장 하나를 실행하는 흔한 경우의 화면과 비용이 같다.
            .when(tab_bar, |this| {
                this.child(
                    TabBar::new("result-tabs")
                        .selected_index(selected)
                        .children(tabs.into_iter().map(|(_, label)| tab_item().label(label)))
                        .on_click(cx.listener(|this, ix: &usize, _, cx| this.select_tab(*ix, cx))),
                )
            })
            .children(filter_row)
            .child(body)
            .when_some(self.menu.as_ref(), |this, open| {
                this.child(
                    deferred(
                        anchored()
                            .position(open.position)
                            .snap_to_window_with_margin(px(8.))
                            .child(open.menu.clone()),
                    )
                    .with_priority(1),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{ColumnKind, FilterOp, ResultRows, RowFilter};
    use gpui_kit::component::table::{ColumnSort, TableSelection};
    use gpui_kit::{Bounds, TestAppContext, TextAlign, point, px, size};

    use super::{CELL_TEXT_MAX_CHARS, ResultTableDelegate, TextScale, chars_for_width, skim_bar};
    use crate::fake_result::{fake_chunk, fake_columns};
    use crate::query_state::{Copied, QueryState};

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
        let chars = |width| chars_for_width(px(width), TextScale::DEFAULT);
        assert_eq!(chars(200.), 34);
        assert_eq!(chars(10.), 8);
        assert_eq!(chars(5_000.), CELL_TEXT_MAX_CHARS);
        // 글자가 작아지면 같은 너비에 더 들어간다.
        assert_eq!(chars_for_width(px(200.), TextScale::of(px(7.))), 67);
        assert_eq!(chars_for_width(px(200.), TextScale::of(px(28.))), 17);
    }

    /// 글자가 작아져도 열 머리의 정렬 표시와 여백은 그대로 들어간다. 크기를 되돌리면 너비도 돌아온다.
    #[test]
    fn columns_keep_room_for_the_sort_mark() {
        let half = TextScale::of(px(7.));
        let narrow = half.column_width(px(100.), TextScale::DEFAULT);
        assert_eq!(narrow, px(66.));
        assert_eq!(TextScale::DEFAULT.column_width(narrow, half), px(100.));
        // 여백보다 좁게 줄여 둔 열은 그대로 둔다.
        assert_eq!(half.column_width(px(20.), TextScale::DEFAULT), px(20.));
    }

    #[test]
    fn skim_bar_sits_where_the_text_does() {
        let cell = Bounds::new(point(px(100.), px(40.)), size(px(200.), px(16.)));
        let drawn = |align| skim_bar(cell, align, TextScale::DEFAULT).map(|length| length.round());
        let bar = |left| Bounds::new(point(px(left), px(46.)), size(px(120.), px(10.)));

        assert_eq!(drawn(TextAlign::Left), bar(100.));
        assert_eq!(drawn(TextAlign::Right), bar(180.));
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

        delegate.sync_widths(&widths);

        let memo = delegate.display_cell(0, MEMO).unwrap();
        assert_eq!(memo.chars().count(), CELL_TEXT_MAX_CHARS + 1);
    }

    /// 처음 열 너비(값 종류로 정한 것). 열 순서는 결과 순서다.
    fn first_widths() -> Vec<gpui_kit::Pixels> {
        fake_columns()
            .iter()
            .map(|info| px(super::column_width(info.kind)))
            .collect()
    }

    #[test]
    fn sort_maps_rows_and_restores() {
        let mut delegate = loaded_delegate();

        delegate.apply_sort(0, ColumnSort::Descending);
        assert_eq!(delegate.display_cell(0, 0).as_deref(), Some("10"));
        assert_eq!(delegate.display_cell(9, 0).as_deref(), Some("1"));

        delegate.apply_sort(0, ColumnSort::Ascending);
        assert_eq!(delegate.display_cell(0, 0).as_deref(), Some("1"));

        delegate.apply_sort(0, ColumnSort::Descending);
        delegate.apply_sort(0, ColumnSort::Default);
        assert_eq!(delegate.display_cell(0, 0).as_deref(), Some("1"));
        assert_eq!(delegate.display_cell(9, 0).as_deref(), Some("10"));
    }

    #[test]
    fn moved_column_draws_its_cells() {
        let mut delegate = loaded_delegate();
        let before: Vec<_> = (0..3).map(|col| delegate.display_cell(0, col)).collect();

        delegate.reorder_column(0, 2);

        assert_eq!(&*delegate.column_info(2).unwrap().name, "id");
        assert_eq!(&*delegate.column_info(0).unwrap().name, "name_ko");
        assert_eq!(delegate.display_cell(0, 0), before[1]);
        assert_eq!(delegate.display_cell(0, 1), before[2]);
        assert_eq!(delegate.display_cell(0, 2), before[0]);
    }

    #[test]
    fn sort_and_widths_follow_moved_column() {
        let mut delegate = loaded_delegate();
        delegate.reorder_column(0, 2);

        delegate.apply_sort(2, ColumnSort::Descending);
        assert_eq!(delegate.display_cell(0, 2).as_deref(), Some("10"));

        // 메모 열(200px, 34자)을 맨 앞으로 옮기면 글자 수도 함께 옮겨 간다.
        let mut delegate = loaded_delegate();
        delegate.reorder_column(MEMO, 0);
        assert_eq!(delegate.display_cell(0, 0).unwrap().chars().count(), 35);

        // 열 너비는 보이는 순서로 온다: 메모, 그다음 원래 0~14열, 16~19열.
        let mut widths = first_widths();
        let memo_width = widths.remove(MEMO);
        widths.insert(0, memo_width);
        widths[0] = px(1_200.);
        assert!(delegate.sync_widths(&widths));
        assert_eq!(
            delegate.display_cell(0, 0).unwrap().chars().count(),
            CELL_TEXT_MAX_CHARS + 1
        );
        // 원래 0열(id)의 글자 수는 그대로다.
        assert_eq!(delegate.display_cell(0, 1).as_deref(), Some("1"));
    }

    /// 숨긴 열에도 필터를 걸 수 있다. 보이는 열 뒤에 온다.
    #[test]
    fn filter_offers_hidden_columns_last() {
        let mut delegate = loaded_delegate();
        delegate.layout.hide(&[0]);
        delegate.fit_limits();

        let items = delegate.column_items();

        assert_eq!(items.len(), fake_columns().len());
        assert_eq!(items[0].name, "name_ko");
        let last = items.last().unwrap();
        assert_eq!((last.name.as_ref(), last.choice.col), ("id", 0));
    }

    #[test]
    fn sync_widths_reports_change_once() {
        let mut delegate = loaded_delegate();
        let mut widths = first_widths();

        assert!(!delegate.sync_widths(&widths));
        widths[MEMO] = px(600.);
        assert!(delegate.sync_widths(&widths));
        assert!(!delegate.sync_widths(&widths));
    }

    #[test]
    fn stale_sort_result_is_dropped() {
        let mut delegate = loaded_delegate();
        let first = delegate.begin_sort(0, ColumnSort::Descending).unwrap();
        let second = delegate.begin_sort(0, ColumnSort::Ascending).unwrap();

        assert!(!delegate.finish_view(first.generation, first.order()));
        assert!(delegate.view_pending());
        assert_eq!(delegate.display_cell(0, 0).as_deref(), Some("1"));

        assert!(delegate.finish_view(second.generation, second.order()));
        assert!(!delegate.view_pending());
        assert_eq!(delegate.display_cell(9, 0).as_deref(), Some("10"));
    }

    #[test]
    fn default_order_drops_pending_sort() {
        let mut delegate = loaded_delegate();
        let job = delegate.begin_sort(0, ColumnSort::Descending).unwrap();

        assert!(delegate.begin_sort(0, ColumnSort::Default).is_none());

        assert!(!delegate.finish_view(job.generation, job.order()));
        assert!(!delegate.view_pending());
        assert_eq!(delegate.display_cell(0, 0).as_deref(), Some("1"));
    }

    /// `id`(0열) 조건.
    fn id_filter(op: FilterOp, operand: &str) -> RowFilter {
        RowFilter::new(0, op, operand, ColumnKind::Int).unwrap()
    }

    /// 보이는 행의 `id` 열.
    fn shown_ids(delegate: &ResultTableDelegate) -> Vec<String> {
        (0..delegate.visible_rows())
            .map(|row| delegate.display_cell(row, 0).unwrap())
            .collect()
    }

    #[test]
    fn filter_shows_only_matching_rows() {
        let mut delegate = loaded_delegate();

        delegate.apply_filters(vec![id_filter(FilterOp::Greater, "7")]);

        assert_eq!(delegate.visible_rows(), 3);
        assert_eq!(shown_ids(&delegate), ["8", "9", "10"]);
        assert_eq!(delegate.display_cell(3, 0), None);
        assert_eq!(delegate.cell_key(0, 0), Some((7, 0)));

        delegate.apply_filters(Vec::new());
        assert_eq!(delegate.visible_rows(), 10);
        assert_eq!(delegate.display_cell(0, 0).as_deref(), Some("1"));
    }

    /// 받은 행이 있는데 모두 걸러졌으면 조회한 행이 없는 것과 가린다.
    #[gpui_kit::test]
    fn empty_text_tells_filtered_from_no_rows(cx: &mut TestAppContext) {
        let mut delegate = loaded_delegate();
        delegate.state = QueryState::Done { rows: 10 };
        delegate.apply_filters(vec![id_filter(FilterOp::Greater, "100")]);
        assert_eq!(delegate.visible_rows(), 0);
        assert_eq!(
            cx.read(|cx| delegate.empty_text(cx)).as_deref(),
            Some("필터 조건에 맞는 행이 없습니다")
        );

        let mut none = ResultTableDelegate::new();
        none.set_rows(ResultRows::new(fake_columns()));
        none.state = QueryState::Done { rows: 0 };
        assert_eq!(
            cx.read(|cx| none.empty_text(cx)).as_deref(),
            Some("조회한 행이 없습니다")
        );
    }

    #[test]
    fn filter_keeps_sorted_order() {
        let mut delegate = loaded_delegate();
        delegate.apply_sort(0, ColumnSort::Descending);

        delegate.apply_filters(vec![
            id_filter(FilterOp::GreaterOrEqual, "3"),
            id_filter(FilterOp::Less, "6"),
        ]);
        assert_eq!(shown_ids(&delegate), ["5", "4", "3"]);

        // 거르기를 풀면 정렬은 남는다.
        delegate.apply_filters(Vec::new());
        assert_eq!(delegate.visible_rows(), 10);
        assert_eq!(delegate.display_cell(0, 0).as_deref(), Some("10"));

        // 정렬을 풀면 거르기는 남는다.
        delegate.apply_filters(vec![id_filter(FilterOp::Less, "3")]);
        delegate.apply_sort(0, ColumnSort::Default);
        assert_eq!(shown_ids(&delegate), ["1", "2"]);
    }

    #[test]
    fn stale_filter_result_is_dropped() {
        let mut delegate = loaded_delegate();
        let first = delegate
            .set_filters(vec![id_filter(FilterOp::Equal, "1")].into())
            .unwrap();
        let second = delegate
            .set_filters(vec![id_filter(FilterOp::Equal, "2")].into())
            .unwrap();

        assert!(!delegate.finish_view(first.generation, first.order()));
        // 첫 거르기가 끝나기 전에는 받은 행이 그대로 보이고 안내도 없다.
        assert_eq!(delegate.visible_rows(), 10);
        assert_eq!(delegate.filter_status(), None);

        assert!(delegate.finish_view(second.generation, second.order()));
        assert_eq!(shown_ids(&delegate), ["2"]);
        assert_eq!(
            delegate.filter_status().as_deref(),
            Some("10행 중 1행이 맞습니다")
        );
    }

    #[test]
    fn rows_after_filtered_order_wait_for_refilter() {
        let mut delegate = loaded_delegate();
        delegate.apply_filters(vec![id_filter(FilterOp::Greater, "8")]);

        delegate.rows.push_chunk(fake_chunk(10, 5)).unwrap();
        assert_eq!(shown_ids(&delegate), ["9", "10"]);

        let job = delegate.next_view_job().unwrap();
        delegate.finish_view(job.generation, job.order());
        assert_eq!(
            shown_ids(&delegate),
            ["9", "10", "11", "12", "13", "14", "15"]
        );
    }

    #[test]
    fn new_rows_clear_filter() {
        let mut delegate = loaded_delegate();
        delegate.apply_filters(vec![id_filter(FilterOp::Equal, "1")]);

        let mut rows = ResultRows::new(fake_columns());
        rows.push_chunk(fake_chunk(0, 4)).unwrap();
        delegate.set_rows(rows);

        assert!(delegate.filters().is_empty());
        assert_eq!(delegate.visible_rows(), 4);
        assert_eq!(delegate.filter_status(), None);
    }

    #[test]
    fn empty_text_cell_filters_by_empty_text() {
        let columns: std::sync::Arc<[dadb_core::ColumnInfo]> =
            std::sync::Arc::from([dadb_core::ColumnInfo::new("memo", "text", ColumnKind::Text)]);
        let mut rows = ResultRows::new(columns);
        let values = ["", "a", ""].map(|text| dadb_core::Value::Text(text.into()));
        rows.push_chunk(dadb_core::ResultChunk::new(1, values.to_vec()).unwrap())
            .unwrap();
        let mut delegate = ResultTableDelegate::new();
        delegate.set_rows(rows);

        let same = delegate
            .cell_filter(0, 0, super::CellMatch::Same)
            .unwrap()
            .unwrap();
        assert_eq!((same.op(), same.operand()), (FilterOp::Equal, ""));
        delegate.apply_filters(vec![same]);
        assert_eq!(delegate.visible_rows(), 2);

        delegate.apply_filters(Vec::new());
        let except = delegate
            .cell_filter(0, 0, super::CellMatch::Except)
            .unwrap()
            .unwrap();
        delegate.apply_filters(vec![except]);
        assert_eq!(delegate.visible_rows(), 1);
        assert_eq!(delegate.display_cell(0, 0).as_deref(), Some("a"));
    }

    #[test]
    fn column_copy_follows_filter() {
        let mut delegate = loaded_delegate();
        delegate.apply_sort(0, ColumnSort::Descending);
        delegate.apply_filters(vec![id_filter(FilterOp::LessOrEqual, "3")]);

        let Some(super::CopyWork::Block(copy)) =
            delegate.copy_text(TableSelection::Column(0), true)
        else {
            panic!("열 복사는 백그라운드 작업이다");
        };

        assert_eq!(
            copy.text(),
            ("id\n3\n2\n1".to_owned(), Copied::Column { rows: 3 })
        );
    }

    #[test]
    fn range_copy_follows_visible_rows_and_columns() {
        const EMAIL: usize = 3;
        let mut delegate = loaded_delegate();
        delegate.apply_filters(vec![id_filter(FilterOp::LessOrEqual, "6")]);
        delegate.apply_sort(0, ColumnSort::Descending);
        delegate.reorder_column(EMAIL, 0);
        delegate.range.select((3, 1), false);
        delegate.range.select((1, 0), true);

        let Some(super::CopyWork::Block(copy)) =
            delegate.copy_text(TableSelection::Cell(1, 0), true)
        else {
            panic!("범위 복사는 백그라운드 작업이다");
        };

        assert_eq!(
            copy.text(),
            (
                "email\tid\nuser5@example.com\t5\nuser4@example.com\t4\nuser3@example.com\t3"
                    .to_owned(),
                Copied::Range { rows: 3, cols: 2 }
            )
        );
    }

    #[test]
    fn view_change_and_column_move_clear_range() {
        let mut delegate = loaded_delegate();
        delegate.range.select((0, 0), false);
        delegate.range.select((2, 1), true);
        delegate.apply_sort(0, ColumnSort::Descending);
        assert_eq!(delegate.range_size(), None, "정렬");

        delegate.range.select((2, 1), true);
        assert_eq!(delegate.range_size(), None, "붙잡은 셀도 푼다");
        delegate.range.select((4, 2), true);
        assert_eq!(delegate.range_size(), Some((3, 2)));
        delegate.reorder_column(0, 1);
        assert_eq!(delegate.range_size(), None, "열 옮기기");

        delegate.range.select((0, 0), false);
        delegate.range.select((1, 1), true);
        delegate.set_rows(ResultRows::new(fake_columns()));
        assert_eq!(delegate.range_size(), None, "새 결과");
    }

    #[test]
    fn range_chosen_while_sorting_clears_when_order_lands() {
        let mut delegate = loaded_delegate();
        let job = delegate.begin_sort(0, ColumnSort::Descending).unwrap();
        // 정렬이 도는 동안은 앞 순서가 보이고 범위를 고를 수 있다.
        delegate.range.select((0, 0), false);
        delegate.range.select((2, 1), true);
        assert_eq!(delegate.range_size(), Some((3, 2)));

        assert!(delegate.finish_view(job.generation, job.order()));
        assert_eq!(delegate.range_size(), None);
    }

    #[test]
    fn rows_after_sorted_order_show_in_received_order() {
        let mut delegate = loaded_delegate();
        delegate.apply_sort(0, ColumnSort::Descending);

        delegate.rows.push_chunk(fake_chunk(10, 5)).unwrap();

        assert_eq!(delegate.display_cell(0, 0).as_deref(), Some("10"));
        assert_eq!(delegate.display_cell(9, 0).as_deref(), Some("1"));
        assert_eq!(delegate.display_cell(10, 0).as_deref(), Some("11"));
        assert_eq!(delegate.display_cell(14, 0).as_deref(), Some("15"));
    }

    /// #9 M-6: 다음 묶음을 요청해 둔 동안(`fetching`) 다시 요청해도 세션에 보내지 않는다.
    ///
    /// 화면 테스트로는 시험할 수 없다. 이 조건이 깨지면 표가 그릴 때마다 요청하고 다시 그리기를 되풀이해
    /// 테스트가 실패하지 않고 멈춘다.
    #[tokio::test]
    async fn request_while_fetching_sends_nothing() {
        use std::sync::Arc;
        use std::sync::atomic::Ordering;
        use std::time::Duration;

        use dadb_core::{
            AccessMode, ConnectionConfig, LoginMethod, NetworkTarget, Password, Route, Target,
            TlsMode,
        };

        use crate::fake_driver::FakeDriver;
        use crate::query_state::{CHUNK, EARLIER_TABS, QueryState};
        use crate::session::{RunId, SessionEvent, SessionOptions, connect};

        const RUN: RunId = RunId(1);
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let config = ConnectionConfig {
            target: Target::Network(NetworkTarget {
                host: "localhost".into(),
                port: 5432,
                user: "postgres".into(),
                login: LoginMethod::Password,
                password: Password::new("pw"),
                database: "postgres".into(),
                tls: TlsMode::Prefer,
                route: Route::Direct,
                client_cert: None,
            }),
            access: AccessMode::ReadWrite,
            purpose: dadb_core::ConnectionPurpose::Editor,
            commit: dadb_core::CommitMode::Auto,
        };
        let (session, mut events) = connect(Arc::new(driver), config, SessionOptions::default())
            .await
            .unwrap();
        session
            .handle()
            .execute(RUN, vec!["fake held rows 5000".into()], CHUNK, EARLIER_TABS);
        while !matches!(events.recv().await, Some(SessionEvent::Chunk { .. })) {}
        let mut delegate = ResultTableDelegate::new();
        delegate.session = Some(session.handle());
        delegate.state = QueryState::Streaming {
            run: RUN,
            received: 1_000,
            more: true,
            fetching: false,
            fully_read: false,
        };

        for _ in 0..3 {
            delegate.request_more();
        }
        // 다음 묶음은 붙잡혀 있다. 놓아준 뒤 세션이 줄 서 있던 요청이 있으면 또 받는다.
        state.release.notify_one();
        while !matches!(events.recv().await, Some(SessionEvent::Chunk { .. })) {}
        tokio::time::sleep(Duration::from_millis(100)).await;

        assert!(matches!(
            delegate.state,
            QueryState::Streaming { fetching: true, .. }
        ));
        assert_eq!(state.chunk_requests.load(Ordering::SeqCst), 2);
    }
}
