use std::ops::Range;
use std::rc::Rc;

use dadb_core::{
    FormatGap, FormatOutcome, NameSite, SqlDialect, Text, format_sql, insert_after_statement,
    toggle_line_comments, tr,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{
    Editor, EditorState, Enter, Escape, GoToDefinition, InputEvent, RopeExt as _,
    default_context_menu,
};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityInputHandler as _, EventEmitter, FocusHandle,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Pixels, Render,
    Styled as _, Subscription, Window, div, px,
};

use crate::catalog_model::CatalogModel;
use crate::completion::SqlCompletion;
use crate::completion_items::{Trigger, highlight_typed};
use crate::definition::DefinitionLinks;
use crate::note::note;
use crate::settings::AppSettings;
use crate::snippet_fill::{Direction, SnippetFill};

/// 자동완성 메뉴의 최대 너비. GPUI Kit 기본값(320px)은 긴 이름과 설명 글자(`timestamp with time zone · 테이블
/// 이름`)를 자른다.
pub const MENU_MAX_WIDTH: Pixels = px(480.);

gpui_kit::actions!(
    sql_editor,
    [
        /// 자동완성 메뉴를 띄운다(Ctrl+Space). 후보가 하나면 바로 넣는다.
        TriggerCompletion,
        /// 메뉴가 열려 있으면 고른 후보를 넣는다(Tab). 닫혀 있으면 템플릿의 다음 자리로 가고, 채우는 중이 아니면
        /// 들여쓰기로 넘긴다.
        AcceptCompletion,
        /// 템플릿의 앞 자리로 간다(Shift+Tab, #178). 채우는 중이 아니면 내어쓰기로 넘긴다.
        PreviousStop,
        /// 고른 줄이나 커서가 있는 줄을 줄 주석으로 바꾸거나 되돌린다(Ctrl+/, #156).
        ToggleLineComment,
        /// 고른 문장들이나 커서가 있는 문장을 읽기 좋게 정리한다(Ctrl+Shift+F, #162).
        FormatSql,
        /// 커서가 있는 문장이나 고른 문장의 예상 실행 계획을 보인다(Ctrl+Shift+E, #163). 화면(`main_view`)이 받는다.
        ShowPlan,
        /// 그 문장을 실제로 실행해 단계마다 행 수와 시간을 잰 계획을 보인다(#163).
        MeasurePlan
    ]
);

/// 자동완성 단축키가 듣는 키 문맥. GPUI Kit 에디터 입력란의 문맥이고, 앱에서 에디터 모드 입력란은 SQL 에디터뿐이다.
const KEY_CONTEXT: &str = "Input && mode == editor";

// DBeaver와 같은 키다. macOS도 Ctrl+Space다(Cmd+Space는 Spotlight).
const TRIGGER_KEY: &str = "ctrl-space";

// DBeaver와 같은 키다.
#[cfg(target_os = "macos")]
const COMMENT_KEY: &str = "cmd-/";
#[cfg(not(target_os = "macos"))]
const COMMENT_KEY: &str = "ctrl-/";

// DBeaver와 같은 키다. macOS의 Cmd+Shift+F는 GPUI Kit의 바꾸기라 모든 OS에서 Ctrl이다.
pub const FORMAT_KEY: &str = "ctrl-shift-f";

// DBeaver와 같은 키다.
pub const DEFINITION_KEY: &str = "f4";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(TRIGGER_KEY, TriggerCompletion, Some(KEY_CONTEXT)),
        // GPUI Kit의 `tab`(들여쓰기)보다 나중에 묶어 먼저 받는다. 메뉴가 닫혀 있으면 넘겨 들여쓰기가 된다.
        KeyBinding::new("tab", AcceptCompletion, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", PreviousStop, Some(KEY_CONTEXT)),
        KeyBinding::new(COMMENT_KEY, ToggleLineComment, Some(KEY_CONTEXT)),
        KeyBinding::new(FORMAT_KEY, FormatSql, Some(KEY_CONTEXT)),
        KeyBinding::new(DEFINITION_KEY, GoToDefinition, Some(KEY_CONTEXT)),
    ]);
}

/// 안내 문구. 한글로 두어 입력하기 전에도 한글 글꼴이 제대로 그려지는지 보이게 한다.
const PLACEHOLDER: Text = Text::new("여기에 SQL을 입력하세요", "Type SQL here");

/// 정리하지 못했다는 알림을 하나만 띄우는 이름표.
struct FormatNote;

/// 정리하지 못한 까닭. `dialect`는 연결의 방언이고, 연결이 없으면 `None`이다.
fn format_gap_text(gap: FormatGap, dialect: Option<SqlDialect>) -> &'static str {
    match gap {
        FormatGap::Empty => tr!("정리할 문장이 없습니다", "There is no statement to format"),
        FormatGap::Unsupported => tr!(
            "이 문장은 정리하지 않습니다. SELECT, INSERT, UPDATE, DELETE, MERGE, CREATE TABLE, \
             CREATE VIEW를 정리합니다",
            "This statement is not formatted. SELECT, INSERT, UPDATE, DELETE, MERGE, CREATE \
             TABLE, and CREATE VIEW are"
        ),
        FormatGap::Unreadable => tr!(
            "괄호의 짝이 맞지 않거나 너무 깊어 정리하지 못했습니다",
            "Not formatted because the parentheses do not match or are nested too deeply"
        ),
        FormatGap::Unsafe if dialect.is_none() => tr!(
            "DB마다 다르게 읽는 SQL이라 정리하지 않았습니다. 연결한 뒤 다시 정리하세요",
            "Not formatted because databases read this SQL differently. Connect, then format it \
             again"
        ),
        FormatGap::Unsafe => tr!(
            "정리하면 SQL의 뜻이 달라질 수 있어 그대로 두었습니다",
            "Left as it is because formatting could change what the SQL means"
        ),
    }
}

/// 에디터의 오른쪽 단추 메뉴. 단축키를 모르는 사람도 찾을 수 있게 앱의 명령을 GPUI Kit의 항목 앞에 둔다.
fn context_menu(menu: NativeMenu, state: &EditorState) -> NativeMenu {
    let capabilities = state.context_menu_capabilities();
    let locked = capabilities.is_disabled();
    let menu = menu
        .menu_with_disabled(
            tr!("실행 계획 보기", "Show query plan"),
            locked,
            Box::new(ShowPlan),
        )
        .menu_with_disabled(tr!("SQL 정리", "Format SQL"), locked, Box::new(FormatSql))
        .menu_with_disabled(
            tr!("줄 주석", "Toggle line comment"),
            locked,
            Box::new(ToggleLineComment),
        )
        .separator();
    default_context_menu(menu, capabilities)
}

/// 사용자가 실행을 요청했다(Ctrl+Enter).
pub struct RunRequested;

/// 사용자가 글을 바꿨다. 코드로 넣은 글(`restore`, `set_value`)에는 오지 않는다.
pub struct Edited;

/// 사용자가 이 자리(바이트)에 있는 이름의 정의를 열어 달라고 했다(F4, Ctrl+클릭, 메뉴, #167).
pub struct DefinitionRequested {
    pub offset: usize,
}

/// 에디터가 입력을 받는지. 시작할 때 이전 SQL을 되살리는 동안 잠근다(#50).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock {
    Open,
    Locked,
}

/// SQL 문법 강조가 켜진 코드 에디터.
pub struct SqlEditor {
    state: Entity<EditorState>,
    completion: Rc<SqlCompletion>,
    /// 채우는 중인 템플릿(#178).
    fill: Option<SnippetFill>,
    /// 지금 연결의 스키마 트리를 지켜본다. 불러오기가 끝나면 자동완성 메뉴를 다시 채운다.
    catalog_watch: Option<Subscription>,
    lock: Lock,
    _subscriptions: Vec<Subscription>,
    /// 시험 도구: `render`를 부른 횟수.
    #[cfg(test)]
    renders: usize,
}

impl EventEmitter<RunRequested> for SqlEditor {}
impl EventEmitter<Edited> for SqlEditor {}
impl EventEmitter<DefinitionRequested> for SqlEditor {}

impl SqlEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_keys(cx);
        let completion = Rc::new(SqlCompletion::new());
        let editor = cx.entity().downgrade();
        let state = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language("sql")
                .line_number(true)
                .placeholder(PLACEHOLDER.get());
            let lsp = state.lsp_mut();
            lsp.completion_provider = Some(completion.clone());
            lsp.set_completion_highlighter(Rc::new(highlight_typed));
            lsp.completion_menu.max_width = MENU_MAX_WIDTH;
            lsp.definition_provider = Some(Rc::new(DefinitionLinks::new(completion.clone())));
            // 정의는 에디터 밖(객체 패널)에 있다. Ctrl을 누르고 밑줄 친 이름을 클릭하면 그 자리만 받는다. 에디터를 고치는
            // 중에 불리므로 글은 이 일이 끝난 뒤에 읽는다.
            lsp.show_document = Some(Rc::new(move |link, window, cx| {
                if let Some(range) = link.selection {
                    let editor = editor.clone();
                    window.defer(cx, move |_, cx| {
                        editor
                            .update(cx, |editor, cx| editor.clicked_name(range.start, cx))
                            .ok();
                    });
                }
                true
            }));
            state
        });
        // 에디터는 Ctrl+Enter를 줄바꿈 없이 "제출"(PressEnter { secondary: true })로 보낸다. 자동완성 메뉴는
        // Ctrl+Enter를 받지 않고 넘긴다.
        let run = cx.subscribe(&state, |editor, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter {
                secondary: true, ..
            } => editor.request_run(cx),
            InputEvent::Change => {
                editor.follow_snippet(cx);
                cx.emit(Edited);
            }
            InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => {}
        });
        // GPUI Kit은 한글 조합 중에도 열린 메뉴를 닫지 않는다. 한국어 IME는 조합을 확정하면서 Enter도 넘기므로,
        // 메뉴가 열려 있으면 줄을 바꾸려던 Enter가 후보를 넣는다. 조합이 시작되면 닫는다.
        // 메뉴가 열려 있는지도 공급자에 적는다. 저절로 띄우기를 껐을 때 열린 메뉴만 이어 치는 글자로 채운다(#84).
        let composing = cx.observe_in(&state, window, |editor, state, window, cx| {
            let open = state.update(cx, |state, cx| {
                if state.completion_menu_state().open
                    && state.marked_text_range(window, cx).is_some()
                {
                    state.dismiss_completion_overlay(cx);
                }
                state.completion_menu_state().open
            });
            editor.completion.note_menu_open(open);
        });
        Self {
            state,
            completion,
            fill: None,
            catalog_watch: None,
            lock: Lock::Open,
            _subscriptions: vec![run, composing],
            #[cfg(test)]
            renders: 0,
        }
    }

    /// 연결의 스키마 트리로 자동완성 이름을 낸다. 트리가 바뀌면(불러오기가 끝나면) 기다리던 메뉴를 다시 채운다.
    pub fn set_catalog(
        &mut self,
        catalog: Entity<CatalogModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let watch = cx.observe_in(&catalog, window, |editor, _, window, cx| {
            editor.completion.refill(&editor.state, window, cx);
        });
        self.completion.set_catalog(Some(catalog), cx);
        self.catalog_watch = Some(watch);
    }

    /// 연결이 없다. 자동완성은 키워드만 낸다.
    pub fn clear_catalog(&mut self, cx: &mut Context<Self>) {
        self.completion.set_catalog(None, cx);
        self.catalog_watch = None;
    }

    /// `offset`(바이트)에 있는 이름(#167).
    pub fn name_at(&self, offset: usize, cx: &App) -> Option<NameSite> {
        self.completion
            .name_at(self.state.read(cx).text(), offset, cx)
    }

    /// Ctrl을 누르고 밑줄 친 이름을 클릭했다. `start`는 그 이름의 처음이다.
    fn clicked_name(&mut self, start: lsp_types::Position, cx: &mut Context<Self>) {
        let offset = self.state.read(cx).text().position_to_offset(&start);
        cx.emit(DefinitionRequested { offset });
    }

    /// F4와 오른쪽 단추 메뉴. GPUI Kit은 찾지 못하면 아무 일도 하지 않으므로 여기서 받아 이유를 알리게 한다.
    fn go_to_definition(&mut self, _: &GoToDefinition, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if !self.is_locked() {
            let offset = self.state.read(cx).cursor();
            cx.emit(DefinitionRequested { offset });
        }
    }

    /// Tab. 메뉴가 열려 있으면 Enter처럼 후보를 넣고 키를 여기서 멈춘다(메뉴가 키를 넘기도록 표시해 두어
    /// 멈추지 않으면 들여쓰기까지 된다). 닫혀 있으면 넘겨 GPUI Kit의 들여쓰기가 받는다.
    fn accept_completion(
        &mut self,
        _: &AcceptCompletion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let accepted = self.state.update(cx, |state, cx| {
            let enter = Enter {
                secondary: false,
                shift: false,
            };
            state.route_overlay_action(Box::new(enter), window, cx)
        });
        if accepted || self.move_in_snippet(Direction::Next, window, cx) {
            cx.stop_propagation();
        } else {
            cx.propagate();
        }
    }

    /// Shift+Tab. 템플릿을 채우는 중이면 앞 자리로 가고, 아니면 GPUI Kit의 내어쓰기로 넘긴다.
    fn previous_stop(&mut self, _: &PreviousStop, window: &mut Window, cx: &mut Context<Self>) {
        if self.move_in_snippet(Direction::Previous, window, cx) {
            cx.stop_propagation();
        } else {
            cx.propagate();
        }
    }

    /// 글이 바뀌었다. 템플릿을 넣었으면 첫 자리를 고르고, 채우는 중이면 자리를 맞춘다.
    fn follow_snippet(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let (text, cursor) = (state.text(), state.cursor());
        if let Some((start, snippet)) = self.completion.inserted_snippet(text, cursor) {
            let end = start + snippet.end;
            self.fill = SnippetFill::begin(text, start, &snippet);
            let first = self.fill.as_ref().map_or(end..end, SnippetFill::current);
            self.state
                .update(cx, |state, cx| state.set_selected_range(first, cx));
        } else if let Some(fill) = &mut self.fill
            && !fill.follow(text, cursor)
        {
            self.fill = None;
        }
    }

    /// 채우던 템플릿의 다른 자리로 간다. 채우는 중이 아니거나 커서가 지금 자리 밖이면 `false`이고 채우기를 그만둔다.
    fn move_in_snippet(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mut fill) = self.fill.take() else {
            return false;
        };
        let finished = self.state.update(cx, |state, cx| {
            commit_composition(state, window, cx);
            // 조합하던 글자는 여기서 확정해 아직 따라가지 않았다.
            if !fill.follow(state.text(), state.cursor()) {
                return None;
            }
            let step = fill.step(state.text(), &selected(state), direction)?;
            if !step.edits.is_empty() {
                state.begin_undo_group();
                for (range, text) in step.edits {
                    state.set_selected_range(range, cx);
                    state.replace(text, window, cx);
                }
                state.end_undo_group();
            }
            state.set_selected_range(step.select, cx);
            fill.settle(state.text());
            Some(step.finished)
        });
        if finished == Some(false) {
            self.fill = Some(fill);
        }
        finished.is_some()
    }

    /// Ctrl+Space. 이미 있는 후보가 하나뿐이면 메뉴 없이 바로 넣는다(DBeaver와 같다, 설정에서 끌 수 있다 #84).
    /// 아니면 메뉴를 띄운다. 한글을 조합하는 중이면 하지 않는다(GPUI Kit `show_completions`와 같다).
    fn trigger_completion(
        &mut self,
        _: &TriggerCompletion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let completion = self.completion.clone();
        self.state.update(cx, |state, cx| {
            if state.marked_text_range(window, cx).is_some() {
                return;
            }
            let suggestions =
                completion.suggest_now(state.text(), state.cursor(), Trigger::Invoked, cx);
            if let [item] = suggestions.items.as_slice()
                && suggestions.missing.is_empty()
                && AppSettings::completion(cx).single_insert
            {
                state.insert_completion(item, suggestions.typed.clone(), window, cx);
            } else {
                state.show_completions(window, cx);
            }
        });
    }

    /// Ctrl+/. 고른 줄마다 `-- `를 붙이거나 뗀다(core [`toggle_line_comments`]). 고른 곳과 커서는 같은 글에 남고, 한 번의
    /// 되돌리기로 되돌아간다. 조합 중인 한글은 먼저 확정한다.
    fn toggle_line_comment(
        &mut self,
        _: &ToggleLineComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_locked() {
            return;
        }
        self.completion.abandon(cx);
        self.state.update(cx, |state, cx| {
            commit_composition(state, window, cx);
            state.dismiss_completion_overlay(cx);
            let (ranges, reversed): (Vec<_>, Vec<_>) = state.selections().into_iter().unzip();
            let Some(edit) = toggle_line_comments(&state.value(), &ranges) else {
                return;
            };
            // 고른 곳을 바꾸기 전에 묶음을 열어야 되돌릴 때 처음 고른 곳으로 돌아간다.
            state.begin_undo_group();
            state.set_selected_range(edit.range, cx);
            state.replace(edit.text, window, cx);
            state.set_selections(edit.selections.into_iter().zip(reversed).collect(), cx);
            state.end_undo_group();
        });
    }

    /// Ctrl+Shift+F. 고른 문장들이나 커서가 있는 문장을 정리한다(core [`format_sql`]). 한 번의 되돌리기로 되돌아간다. 하지
    /// 못하면 까닭을 알린다. 조합 중인 한글은 먼저 확정한다.
    fn format_statements(&mut self, _: &FormatSql, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_locked() {
            return;
        }
        self.completion.abandon(cx);
        let dialect = self.completion.dialect(cx);
        let case = AppSettings::completion(cx).keyword_case.fixed();
        let outcome = self.state.update(cx, |state, cx| {
            commit_composition(state, window, cx);
            state.dismiss_completion_overlay(cx);
            format_sql(&state.value(), selected(state), dialect, case)
        });
        match outcome {
            FormatOutcome::Changed(edit) => self.state.update(cx, |state, cx| {
                // 고른 곳을 바꾸기 전에 묶음을 열어야 되돌릴 때 처음 고른 곳으로 돌아간다.
                state.begin_undo_group();
                state.set_selected_range(edit.range, cx);
                state.replace(edit.text, window, cx);
                state.set_selected_range(edit.selection, cx);
                state.end_undo_group();
            }),
            FormatOutcome::Unchanged => {}
            FormatOutcome::Skipped(gap) => {
                let text = format_gap_text(gap, dialect).into();
                let skipped = note(NotificationType::Warning, "format-skipped", text);
                window.push_notification(skipped.id::<FormatNote>(), cx);
            }
        }
    }

    /// 실행을 청한다(Ctrl+Enter, `실행` 단추). 열린 자동완성 메뉴를 닫고, 이름을 기다리던 요청도 버린다. 실행한 뒤 늦게 온
    /// 이름으로 메뉴가 뜨면 다음 Enter가 후보를 넣는다.
    pub fn request_run(&mut self, cx: &mut Context<Self>) {
        self.close_completion(cx);
        cx.emit(RunRequested);
    }

    /// 열린 자동완성 메뉴를 닫고, 이름을 기다리던 요청도 버린다.
    pub fn close_completion(&mut self, cx: &mut Context<Self>) {
        self.state
            .update(cx, EditorState::dismiss_completion_overlay);
        self.completion.abandon(cx);
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        gpui_kit::Focusable::focus_handle(self.state.read(cx), cx)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle(cx).is_focused(window)
    }

    pub fn text(&self, cx: &App) -> gpui_kit::SharedString {
        self.state.read(cx).value()
    }

    /// 보존할 커서(바이트 위치). 글은 [`Self::text`]로 복사 없이 받는다.
    pub fn cursor_offset(&self, cx: &App) -> usize {
        self.state.read(cx).cursor()
    }

    /// 글을 `text`로 바꾸고 커서를 `cursor`(바이트, 글자 경계)에 둔다. 되돌리기 기록을 비우고 [`Edited`]를
    /// 보내지 않는다(`EditorState::set_value`). 되살린 글이 되돌리기로 사라지지 않는다.
    pub fn restore(&self, text: &str, cursor: usize, window: &mut Window, cx: &mut App) {
        let text = text.to_owned();
        self.state.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.set_selected_range(cursor..cursor, cx);
        });
    }

    /// 입력을 막는다. 그리기에서 에디터 요소에 넘긴다(상태에 걸면 요소가 그릴 때 덮어쓴다).
    pub fn lock(&mut self, cx: &mut Context<Self>) {
        self.lock = Lock::Locked;
        cx.notify();
    }

    pub fn unlock(&mut self, cx: &mut Context<Self>) {
        self.lock = Lock::Open;
        cx.notify();
    }

    pub fn is_locked(&self) -> bool {
        self.lock == Lock::Locked
    }

    /// `render`를 부른 횟수.
    #[cfg(test)]
    pub fn renders(&self) -> usize {
        self.renders
    }

    /// 에디터 상태(테스트가 한글 조합을 흉내 낸다).
    #[cfg(test)]
    pub fn state(&self) -> &Entity<EditorState> {
        &self.state
    }

    /// 사용자가 친 것처럼 커서 자리에 `text`를 넣는다(입력 처리기 경로라 [`Edited`]가 온다).
    #[cfg(test)]
    pub fn type_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| {
            state.replace_text_in_range(None, text, window, cx);
        });
    }

    /// 선택 영역의 바이트 범위. 선택이 없으면 커서 위치의 빈 범위다. 커서가 여럿이면 활성 선택이다.
    /// 한글 조합 중이면 조합 중인 글자까지 넣는다.
    pub fn selection(&self, cx: &App) -> Range<usize> {
        selected(self.state.read(cx))
    }

    /// 커서를 (줄, 글자) 위치로 옮긴다. 둘 다 0부터 센다.
    pub fn move_cursor_to(&self, line: u32, column: u32, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| {
            state.set_cursor_position(
                gpui_kit::component::input::Position {
                    line,
                    character: column,
                },
                window,
                cx,
            );
        });
    }

    /// 선택 영역이 있으면 `text`로 바꾸고, 없으면 커서 자리에 넣는다. 커서는 넣은 글 끝에 둔다.
    ///
    /// 한글을 조합하는 중이면 조합 중인 글자를 먼저 확정한다. 확정하지 않으면 그 글자가 넣는 글로 바뀌어
    /// 사라진다. 한 번의 되돌리기로 되돌아간다.
    pub fn insert_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        let text = text.to_owned();
        self.state.update(cx, |state, cx| {
            commit_composition(state, window, cx);
            if state.selected_range().is_empty() {
                state.insert(text, window, cx);
            } else {
                state.replace(text, window, cx);
            }
        });
    }

    /// 커서가 있는 문장의 끝 뒤에 새 줄로 `statement`를 넣고 커서를 그 문장 끝에 둔다(core
    /// [`insert_after_statement`]). 그래서 바로 Ctrl+Enter로 넣은 문장을 실행한다.
    pub fn insert_statement(
        &self,
        statement: &str,
        dialect: SqlDialect,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.state.update(cx, |state, cx| {
            commit_composition(state, window, cx);
            let insertion =
                insert_after_statement(&state.value(), state.cursor(), statement, dialect);
            state.set_selected_range(insertion.at..insertion.at, cx);
            state.insert(insertion.text, window, cx);
        });
    }

    /// 커서 위치(줄, 글자).
    #[cfg(test)]
    pub fn cursor(&self, cx: &App) -> (u32, u32) {
        let position = self.state.read(cx).cursor_position();
        (position.line, position.character)
    }

    /// 글을 `text`로 바꾸고 커서를 `cursor`(바이트)에 둔다.
    #[cfg(test)]
    pub fn set_text(&self, text: &str, cursor: usize, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| {
            state.set_value(text.to_owned(), window, cx);
            state.set_selected_range(cursor..cursor, cx);
        });
    }

    /// 커서를 `cursor`(바이트)로 옮긴다.
    #[cfg(test)]
    pub fn set_cursor(&self, cursor: usize, cx: &mut App) {
        self.state
            .update(cx, |state, cx| state.set_selected_range(cursor..cursor, cx));
    }

    /// `range`(바이트)의 글이 그려진 자리. 화면에 없으면 `None`이다.
    #[cfg(test)]
    pub fn text_bounds(&self, range: &Range<usize>, cx: &App) -> Option<gpui_kit::Bounds<Pixels>> {
        self.state.read(cx).range_to_bounds(range)
    }

    /// 자동완성 메뉴의 판. 메뉴를 다시 채울 때마다 는다.
    #[cfg(test)]
    pub fn menu_revision(&self, cx: &App) -> u64 {
        self.state.read(cx).completion_menu_state().revision()
    }

    /// 열린 자동완성 메뉴의 후보 글자. 닫혀 있으면 빈 목록이다.
    #[cfg(test)]
    pub fn menu_labels(&self, cx: &App) -> Vec<String> {
        let menu = self.state.read(cx).completion_menu_state();
        if menu.open {
            menu.items.iter().map(|item| item.label.clone()).collect()
        } else {
            Vec::new()
        }
    }
}

/// 고른 곳. 없으면 커서 자리의 빈 범위다.
fn selected(state: &EditorState) -> Range<usize> {
    let range = state.selected_range();
    if range.is_empty() {
        let cursor = state.cursor();
        cursor..cursor
    } else {
        range
    }
}

/// 조합 중인 글자가 있으면 그대로 확정한다.
fn commit_composition(state: &mut EditorState, window: &mut Window, cx: &mut Context<EditorState>) {
    if state.marked_text_range(window, cx).is_some() {
        state.unmark_text(window, cx);
    }
}

impl Render for SqlEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.renders += 1;
        }
        div()
            .key_context("SqlEditor")
            .size_full()
            .on_action(cx.listener(Self::accept_completion))
            .on_action(cx.listener(Self::previous_stop))
            .on_action(cx.listener(Self::trigger_completion))
            .on_action(cx.listener(Self::toggle_line_comment))
            .on_action(cx.listener(Self::format_statements))
            .capture_action(cx.listener(Self::go_to_definition))
            // Esc는 에디터가 받아 메뉴를 닫는다. 여기서는 앞 단계에서 보기만 하고 이름을 기다리던 요청을 버린다.
            // 메뉴가 닫혀 있으면 템플릿 채우기도 그만둔다. 그 뒤의 Tab은 들여쓰기다.
            .capture_action(cx.listener(|editor, _: &Escape, _, cx| {
                editor.completion.abandon(cx);
                if !editor.state.read(cx).completion_menu_state().open {
                    editor.fill = None;
                }
            }))
            .child(
                Editor::new(&self.state)
                    .aria_label(tr!("SQL 에디터", "SQL editor"))
                    .disabled(self.is_locked())
                    .context_menu({
                        let state = self.state.clone();
                        move |menu, _, cx| context_menu(menu, state.read(cx))
                    })
                    .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use dadb_core::SqlDialect;
    use gpui_kit::component::input::EditorState;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Entity, EntityInputHandler as _, TestAppContext,
    };

    use super::SqlEditor;
    use crate::test_window::open_window;

    mod snippets;

    /// 실제 앱처럼 `Root`로 감싼 에디터 창을 연다.
    struct Harness {
        handle: AnyWindowHandle,
        view: Entity<SqlEditor>,
        state: Entity<EditorState>,
    }

    impl Harness {
        fn open(cx: &mut TestAppContext) -> Self {
            cx.update(gpui_kit::init);
            let (handle, view) =
                open_window(cx, |window, cx| cx.new(|cx| SqlEditor::new(window, cx)));
            let state = cx.update(|cx| view.read(cx).state.clone());
            Self {
                handle,
                view,
                state,
            }
        }

        /// IME가 조합 중인 글자를 바꿀 때처럼 표시된 조합 문자열을 교체한다.
        fn compose(&self, text: &str, cx: &mut TestAppContext) {
            cx.update_window(self.handle, |_, window, cx| {
                self.state.update(cx, |state, cx| {
                    state.replace_and_mark_text_in_range(None, text, None, window, cx);
                });
                window.render_frame(cx);
            })
            .unwrap();
        }

        /// IME가 조합을 끝내고 글자를 확정하거나, 조합 없이 글자를 넣을 때처럼 입력한다.
        fn commit(&self, text: &str, cx: &mut TestAppContext) {
            cx.update_window(self.handle, |_, window, cx| {
                self.state.update(cx, |state, cx| {
                    state.replace_text_in_range(None, text, window, cx);
                });
                window.render_frame(cx);
            })
            .unwrap();
        }

        fn marked_range(&self, cx: &mut TestAppContext) -> Option<Range<usize>> {
            cx.update_window(self.handle, |_, window, cx| {
                self.state
                    .update(cx, |state, cx| state.marked_text_range(window, cx))
            })
            .unwrap()
        }

        fn text(&self, cx: &mut TestAppContext) -> String {
            cx.update(|cx| self.view.read(cx).text(cx).to_string())
        }

        /// 글을 `text`로 바꾸고 `selection`(바이트 범위)을 고른다.
        fn set(&self, text: &str, selection: Range<usize>, cx: &mut TestAppContext) {
            cx.update_window(self.handle, |_, window, cx| {
                self.state.update(cx, |state, cx| {
                    state.set_value(text.to_owned(), window, cx);
                    state.set_selected_range(selection, cx);
                });
            })
            .unwrap();
        }

        fn cursor_offset(&self, cx: &mut TestAppContext) -> usize {
            cx.update(|cx| self.state.read(cx).cursor())
        }

        fn insert_text(&self, text: &str, cx: &mut TestAppContext) {
            cx.update_window(self.handle, |_, window, cx| {
                self.view
                    .update(cx, |editor, cx| editor.insert_text(text, window, cx));
                window.render_frame(cx);
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn insert_text_at_cursor(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.set("SELECT  FROM x", 7..7, cx);

        editor.insert_text("public.orders", cx);

        assert_eq!(editor.text(cx), "SELECT public.orders FROM x");
        assert_eq!(editor.cursor_offset(cx), 20);
    }

    #[gpui_kit::test]
    fn insert_text_replaces_selection(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.set("SELECT a FROM x", 7..8, cx);

        editor.insert_text("id", cx);

        assert_eq!(editor.text(cx), "SELECT id FROM x");
    }

    #[gpui_kit::test]
    fn insert_text_keeps_composed_syllable(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.compose("한", cx);

        editor.insert_text("x", cx);

        assert_eq!(editor.text(cx), "한x");
        assert_eq!(editor.marked_range(cx), None);
    }

    #[gpui_kit::test]
    fn insert_statement_goes_after_current_statement(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.set("SELECT 1", 0..0, cx);

        cx.update_window(editor.handle, |_, window, cx| {
            editor.view.update(cx, |view, cx| {
                view.insert_statement(
                    "SELECT * FROM public.users LIMIT 200;",
                    SqlDialect::Postgres,
                    window,
                    cx,
                );
            });
        })
        .unwrap();

        let expected = "SELECT 1;\nSELECT * FROM public.users LIMIT 200;";
        assert_eq!(editor.text(cx), expected);
        assert_eq!(editor.cursor_offset(cx), expected.len());
    }

    // ---- 줄 주석(#156). 어느 줄에 어떻게 붙이는지는 core의 시험이 본다.

    #[cfg(target_os = "macos")]
    const UNDO: &str = "cmd-z";
    #[cfg(not(target_os = "macos"))]
    const UNDO: &str = "ctrl-z";

    impl Harness {
        fn selections(&self, cx: &mut TestAppContext) -> Vec<(Range<usize>, bool)> {
            cx.update(|cx| self.state.read(cx).selections())
        }

        fn select(&self, selections: Vec<(Range<usize>, bool)>, cx: &mut TestAppContext) {
            cx.update(|cx| {
                self.state
                    .update(cx, |state, cx| state.set_selections(selections, cx));
            });
        }
    }

    #[gpui_kit::test]
    fn comment_key_toggles_the_cursor_line(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.set("SELECT 1;\nSELECT 2;", 13..13, cx);

        editor.keys(super::COMMENT_KEY, cx);
        assert_eq!(editor.text(cx), "SELECT 1;\n-- SELECT 2;");
        assert_eq!(editor.selections(cx), [(16..16, false)]);

        editor.keys(super::COMMENT_KEY, cx);
        assert_eq!(editor.text(cx), "SELECT 1;\nSELECT 2;");
        assert_eq!(editor.selections(cx), [(13..13, false)]);
    }

    /// 되돌리기 한 번이면 글과 고른 곳(방향까지)이 누르기 전으로 돌아간다. 그 앞에 친 글자는 남는다.
    #[gpui_kit::test]
    fn one_undo_restores_text_and_selection(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.set("SELECT a,\n  b\nFROM t", 20..20, cx);
        editor.type_text(";", cx);
        // 아래에서 위로 끌어 고른 것처럼 커서가 앞에 있다.
        editor.select(vec![(0..12, true)], cx);

        editor.keys(super::COMMENT_KEY, cx);
        assert_eq!(editor.text(cx), "-- SELECT a,\n--   b\nFROM t;");
        assert_eq!(editor.selections(cx), [(0..18, true)]);

        editor.keys(UNDO, cx);
        assert_eq!(editor.text(cx), "SELECT a,\n  b\nFROM t;");
        assert_eq!(editor.selections(cx), [(0..12, true)]);
    }

    #[gpui_kit::test]
    fn every_cursor_keeps_its_place(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.set("a\nb\nc", 0..0, cx);
        editor.select(vec![(5..5, false), (0..1, false)], cx);

        editor.keys(super::COMMENT_KEY, cx);

        assert_eq!(editor.text(cx), "-- a\nb\n-- c");
        assert_eq!(editor.selections(cx), [(11..11, false), (0..4, false)]);
    }

    #[gpui_kit::test]
    fn comment_key_keeps_composed_syllable(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.commit("SELECT ", cx);
        editor.compose("한", cx);

        editor.keys(super::COMMENT_KEY, cx);

        assert_eq!(editor.text(cx), "-- SELECT 한");
        assert_eq!(editor.marked_range(cx), None);
        // 이어서 치는 글자는 그 뒤에 들어간다.
        editor.commit("글", cx);
        assert_eq!(editor.text(cx), "-- SELECT 한글");
    }

    /// 바뀐 것으로 알려야 탭에 ●가 붙고 저장한다. 메뉴는 닫고 새로 띄우지 않는다.
    #[gpui_kit::test]
    fn comment_key_reports_an_edit_and_closes_the_menu(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.type_text("sel", cx);
        assert!(editor.menu_open(cx));
        let edits = editor.count_edits(cx);

        editor.keys(super::COMMENT_KEY, cx);

        assert_eq!(editor.text(cx), "-- sel");
        assert!(edits.get() > 0);
        assert!(!editor.menu_open(cx));
    }

    /// 이전 글을 되살리는 동안에는 글도 되돌리기 기록도 그대로다.
    #[gpui_kit::test]
    fn locked_editor_ignores_the_comment_key(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.set("SELECT 1", 3..3, cx);
        cx.update(|cx| editor.view.update(cx, SqlEditor::lock));
        cx.run_until_parked();

        editor.keys(super::COMMENT_KEY, cx);

        assert_eq!(editor.text(cx), "SELECT 1");
        assert_eq!(editor.selections(cx), [(3..3, false)]);
    }

    impl Harness {
        /// 이제부터 [`super::Edited`]를 센다.
        fn count_edits(&self, cx: &mut TestAppContext) -> std::rc::Rc<std::cell::Cell<usize>> {
            let edits = std::rc::Rc::new(std::cell::Cell::new(0));
            let counter = edits.clone();
            cx.update(|cx| {
                cx.subscribe(&self.view, move |_, _: &super::Edited, _| {
                    counter.set(counter.get() + 1);
                })
                .detach();
            });
            edits
        }

        /// 정리하지 못한 까닭으로 뜬 알림의 글.
        fn note(&self, cx: &mut TestAppContext) -> Option<String> {
            cx.update_window(self.handle, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find("format-skipped")
                    .and_then(|note| note.value().map(str::to_owned))
            })
            .unwrap()
        }
    }

    /// 정리해도 되돌리기 한 번이면 글과 고른 곳이 누르기 전으로 돌아간다. 그 앞에 친 글자는 남는다.
    #[gpui_kit::test]
    fn format_key_formats_the_cursor_statement(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.set("select 1;\nselect a from users where id=", 39..39, cx);
        editor.type_text("1", cx);

        editor.keys(super::FORMAT_KEY, cx);
        assert_eq!(
            editor.text(cx),
            "select 1;\nselect a\nfrom users\nwhere id = 1"
        );
        let end = editor.text(cx).len();
        assert_eq!(editor.selections(cx), [(end..end, false)]);

        editor.keys(UNDO, cx);
        assert_eq!(editor.text(cx), "select 1;\nselect a from users where id=1");
        assert_eq!(editor.selections(cx), [(40..40, false)]);
    }

    /// 고른 곳이 있으면 그 안의 문장을 모두 정리하고, 바뀐 글을 고른 채로 둔다.
    #[gpui_kit::test]
    fn format_key_formats_every_selected_statement(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.set("select a from t; select b from u;", 0..33, cx);

        editor.keys(super::FORMAT_KEY, cx);

        let text = "select a\nfrom t;\nselect b\nfrom u;";
        assert_eq!(editor.text(cx), text);
        assert_eq!(editor.selections(cx), [(0..text.len(), false)]);
    }

    #[gpui_kit::test]
    fn format_key_keeps_composed_syllable(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.commit("select a  as ", cx);
        editor.compose("한", cx);

        editor.keys(super::FORMAT_KEY, cx);

        assert_eq!(editor.text(cx), "select a as 한");
        assert_eq!(editor.marked_range(cx), None);
        editor.commit("글", cx);
        assert_eq!(editor.text(cx), "select a as 한글");
    }

    /// 바꿀 것이 없으면 바뀐 것으로 알리지 않는다. 저장된 파일의 탭에 ●가 붙지 않는다.
    #[gpui_kit::test]
    fn format_key_reports_only_real_changes(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.set("select a\nfrom t", 0..0, cx);
        let edits = editor.count_edits(cx);

        editor.keys(super::FORMAT_KEY, cx);
        assert_eq!(edits.get(), 0);
        assert_eq!(editor.note(cx), None);

        editor.set("select a from t", 0..0, cx);
        editor.keys(super::FORMAT_KEY, cx);
        assert!(edits.get() > 0);
    }

    /// 하지 못하면 글을 그대로 두고 까닭을 알린다. 여러 번 눌러도 알림은 하나다.
    #[gpui_kit::test]
    fn format_key_tells_why_nothing_happened(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        for (sql, said) in [
            ("select (a from t", "괄호의 짝이"),
            ("grant a to b", "이 문장은 정리하지 않습니다"),
            // 연결이 없으면 방언을 모른다. MySQL에서는 이름 하나인 글이다.
            ("select `a from b` from t", "연결한 뒤 다시"),
            ("", "정리할 문장이 없습니다"),
        ] {
            editor.set(sql, 0..0, cx);
            editor.keys(super::FORMAT_KEY, cx);
            editor.keys(super::FORMAT_KEY, cx);
            assert_eq!(editor.text(cx), sql);
            let note = editor.note(cx).unwrap_or_default();
            assert!(note.contains(said), "{sql}: {note}");
        }
    }

    #[gpui_kit::test]
    fn locked_editor_ignores_the_format_key(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        editor.set("select a from t", 3..3, cx);
        cx.update(|cx| editor.view.update(cx, SqlEditor::lock));
        cx.run_until_parked();

        editor.keys(super::FORMAT_KEY, cx);

        assert_eq!(editor.text(cx), "select a from t");
        assert_eq!(editor.note(cx), None);
    }

    // ---- 자동완성. 처음 다섯은 GPUI Kit 메뉴에 대한 가정이다(구현계획서 1단계 1번).

    impl Harness {
        fn focus(&self, cx: &mut TestAppContext) {
            cx.update_window(self.handle, |_, window, cx| {
                self.view.update(cx, |editor, cx| editor.focus(window, cx));
            })
            .unwrap();
            cx.run_until_parked();
        }

        /// 글자마다 IME 없이 넣는다(영문 키를 칠 때처럼).
        fn type_text(&self, text: &str, cx: &mut TestAppContext) {
            for ch in text.chars() {
                self.commit(&ch.to_string(), cx);
                cx.run_until_parked();
            }
        }

        /// 키를 누른다(공백으로 나눈 여러 키). GPUI Kit의 `press`를 쓴다. `simulate_keystrokes`는 Enter·Tab을
        /// 처리한 뒤에도 흉내 낸 IME 글자(`\n`, `\t`)를 다시 넣는데, 실제 플랫폼은 그러지 않는다.
        fn keys(&self, keys: &str, cx: &mut TestAppContext) {
            for key in keys.split(' ') {
                cx.update_window(self.handle, |_, window, cx| window.press(key, cx))
                    .unwrap();
                cx.run_until_parked();
            }
        }

        fn menu_open(&self, cx: &mut TestAppContext) -> bool {
            cx.update(|cx| self.state.read(cx).completion_menu_state().open)
        }

        fn menu_labels(&self, cx: &mut TestAppContext) -> Vec<String> {
            cx.update(|cx| {
                let menu = self.state.read(cx).completion_menu_state();
                if menu.open {
                    menu.items.iter().map(|item| item.label.clone()).collect()
                } else {
                    Vec::new()
                }
            })
        }

        /// `RunRequested`를 센다.
        fn count_runs(&self, cx: &mut TestAppContext) -> std::rc::Rc<std::cell::Cell<usize>> {
            let runs = std::rc::Rc::new(std::cell::Cell::new(0));
            let counter = runs.clone();
            cx.update(|cx| {
                cx.subscribe(&self.view, move |_, _: &super::RunRequested, _| {
                    counter.set(counter.get() + 1);
                })
                .detach();
            });
            runs
        }
    }

    #[gpui_kit::test]
    fn tab_accepts_only_when_menu_open(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);

        editor.type_text("sel", cx);
        assert!(editor.menu_open(cx));
        editor.keys("tab", cx);
        // 문장 맨 앞에서 소문자로 쳤으니 소문자로 넣는다(#65 25-13).
        assert_eq!(editor.text(cx), "select ");
        assert!(!editor.menu_open(cx));

        editor.set("", 0..0, cx);
        editor.keys("tab", cx);
        let indented = editor.text(cx);
        assert!(!indented.is_empty() && indented.chars().all(char::is_whitespace));
    }

    #[gpui_kit::test]
    fn space_closes_menu(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);

        editor.type_text("sel", cx);
        assert!(editor.menu_open(cx));
        editor.type_text(" ", cx);

        assert!(!editor.menu_open(cx));
        assert_eq!(editor.text(cx), "sel ");
    }

    #[gpui_kit::test]
    fn ctrl_enter_with_menu_open_runs_and_closes(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        let runs = editor.count_runs(cx);

        editor.type_text("sel", cx);
        assert!(editor.menu_open(cx));
        editor.keys("ctrl-enter", cx);

        assert_eq!(runs.get(), 1);
        assert!(!editor.menu_open(cx));
        assert_eq!(editor.text(cx), "sel");
    }

    #[gpui_kit::test]
    fn composition_closes_open_menu(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);

        editor.type_text("sel", cx);
        assert!(editor.menu_open(cx));
        editor.compose("ㅎ", cx);
        cx.run_until_parked();
        assert!(!editor.menu_open(cx));

        editor.commit("한", cx);
        cx.run_until_parked();
        editor.keys("enter", cx);
        assert_eq!(editor.text(cx), "sel한\n");
    }

    #[gpui_kit::test]
    fn refilled_menu_accepts_new_item(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);

        editor.type_text("sel", cx);
        assert!(editor.menu_open(cx));
        cx.update(|cx| {
            editor.state.update(cx, |state, cx| {
                let item = lsp_types::CompletionItem {
                    label: "SELECTED".to_owned(),
                    text_edit: Some(lsp_types::CompletionTextEdit::Edit(lsp_types::TextEdit {
                        range: lsp_types::Range {
                            start: lsp_types::Position::new(0, 0),
                            end: lsp_types::Position::new(0, 3),
                        },
                        new_text: "SELECTED ".to_owned(),
                    })),
                    ..Default::default()
                };
                state.present_completion_items(0, "sel", vec![item], cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(editor.menu_labels(cx), ["SELECTED"]);
        editor.keys("enter", cx);

        assert_eq!(editor.text(cx), "SELECTED ");
    }

    #[gpui_kit::test]
    fn typing_letters_opens_filtered_menu(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);

        editor.type_text("s", cx);
        assert!(editor.menu_open(cx));
        editor.type_text("el", cx);

        let labels = editor.menu_labels(cx);
        assert_eq!(labels[0], "select");
        assert!(
            labels
                .iter()
                .all(|label| label.to_ascii_lowercase().contains("sel"))
        );
    }

    #[gpui_kit::test]
    fn enter_accepts_candidate(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);

        editor.type_text("sel", cx);
        editor.keys("enter", cx);

        assert_eq!(editor.text(cx), "select ");
        assert!(!editor.menu_open(cx));
    }

    #[gpui_kit::test]
    fn exact_word_closes_menu_and_enter_breaks_line(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);

        editor.type_text("fro", cx);
        assert!(editor.menu_open(cx));
        editor.type_text("m", cx);
        assert!(!editor.menu_open(cx));
        editor.keys("enter", cx);

        assert_eq!(editor.text(cx), "from\n");
    }

    #[gpui_kit::test]
    fn escape_closes_menu_only(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);

        editor.type_text("sel", cx);
        editor.keys("escape", cx);

        assert!(!editor.menu_open(cx));
        assert_eq!(editor.text(cx), "sel");
    }

    #[gpui_kit::test]
    fn ctrl_space_opens_menu_without_typing(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.set("SELECT * ", 9..9, cx);
        editor.focus(cx);

        editor.keys("ctrl-space", cx);

        assert!(editor.menu_labels(cx).iter().any(|label| label == "FROM"));
    }

    #[gpui_kit::test]
    fn ctrl_space_inserts_single_candidate(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.set("selec", 5..5, cx);
        editor.focus(cx);

        editor.keys("ctrl-space", cx);

        assert_eq!(editor.text(cx), "select ");
        assert!(!editor.menu_open(cx));
    }

    #[gpui_kit::test]
    fn alias_then_enter_breaks_line(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        let sql = "SELECT * FROM users ";
        editor.set(sql, sql.len()..sql.len(), cx);
        editor.focus(cx);

        editor.type_text("u", cx);
        assert!(
            !editor.menu_open(cx),
            "별칭 자리에서는 저절로 띄우지 않는다"
        );
        editor.keys("enter", cx);

        assert_eq!(editor.text(cx), "SELECT * FROM users u\n");
    }

    #[gpui_kit::test]
    fn hangul_does_not_open_menu(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);

        for jamo in ["ㅎ", "하", "한"] {
            editor.compose(jamo, cx);
        }
        editor.commit("한", cx);
        cx.run_until_parked();

        assert!(!editor.menu_open(cx));
        assert_eq!(editor.text(cx), "한");
    }

    /// Microsoft IME로 "한글 "을 칠 때 에디터가 받는 호출 순서를 흉내 낸다.
    /// 실제 IME와 후보창은 거치지 않으므로 수동 확인을 대신하지 않는다.
    #[gpui_kit::test]
    fn hangul_composition_commits_every_syllable(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);

        for jamo in ["ㅎ", "하", "한"] {
            editor.compose(jamo, cx);
        }
        assert_eq!(editor.text(cx), "한");
        assert_eq!(editor.marked_range(cx), Some(0..1));

        editor.commit("한", cx);
        for jamo in ["ㄱ", "그", "글"] {
            editor.compose(jamo, cx);
        }
        editor.commit("글", cx);
        editor.commit(" ", cx);

        assert_eq!(editor.text(cx), "한글 ");
        assert_eq!(editor.marked_range(cx), None);
    }

    /// 큰 SQL을 넣고 한 번 그리는 데 걸리는 시간. 열기 크기 한도(`sql_file::OPEN_LIMIT_BYTES`)를 정할 때 썼다(#50).
    #[gpui_kit::test]
    #[ignore = "측정용(#50): cargo test -p dadb-app --release -- --ignored \
        large_sql_set_value_time --nocapture"]
    fn large_sql_set_value_time(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        let line = "INSERT INTO t (id, name, memo) VALUES (1, '가나다', 'abcdefghij');\n";
        for mb in [1_usize, 5, 10, 20] {
            let text = line.repeat(mb * 1024 * 1024 / line.len());
            let start = std::time::Instant::now();
            editor.set(&text, 0..0, cx);
            let set = start.elapsed();
            let start = std::time::Instant::now();
            cx.update_window(editor.handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            let draw = start.elapsed();
            println!("{mb} MB: set_value {set:?}, 첫 그리기 {draw:?}");
        }
    }

    /// 큰 SQL 전체를 골라 주석으로 바꾸고 되돌리는 시간(#156).
    #[gpui_kit::test]
    #[ignore = "측정용(#156): cargo test -p dadb-app --release -- --ignored \
        large_sql_comment_time --nocapture"]
    fn large_sql_comment_time(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.focus(cx);
        let line = "INSERT INTO t (id, name, memo) VALUES (1, '가나다', 'abcdefghij');\n";
        for lines in [100_usize, 10_000, 100_000] {
            let text = line.repeat(lines);
            for (what, picked) in [("한 줄", 0..0), ("전체", 0..text.len())] {
                editor.set(&text, picked, cx);
                let times = [(); 2].map(|()| {
                    let start = std::time::Instant::now();
                    cx.update_window(editor.handle, |_, window, cx| {
                        window.press(super::COMMENT_KEY, cx);
                        window.render_frame(cx);
                    })
                    .unwrap();
                    start.elapsed()
                });
                println!(
                    "{lines}줄, {what}: 붙이기 {:?}, 떼기 {:?}",
                    times[0], times[1]
                );
            }
            assert_eq!(editor.text(cx), text);
        }
    }
}
