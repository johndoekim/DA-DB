//! 값 패널(#66): 결과 표 오른쪽에 고른 셀의 값을 자르지 않고 보이는 `값` 탭과, 고른 행을 열 목록으로 보이는
//! `행` 탭(레코드 보기).
//!
//! 표의 셀은 열 너비만큼만 글자를 만든다(CLAUDE.md 5절). `값` 탭은 고른 셀 하나만 [`ValueView`]로 바꾸고, 그 일은
//! 백그라운드에서 한다. 큰 값은 [`VIEW_LIMITS`]까지만 보인다. `행` 탭은 보이는 줄의 값만 한 줄 글자로 만든다.
//! 열림 상태와 너비는 창 전체에 하나이고 화면 배치 파일에 남긴다([`ValuePanelState`], #123).
//!
//! 셀 편집 2(#71): 결과 패널이 고칠 수 있다고 한 셀([`CellEditing::Editable`])은 에디터에서 고친다. 보이는 글이 값
//! 전체이고 그 글로 값을 다시 읽을 수 있을 때만이다(잘린 값, 16진 바이트, 정리한 글자 값은 아니다). `적용`을 누르면
//! [`PanelEvent::Apply`]를 내고, 결과 패널이 칸 편집과 같은 변경 목록에 넣는다.

use std::ops::Range;

use dadb_config::ValuePanelLayout;
pub use dadb_config::ValuePanelTab as PanelTab;
use dadb_core::{
    ResultRows, ShownValue, Text, VIEW_LIMITS, Value, ValueSize, ValueView, ViewFormat,
    cut_long_line, plural, tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, EventEmitter, FontWeight,
    Global, InteractiveElement as _, IntoElement, ParentElement, Pixels, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, UniformListScrollHandle, Window, div, px, uniform_list,
};

use crate::local_zone::{PcTimeZone, pc_time_zone};
use crate::panel_layout::{panel_width, saved_width};
use crate::query_state::with_commas;
use crate::result_panel::CELL_TEXT_MAX_CHARS;
use crate::settings::AppSettings;
use crate::tab_item::tab_item;

/// 값 패널의 처음 너비. 표와의 경계를 끌어 바꾼다.
const VALUE_PANEL_WIDTH: Pixels = px(360.);
pub const VALUE_PANEL_MIN_WIDTH: Pixels = px(240.);
pub const VALUE_PANEL_MAX_WIDTH: Pixels = px(900.);

/// 줄 바꿈을 켜는 값 글자의 최대 크기(바이트). 에디터는 줄을 바꾸면 글을 넣을 때 글 전체의 줄 나눔을 셈해, 큰
/// 값은 열 때 한 프레임을 훨씬 넘게 멈춘다(release·헤드리스에서 1 MiB 한 줄 약 200 ms, 줄을 바꾸지 않으면 약
/// 40 ms). 넘으면 줄을 바꾸지 않고 옆으로 스크롤한다.
const WRAP_MAX_BYTES: usize = 64 << 10;

/// `값` 탭에 보이는 셀이 없을 때의 안내.
pub const VALUE_HINT_TEXT: Text = Text::new(
    "셀을 선택하면 값이 보입니다",
    "Select a cell to see its value",
);
/// `행` 탭에 보이는 행이 없을 때의 안내.
pub const RECORD_HINT_TEXT: Text = Text::new(
    "셀이나 행을 선택하면 그 행이 보입니다",
    "Select a cell or row to see the row",
);
/// 레코드 보기 한 줄의 높이.
const RECORD_ROW_HEIGHT: Pixels = px(24.);

/// 값 패널의 열림, 보이는 탭, 너비. 창 전체(모든 SQL 탭)에 하나다. 바뀌면 `MainView`가 화면 배치 파일에 남긴다(#123).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ValuePanelState {
    layout: ValuePanelLayout,
}

impl Global for ValuePanelState {}

impl ValuePanelState {
    /// 화면 배치 파일에 남길 모양.
    pub fn layout(cx: &App) -> ValuePanelLayout {
        cx.try_global::<Self>()
            .map_or_else(ValuePanelLayout::default, |state| state.layout)
    }

    /// 앞 실행이 남긴 배치로 시작한다. 열어 두었으면 첫 화면부터 연 채다(셀을 고르라는 안내가 보인다).
    pub fn restore(layout: ValuePanelLayout, cx: &mut App) {
        cx.set_global(Self { layout });
    }

    /// 열린 탭. 닫혀 있으면 `None`.
    pub fn open(cx: &App) -> Option<PanelTab> {
        Self::layout(cx).open
    }

    /// `tab`이 열려 있으면 닫고, 아니면 `tab`으로 연다.
    pub fn toggle(tab: PanelTab, cx: &mut App) {
        Self::set_open((Self::open(cx) != Some(tab)).then_some(tab), cx);
    }

    /// `tab`으로 연다.
    pub fn show(tab: PanelTab, cx: &mut App) {
        Self::set_open(Some(tab), cx);
    }

    pub fn close(cx: &mut App) {
        Self::set_open(None, cx);
    }

    fn set_open(open: Option<PanelTab>, cx: &mut App) {
        let layout = Self::layout(cx);
        cx.set_global(Self {
            layout: ValuePanelLayout { open, ..layout },
        });
    }

    /// 패널을 그릴 너비.
    pub fn width(cx: &App) -> Pixels {
        panel_width(
            Self::layout(cx).width,
            VALUE_PANEL_WIDTH,
            VALUE_PANEL_MIN_WIDTH..VALUE_PANEL_MAX_WIDTH,
        )
    }

    /// 표와의 경계 끌기를 끝냈다. 다른 SQL 탭의 패널도 다음에 그릴 때 이 너비로 시작한다.
    pub fn set_width(width: Pixels, cx: &mut App) {
        let layout = Self::layout(cx);
        let width = Some(saved_width(width));
        if layout.width != width {
            cx.set_global(Self {
                layout: ValuePanelLayout { width, ..layout },
            });
        }
    }
}

/// 패널에 보일 셀: 받은 행과 그 안의 번호(받은 순서의 행, 결과 열). 행은 묶음을 `Arc`로 나눠 가진 것이라 값을
/// 복사하지 않는다.
pub struct CellSource {
    pub rows: ResultRows,
    pub row: usize,
    pub col: usize,
    /// 저장하지 않은 고친 값(#71). 있으면 받은 값 대신 보인다.
    pub edited: Option<Value>,
    pub editing: CellEditing,
}

/// `값` 탭의 셀을 고칠 수 있는지(#71). 결과 패널이 정한다(지금 결과인지, 고칠 대상, 저장 중, 지울 행).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellEditing {
    ReadOnly,
    Editable,
    /// 고칠 대상을 아직 모른다. `고치기`를 누르면 판별한다([`PanelEvent::BeginEdit`]).
    CanAsk,
}

/// 레코드 보기에 보일 행. 행은 묶음을 `Arc`로 나눠 가진 것이라 값을 복사하지 않는다.
pub struct RecordSource {
    pub rows: ResultRows,
    /// 받은 순서의 행.
    pub row: usize,
    /// 표에 보이는 행 번호(0부터). 머리 줄에 쓴다.
    pub shown_row: usize,
    /// 보이는 순서의 결과 열.
    pub cols: Vec<usize>,
    /// 고른 셀의 보이는 열. 행을 골랐으면 `None`.
    pub current: Option<usize>,
    /// 저장하지 않은 고친 칸(결과 열, 값). 받은 값 대신 보인다.
    pub edited: Vec<(usize, Value)>,
}

/// 패널이 결과 패널에 바라는 일. 표의 선택은 결과 패널이 바꾼다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelEvent {
    /// 레코드 보기의 줄을 눌렀다: 고른 행의 이 보이는 열 셀을 고른다.
    PickColumn(usize),
    /// 앞이나 뒤 행으로 옮긴다.
    MoveRow(RowStep),
    /// `고치기`: 보이는 셀의 고칠 대상을 판별한다.
    BeginEdit,
    /// `적용`: 에디터의 글을 보이는 셀의 값으로 적용한다. 결과 패널이 [`ValuePanel::unapplied`]로 글을 읽는다.
    Apply,
}

/// 옮길 방향.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStep {
    Previous,
    Next,
}

/// JSON·XML 값을 어떻게 보일지. 고른 것은 다음 셀에도 이어진다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// 들여 쓴 글(정리할 수 없는 값은 원문).
    Pretty,
    /// 받은 그대로.
    Raw,
}

/// 보이는 셀.
struct ShownCell {
    /// 열 이름 · DB 타입 · 크기.
    header: SharedString,
    view: ValueView,
    /// JSON 값이다. 정리한 글로 고쳐도 같은 JSON이다.
    json: bool,
}

/// 값 글자를 보이는 에디터와, 사용자가 글을 바꾼 것을 받는 구독.
struct PanelEditor {
    state: Entity<EditorState>,
    _events: Subscription,
}

/// 에디터 글이 무엇인지(#71).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorText {
    /// 보이는 값의 글로 바꾸는 작업을 기다린다. 그동안은 고치지 못한다.
    Filling,
    /// 보이는 값의 글이다.
    Shown,
    /// 사용자가 바꿨고 아직 적용하지 않았다.
    Changed,
}

/// 에디터 글을 넣은 뒤 할 일(#71).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterFill {
    Nothing,
    /// `고치기`를 눌렀다. 고칠 수 있게 되면 에디터에 포커스를 준다.
    FocusEditor,
}

/// 값 패널. 결과 패널(SQL 탭)마다 하나이고, 처음 열 때 만든다.
pub struct ValuePanel {
    /// 패널이 있는 창. 에디터 글은 창이 있어야 바꿀 수 있는데, 실행을 시작할 때처럼 창 없이 비우는 일이 있다.
    window: AnyWindowHandle,
    /// 값 글자를 보이는 에디터. 읽기 전용으로 그려 고르기·복사·찾기만 된다. 보일 글자가 있을 때만 두고, 없으면
    /// 버린다. 에디터는 마지막으로 그린 줄의 글자 모양을 들고 있어, 글을 비워도 그리지 않으면 큰 값의 메모리가
    /// 남는다(#66 최종 검토).
    editor: Option<PanelEditor>,
    /// 보이는 셀. 없으면 안내를 보인다.
    shown: Option<ShownCell>,
    /// 새로 고른 셀의 값을 만드는 중이다. 앞 값이 없으면 그동안 안내 대신 빈 칸을 보인다.
    pending: bool,
    /// 보이는 글자에 한도보다 긴 줄이 있어 앞부분만 넣었다(`VIEW_LIMITS.line_bytes`).
    line_cut: bool,
    layout: Layout,
    /// 값을 만드는 작업. 새 셀을 고르면 바꿔 버리므로 앞 셀의 늦은 결과가 남지 않는다.
    job: Option<Task<()>>,
    /// 에디터 글을 바꾸는 작업.
    fill: Option<Task<()>>,
    /// 에디터가 줄을 바꾸고 있다.
    wrapped: bool,
    /// 보이는 셀을 고칠 수 있는지(결과 패널이 정한 것). 새 셀의 값을 만드는 동안은 읽기 전용이다.
    editing: CellEditing,
    text: EditorText,
    after_fill: AfterFill,
    /// `행` 탭에 보이는 행. 없으면 안내를 보인다.
    record: Option<RecordSource>,
    record_scroll: UniformListScrollHandle,
    /// `행` 탭의 `timestamptz`를 보일 PC 시간대.
    zone: PcTimeZone,
    _subscriptions: Vec<Subscription>,
    /// 시험 도구: 값을 만든 뒤 테스트가 놓을 때까지 붙잡는다(작업마다 하나).
    #[cfg(test)]
    held: Option<Vec<tokio::sync::oneshot::Sender<()>>>,
    /// 시험 도구: `render`를 부른 횟수.
    #[cfg(test)]
    renders: usize,
}

impl ValuePanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // 탭을 바꾸거나 닫으면 다시 그린다(패널은 캐시해 그려 알려야 다시 그린다).
        let tab = cx.observe_global::<ValuePanelState>(|_, cx| cx.notify());
        Self {
            window: window.window_handle(),
            editor: None,
            shown: None,
            pending: false,
            line_cut: false,
            layout: Layout::Pretty,
            job: None,
            fill: None,
            wrapped: true,
            editing: CellEditing::ReadOnly,
            text: EditorText::Filling,
            after_fill: AfterFill::Nothing,
            record: None,
            record_scroll: UniformListScrollHandle::new(),
            zone: pc_time_zone(),
            _subscriptions: vec![tab],
            #[cfg(test)]
            held: None,
            #[cfg(test)]
            renders: 0,
        }
    }

    /// 셀 하나를 `값` 탭에 보인다. 값 글자는 백그라운드에서 만들고, 그동안은 앞 값을 읽기 전용으로 둔다. 적용하지
    /// 않은 글은 버린다.
    pub fn show(&mut self, source: CellSource, cx: &mut Context<Self>) {
        self.record = None;
        self.text = EditorText::Filling;
        if self.editing != CellEditing::ReadOnly {
            self.editing = CellEditing::ReadOnly;
            cx.notify();
        }
        let editing = source.editing;
        if editing != CellEditing::Editable {
            self.after_fill = AfterFill::Nothing;
        }
        let Some(info) = source.rows.columns().get(source.col) else {
            self.clear(cx);
            return;
        };
        let (name, db_type) = (info.name.clone(), info.db_type.clone());
        if self.shown.is_none() && !self.pending {
            self.pending = true;
            cx.notify();
        }
        let work = cx.background_spawn(async move {
            let CellSource {
                rows,
                row,
                col,
                edited,
                ..
            } = source;
            let db_type = rows.columns().get(col).map_or("", |info| &*info.db_type);
            let value = edited.as_ref().or_else(|| rows.cell(row, col))?;
            Some((
                ValueView::of(value, db_type, &pc_time_zone(), VIEW_LIMITS),
                matches!(value, Value::Json(_)),
            ))
        });
        #[cfg(test)]
        let gate = self.held.as_mut().map(|held| {
            let (release, gate) = tokio::sync::oneshot::channel();
            held.push(release);
            gate
        });
        self.job = Some(cx.spawn(async move |panel, cx| {
            let view = work.await;
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            let shown = view.map(|(view, json)| ShownCell {
                header: header_text(&name, &db_type, &view).into(),
                view,
                json,
            });
            let _ = panel.update(cx, |panel, cx| panel.set_shown(shown, editing, cx));
        }));
    }

    /// 행 하나를 `행` 탭에 보인다. `값` 탭의 값은 비운다.
    pub fn show_record(&mut self, source: RecordSource, cx: &mut Context<Self>) {
        self.clear_value(cx);
        if let Some(col) = source.current {
            self.record_scroll
                .scroll_to_item(col, ScrollStrategy::Nearest);
        }
        self.record = Some(source);
        cx.notify();
    }

    /// 안내만 보인다. 에디터 글을 비우고(값 글자의 메모리를 놓는다) 만드는 중인 값도 버린다.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.clear_value(cx);
        if self.record.take().is_some() {
            cx.notify();
        }
    }

    fn clear_value(&mut self, cx: &mut Context<Self>) {
        self.job = None;
        self.pending = false;
        self.text = EditorText::Filling;
        if self.shown.is_some() || self.editor.is_some() {
            self.set_shown(None, CellEditing::ReadOnly, cx);
        }
    }

    fn set_shown(
        &mut self,
        shown: Option<ShownCell>,
        editing: CellEditing,
        cx: &mut Context<Self>,
    ) {
        self.shown = shown;
        self.editing = editing;
        self.pending = false;
        self.refill(cx);
        cx.notify();
    }

    fn set_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        if self.layout != layout {
            self.layout = layout;
            self.refill(cx);
            cx.notify();
        }
    }

    /// 에디터 글을 보이는 값의 글자(고른 형식, 긴 줄은 앞부분)로 바꾼다. 보일 글자가 없으면 에디터를 버린다(고칠
    /// 수 있는 NULL·빈 글자는 빈 에디터를 둔다). 에디터는 창이 있어야 만들고 글을 바꾸므로 지금 일이 끝난 뒤 창에서
    /// 한다.
    fn refill(&mut self, cx: &mut Context<Self>) {
        self.text = EditorText::Filling;
        let window = self.window;
        self.fill = Some(cx.spawn(async move |panel, cx| {
            let _ = cx.update_window(window, |_, window, cx| {
                panel.update(cx, |panel, cx| panel.fill_editor(window, cx))
            });
        }));
    }

    fn fill_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let blank = self.editing == CellEditing::Editable
            && matches!(
                self.shown.as_ref().map(|shown| &shown.view),
                Some(ValueView::Null | ValueView::Empty(ValueSize::Chars(_)))
            );
        // 필드를 따로 빌려, 값 글자를 복사하지 않고 에디터에 넣는다.
        let (text, wrap) = match shown_value(self.shown.as_ref()) {
            Some(value) => {
                let full = layout_text(self.layout, value);
                let text = cut_long_line(full, VIEW_LIMITS.line_bytes);
                self.line_cut = text.len() < full.len();
                (text, wraps(value.format, text))
            }
            None if blank => {
                self.line_cut = false;
                ("", true)
            }
            None => {
                self.line_cut = false;
                if self.editor.take().is_some() {
                    cx.notify();
                }
                return;
            }
        };
        // 새 에디터는 줄을 바꾼다.
        let (editor, was) = if let Some(editor) = &self.editor {
            (editor.state.clone(), self.wrapped)
        } else {
            let editor = cx.new(|cx| {
                EditorState::new(window, cx)
                    .line_number(false)
                    .soft_wrap(true)
                    .searchable(true)
            });
            // 글을 넣는 것(`set_value`)은 바뀜을 내지 않는다. 사용자가 고친 것만 온다.
            let events = cx.subscribe(&editor, |panel, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && panel.text == EditorText::Shown {
                    panel.text = EditorText::Changed;
                    cx.notify();
                }
            });
            self.editor = Some(PanelEditor {
                state: editor.clone(),
                _events: events,
            });
            (editor, true)
        };
        // 큰 글을 줄 바꿈한 채로 넣지 않도록, 끌 때는 글을 넣기 전에 끄고 켤 때는 글을 넣은 뒤에 켠다.
        editor.update(cx, |editor, cx| {
            if !wrap && was {
                editor.set_soft_wrap(false, window, cx);
            }
            editor.set_value(text, window, cx);
            if wrap && !was {
                editor.set_soft_wrap(true, window, cx);
            }
        });
        self.wrapped = wrap;
        self.text = EditorText::Shown;
        // `고치기`를 누른 단추는 고칠 수 있게 되면 사라진다. 포커스를 에디터로 옮겨 바로 쓰게 한다.
        if self.after_fill == AfterFill::FocusEditor && self.editable() {
            self.after_fill = AfterFill::Nothing;
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    /// 에디터에서 고칠 수 있는지: 결과 패널이 고칠 수 있다고 했고, 에디터 글이 값 전체이며 그 글로 값을 다시 읽을
    /// 수 있다.
    fn editable(&self) -> bool {
        self.editing == CellEditing::Editable
            && self.text != EditorText::Filling
            && self.editor.is_some()
            && self.edit_refusal().is_none()
    }

    /// 보이는 값을 패널에서 고치지 않는 까닭. 고칠 수 있으면(또는 보이는 값이 없으면) `None`.
    fn edit_refusal(&self) -> Option<&'static str> {
        edit_refusal(self.shown.as_ref()?, self.layout, self.line_cut)
    }

    /// 적용하지 않은 글이 있는지.
    pub fn is_dirty(&self) -> bool {
        self.text == EditorText::Changed
    }

    /// 적용할 글: 사용자가 바꿨고 넣은 글과 다르다. 고칠 수 없거나 바꾸지 않았으면 `None`.
    pub fn unapplied(&self, cx: &App) -> Option<SharedString> {
        if !self.is_dirty() || !self.editable() {
            return None;
        }
        let text = self.editor.as_ref()?.state.read(cx).value();
        // NULL은 빈 에디터로 보인다. 글을 바꿨다가 비우면 빈 글자로 바꾸려는 것이다(#71 최종 검토).
        if matches!(
            self.shown.as_ref().map(|shown| &shown.view),
            Some(ValueView::Null)
        ) {
            return Some(text);
        }
        let original =
            shown_value(self.shown.as_ref()).map_or("", |value| layout_text(self.layout, value));
        (text.as_ref() != original).then_some(text)
    }

    /// 글을 적용했다(또는 적용할 것이 없었다). 결과 패널이 고친 값으로 다시 보인다.
    pub fn applied(&mut self, cx: &mut Context<Self>) {
        if self.is_dirty() {
            self.text = EditorText::Shown;
            cx.notify();
        }
    }

    /// 적용하지 않은 글을 버리고 보이는 값의 글로 되돌린다(`되돌리기`).
    pub fn revert(&mut self, cx: &mut Context<Self>) {
        if self.is_dirty() {
            self.refill(cx);
            cx.notify();
        }
    }

    fn shown_value(&self) -> Option<&ShownValue> {
        shown_value(self.shown.as_ref())
    }

    /// 에디터의 글. 에디터가 없으면 `None`.
    #[cfg(test)]
    pub fn text(&self, cx: &App) -> Option<String> {
        self.editor
            .as_ref()
            .map(|editor| editor.state.read(cx).value().to_string())
    }

    #[cfg(test)]
    pub fn editor(&self) -> Option<&Entity<EditorState>> {
        self.editor.as_ref().map(|editor| &editor.state)
    }

    /// `render`를 부른 횟수.
    #[cfg(test)]
    pub fn renders(&self) -> usize {
        self.renders
    }

    /// 이제부터 만드는 값을 [`Self::release_job`]까지 붙잡는다.
    #[cfg(test)]
    pub fn hold_jobs(&mut self) {
        self.held = Some(Vec::new());
    }

    /// 붙잡은 `ix`번째(0부터) 작업을 놓는다.
    #[cfg(test)]
    pub fn release_job(&mut self, ix: usize) {
        if let Some(release) = self.held.as_mut().and_then(|held| held.get_mut(ix)) {
            let (dummy, _) = tokio::sync::oneshot::channel();
            let _ = std::mem::replace(release, dummy).send(());
        }
    }
}

/// 보이는 셀의 값 글자. NULL·빈 값·없음은 `None`.
fn shown_value(shown: Option<&ShownCell>) -> Option<&ShownValue> {
    match shown.map(|shown| &shown.view) {
        Some(ValueView::Shown(value)) => Some(value),
        Some(ValueView::Null | ValueView::Empty(_)) | None => None,
    }
}

/// 보이는 값을 패널에서 고치지 않는 까닭: 에디터 글이 값 전체가 아니거나 그 글로 값을 다시 읽을 수 없다.
/// `line_cut`이면 긴 줄의 앞부분만 넣었다.
fn edit_refusal(shown: &ShownCell, layout: Layout, line_cut: bool) -> Option<&'static str> {
    match &shown.view {
        ValueView::Empty(ValueSize::Bytes(_)) => Some(EDIT_BYTES_TEXT.get()),
        ValueView::Shown(value) if value.format == ViewFormat::Hex => Some(EDIT_BYTES_TEXT.get()),
        ValueView::Shown(value) if value.truncated || line_cut => Some(EDIT_CUT_TEXT.get()),
        // 정리한 글자 값(JSON·XML처럼 보이는 글)을 고치면 정리한 글이 저장된다. JSON 값은 정리해도 같은 값이다.
        ValueView::Shown(value)
            if value.pretty.is_some() && layout == Layout::Pretty && !shown.json =>
        {
            Some(EDIT_PRETTY_TEXT.get())
        }
        ValueView::Null | ValueView::Empty(ValueSize::Chars(_)) | ValueView::Shown(_) => None,
    }
}

/// 고른 형식의 값 글자. 정리할 수 없는 값은 원문이다.
fn layout_text(layout: Layout, value: &ShownValue) -> &str {
    match (layout, &value.pretty) {
        (Layout::Pretty, Some(pretty)) => pretty,
        (Layout::Pretty | Layout::Raw, _) => &value.raw,
    }
}

/// 값 글자를 줄 바꿈해 보일지. 16진 덤프는 줄 길이가 정해져 있어 바꾸지 않고, 큰 글은 열 때 멈추지 않도록
/// 바꾸지 않는다([`WRAP_MAX_BYTES`]).
fn wraps(format: ViewFormat, text: &str) -> bool {
    format != ViewFormat::Hex && text.len() <= WRAP_MAX_BYTES
}

/// 머리글: 열 이름 · DB 타입 · 크기. NULL은 크기가 없다.
fn header_text(name: &str, db_type: &str, view: &ValueView) -> String {
    let size = match view {
        ValueView::Null => None,
        ValueView::Empty(size) => Some(*size),
        ValueView::Shown(value) => Some(value.size),
    };
    match size {
        Some(size) => format!("{name} · {db_type} · {}", size_text(size)),
        None => format!("{name} · {db_type}"),
    }
}

fn size_text(size: ValueSize) -> String {
    match size {
        ValueSize::Chars(chars) => {
            let characters_en = plural(chars, "character", "characters");
            tr_format!("{}자", "{} {characters_en}", with_commas(chars))
        }
        ValueSize::Bytes(bytes) => {
            let bytes_en = plural(bytes, "byte", "bytes");
            tr_format!("{}바이트", "{} {bytes_en}", with_commas(bytes))
        }
    }
}

/// 빈 값의 문구. NULL과 가른다.
fn empty_text(size: ValueSize) -> &'static str {
    match size {
        ValueSize::Chars(_) => tr!("빈 문자열(길이 0)", "Empty string (length 0)"),
        ValueSize::Bytes(_) => tr!("빈 바이트열(길이 0)", "Empty bytes (length 0)"),
    }
}

/// 한도를 넘어 앞부분만 보일 때의 알림.
fn truncated_text(value: &ShownValue) -> String {
    match value.size {
        ValueSize::Chars(_) => tr_format!(
            "값이 커서 앞 {} MiB만 보입니다(전체 {})",
            "The value is large, so only the first {} MiB are shown (total {})",
            VIEW_LIMITS.text_bytes >> 20,
            size_text(value.size)
        ),
        ValueSize::Bytes(_) => tr_format!(
            "값이 커서 앞 {} KiB만 16진수로 보입니다(전체 {})",
            "The value is large, so only the first {} KiB are shown in hex (total {})",
            VIEW_LIMITS.bytes >> 10,
            size_text(value.size)
        ),
    }
}

/// 긴 줄의 앞부분만 넣었을 때의 알림.
fn line_cut_text(value: &ShownValue) -> String {
    tr_format!(
        "줄이 길어 그 줄의 앞 {} KiB까지만 보입니다(전체 {})",
        "The line is long, so only its first {} KiB are shown (total {})",
        VIEW_LIMITS.line_bytes >> 10,
        size_text(value.size)
    )
}

/// 패널에서 고치지 않는 값의 안내(#71).
pub const EDIT_BYTES_TEXT: Text = Text::new(
    "바이트 값은 패널에서 편집할 수 없습니다",
    "Byte values cannot be edited in the panel",
);
pub const EDIT_CUT_TEXT: Text = Text::new(
    "값의 앞부분만 보여 패널에서 편집할 수 없습니다",
    "Only the beginning of the value is shown, so it cannot be edited in the panel",
);
pub const EDIT_PRETTY_TEXT: Text = Text::new(
    "정리한 내용은 편집할 수 없습니다. 편집하려면 원문으로 보세요",
    "Formatted text cannot be edited. Switch to the original text to edit it",
);

/// 형식 단추의 이름.
fn format_name(format: ViewFormat) -> &'static str {
    match format {
        ViewFormat::Json => tr!("JSON 정리", "Formatted JSON"),
        ViewFormat::Xml => tr!("XML 정리", "Formatted XML"),
        ViewFormat::Text | ViewFormat::Hex => tr!("정리", "Formatted"),
    }
}

impl EventEmitter<PanelEvent> for ValuePanel {}

impl ValuePanel {
    /// `값` 탭: 머리 줄(열 · 타입 · 크기, 형식 단추, 고치는 단추)과 값.
    fn render_value(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let Some(shown) = &self.shown else {
            if self.pending {
                // 값을 만드는 동안 안내가 잠깐 보였다 사라지지 않게 한다.
                return div().id("value-pending").test_support().into_any_element();
            }
            return Label::new(VALUE_HINT_TEXT.get())
                .id("value-hint")
                .text_color(muted)
                .into_any_element();
        };
        let editable = self.editable();
        let (note, notice) = match &shown.view {
            ValueView::Null => (Some(("value-null", "NULL")), None),
            ValueView::Empty(size) => (Some(("value-empty", empty_text(*size))), None),
            // 긴 줄을 자른 알림이 먼저다: 보이는 글은 1 MiB보다 훨씬 짧다.
            ValueView::Shown(value) => (
                None,
                if self.line_cut {
                    Some(line_cut_text(value))
                } else {
                    value.truncated.then(|| truncated_text(value))
                },
            ),
        };
        // 패널에서 고치지 않는 까닭은 결과 패널이 고칠 수 있다고 한 셀에만 보인다.
        let refusal = if self.editing == CellEditing::ReadOnly {
            None
        } else {
            self.edit_refusal()
        };
        // NULL·빈 값은 고칠 수 있을 때만 (빈) 에디터를 보인다.
        let editor = self
            .editor
            .as_ref()
            .filter(|_| editable || matches!(shown.view, ValueView::Shown(_)))
            .map(|editor| {
                div().flex_1().min_h_0().child(
                    Editor::new(&editor.state)
                        .readonly(!editable)
                        .bordered(editable)
                        .h_full()
                        .aria_label(tr!("셀 값", "Cell value")),
                )
            });
        let body = v_flex()
            .size_full()
            .gap_1()
            .when_some(note, |this, (id, text)| {
                this.child(Label::new(text).id(id).text_color(muted))
            })
            .when_some(notice, |this, notice| {
                this.child(
                    Label::new(notice)
                        .id("value-truncated")
                        .text_color(cx.theme().warning),
                )
            })
            .when_some(refusal, |this, text| {
                this.child(Label::new(text).id("value-edit-refusal").text_color(muted))
            })
            .when_some(editor, ParentElement::child);
        v_flex()
            .size_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .child(
                        Label::new(shown.header.clone())
                            .id("value-header")
                            .text_color(muted)
                            .truncate(),
                    )
                    .child(
                        h_flex()
                            .ml_auto()
                            .gap_1()
                            .children(self.layout_buttons(cx))
                            .children(self.edit_buttons(editable, refusal.is_none(), cx)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// 형식 단추(정리, 원문). 정리할 수 있는 값에만 있고, 적용하지 않은 글이 있으면 끈다(바꾸면 글을 다시 넣는다).
    fn layout_buttons(&self, cx: &mut Context<Self>) -> Vec<Button> {
        let Some(format) = self
            .shown_value()
            .filter(|value| value.pretty.is_some())
            .map(|value| value.format)
        else {
            return Vec::new();
        };
        let layout = self.layout;
        vec![
            Button::new("value-pretty")
                .label(format_name(format))
                .ghost()
                .xsmall()
                .selected(layout == Layout::Pretty)
                .disabled(self.is_dirty())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_layout(Layout::Pretty, cx);
                })),
            Button::new("value-raw")
                .label(tr!("원문", "Original"))
                .ghost()
                .xsmall()
                .selected(layout == Layout::Raw)
                .disabled(self.is_dirty())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_layout(Layout::Raw, cx);
                })),
        ]
    }

    /// 고치는 단추(#71): 고칠 수 있으면 `적용`·`되돌리기`(바꾼 글이 있을 때 켠다), 고칠 대상을 모르면 `고치기`.
    fn edit_buttons(&self, editable: bool, can_edit: bool, cx: &mut Context<Self>) -> Vec<Button> {
        if editable {
            return vec![
                Button::new("value-apply")
                    .label(tr!("적용", "Apply"))
                    .primary()
                    .xsmall()
                    .disabled(!self.is_dirty())
                    .tooltip(tr!(
                        "편집한 내용을 셀에 적용합니다. DB에는 변경 줄의 `저장`으로 저장합니다",
                        "Applies the edited text to the cell. Use `Save` in the changes bar \
                             to save it to the database"
                    ))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Apply))),
                Button::new("value-revert")
                    .label(tr!("되돌리기", "Discard"))
                    .ghost()
                    .xsmall()
                    .disabled(!self.is_dirty())
                    .tooltip(tr!(
                        "적용하지 않은 내용을 버립니다",
                        "Discards text that was not applied"
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.revert(cx))),
            ];
        }
        if self.editing == CellEditing::CanAsk && can_edit {
            return vec![
                Button::new("value-edit")
                    .label(tr!("편집", "Edit"))
                    .accessibility_label(tr!("값 편집", "Edit value"))
                    .ghost()
                    .xsmall()
                    .tooltip(tr!(
                        "이 셀을 편집할 수 있는지 확인합니다",
                        "Checks whether this cell can be edited"
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.after_fill = AfterFill::FocusEditor;
                        cx.emit(PanelEvent::BeginEdit);
                    })),
            ];
        }
        Vec::new()
    }

    /// `행` 탭: 머리 줄(몇 번째 행, 앞뒤 단추)과 열 목록. 보이는 줄만 만든다.
    fn render_record(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let Some(record) = &self.record else {
            return Label::new(RECORD_HINT_TEXT.get())
                .id("record-hint")
                .text_color(muted)
                .into_any_element();
        };
        let step = |id: &'static str, label: &'static str, step: RowStep| {
            Button::new(id)
                .label(label)
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(PanelEvent::MoveRow(step))))
        };
        v_flex()
            .id("record-view")
            .test_support()
            .size_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .child(
                        Label::new(tr_format!(
                            "{}번째 행",
                            "Row {}",
                            with_commas(record.shown_row + 1)
                        ))
                        .id("record-header")
                        .text_color(muted),
                    )
                    .child(
                        h_flex()
                            .ml_auto()
                            .gap_1()
                            .child(step(
                                "record-previous",
                                tr!("이전 행", "Previous row"),
                                RowStep::Previous,
                            ))
                            .child(step(
                                "record-next",
                                tr!("다음 행", "Next row"),
                                RowStep::Next,
                            )),
                    ),
            )
            .child(
                uniform_list(
                    "record-list",
                    record.cols.len(),
                    cx.processor(|this, range: Range<usize>, _window, cx| {
                        this.render_record_rows(range, cx)
                    }),
                )
                .track_scroll(&self.record_scroll)
                .flex_1()
                .min_h_0(),
            )
            .into_any_element()
    }

    /// 레코드 보기의 `range` 줄: 열 이름, DB 타입, 값(셀처럼 한 줄로 자른 글자). 줄을 누르면 그 셀을 고른다.
    fn render_record_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(record) = &self.record else {
            return Vec::new();
        };
        let theme = cx.theme();
        let (muted, current_bg) = (theme.muted_foreground, theme.accent);
        let columns = record.rows.columns();
        let format = AppSettings::display_format(cx);
        range
            .filter_map(|ix| {
                let col = *record.cols.get(ix)?;
                let info = columns.get(col)?;
                let value = record
                    .edited
                    .iter()
                    .find(|(edited, _)| *edited == col)
                    .map(|(_, value)| value)
                    .or_else(|| record.rows.cell(record.row, col))?;
                let null = matches!(value, dadb_core::Value::Null);
                let text = value.display_with(CELL_TEXT_MAX_CHARS, &self.zone, format);
                Some(
                    h_flex()
                        .id(("record-row", ix))
                        .test_support()
                        .w_full()
                        .h(RECORD_ROW_HEIGHT)
                        .px_1()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .when(record.current == Some(ix), |line| line.bg(current_bg))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(PanelEvent::PickColumn(ix));
                        }))
                        .child(
                            Label::new(SharedString::from(info.name.to_string()))
                                .id(("record-name", ix))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .flex_none()
                                .w(px(120.)),
                        )
                        .child(
                            Label::new(SharedString::from(info.db_type.to_string()))
                                .text_xs()
                                .text_color(muted)
                                .truncate()
                                .flex_none()
                                .w(px(64.)),
                        )
                        .child(
                            Label::new(text)
                                .id(("record-value", ix))
                                .when(null, |label| label.text_color(muted))
                                .truncate()
                                .flex_1()
                                .min_w_0(),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }
}

impl Render for ValuePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.renders += 1;
        }
        let tab = ValuePanelState::open(cx).unwrap_or(PanelTab::Value);
        let body = match tab {
            PanelTab::Value => self.render_value(cx),
            PanelTab::Record => self.render_record(cx),
        };
        v_flex()
            .id("value-panel")
            .test_support()
            .size_full()
            .border_l_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            // 탭 줄은 옆의 표 머리글과 같은 높이에 있다(#147). 탭 줄을 패널 너비로 칠한다. 탭 둘만 칠하면 고르지 않은 탭이 칠한 상자로 보여 고른 탭처럼 보인다.
            .child(
                TabBar::new("value-panel-tabs")
                    .selected_index(match tab {
                        PanelTab::Value => 0,
                        PanelTab::Record => 1,
                    })
                    .child(tab_item().label(tr!("값", "Value")))
                    .child(tab_item().label(tr!("행", "Row")))
                    .suffix(
                        Button::new("value-panel-close")
                            .label(tr!("닫기", "Close"))
                            .ghost()
                            .xsmall()
                            .on_click(|_, _, cx| ValuePanelState::close(cx)),
                    )
                    .on_click(|ix: &usize, _, cx| {
                        let tab = if *ix == 0 {
                            PanelTab::Value
                        } else {
                            PanelTab::Record
                        };
                        ValuePanelState::show(tab, cx);
                    }),
            )
            .child(div().flex_1().min_h_0().p_2().child(body))
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{ShownValue, ValueSize, ValueView, ViewFormat};

    use super::{
        EDIT_BYTES_TEXT, EDIT_CUT_TEXT, EDIT_PRETTY_TEXT, Layout, ShownCell, WRAP_MAX_BYTES,
        edit_refusal, header_text, line_cut_text, truncated_text, wraps,
    };

    fn shown(size: ValueSize) -> ValueView {
        ValueView::Shown(ShownValue {
            raw: String::new(),
            pretty: None,
            format: ViewFormat::Text,
            size,
            truncated: true,
        })
    }

    #[test]
    fn header_has_name_type_and_size() {
        assert_eq!(
            header_text("memo", "text", &shown(ValueSize::Chars(12_345))),
            "memo · text · 12,345자"
        );
        assert_eq!(
            header_text("avatar", "bytea", &ValueView::Empty(ValueSize::Bytes(0))),
            "avatar · bytea · 0바이트"
        );
        assert_eq!(header_text("id", "int8", &ValueView::Null), "id · int8");
    }

    fn cell(view: ValueView, json: bool) -> ShownCell {
        ShownCell {
            header: "".into(),
            view,
            json,
        }
    }

    fn text_view(pretty: Option<&str>, format: ViewFormat, truncated: bool) -> ValueView {
        ValueView::Shown(ShownValue {
            raw: "{\"a\":1}".into(),
            pretty: pretty.map(str::to_owned),
            format,
            size: ValueSize::Chars(7),
            truncated,
        })
    }

    #[test]
    fn panel_edits_only_whole_readable_text() {
        let pretty = Some("{\n  \"a\": 1\n}");
        let refusal =
            |view, json, layout, line_cut| edit_refusal(&cell(view, json), layout, line_cut);
        // NULL·빈 글자·자르지 않은 글은 고친다.
        assert_eq!(refusal(ValueView::Null, false, Layout::Pretty, false), None);
        assert_eq!(
            refusal(
                ValueView::Empty(ValueSize::Chars(0)),
                false,
                Layout::Pretty,
                false
            ),
            None
        );
        let plain = || text_view(None, ViewFormat::Text, false);
        assert_eq!(refusal(plain(), false, Layout::Pretty, false), None);
        // 바이트 값.
        assert_eq!(
            refusal(
                ValueView::Empty(ValueSize::Bytes(0)),
                false,
                Layout::Raw,
                false
            ),
            Some(EDIT_BYTES_TEXT.get())
        );
        assert_eq!(
            refusal(
                text_view(None, ViewFormat::Hex, false),
                false,
                Layout::Raw,
                false
            ),
            Some(EDIT_BYTES_TEXT.get())
        );
        // 앞부분만 만든 값, 긴 줄의 앞부분만 넣은 글.
        assert_eq!(
            refusal(
                text_view(None, ViewFormat::Text, true),
                false,
                Layout::Raw,
                false
            ),
            Some(EDIT_CUT_TEXT.get())
        );
        assert_eq!(
            refusal(plain(), false, Layout::Raw, true),
            Some(EDIT_CUT_TEXT.get())
        );
        // 정리한 글: JSON 값만 고친다. 글자 값은 원문으로 보면 고친다.
        let json_text = || text_view(pretty, ViewFormat::Json, false);
        assert_eq!(refusal(json_text(), true, Layout::Pretty, false), None);
        assert_eq!(
            refusal(json_text(), false, Layout::Pretty, false),
            Some(EDIT_PRETTY_TEXT.get())
        );
        assert_eq!(refusal(json_text(), false, Layout::Raw, false), None);
    }

    #[test]
    fn only_small_text_wraps() {
        let small = "a".repeat(WRAP_MAX_BYTES);
        let big = "a".repeat(WRAP_MAX_BYTES + 1);
        assert!(wraps(ViewFormat::Text, &small));
        assert!(wraps(ViewFormat::Json, &small));
        assert!(!wraps(ViewFormat::Text, &big));
        assert!(!wraps(ViewFormat::Xml, &big));
        assert!(!wraps(ViewFormat::Hex, "00000000  00 |.|"));
    }

    #[test]
    fn truncated_notice_tells_limit_and_size() {
        let ValueView::Shown(text) = shown(ValueSize::Chars(2_000_000)) else {
            unreachable!()
        };
        assert_eq!(
            truncated_text(&text),
            "값이 커서 앞 1 MiB만 보입니다(전체 2,000,000자)"
        );
        let ValueView::Shown(bytes) = shown(ValueSize::Bytes(100_000)) else {
            unreachable!()
        };
        assert_eq!(
            truncated_text(&bytes),
            "값이 커서 앞 64 KiB만 16진수로 보입니다(전체 100,000바이트)"
        );
        assert_eq!(
            line_cut_text(&text),
            "줄이 길어 그 줄의 앞 128 KiB까지만 보입니다(전체 2,000,000자)"
        );
    }
}
