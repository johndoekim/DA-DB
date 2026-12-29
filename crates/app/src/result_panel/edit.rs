//! 셀 편집 2(#71): 결과 표에서 값을 고치고 행에 지울 표시를 한다.
//!
//! 고칠 수 있는지는 처음 고칠 때 그 연결의 트리 연결로 한 번 판별한다(`LoadTarget::EditTarget`). 결과 패널은 자기
//! 연결을 모르므로 [`EditTargetNeeded`]를 내고, 화면(`MainView`)이 [`EditAccess`]로 답한다. 변경은
//! [`EditBuffer`]에 쌓아 표에 덮어 그린다. 받은 행은 그대로다(수행계획서 3.2).
//!
//! 지금 결과(마지막 문장의 결과 표)만 고친다. 고정 탭과 앞 문장 탭은 고치지 않는다.
//!
//! 저장은 `저장` 단추나 Ctrl+S로 [`EditSaveRequested`]를 내면 화면이 확인 창을 띄우고 세션에 보낸다
//! ([`ResultPanel::begin_save`]). 답([`ResultPanel::save_finished`])이 성공이면 받은 행에 반영한다. 저장하는 동안은
//! 고치지 못한다.
//!
//! 값 패널도 지금 결과의 고를 수 있는 셀을 고친다. 패널의 `적용`은 칸 안 입력란과 같은 길(값 읽기, [`set_in`])로
//! 변경 목록에 넣는다([`ResultPanel::apply_panel`]).

mod fill;

use std::collections::BTreeSet;
use std::sync::Arc;

use dadb_core::{
    ColumnKind, EditTarget, ResultChunk, ResultRows, SqlDialect, Value, edit_kind, edit_text,
    edit_value, tr,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::table::TableSelection;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EntityId, Focusable as _,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, SharedString,
    Styled as _, Subscription, WeakEntity, Window, div,
};

use self::fill::Paste;
use super::{
    AddRow, DuplicateRows, EditCell, MarkRowsDeleted, PanelKey, PanelTarget, PasteCells,
    ResultPanel, ResultTableDelegate, RevertCell, SetCellEmpty, SetCellNull, ShownTab, Tone,
    reveal_cell,
};
use crate::catalog_model::{CatalogModel, CatalogStatus, Inspected};
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::cell_edit::{
    ADD_ROW_LABEL, CELL_EDITOR_MAX_BYTES, DEFAULT_CELL_TEXT, DUPLICATE_ROW_LABEL, EDITOR_LABEL,
    EditBuffer, EditColumns, FoundRow, Mine, NEW_ROW_EDITOR_LABEL, NewCell, NewRowRead,
    PASTE_LABEL, ReadBack, RowConflict, SavedEdits, read_back,
};
use crate::conflict_dialog::{ConflictCell, ConflictRow, ConflictView, Intended, SHOWN_ROWS};
use crate::query_state::{
    EDIT_CATALOG_CLOSED_TEXT, EDIT_CHECKING_TEXT, EDIT_DELETED_ROW_TEXT, EDIT_FETCHING_TEXT,
    EDIT_KEY_CLASH_TEXT, EDIT_LAST_RESULT_TEXT, EDIT_LIMIT_TEXT, EDIT_LONG_TEXT,
    EDIT_MULTILINE_TEXT, EDIT_NOT_TABLE_COLUMN_TEXT, EDIT_PANEL_DROPPED_TEXT,
    EDIT_SAVE_CANCELLING_TEXT, EDIT_SAVE_LOST_TEXT, EDIT_SAVED_ROLLED_BACK_TEXT, EDIT_SAVING_TEXT,
    EDIT_SORTING_TEXT, edit_count_text, edit_target_failed_text, query_error_text, save_text,
    saving_text, settled_text, with_new_row_notes,
};
use crate::session::{
    RunId, SaveError, SaveFailure, SaveJob, SaveOutcome, Saved, SessionHandle, Undo,
};
use crate::shortcuts::{Command, with_key};
use crate::single_line::single_line_input;
use crate::value_panel::{CellEditing, ValuePanel};

/// 묻는 창(#121)에서 키 값 하나에 보이는 글자 수.
const KEY_CHARS: usize = 60;

/// 칸 안 입력란을 감싸는 요소의 키 문맥. Esc·위·아래 키를 입력란보다 먼저 받는다([`super::bind_keys`]).
pub(super) const EDITOR_CONTEXT: &str = "CellEditor";

/// 입력란의 오른쪽 누름 메뉴를 GPUI Kit이 그리는지. Windows·macOS는 OS 메뉴라 포커스가 입력란에 남지만, 그 밖의
/// OS는 그린 메뉴가 포커스를 가져가 편집기가 닫힌다. 그때는 칸 입력란에 메뉴를 띄우지 않는다(빈 메뉴는 뜨지 않는다).
/// 잘라내기·복사·붙여넣기는 키로 한다.
const DRAWN_INPUT_MENU: bool = !cfg!(any(target_os = "macos", target_os = "windows"));
/// 칸 안 입력란에서만 쓰는 단축키의 문맥.
pub(super) const EDITOR_KEYS: &str = "CellEditor > Input";

/// 결과 패널이 고칠 대상을 물어 달라고 한다. 화면이 [`ResultPanel::edit_target_access`]로 답한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditTargetNeeded;

/// 고칠 대상을 물을 곳. 결과 패널은 자기 연결을 모르므로 화면이 정해 준다. 행의 키로 SQL을 만들 때(#164)도 쓴다.
pub enum EditAccess {
    /// 그 연결의 트리 연결.
    Catalog(Entity<CatalogModel>),
    /// 물을 수 없다(읽기 전용, 연결 없음 등). 화면에 보일 까닭이다.
    Refused(&'static str),
}

/// 결과 패널이 변경을 저장해 달라고 한다(`저장` 단추, Ctrl+S). 화면이 확인 창을 띄운다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditSaveRequested;

/// 저장할 것. 화면이 확인 창에 보이고 세션에 보낸다.
#[derive(Debug)]
pub struct SavePlan {
    /// 보낼 것. 문장은 받은 행 차례의 `UPDATE`·`DELETE`, 그 뒤 새 행의 `INSERT`와 다시 읽는 `SELECT`(#104)다. 그 앞에
    /// 바꿀 행의 지금 값을 읽어 견준다(#121).
    pub job: SaveJob,
    /// 견줄 칸 가운데 바뀌었는지 알 수 없는 칸 수(#121).
    pub unseen: usize,
    /// 새 행마다 다시 읽는지(#104).
    pub new_rows: Vec<NewRowRead>,
    /// 변경 건수. 다시 읽는 `SELECT`는 세지 않는다.
    pub count: usize,
    /// 지금 결과가 더 받을 행이 남아 열려 있다. 저장하기 전에 닫는다.
    pub closes_open: bool,
}

/// 칸이 든 행(#104): 받은 행이나 새 행.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowRef {
    /// 받은 행 번호.
    Received(usize),
    /// 새 행 번호(만든 차례).
    New(usize),
}

/// 고칠 칸: 행과 결과 열.
pub(super) type CellRef = (RowRef, usize);

/// 고칠 대상을 알고 나서 할 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum EditIntent {
    Open(CellRef),
    /// 행들과 열들이 만나는 칸을 모두 NULL로 바꾼다.
    Null {
        rows: Vec<RowRef>,
        cols: Vec<usize>,
    },
    /// 새 행의 글자 열 칸을 빈 글로 바꾼다(#124).
    Empty(CellRef),
    /// 받은 행들에 지울 표시를 한다. 모두 이미 표시했으면 푼다.
    Delete(Vec<usize>),
    /// 표 끝에 새 행을 더한다(#104).
    AddRow,
    /// 행들을 복제해 표 끝에 새 행으로 더한다(#157).
    Duplicate(Vec<RowRef>),
    /// 클립보드의 표를 붙여넣는다(#157).
    Paste(Paste),
    /// 판별만 한다(값 패널의 `고치기`). 판별되면 패널이 고칠 수 있게 된다.
    Check,
}

/// 지금 결과를 고칠 수 있는지.
#[derive(Default)]
enum TargetState {
    /// 아직 묻지 않았다. 묻다가 실패한 뒤에도 여기로 돌아와 다음에 다시 묻는다.
    #[default]
    Unknown,
    /// 화면에 물을 곳을 묻는 중이다.
    Asking(EditIntent),
    /// 트리 연결에 물었다. 모델이 사라지거나 트리 연결을 잃으면 까닭을 보이고 [`Self::Unknown`]으로 돌아간다.
    Loading {
        id: LoadId,
        model: WeakEntity<CatalogModel>,
        then: EditIntent,
        _watch: [Subscription; 3],
    },
    Ready {
        target: EditTarget,
        columns: EditColumns,
        dialect: SqlDialect,
    },
    /// 이 결과는 고칠 수 없다. 화면에 보일 까닭이다.
    NotEditable(SharedString),
}

/// 칸 안 입력란.
pub(super) struct CellEditor {
    cell: CellRef,
    input: Entity<InputState>,
    /// 연 때의 글. 그대로 두고 적용하면 변경이 아니다.
    original: SharedString,
    /// 글을 읽을 값 종류([`edit_kind`]).
    kind: ColumnKind,
    /// 적용하지 못한 까닭을 알림 줄에 보였다. 닫히면 지운다.
    failed: bool,
    _events: Subscription,
}

/// 지금 결과의 편집 상태. 새로 실행하거나 연결을 바꾸면([`ResultPanel::reset_edit`]) 처음으로 돌아간다.
#[derive(Default)]
pub(super) struct EditState {
    target: TargetState,
    buffer: EditBuffer,
    editor: Option<CellEditor>,
    /// 보내고 답을 기다리는 저장.
    saving: Option<Saving>,
    /// 받은 뒤 다른 곳에서 바뀐 행이 있어 저장하지 못했다(#121). 그 저장과 바뀐 행이다. 묻는 창이 이것으로 고친다.
    conflict: Option<(RunId, Arc<[RowConflict]>)>,
    /// 여기서 저장해 받은 값 자리에 보낸 값이 든 칸(받은 행, 결과 열). 바뀌었다고 나오면 DB가 다르게 적은 것일 수
    /// 있다(#121).
    saved_cells: BTreeSet<(usize, usize)>,
    /// 저장한 변경이 커밋하지 않은 트랜잭션 안에 있다(수동 커밋, 이미 열린 트랜잭션). 그 트랜잭션이 롤백되면 알린다.
    saved_uncommitted: bool,
}

/// 보내고 답을 기다리는 저장.
struct Saving {
    run: RunId,
    /// 저장을 보낸 세션. 취소를 보낸다.
    handle: SessionHandle,
    /// 보낼 때의 변경. 저장하는 동안 고치지 못하므로 답이 올 때도 같다.
    saved: SavedEdits,
    /// 새 행마다 다시 읽는지(#104).
    new_rows: Vec<NewRowRead>,
    count: usize,
}

/// 편집기를 닫은 뒤 포커스를 어디에 둘지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterClose {
    /// 표에 준다(Enter, Esc, 위·아래). 입력란이 사라지면 창의 포커스가 비어 SQL 에디터로 가기 때문이다.
    FocusTable,
    /// 그대로 둔다(포커스가 이미 다른 곳으로 갔다).
    Keep,
}

/// 우클릭 메뉴의 셀 편집 항목.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellItems {
    /// 셀을 고르지 않았다.
    Hidden,
    /// `고치기`, `NULL로 바꾸기`.
    Unchanged,
    /// 바꾼 셀이라 `이 셀 되돌리기`도 있다.
    Edited,
    /// 고른 범위에 바꾼 셀이 있어 `선택한 셀 되돌리기`도 있다(#157).
    EditedRange,
}

/// 우클릭 메뉴의 지울 표시 항목.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowItems {
    /// 고른 행이 없다.
    Hidden,
    /// `행 복제`(#157)와 `행 지우기`.
    Mark,
    /// 고른 행이 모두 지울 행이라 `지우기 취소`.
    Unmark,
}

/// 우클릭 메뉴의 편집 항목. 지금 결과가 보일 때만 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct EditMenu {
    /// `행 추가`(#104).
    add_row: bool,
    /// `붙여넣기`(#157). 셀이나 행을 골랐을 때만 있다.
    paste: bool,
    cell: CellItems,
    /// `빈 글로 바꾸기`(#124). 새 행의 글자 열 칸을 골랐을 때만 있다.
    empty: bool,
    rows: RowItems,
}

impl EditMenu {
    const NONE: Self = Self {
        add_row: false,
        paste: false,
        cell: CellItems::Hidden,
        empty: false,
        rows: RowItems::Hidden,
    };

    /// 메뉴 끝에 편집 항목을 더한다.
    pub(super) fn add_to(self, menu: PopupMenu) -> PopupMenu {
        let (cell, rows) = (
            self.cell != CellItems::Hidden,
            self.rows != RowItems::Hidden,
        );
        menu.when(self.add_row || cell || rows, PopupMenu::separator)
            .when(self.add_row, |menu| {
                menu.menu(ADD_ROW_LABEL.get(), Box::new(AddRow))
            })
            .when(rows, |menu| {
                menu.menu(DUPLICATE_ROW_LABEL.get(), Box::new(DuplicateRows))
            })
            .when(self.paste, |menu| {
                menu.menu(PASTE_LABEL.get(), Box::new(PasteCells))
            })
            .when(cell, |menu| {
                menu.menu(tr!("편집", "Edit"), Box::new(EditCell))
                    .menu(tr!("NULL로 바꾸기", "Set to NULL"), Box::new(SetCellNull))
            })
            .when(self.empty, |menu| {
                menu.menu(
                    tr!("빈 문자열로 바꾸기", "Set to empty string"),
                    Box::new(SetCellEmpty),
                )
            })
            .when(self.cell == CellItems::Edited, |menu| {
                menu.menu(
                    tr!("이 셀 되돌리기", "Discard change in this cell"),
                    Box::new(RevertCell),
                )
            })
            .when(self.cell == CellItems::EditedRange, |menu| {
                menu.menu(
                    tr!("선택한 셀 되돌리기", "Discard changes in these cells"),
                    Box::new(RevertCell),
                )
            })
            .when(rows, |menu| {
                let label = if self.rows == RowItems::Unmark {
                    tr!("지우기 취소", "Undo delete")
                } else {
                    tr!("행 지우기", "Delete row")
                };
                menu.menu(label, Box::new(MarkRowsDeleted))
            })
    }
}

impl EditState {
    /// 고칠 대상. 아직 모르면 `None`이다.
    pub(super) fn target(&self) -> Option<&EditTarget> {
        match &self.target {
            TargetState::Ready { target, .. } => Some(target),
            TargetState::Unknown
            | TargetState::Asking(_)
            | TargetState::Loading { .. }
            | TargetState::NotEditable(_) => None,
        }
    }

    fn columns(&self) -> Option<&EditColumns> {
        match &self.target {
            TargetState::Ready { columns, .. } => Some(columns),
            TargetState::Unknown
            | TargetState::Asking(_)
            | TargetState::Loading { .. }
            | TargetState::NotEditable(_) => None,
        }
    }

    /// 받은 `row`행 결과 `col`열의 고친 값.
    fn edited(&self, row: usize, col: usize) -> Option<&Value> {
        if self.buffer.is_empty() {
            return None;
        }
        self.buffer.cell(row, col, self.columns()?)
    }
}

impl ResultTableDelegate {
    /// 보이는 `row`행 `col`열에 보일 값: 고친 값이 있으면 그것, 아니면 받은 값.
    pub(super) fn shown_at(&self, row: usize, col: usize) -> Option<&Value> {
        let (row, col) = (self.received_row(row)?, self.layout.at(col)?);
        self.edit
            .edited(row, col)
            .or_else(|| self.rows.cell(row, col))
    }

    /// 보이는 `row`행 `col`열을 고쳤는지.
    pub(super) fn is_edited(&self, row: usize, col: usize) -> bool {
        !self.edit.buffer.is_empty()
            && self
                .cell_key(row, col)
                .is_some_and(|(row, col)| self.edit.edited(row, col).is_some())
    }

    /// 값 패널: 받은 `row`행 결과 `col`열의 고친 값. 셀 하나라 복사한다.
    pub(super) fn edited_value(&self, row: usize, col: usize) -> Option<Value> {
        self.edit.edited(row, col).cloned()
    }

    /// 레코드 보기: 받은 `row`행의 고친 칸들(결과 열, 값).
    pub(super) fn edited_row(&self, row: usize) -> Vec<(usize, Value)> {
        if self.edit.buffer.is_empty() {
            return Vec::new();
        }
        (0..self.rows.columns().len())
            .filter_map(|col| Some((col, self.edit.edited(row, col)?.clone())))
            .collect()
    }

    /// 변경 목록을 바꾼 횟수. 값 패널이 다시 보일지 정한다.
    pub(super) fn edit_revision(&self) -> u64 {
        self.edit.buffer.revision()
    }

    /// 값 패널이 받은 `row`행 결과 `col`열을 고칠 수 있는지. `live`는 이 표가 보이는 지금 결과인지다.
    pub(super) fn cell_editing(&self, live: bool, (row, col): (usize, usize)) -> CellEditing {
        let edit = &self.edit;
        if !live || edit.saving.is_some() {
            return CellEditing::ReadOnly;
        }
        match &edit.target {
            TargetState::Ready { columns, .. }
                if columns.canonical(col).is_some() && !edit.buffer.is_deleted(row) =>
            {
                CellEditing::Editable
            }
            // 판별하는 동안에도 `고치기`를 둔다(다시 눌러도 같은 판별을 기다린다).
            TargetState::Unknown | TargetState::Asking(_) | TargetState::Loading { .. }
                if self
                    .rows
                    .columns()
                    .get(col)
                    .is_some_and(|column| column.origin.is_some()) =>
            {
                CellEditing::CanAsk
            }
            TargetState::Unknown
            | TargetState::Asking(_)
            | TargetState::Loading { .. }
            | TargetState::Ready { .. }
            | TargetState::NotEditable(_) => CellEditing::ReadOnly,
        }
    }

    /// 세션이 다시 읽어 온 행을 새 행에 맞춰 결과 열 차례로 편다(#104). 고칠 대상을 모르면 모두 다시 읽지 못한 것이다.
    fn read_back(&self, new_rows: &[NewRowRead], rows: &[Option<Box<[Value]>>]) -> ReadBack {
        let width = self.rows.columns().len();
        match &self.edit.target {
            TargetState::Ready {
                target,
                columns,
                dialect,
                ..
            } => read_back(
                new_rows,
                rows,
                &target.reread_columns(*dialect),
                columns,
                width,
            ),
            _ => ReadBack {
                values: Vec::new(),
                rows: 0,
                unread: new_rows.len(),
            },
        }
    }

    /// 결과에 테이블 열이 아닌 열(식·집계)이 있는지. 다시 읽은 새 행의 그 칸은 NULL이다(#104).
    fn has_expression_columns(&self) -> bool {
        self.edit.columns().is_some_and(|columns| {
            (0..self.rows.columns().len()).any(|col| columns.canonical(col).is_none())
        })
    }

    /// 이 결과에 편집 항목(행 추가 포함)을 둘지: 테이블 열에서 온 열이 있고, 고칠 수 없다고 판별하지 않았다.
    fn can_add_rows(&self) -> bool {
        self.rows
            .columns()
            .iter()
            .any(|column| column.origin.is_some())
            && !matches!(self.edit.target, TargetState::NotEditable(_))
    }

    /// 새 행(#104) 수.
    pub(super) fn new_rows(&self) -> usize {
        self.edit.buffer.new_rows()
    }

    /// 보이는 `row`행이 새 행(#104)이면 그 번호. 새 행은 보이는 받은 행 뒤다. 받은 행이면 뺄셈 하나다.
    pub(super) fn new_row_at(&self, row: usize) -> Option<usize> {
        row.checked_sub(self.visible_rows())
            .filter(|&ix| ix < self.edit.buffer.new_rows())
    }

    /// 보이는 `row`행 `col`열 칸의 행과 결과 열. 표 밖이면 `None`.
    pub(super) fn cell_ref(&self, row: usize, col: usize) -> Option<CellRef> {
        if let Some((row, col)) = self.cell_key(row, col) {
            return Some((RowRef::Received(row), col));
        }
        Some((RowRef::New(self.new_row_at(row)?), self.layout.at(col)?))
    }

    /// 보이는 고른 것의 새 행들(#104). 범위가 있으면 그 행들, 셀이나 행을 골랐으면 그 행.
    fn selected_new_rows(&self, selection: TableSelection) -> Vec<usize> {
        match selection {
            TableSelection::Cell(..) if let Some(range) = self.range.range() => range
                .rows()
                .filter_map(|row| self.new_row_at(row))
                .collect(),
            TableSelection::Cell(row, _) | TableSelection::Row(row) => {
                self.new_row_at(row).into_iter().collect()
            }
            TableSelection::Column(_) | TableSelection::None => Vec::new(),
        }
    }

    /// 새 행 `ix`의 결과 `col`열 칸. 고칠 수 없는 열이면 `None`.
    pub(super) fn new_cell(&self, ix: usize, col: usize) -> Option<NewCell<'_>> {
        self.edit.buffer.new_cell(ix, col, self.edit.columns()?)
    }

    /// `cell`을 메뉴에서 빈 글로 바꿀 수 있는지(#124): 새 행의, 고칠 수 있는 글자 열 칸이다. 받은 행은 입력란을 비우면
    /// 빈 글이 되어 메뉴가 필요 없다.
    fn takes_empty_text(&self, (row, col): CellRef) -> bool {
        let RowRef::New(ix) = row else {
            return false;
        };
        let text = self
            .rows
            .columns()
            .get(col)
            .is_some_and(|info| info.kind == ColumnKind::Text);
        text && self.new_cell(ix, col).is_some()
    }

    /// 새 행 `ix`의 보이는 `col_ix`열 칸의 글과 흐리게 그릴지. 준 값은 받은 값처럼, 주지 않은 칸은 `기본값`,
    /// 고칠 수 없는 열은 빈 칸이다.
    pub(super) fn new_cell_text(&self, ix: usize, col_ix: usize) -> (String, bool) {
        let cell = self
            .layout
            .at(col_ix)
            .and_then(|col| self.new_cell(ix, col));
        match cell {
            Some(NewCell::Given(value)) => (
                value.display_with(self.char_limit(col_ix), &self.zone, self.format),
                matches!(value, Value::Null),
            ),
            Some(NewCell::Default) => (DEFAULT_CELL_TEXT.get().to_owned(), true),
            None => (String::new(), false),
        }
    }

    /// `run`번 저장에서 다른 곳에서 바뀐 행들을 묻는 창에 보일 글로 바꾼다(#121).
    fn conflict_view(&self, run: RunId) -> Option<ConflictView> {
        let (_, conflicts) = self
            .edit
            .conflict
            .as_ref()
            .filter(|(asked, _)| *asked == run)?;
        let TargetState::Ready { target, .. } = &self.edit.target else {
            return None;
        };
        let rows = conflicts
            .iter()
            .take(SHOWN_ROWS)
            .filter_map(|conflict| self.conflict_row(conflict, target))
            .collect();
        let missing = conflicts
            .iter()
            .filter(|conflict| conflict.found == FoundRow::Missing)
            .count();
        Some(ConflictView {
            rows,
            more: conflicts.len().saturating_sub(SHOWN_ROWS),
            missing,
            overwritable: missing < conflicts.len(),
            saved_before: conflicts.iter().any(|conflict| match &conflict.found {
                FoundRow::Missing => false,
                FoundRow::Changed(cells) => cells
                    .iter()
                    .any(|(col, _)| self.edit.saved_cells.contains(&(conflict.row, *col))),
            }),
        })
    }

    fn conflict_row(&self, conflict: &RowConflict, target: &EditTarget) -> Option<ConflictRow> {
        let received = self.rows.row(conflict.row)?;
        let name = |col: usize| self.rows.columns().get(col).map(|info| &*info.name);
        let key = target
            .key()
            .iter()
            .filter_map(|&col| {
                let value = received
                    .get(col)?
                    .display_with(KEY_CHARS, &self.zone, self.format);
                Some(format!("{} = {value}", name(col)?))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let cells = match &conflict.found {
            FoundRow::Missing => Vec::new(),
            FoundRow::Changed(cells) => cells
                .iter()
                .filter_map(|(col, current)| {
                    let mine = if self.edit.buffer.is_deleted(conflict.row) {
                        Intended::Delete
                    } else {
                        Intended::Set(self.edit.edited(conflict.row, *col)?)
                    };
                    let was = received.get(*col)?;
                    Some(ConflictCell::new(
                        name(*col)?,
                        was,
                        current,
                        mine,
                        &self.zone,
                    ))
                })
                .collect(),
        };
        Some(ConflictRow {
            key: key.into(),
            cells,
        })
    }

    /// 보이는 `row`행이 지울 행인지.
    pub(super) fn is_marked_deleted(&self, row: usize) -> bool {
        !self.edit.buffer.is_empty()
            && self
                .received_row(row)
                .is_some_and(|row| self.edit.buffer.is_deleted(row))
    }

    /// 보이는 `row`행 `col`열에 열린 편집기를 그린다. 그 칸이 아니면 `None`.
    pub(super) fn render_editor(&self, row: usize, col: usize) -> Option<AnyElement> {
        let editor = self.edit.editor.as_ref()?;
        if self.cell_ref(row, col) != Some(editor.cell) {
            return None;
        }
        let label = match editor.cell.0 {
            RowRef::Received(_) => EDITOR_LABEL.get(),
            RowRef::New(_) => NEW_ROW_EDITOR_LABEL.get(),
        };
        // 입력란 안의 오른쪽 누름이 칸(GPUI Kit)에 닿으면 표 메뉴가 열려 포커스를 가져가고 편집기가 닫힌다.
        // 누름을 여기서 멈춘다. 왼쪽 누름은 같은 칸을 다시 고를 뿐이라(행 머리가 있어 행으로 넓히지 않는다) 둔다.
        Some(
            div()
                .key_context(EDITOR_CONTEXT)
                .size_full()
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    single_line_input(&editor.input)
                        .xsmall()
                        .aria_label(label)
                        .when(DRAWN_INPUT_MENU, |input| {
                            input.context_menu(|menu, _, _| menu)
                        }),
                )
                .into_any_element(),
        )
    }

    /// 열·범위 복사가 덮어 쓸 변경. 변경이 없으면 `None`(복사하지 않는다).
    pub(super) fn edit_overlay(&self) -> Option<(EditBuffer, EditColumns)> {
        let received = self.edit.buffer.received_only();
        if received.is_empty() {
            return None;
        }
        Some((received, self.edit.columns()?.clone()))
    }

    /// 보이는 고른 것의 받은 행들: 범위가 있으면 그 행들, 셀이나 행을 골랐으면 그 행. 열을 골랐으면 없다.
    fn selected_rows(&self, selection: TableSelection) -> Vec<usize> {
        match selection {
            TableSelection::Cell(..) if let Some(range) = self.range.range() => range
                .rows()
                .filter_map(|row| self.received_row(row))
                .collect(),
            TableSelection::Cell(row, _) | TableSelection::Row(row) => {
                self.received_row(row).into_iter().collect()
            }
            TableSelection::Column(_) | TableSelection::None => Vec::new(),
        }
    }
}

/// 받은 행에 `edits`를 덮은 값(열·범위 복사).
pub(super) fn overlaid(
    edits: Option<&(EditBuffer, EditColumns)>,
    row: usize,
    col: usize,
) -> Option<&Value> {
    let (buffer, columns) = edits?;
    buffer.cell(row, col, columns)
}

/// 저장 알림의 무게(#146). 사용자가 취소해 말끔히 되돌린 저장은 문제가 아니다.
fn save_tone(result: &Result<Saved, Box<SaveError>>) -> Tone {
    match result {
        Ok(_) => Tone::Plain,
        Err(error) => match (&error.failure, &error.undo) {
            (SaveFailure::Cancelled, Undo::Nothing | Undo::RolledBack | Undo::ToSavepoint) => {
                Tone::Plain
            }
            _ => Tone::Problem,
        },
    }
}

impl ResultPanel {
    /// 보이는 탭이 지금 결과인지. 아니면 알림을 남긴다.
    fn editing_live(&mut self, cx: &mut Context<Self>) -> bool {
        if self.shown == ShownTab::Live {
            return true;
        }
        self.set_problem(EDIT_LAST_RESULT_TEXT.get(), cx);
        false
    }

    /// 표의 칸을 두 번 눌렀다. 지금 결과의 표면 그 칸을 고치기 시작한다.
    pub(super) fn double_clicked(
        &mut self,
        table: EntityId,
        (row, col): (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if table != self.live.entity_id() {
            self.set_problem(EDIT_LAST_RESULT_TEXT.get(), cx);
            return;
        }
        let Some(cell) = self.live.read(cx).delegate().cell_ref(row, col) else {
            return;
        };
        self.begin_edit(EditIntent::Open(cell), window, cx);
    }

    /// 표에서 셀을 골랐다. 편집 중인 다른 칸이 있으면 적용한다.
    pub(super) fn cell_selected(
        &mut self,
        table: EntityId,
        (row, col): (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if table != self.live.entity_id() {
            return;
        }
        let other = {
            let delegate = self.live.read(cx).delegate();
            delegate
                .edit
                .editor
                .as_ref()
                .is_some_and(|editor| delegate.cell_ref(row, col) != Some(editor.cell))
        };
        if other {
            self.apply_editor(AfterClose::FocusTable, window, cx);
        }
    }

    /// 고른 셀을 고친다(F2, 메뉴 `고치기`).
    pub(super) fn edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cell) = self.selected_cell(cx) {
            self.begin_edit(EditIntent::Open(cell), window, cx);
        }
    }

    /// 새 행의 고른 글자 열 칸을 빈 글로 바꾼다(메뉴, #124). 다른 칸이면 아무 일도 하지 않는다.
    pub(super) fn empty_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cell) = self.selected_cell(cx)
            && self.live.read(cx).delegate().takes_empty_text(cell)
        {
            self.begin_edit(EditIntent::Empty(cell), window, cx);
        }
    }

    /// 고른 행(범위가 걸친 행)에 지울 표시를 하거나, 모두 지울 행이면 푼다(Delete, 메뉴). 고른 새 행(#104)은 바로
    /// 뺀다.
    pub(super) fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_live(cx) || self.refuse_while_saving(cx) {
            return;
        }
        let (rows, new_rows) = {
            let table = self.live.read(cx);
            let selection = table.selection();
            let delegate = table.delegate();
            (
                delegate.selected_rows(selection),
                delegate.selected_new_rows(selection),
            )
        };
        if !new_rows.is_empty() {
            self.remove_new_rows(&new_rows, window, cx);
        }
        if !rows.is_empty() {
            self.begin_edit(EditIntent::Delete(rows), window, cx);
        }
    }

    /// 새 행들을 뺀다(#104). 새 행에 열린 편집기는 닫는다(뒤 새 행의 번호가 당겨진다). 고른 것은 푼다.
    fn remove_new_rows(&mut self, rows: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let on_new = self
            .live
            .read(cx)
            .delegate()
            .edit
            .editor
            .as_ref()
            .is_some_and(|editor| matches!(editor.cell.0, RowRef::New(_)));
        if on_new {
            self.close_editor(AfterClose::FocusTable, window, cx);
        }
        self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.edit.buffer.remove_new(rows.iter().copied());
            delegate.range.clear();
            table.clear_selection(cx);
            table.refresh(cx);
        });
        cx.notify();
    }

    /// 표 끝에 새 행을 더한다(`행 추가` 단추·메뉴, Alt+Insert, #104).
    pub(super) fn add_row_requested(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_live(cx) {
            self.begin_edit(EditIntent::AddRow, window, cx);
        }
    }

    /// 새 행을 더하고 그 행의 첫 고칠 수 있는 칸을 골라 편집기를 연다. 열린 편집기는 먼저 적용한다. 요청해 둔 묶음이
    /// 아직 오지 않았으면 더하지 않는다(그 묶음이 새 행 앞에 붙어 고른 칸이 받은 행을 가리킨다).
    fn add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.live.read(cx).delegate().state.chunk_pending() {
            self.set_notice(EDIT_FETCHING_TEXT.get(), cx);
            return;
        }
        let editing = self.live.read(cx).delegate().edit.editor.is_some();
        if editing && !self.apply_editor(AfterClose::Keep, window, cx) {
            return;
        }
        let added = self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            let columns = delegate.edit.columns()?;
            let first = delegate
                .layout
                .shown()
                .iter()
                .position(|&col| columns.canonical(col).is_some());
            let ix = delegate.edit.buffer.add_row()?;
            let row = delegate.visible_rows() + ix;
            table.refresh(cx);
            cx.notify();
            Some((ix, row, first))
        });
        let Some((ix, row, first)) = added else {
            self.set_problem(EDIT_LIMIT_TEXT.get(), cx);
            return;
        };
        let Some(col_ix) = first else {
            self.live
                .update(cx, |table, cx| table.scroll_to_row(row, cx));
            return;
        };
        let col = self.live.read(cx).delegate().layout.shown()[col_ix];
        self.live
            .update(cx, |table, cx| reveal_cell(table, row, col_ix, cx));
        self.open_editor((RowRef::New(ix), col), window, cx);
    }

    /// 고른 셀(범위면 그 셀들)의 변경을 되돌린다(메뉴).
    pub(super) fn revert_selected(&mut self, cx: &mut Context<Self>) {
        if self.refuse_while_saving(cx) {
            return;
        }
        if !self.editing_live(cx) {
            return;
        }
        self.live.update(cx, |table, cx| {
            let changed: Vec<CellRef> = table.delegate().changed_cells(table.selection()).collect();
            let edit = &mut table.delegate_mut().edit;
            if let TargetState::Ready { columns, .. } = &edit.target {
                for (row, col) in changed {
                    match row {
                        RowRef::Received(row) => edit.buffer.revert_cell(row, col, columns),
                        RowRef::New(ix) => edit.buffer.revert_new(ix, col, columns),
                    }
                }
                cx.notify();
            }
        });
        cx.notify();
    }

    /// 변경을 모두 되돌린다(변경 줄의 `되돌리기`).
    pub(super) fn revert_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_while_saving(cx) {
            return;
        }
        let had_editor = self.close_editor(AfterClose::Keep, window, cx);
        self.live.update(cx, |table, cx| {
            table.delegate_mut().edit.buffer.clear();
            cx.notify();
        });
        if had_editor {
            self.focus_live(window, cx);
        }
        cx.notify();
    }

    /// 고른 셀의 행·결과 열. 지금 결과가 아니면 알림을 남기고 `None`.
    fn selected_cell(&mut self, cx: &mut Context<Self>) -> Option<CellRef> {
        if !self.editing_live(cx) {
            return None;
        }
        let table = self.live.read(cx);
        match table.selection() {
            TableSelection::Cell(row, col) => table.delegate().cell_ref(row, col),
            TableSelection::Row(_) | TableSelection::Column(_) | TableSelection::None => None,
        }
    }

    /// 고칠 대상을 알면 `intent`를 하고, 모르면 묻는다.
    fn begin_edit(&mut self, intent: EditIntent, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_while_saving(cx) {
            return;
        }
        let mut ask = false;
        let mut notice = None;
        self.live.update(cx, |table, _| {
            let target = &mut table.delegate_mut().edit.target;
            match target {
                TargetState::Ready { .. } => {}
                TargetState::NotEditable(text) => notice = Some(text.clone()),
                TargetState::Unknown => {
                    *target = TargetState::Asking(intent.clone());
                    ask = true;
                }
                TargetState::Asking(then) | TargetState::Loading { then, .. } => {
                    *then = intent.clone();
                }
            }
        });
        if let Some(text) = notice {
            self.set_problem(text, cx);
        } else if ask {
            self.set_notice(EDIT_CHECKING_TEXT.get(), cx);
            cx.emit(EditTargetNeeded);
        } else if self.edit_ready(cx) {
            self.perform(intent, window, cx);
        }
    }

    fn edit_ready(&self, cx: &App) -> bool {
        matches!(
            self.live.read(cx).delegate().edit.target,
            TargetState::Ready { .. }
        )
    }

    /// 화면이 고칠 대상을 물을 곳을 알려 왔다([`EditTargetNeeded`]의 답). 그새 결과가 바뀌었으면 버린다.
    pub fn edit_target_access(
        &mut self,
        access: EditAccess,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asking = self.live.update(cx, |table, _| {
            let target = &mut table.delegate_mut().edit.target;
            match std::mem::take(target) {
                TargetState::Asking(then) => Some(then),
                other => {
                    *target = other;
                    None
                }
            }
        });
        let Some(then) = asking else {
            return;
        };
        let model = match access {
            EditAccess::Refused(text) => {
                self.set_problem(text, cx);
                return;
            }
            EditAccess::Catalog(model) => model,
        };
        let Some(statement) = self
            .result_base
            .as_ref()
            .map(|base| base.run.statement.as_str())
        else {
            self.set_problem(
                edit_target_failed_text(tr!(
                    "결과를 낸 문장이 없습니다",
                    "There is no statement for this result"
                )),
                cx,
            );
            return;
        };
        let load = LoadTarget::EditTarget {
            statement: statement.into(),
            columns: Arc::clone(self.live.read(cx).delegate().rows.shared_columns()),
            dialect: model.read(cx).dialect(),
        };
        let Some(id) = model.update(cx, |model, cx| model.inspect(load, cx)) else {
            let text = catalog_failure(model.read(cx).status()).map_or_else(
                || EDIT_CATALOG_CLOSED_TEXT.get().to_owned(),
                edit_target_failed_text,
            );
            self.set_problem(text, cx);
            return;
        };
        let watch = [
            cx.subscribe_in(
                &model,
                window,
                |panel, model, event: &Inspected, window, cx| {
                    panel.edit_target_arrived(model, event.0, window, cx);
                },
            ),
            cx.observe(&model, |panel, model, cx| {
                if let Some(message) = catalog_failure(model.read(cx).status()) {
                    let text = edit_target_failed_text(message);
                    panel.edit_target_failed(text, cx);
                }
            }),
            // 연결을 끊거나 지우면 모델이 사라진다. 기다리던 답은 오지 않는다.
            cx.observe_release(&model, |panel, _, cx| {
                panel.edit_target_failed(EDIT_CATALOG_CLOSED_TEXT.get(), cx);
            }),
        ];
        let model = model.downgrade();
        self.live.update(cx, |table, _| {
            table.delegate_mut().edit.target = TargetState::Loading {
                id,
                model,
                then,
                _watch: watch,
            };
        });
    }

    /// 트리 연결의 답이 왔다.
    fn edit_target_arrived(
        &mut self,
        model: &Entity<CatalogModel>,
        id: LoadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waiting = matches!(
            self.live.read(cx).delegate().edit.target,
            TargetState::Loading { id: waiting, .. } if waiting == id
        );
        if !waiting {
            return;
        }
        let Some(result) = model.update(cx, |model, _| model.take_inspected(id)) else {
            return;
        };
        let dialect = model.read(cx).dialect();
        let then = self.live.update(cx, |table, _| {
            match std::mem::take(&mut table.delegate_mut().edit.target) {
                TargetState::Loading { then, .. } => Some(then),
                TargetState::Unknown
                | TargetState::Asking(_)
                | TargetState::Ready { .. }
                | TargetState::NotEditable(_) => None,
            }
        });
        let Some(then) = then else {
            return;
        };
        match result {
            Ok(Loaded::EditTarget(Ok(target))) => {
                let columns = EditColumns::new(&target, dialect);
                self.live.update(cx, |table, _| {
                    table.delegate_mut().edit.target = TargetState::Ready {
                        target,
                        columns,
                        dialect,
                    };
                });
                if self
                    .notice
                    .as_ref()
                    .is_some_and(|notice| notice.text == EDIT_CHECKING_TEXT.get())
                {
                    self.notice = None;
                }
                self.perform(then, window, cx);
            }
            Ok(Loaded::EditTarget(Err(not))) => {
                let text: SharedString = not.to_string().into();
                self.live.update(cx, |table, _| {
                    table.delegate_mut().edit.target = TargetState::NotEditable(text.clone());
                });
                self.set_problem(text, cx);
            }
            Ok(_) => self.set_problem(
                edit_target_failed_text(tr!(
                    "다른 답이 왔습니다",
                    "An unexpected response arrived"
                )),
                cx,
            ),
            Err(error) => self.set_problem(edit_target_failed_text(&query_error_text(&error)), cx),
        }
    }

    /// 판별을 기다리던 중 트리 연결을 잃었다. 까닭을 보이고 다음에 다시 묻는다.
    fn edit_target_failed(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let waiting = self.live.update(cx, |table, _| {
            let target = &mut table.delegate_mut().edit.target;
            match std::mem::take(target) {
                TargetState::Loading { id, model, .. } => Some((id, model)),
                other => {
                    *target = other;
                    None
                }
            }
        });
        let Some((id, model)) = waiting else {
            return;
        };
        if let Some(model) = model.upgrade() {
            model.update(cx, |model, _| model.withdraw_inspect(id));
        }
        self.set_problem(text, cx);
    }

    /// 지금 결과의 편집을 처음으로 돌린다(새 실행, 연결 바꿈). 판별 중이면 그 요청을 거둔다.
    pub(super) fn reset_edit(&mut self, cx: &mut Context<Self>) {
        let old = self.live.update(cx, |table, _| {
            std::mem::take(&mut table.delegate_mut().edit)
        });
        // 결과가 바뀌면 기다리던 저장은 반영할 곳이 없다. 취소를 보내 세션이 되돌리게 한다.
        if let Some(saving) = &old.saving {
            saving.handle.cancel(saving.run);
        }
        if let TargetState::Loading { id, model, .. } = old.target
            && let Some(model) = model.upgrade()
        {
            model.update(cx, |model, _| model.withdraw_inspect(id));
        }
    }

    /// 고칠 대상을 아는 결과에 `intent`를 한다.
    fn perform(&mut self, intent: EditIntent, window: &mut Window, cx: &mut Context<Self>) {
        match intent {
            EditIntent::Open(cell) => self.open_editor(cell, window, cx),
            EditIntent::Null { rows, cols } => self.set_null(&rows, &cols, window, cx),
            EditIntent::Empty(cell) => {
                if self.close_editor_on(cell, window, cx) {
                    self.set_cell(cell, Value::Text(String::new().into()), cx);
                }
            }
            EditIntent::Delete(rows) => self.mark_rows(&rows, window, cx),
            EditIntent::AddRow => self.add_row(window, cx),
            EditIntent::Duplicate(rows) => self.duplicate_rows(&rows, window, cx),
            EditIntent::Paste(paste) => self.paste(&paste, window, cx),
            EditIntent::Check => {}
        }
    }

    /// 값 패널의 `고치기`: 고른 셀의 고칠 대상을 판별한다.
    pub(super) fn panel_begin_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.selected_cell(cx), Some((RowRef::Received(_), _))) {
            self.begin_edit(EditIntent::Check, window, cx);
        }
    }

    /// 값 패널에서 적용하지 않은 글을 그 셀 값으로 적용한다(패널의 `적용`, 저장 전). 적용할 글이 없으면 `true`.
    /// 읽지 못하면 까닭을 알리고 `false`(글은 패널에 남는다). 같은 칸에 열린 입력란은 닫고, 다른 칸의 입력란은
    /// 먼저 적용한다.
    pub(super) fn apply_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(panel) = self.value_panel.clone() else {
            return true;
        };
        if !panel.read(cx).is_dirty() {
            return true;
        }
        if let Some(text) = panel.read(cx).unapplied(cx) {
            let generation = self.live.read(cx).delegate().rows_generation;
            let cell = match self.panel_cell {
                Some(PanelKey {
                    table,
                    generation: shown,
                    target: PanelTarget::Cell { row, col },
                    editing: CellEditing::Editable,
                    ..
                }) if table == self.live.entity_id() && shown == generation => (row, col),
                // 고칠 수 있는 셀이 바뀌면 패널이 글을 버리므로 여기 오지 않는다.
                _ => {
                    panel.update(cx, ValuePanel::revert);
                    self.set_notice(EDIT_PANEL_DROPPED_TEXT.get(), cx);
                    return true;
                }
            };
            if self.refuse_while_saving(cx)
                || !self.close_editor_on((RowRef::Received(cell.0), cell.1), window, cx)
            {
                return false;
            }
            let refused = self.live.update(cx, |table, cx| {
                let refused = read_into(table.delegate_mut(), cell, &text);
                cx.notify();
                refused
            });
            if let Some(text) = refused {
                self.set_problem(text, cx);
                return false;
            }
        }
        panel.update(cx, ValuePanel::applied);
        cx.notify();
        true
    }

    /// 값 패널에 적용하지 않은 글이 있는지.
    fn panel_dirty(&self, cx: &App) -> bool {
        self.value_panel
            .as_ref()
            .is_some_and(|panel| panel.read(cx).is_dirty())
    }

    /// `cell`에 편집기가 열려 있으면 닫는다. 다른 칸에 열려 있으면 적용한다. 적용하지 못하면 `false`.
    fn close_editor_on(
        &mut self,
        cell: CellRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let open = self
            .live
            .read(cx)
            .delegate()
            .edit
            .editor
            .as_ref()
            .map(|editor| editor.cell);
        match open {
            None => true,
            Some(open) if open == cell => {
                self.close_editor(AfterClose::FocusTable, window, cx);
                true
            }
            Some(_) => self.apply_editor(AfterClose::FocusTable, window, cx),
        }
    }

    /// `cell`의 값을 바꾼다. 고칠 수 없는 열, 지울 행, 건수 한도면 알림만 남긴다.
    fn set_cell(&mut self, cell: CellRef, value: Value, cx: &mut Context<Self>) {
        let refused = self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            let refused = set_in(delegate, cell, value);
            cx.notify();
            refused
        });
        if let Some(text) = refused {
            self.set_problem(text, cx);
        }
        cx.notify();
    }

    /// 받은 행들에 지울 표시를 하거나(모두 지울 행이면) 푼다. 편집 중인 칸이 그 행에 있으면 편집을 그만둔다.
    fn mark_rows(&mut self, rows: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let editing_row = self
            .live
            .read(cx)
            .delegate()
            .edit
            .editor
            .as_ref()
            .map(|editor| editor.cell.0);
        if editing_row
            .is_some_and(|row| matches!(row, RowRef::Received(row) if rows.contains(&row)))
        {
            self.close_editor(AfterClose::FocusTable, window, cx);
        }
        let refused = self.live.update(cx, |table, cx| {
            let buffer = &mut table.delegate_mut().edit.buffer;
            if rows.iter().all(|&row| buffer.is_deleted(row)) {
                buffer.unmark_deleted(rows.iter().copied());
            } else if buffer.fits(rows.iter().copied()) {
                buffer.mark_deleted(rows.iter().copied());
            } else {
                return true;
            }
            cx.notify();
            false
        });
        if refused {
            self.set_problem(EDIT_LIMIT_TEXT.get(), cx);
        }
        cx.notify();
    }

    /// `cell`에 편집기를 연다. 다른 칸에 열려 있으면 먼저 적용한다.
    fn open_editor(&mut self, cell: CellRef, window: &mut Window, cx: &mut Context<Self>) {
        let open = self
            .live
            .read(cx)
            .delegate()
            .edit
            .editor
            .as_ref()
            .map(|editor| (editor.cell, editor.input.clone()));
        match open {
            Some((open, input)) if open == cell => {
                input.update(cx, |input, cx| input.focus(window, cx));
                return;
            }
            Some(_) if !self.apply_editor(AfterClose::Keep, window, cx) => return,
            Some(_) | None => {}
        }
        let opened = {
            let delegate = self.live.read(cx).delegate();
            editor_text(delegate, cell)
        };
        let (text, kind, placeholder) = match opened {
            Ok(opened) => opened,
            Err(text) => {
                self.set_problem(text, cx);
                return;
            }
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(text)
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |panel, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    panel.apply_editor(AfterClose::FocusTable, window, cx);
                }
                InputEvent::Blur => panel.editor_blurred(input, window, cx),
                InputEvent::Change | InputEvent::Focus => {}
            },
        );
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let original = input.read(cx).value();
        self.live.update(cx, |table, cx| {
            table.delegate_mut().edit.editor = Some(CellEditor {
                cell,
                input,
                original,
                kind,
                failed: false,
                _events: events,
            });
            cx.notify();
        });
        cx.notify();
    }

    /// 편집기의 글을 값으로 읽어 적용하고 닫는다. 연 때의 글 그대로면 변경 없이 닫는다. 읽지 못하면 편집기를 두고
    /// 까닭을 알림 줄에 보인 뒤 `false`.
    fn apply_editor(
        &mut self,
        after: AfterClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let refused = self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            let Some(editor) = &delegate.edit.editor else {
                return None;
            };
            let (cell, kind) = (editor.cell, editor.kind);
            let text = editor.input.read(cx).value();
            if text == editor.original {
                return None;
            }
            let TargetState::Ready { dialect, .. } = &delegate.edit.target else {
                return None;
            };
            let refused = match edit_value(&text, kind, *dialect) {
                Ok(value) => set_in(delegate, cell, value),
                Err(error) => Some(SharedString::from(error.to_string())),
            };
            if refused.is_some()
                && let Some(editor) = &mut delegate.edit.editor
            {
                editor.failed = true;
            }
            cx.notify();
            refused
        });
        if let Some(text) = refused {
            self.set_problem(text, cx);
            return false;
        }
        self.close_editor(after, window, cx);
        true
    }

    /// 칸 편집기가 열려 있으면 적용하고 닫은 뒤 표에 포커스를 준다. 값을 읽지 못해 닫지 못하면 `false`.
    pub(super) fn finish_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let editing = self.live.read(cx).delegate().edit.editor.is_some();
        !editing || self.apply_editor(AfterClose::FocusTable, window, cx)
    }

    /// 편집기를 적용하지 않고 닫는다. 열려 있었으면 `true`.
    fn close_editor(
        &mut self,
        after: AfterClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let closed = self.live.update(cx, |table, cx| {
            let editor = table.delegate_mut().edit.editor.take();
            cx.notify();
            editor
        });
        let Some(editor) = closed else {
            return false;
        };
        if editor.failed {
            self.notice = None;
        }
        if after == AfterClose::FocusTable {
            self.focus_live(window, cx);
        }
        cx.notify();
        true
    }

    /// 편집기를 닫고 표에 포커스를 준다(Esc).
    pub(super) fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_editor(AfterClose::FocusTable, window, cx);
    }

    /// 편집 중 위·아래 키: 적용하고 한 행 위·아래 셀을 고른다.
    pub(super) fn apply_and_step(
        &mut self,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self.live.read(cx).selection();
        if !self.apply_editor(AfterClose::FocusTable, window, cx) {
            return;
        }
        let TableSelection::Cell(row, col) = selection else {
            return;
        };
        let rows = {
            let delegate = self.live.read(cx).delegate();
            delegate.visible_rows() + delegate.edit.buffer.new_rows()
        };
        let next = if down {
            (row + 1 < rows).then_some(row + 1)
        } else {
            row.checked_sub(1)
        };
        if let Some(next) = next {
            self.live
                .update(cx, |table, cx| reveal_cell(table, next, col, cx));
        }
    }

    /// 입력란이 포커스를 잃었다(다른 곳을 누름, 칸이 화면 밖으로 나감). 적용하고, 포커스가 비었으면 표에 준다.
    fn editor_blurred(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = self
            .live
            .read(cx)
            .delegate()
            .edit
            .editor
            .as_ref()
            .is_some_and(|editor| editor.input == *input);
        if !same || input.focus_handle(cx).is_focused(window) {
            return;
        }
        if self.apply_editor(AfterClose::Keep, window, cx) && window.focused(cx).is_none() {
            self.focus_live(window, cx);
        }
    }

    fn focus_live(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.live.read(cx).focus_handle(cx).focus(window, cx);
    }

    /// 우클릭 메뉴의 편집 항목. 지금 결과가 보일 때만 있다.
    pub(super) fn edit_menu(&self, cx: &App) -> EditMenu {
        if self.shown != ShownTab::Live {
            return EditMenu::NONE;
        }
        let table = self.live.read(cx);
        let delegate = table.delegate();
        // 테이블 열에서 온 열이 하나도 없거나 이미 고칠 수 없다고 판별했으면 편집 항목을 두지 않는다.
        if !delegate.can_add_rows() {
            return EditMenu::NONE;
        }
        let selection = table.selection();
        let rows = delegate.selected_rows(selection);
        let new_rows = delegate.selected_new_rows(selection);
        let cell = match selection {
            TableSelection::Cell(..) => {
                let changed = delegate.changed_cells(selection).next().is_some();
                match (changed, delegate.range.range()) {
                    (true, Some(_)) => CellItems::EditedRange,
                    (true, None) => CellItems::Edited,
                    (false, _) => CellItems::Unchanged,
                }
            }
            TableSelection::Row(_) | TableSelection::Column(_) | TableSelection::None => {
                CellItems::Hidden
            }
        };
        let empty = match selection {
            TableSelection::Cell(row, col) => delegate
                .cell_ref(row, col)
                .is_some_and(|cell| delegate.takes_empty_text(cell)),
            TableSelection::Row(_) | TableSelection::Column(_) | TableSelection::None => false,
        };
        let rows = if rows.is_empty() && new_rows.is_empty() {
            RowItems::Hidden
        } else if new_rows.is_empty()
            && rows.iter().all(|&row| delegate.edit.buffer.is_deleted(row))
        {
            RowItems::Unmark
        } else {
            RowItems::Mark
        };
        EditMenu {
            add_row: true,
            paste: matches!(selection, TableSelection::Cell(..) | TableSelection::Row(_)),
            cell,
            empty,
            rows,
        }
    }

    /// `행 추가` 단추를 둘지(#104): 지금 결과가 보이고, 테이블 열에서 온 열이 있고, 고칠 수 없다고 판별하지 않았고,
    /// 저장하는 중이 아니다.
    pub(super) fn can_add_row(&self, cx: &App) -> bool {
        self.shown == ShownTab::Live && {
            let delegate = self.live.read(cx).delegate();
            delegate.can_add_rows() && delegate.edit.saving.is_none()
        }
    }

    /// 상태 줄의 변경 줄: 저장하지 않은 변경 건수와 `저장`·`되돌리기`. 저장하는 동안은 `취소`다. 변경이 없으면 `None`.
    pub(super) fn edit_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let edits = self.edit_count(cx);
        let saving = self.saving_run(cx).is_some();
        (edits > 0).then(|| {
            let bar = h_flex()
                .gap_3()
                .items_center()
                .child(Label::new(edit_count_text(edits)).id("edit-count"));
            if saving {
                return bar.child(
                    Button::new("edit-save-cancel")
                        .label(tr!("취소", "Cancel"))
                        .tooltip(tr!(
                            "저장을 멈추고 되돌립니다",
                            "Stops saving and undoes it"
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_save(cx))),
                );
            }
            bar.child(
                Button::new("edit-save")
                    .primary()
                    .label(tr!("저장", "Save"))
                    .tooltip(with_key(
                        tr!(
                            "실행할 SQL을 먼저 보여 주고 변경을 DB에 저장합니다",
                            "Shows the SQL to run, then saves the changes to the database"
                        ),
                        Command::SaveEdits,
                        cx,
                    ))
                    .on_click(cx.listener(|this, _, window, cx| this.request_save(window, cx))),
            )
            .child(
                Button::new("edit-revert")
                    .label(tr!("되돌리기", "Discard"))
                    .tooltip(tr!(
                        "저장하지 않은 변경을 모두 되돌립니다",
                        "Discards all unsaved changes"
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.revert_edits(window, cx);
                    })),
            )
        })
    }

    /// 저장하는 중이면 알림을 남기고 `true`.
    fn refuse_while_saving(&mut self, cx: &mut Context<Self>) -> bool {
        if self.saving_run(cx).is_none() {
            return false;
        }
        self.set_notice(EDIT_SAVING_TEXT.get(), cx);
        true
    }

    /// 저장을 요청한다(`저장` 단추, Ctrl+S). 열린 입력란은 먼저 적용하고, 적용하지 못하면 요청하지 않는다.
    pub(super) fn request_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_while_saving(cx) {
            return;
        }
        let editing = self.live.read(cx).delegate().edit.editor.is_some();
        if editing && !self.apply_editor(AfterClose::FocusTable, window, cx) {
            return;
        }
        if !self.apply_panel(window, cx) {
            return;
        }
        if self.edit_count(cx) > 0 {
            cx.emit(EditSaveRequested);
        }
    }

    /// Ctrl+S. 지금 결과에 저장할 변경(또는 열린 입력란, 값 패널의 적용하지 않은 글)이 있으면 저장을 요청하고,
    /// 없으면 SQL 파일 저장으로 넘긴다.
    pub(super) fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = self.shown == ShownTab::Live && {
            let edit = &self.live.read(cx).delegate().edit;
            !edit.buffer.is_empty()
                || edit.editor.is_some()
                || edit.saving.is_some()
                || self.panel_dirty(cx)
        };
        if !pending {
            cx.propagate();
            return;
        }
        self.request_save(window, cx);
    }

    /// 저장할 문장과 건수. 저장하는 중이거나, 정렬·거르기 작업 중이거나, 고칠 대상을 모르거나, 문장을 만들지
    /// 못하면 까닭.
    pub fn save_plan(&self, cx: &App) -> Result<SavePlan, SharedString> {
        let delegate = self.live.read(cx).delegate();
        let edit = &delegate.edit;
        if edit.saving.is_some() {
            return Err(EDIT_SAVING_TEXT.get().into());
        }
        if delegate.view_pending() {
            return Err(EDIT_SORTING_TEXT.get().into());
        }
        let TargetState::Ready {
            target,
            columns,
            dialect,
            ..
        } = &edit.target
        else {
            return Err(EDIT_CHECKING_TEXT.get().into());
        };
        let statements = edit
            .buffer
            .statements(target, &delegate.rows, *dialect, &delegate.zone)
            .map_err(|error| SharedString::from(error.to_string()))?;
        if edit
            .buffer
            .moves_key_onto_touched_row(target, columns, &delegate.rows)
        {
            return Err(EDIT_KEY_CLASH_TEXT.get().into());
        }
        Ok(SavePlan {
            job: SaveJob {
                checks: statements.checks,
                rows: delegate.rows.clone(),
                statements: statements.statements,
            },
            unseen: statements.unseen,
            new_rows: statements.new_rows,
            count: edit.buffer.count(),
            closes_open: delegate.state.can_cancel(),
        })
    }

    /// 저장을 보냈다. 답이 올 때까지 고치지 못한다. `new_rows`는 보낸 계획의 새 행마다 다시 읽는지다.
    pub fn begin_save(
        &mut self,
        run: RunId,
        handle: SessionHandle,
        new_rows: Vec<NewRowRead>,
        cx: &mut Context<Self>,
    ) {
        let count = self.live.update(cx, |table, cx| {
            let edit = &mut table.delegate_mut().edit;
            edit.conflict = None;
            let saved = edit.buffer.saved(edit.columns()?);
            let count = edit.buffer.count();
            edit.saving = Some(Saving {
                run,
                handle,
                saved,
                new_rows,
                count,
            });
            cx.notify();
            Some(count)
        });
        if let Some(count) = count {
            // 느리거나 실패한 저장 취소의 알림(#75)이 이 패널에 오게 한다.
            self.started = Some(run);
            self.set_notice(saving_text(count), cx);
        }
    }

    /// 저장의 답이 왔다. 이 패널이 보낸 저장이 아니면(그사이 결과가 바뀌었다) `false`. 성공이면 고친 값을 받은 행에
    /// 넣고 지운 행을 빼고, 다시 읽은 새 행(#104)을 받은 행 끝에 붙인다. 정렬·거르기는 다시 하지 않는다(보이는 차례
    /// 그대로, 붙인 행은 맨 뒤). 실패면 변경을 그대로 둔다.
    pub fn save_finished(
        &mut self,
        run: RunId,
        result: &Result<Saved, Box<SaveError>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let saving = self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            if delegate
                .edit
                .saving
                .as_ref()
                .is_none_or(|saving| saving.run != run)
            {
                return None;
            }
            let saving = delegate.edit.saving.take()?;
            let count = saving.count;
            let mut notes = (0, false);
            if let Ok(saved) = result {
                // 지운 행이 빠지거나 새 행이 다시 읽은 행으로 바뀌면(읽지 못한 행은 빠진다) 보이는 번호가 달라진다.
                let moved = !saving.saved.removed.is_empty() || !saving.new_rows.is_empty();
                let back = delegate.read_back(&saving.new_rows, &saved.rows);
                notes = (
                    back.unread,
                    back.rows > 0 && delegate.has_expression_columns(),
                );
                apply_saved(delegate, saving.saved, back, cx);
                delegate.edit.saved_uncommitted |= saved.outcome == SaveOutcome::InTransaction;
                if moved {
                    table.clear_selection(cx);
                }
                table.refresh(cx);
            } else if let Err(error) = result
                && let SaveFailure::Conflict(conflicts) = &error.failure
            {
                delegate.edit.conflict = Some((run, Arc::clone(conflicts)));
            }
            cx.notify();
            Some((count, notes))
        });
        let Some((count, (unread, blank_expressions))) = saving else {
            return false;
        };
        let text = with_new_row_notes(save_text(result, count), unread, blank_expressions);
        self.set_toned_notice(text, save_tone(result), cx);
        true
    }

    /// `run`번 저장이 다른 곳에서 바뀐 행 때문에 멈췄으면 묻는 창에 보일 것(#121).
    pub fn conflict_view(&self, run: RunId, cx: &App) -> Option<ConflictView> {
        self.live.read(cx).delegate().conflict_view(run)
    }

    /// 묻는 창에서 골랐다(#121). 지금 값을 받은 값으로 삼고, 바뀐 칸의 내 변경을 `mine`에 따라 버리거나 남긴다. 찾지 못한
    /// 행의 변경은 버린다. 그 저장이 이미 지나갔으면(결과가 바뀌었거나 다시 저장했다) 아무것도 하지 않고 `false`다.
    pub fn settle_conflict(&mut self, run: RunId, mine: Mine, cx: &mut Context<Self>) -> bool {
        let settled = self.live.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            let edit = &mut delegate.edit;
            let (_, conflicts) = edit.conflict.take_if(|(asked, _)| *asked == run)?;
            let TargetState::Ready { columns, .. } = &edit.target else {
                return None;
            };
            let current = edit.buffer.settle(&conflicts, mine, columns);
            for (row, col, _) in &current {
                edit.saved_cells.remove(&(*row, *col));
            }
            let missing = conflicts
                .iter()
                .filter(|conflict| conflict.found == FoundRow::Missing)
                .count();
            let left = edit.buffer.count();
            if !current.is_empty() {
                let rows = delegate.rows.with_saved_edits(current, &[]);
                put_rows(delegate, rows);
            }
            table.refresh(cx);
            cx.notify();
            Some((missing, left))
        });
        let Some((missing, left)) = settled else {
            return false;
        };
        self.set_notice(settled_text(missing, left), cx);
        true
    }

    /// 저장을 취소한다(변경 줄의 `취소`). 세션이 되돌리고 `Cancelled`로 답한다.
    pub(super) fn cancel_save(&mut self, cx: &mut Context<Self>) {
        let sent = {
            let delegate = self.live.read(cx).delegate();
            delegate.edit.saving.as_ref().map(|saving| {
                saving.handle.cancel(saving.run);
            })
        };
        if sent.is_some() {
            self.set_notice(EDIT_SAVE_CANCELLING_TEXT.get(), cx);
        }
    }

    /// 답을 기다리는 저장의 실행 번호.
    pub fn saving_run(&self, cx: &App) -> Option<RunId> {
        self.live
            .read(cx)
            .delegate()
            .edit
            .saving
            .as_ref()
            .map(|saving| saving.run)
    }

    /// 저장하지 않은 변경과 열린 입력란을 버린다(연결 끊기·지우기를 받아들임, 탭 닫기). 저장 중이면 취소를 보낸다. 고칠
    /// 대상은 그대로다(결과는 같다).
    pub fn discard_edits(&mut self, cx: &mut Context<Self>) {
        let saving = self.live.update(cx, |table, cx| {
            let edit = &mut table.delegate_mut().edit;
            // 비워도 바꾼 횟수는 이어 간다(값 패널이 다시 보인다).
            edit.buffer.clear();
            edit.editor = None;
            edit.conflict = None;
            cx.notify();
            edit.saving.take()
        });
        if let Some(saving) = saving {
            saving.handle.cancel(saving.run);
        }
        cx.notify();
    }

    /// 이 결과의 연결에서 트랜잭션이 끝났다(커밋·롤백 단추). 저장한 변경이 든 트랜잭션이 롤백됐으면 알린다.
    pub fn transaction_finished(&mut self, rolled_back: bool, cx: &mut Context<Self>) {
        let was = self.live.update(cx, |table, _| {
            std::mem::take(&mut table.delegate_mut().edit.saved_uncommitted)
        });
        if was && rolled_back {
            self.set_notice(EDIT_SAVED_ROLLED_BACK_TEXT.get(), cx);
        }
    }

    /// 세션을 버렸다(연결 끊김, 끊기). 기다리던 저장은 답이 오지 않으니 끝내고, 저장한 변경이 든 트랜잭션은 서버가
    /// 롤백하니 알린다. 저장하지 않은 변경은 남아 보이고, 다시 연결·끊기·닫기 전에 버릴지 묻는다(다시 연결하면 결과를
    /// 비우므로 그 변경을 저장할 수는 없다).
    pub(super) fn edit_session_dropped(&mut self, cx: &mut Context<Self>) {
        let (saving, uncommitted) = self.live.update(cx, |table, cx| {
            let edit = &mut table.delegate_mut().edit;
            cx.notify();
            (
                edit.saving.take().is_some(),
                std::mem::take(&mut edit.saved_uncommitted),
            )
        });
        if saving {
            self.set_problem(EDIT_SAVE_LOST_TEXT.get(), cx);
        } else if uncommitted {
            self.set_problem(EDIT_SAVED_ROLLED_BACK_TEXT.get(), cx);
        }
    }

    /// 저장하지 않은 변경 건수.
    pub fn edit_count(&self, cx: &App) -> usize {
        self.live.read(cx).delegate().edit.buffer.count()
    }

    /// 받은 행에서 편집기가 열린 칸(받은 행, 결과 열).
    #[cfg(test)]
    pub fn editing_cell(&self, cx: &App) -> Option<(usize, usize)> {
        match self.live.read(cx).delegate().edit.editor.as_ref()?.cell {
            (RowRef::Received(row), col) => Some((row, col)),
            (RowRef::New(_), _) => None,
        }
    }

    /// 새 행(#104)에서 편집기가 열린 칸(새 행 번호, 결과 열).
    #[cfg(test)]
    pub fn editing_new_cell(&self, cx: &App) -> Option<(usize, usize)> {
        match self.live.read(cx).delegate().edit.editor.as_ref()?.cell {
            (RowRef::New(ix), col) => Some((ix, col)),
            (RowRef::Received(_), _) => None,
        }
    }

    /// 보이는 탭의 보이는 `row`행이 새 행이면 `col`열 칸의 글과 흐리게 그리는지.
    #[cfg(test)]
    pub fn new_cell_shown(&self, row: usize, col: usize, cx: &App) -> Option<(String, bool)> {
        let delegate = self.shown_table().read(cx).delegate();
        delegate
            .new_row_at(row)
            .map(|ix| delegate.new_cell_text(ix, col))
    }

    /// 지금 결과의 새 행 수(#104).
    #[cfg(test)]
    pub fn new_row_count(&self, cx: &App) -> usize {
        self.live.read(cx).delegate().edit.buffer.new_rows()
    }

    /// 보이는 탭의 보이는 `row`행 `col`열을 고쳤는지.
    #[cfg(test)]
    pub fn cell_edited(&self, row: usize, col: usize, cx: &App) -> bool {
        self.shown_table().read(cx).delegate().is_edited(row, col)
    }

    /// 보이는 탭의 보이는 `row`행이 지울 행인지.
    #[cfg(test)]
    pub fn row_deleted(&self, row: usize, cx: &App) -> bool {
        self.shown_table()
            .read(cx)
            .delegate()
            .is_marked_deleted(row)
    }
}

/// 트리 연결을 쓸 수 없으면 그 원인.
fn catalog_failure(status: CatalogStatus<'_>) -> Option<&str> {
    match status {
        CatalogStatus::Unavailable(message) | CatalogStatus::Lost(message) => Some(message),
        CatalogStatus::Connecting | CatalogStatus::Open => None,
    }
}

/// `cell`을 고칠 편집기의 처음 글, 읽을 값 종류, 빈 입력란의 안내 글(NULL이면 `NULL`, 새 행의 주지 않은 칸이면
/// `기본값`). 고칠 수 없으면 그 까닭.
fn editor_text(
    delegate: &ResultTableDelegate,
    (row, col): CellRef,
) -> Result<(String, ColumnKind, &'static str), &'static str> {
    let edit = &delegate.edit;
    let columns = edit.columns().ok_or(EDIT_NOT_TABLE_COLUMN_TEXT.get())?;
    if columns.canonical(col).is_none() {
        return Err(EDIT_NOT_TABLE_COLUMN_TEXT.get());
    }
    let column_kind = delegate
        .rows
        .columns()
        .get(col)
        .map_or(ColumnKind::Other, |info| info.kind);
    let row = match row {
        RowRef::Received(row) => row,
        RowRef::New(ix) => {
            // 새 행(#104)의 값은 열의 종류로 읽는다.
            let kind = edit_kind(&Value::Null, column_kind);
            return match edit.buffer.new_cell(ix, col, columns) {
                Some(NewCell::Given(value)) => {
                    let text = one_line(edit_text(value, &delegate.zone))?;
                    Ok((
                        text,
                        kind,
                        if matches!(value, Value::Null) {
                            "NULL"
                        } else {
                            ""
                        },
                    ))
                }
                Some(NewCell::Default) => Ok((String::new(), kind, DEFAULT_CELL_TEXT.get())),
                None => Err(EDIT_NOT_TABLE_COLUMN_TEXT.get()),
            };
        }
    };
    if edit.buffer.is_deleted(row) {
        return Err(EDIT_DELETED_ROW_TEXT.get());
    }
    let original = delegate
        .rows
        .cell(row, col)
        .ok_or(EDIT_NOT_TABLE_COLUMN_TEXT.get())?;
    let shown = edit.edited(row, col).unwrap_or(original);
    let text = one_line(edit_text(shown, &delegate.zone))?;
    Ok((
        text,
        edit_kind(original, column_kind),
        if matches!(shown, Value::Null) {
            "NULL"
        } else {
            ""
        },
    ))
}

/// 칸 안 입력란에 넣을 수 있는 글(한 줄, 한도 안)인지. 아니면 그 까닭.
fn one_line(text: String) -> Result<String, &'static str> {
    if text.contains(['\n', '\r']) {
        return Err(EDIT_MULTILINE_TEXT.get());
    }
    if text.len() > CELL_EDITOR_MAX_BYTES {
        return Err(EDIT_LONG_TEXT.get());
    }
    Ok(text)
}

/// `delegate`의 `cell`을 `value`로 바꾼다. 고칠 수 없으면 그 까닭.
fn set_in(
    delegate: &mut ResultTableDelegate,
    (row, col): CellRef,
    value: Value,
) -> Option<SharedString> {
    let edit = &mut delegate.edit;
    let TargetState::Ready { columns, .. } = &edit.target else {
        return Some(EDIT_NOT_TABLE_COLUMN_TEXT.get().into());
    };
    if columns.canonical(col).is_none() {
        return Some(EDIT_NOT_TABLE_COLUMN_TEXT.get().into());
    }
    let row = match row {
        RowRef::Received(row) => row,
        RowRef::New(ix) => {
            return (!edit.buffer.set_new((ix, col), value, columns))
                .then(|| EDIT_NOT_TABLE_COLUMN_TEXT.get().into());
        }
    };
    if edit.buffer.is_deleted(row) {
        return Some(EDIT_DELETED_ROW_TEXT.get().into());
    }
    if !edit.buffer.fits([row]) {
        return Some(EDIT_LIMIT_TEXT.get().into());
    }
    let original = delegate.rows.cell(row, col)?;
    edit.buffer.set((row, col), value, original, columns);
    None
}

/// 값 패널의 글 `text`를 `cell`의 열 종류로 읽어 바꾼다. 읽지 못하거나 고칠 수 없으면 그 까닭.
fn read_into(
    delegate: &mut ResultTableDelegate,
    (row, col): (usize, usize),
    text: &str,
) -> Option<SharedString> {
    let TargetState::Ready { dialect, .. } = &delegate.edit.target else {
        return Some(EDIT_NOT_TABLE_COLUMN_TEXT.get().into());
    };
    let dialect = *dialect;
    let column = delegate
        .rows
        .columns()
        .get(col)
        .map_or(ColumnKind::Other, |info| info.kind);
    let kind = edit_kind(delegate.rows.cell(row, col)?, column);
    match edit_value(text, kind, dialect) {
        Ok(value) => set_in(delegate, (RowRef::Received(row), col), value),
        Err(error) => Some(error.to_string().into()),
    }
}

/// 바뀐 칸과 지울 행을 칠할 색.
pub(super) fn edited_tint(cx: &App) -> gpui_kit::Hsla {
    cx.theme().warning.opacity(0.22)
}

pub(super) fn deleted_tint(cx: &App) -> gpui_kit::Hsla {
    cx.theme().danger.opacity(0.14)
}

/// 새 행(#104)을 칠할 색.
pub(super) fn new_tint(cx: &App) -> gpui_kit::Hsla {
    cx.theme().success.opacity(0.12)
}

/// 값이 바뀐 받은 행들을 넣고 메모리 셈의 몫을 새 크기로 맞춘다.
fn put_rows(delegate: &mut ResultTableDelegate, rows: ResultRows) {
    delegate.rows = rows;
    delegate.rows_generation += 1;
    if let Some(share) = &mut delegate.share {
        share.clear();
        share.add(delegate.rows.approx_bytes());
    }
}

/// 저장한 변경을 받은 행과 보이는 차례에 넣는다. 바뀐 묶음만 새로 만들어(고정 탭·복사·내보내기가 나눠 가진 묶음은 그대로)
/// 메모리 셈의 몫을 새 크기로 맞춘다. 지운 행이 있으면 범위를 푼다.
fn apply_saved(
    delegate: &mut ResultTableDelegate,
    saved: SavedEdits,
    back: ReadBack,
    cx: &mut Context<gpui_kit::component::table::TableState<ResultTableDelegate>>,
) {
    let SavedEdits { cells, removed } = saved;
    let edit = &mut delegate.edit;
    edit.saved_cells = std::mem::take(&mut edit.saved_cells)
        .into_iter()
        .chain(cells.iter().map(|&(row, col, _)| (row, col)))
        .filter(|(row, _)| removed.binary_search(row).is_err())
        .map(|(row, col)| (row - removed.partition_point(|&gone| gone < row), col))
        .collect();
    let mut rows = delegate.rows.with_saved_edits(cells, &removed);
    delegate.view = delegate.view.without_rows(&removed);
    // 다시 읽은 새 행(#104)은 묶음 하나로 받은 행 끝에 붙인다. 붙이지 못하면(열 수가 다름) 넣지 않는다.
    let first = rows.row_count();
    let width = rows.columns().len();
    let appended = match ResultChunk::new(width, back.values) {
        Ok(chunk) if back.rows > 0 => rows.push_chunk(chunk).map_or(0, |()| back.rows),
        Ok(_) | Err(_) => 0,
    };
    delegate.view = delegate.view.with_appended(first, appended);
    put_rows(delegate, rows);
    delegate.edit.buffer.clear();
    if !removed.is_empty() {
        delegate.range.clear();
    }
    if !removed.is_empty() || appended > 0 {
        delegate.state = std::mem::replace(&mut delegate.state, super::QueryState::Idle)
            .rows_changed(removed.len(), appended);
    }
    // 저장하는 사이 정렬·거르기를 바꿨으면 새 행으로 다시 만든다(앞 행으로 만든 차례는 번호가 어긋난다).
    if delegate.view_pending()
        && let Some(job) = delegate.next_view_job()
    {
        delegate.run_view_job(job, cx);
    }
}
