//! 테이블을 만들거나 구조를 바꾸는 창(#172). 열과 제약, 인덱스를 고른 다음, 실행할 SQL을 보이고 확인받는다.
//!
//! 고친 내용은 core의 [`TableDraft`]에 있고 문장도 core가 만든다. 이 창은 칸을 그 사본에 잇고, DB가 할 수 없는 칸을 끈다.
//! 실행은 [`crate::alter_dialog`]의 길을 쓴다.

mod columns;
mod keys;
mod review;

use std::sync::Arc;

use dadb_core::{
    DesignFeature, DraftProblem, SqlDialect, TableChange, TableDesign, TableDraft, Text,
    alter_table_sql, create_table_sql, supports, tr, tr_format,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{EditorState, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::TabBar;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    Styled as _, Subscription, TestSupportExt as _, Window, div, px,
};

use self::columns::ColumnEditor;
use self::keys::KeyEditor;
use crate::alter_dialog::{
    AlterActions, AlterForm, AlterPlace, Execution, RunButton, RunTone, open_alter, render_running,
    run_footer, script,
};
use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::confirm_dialog::close_finished;
use crate::dialog_style::dialog_body;
use crate::inquiry::{Answer, InquiryError};
use crate::live::LiveKey;
use crate::server_names::labeled_row;
use crate::session::AlterJob;
use crate::single_line::single_line_input;
use crate::tab_item::tab_item;
use crate::transfer::{Asked, place_line, render_problem};

/// 창의 너비.
const WIDTH: Pixels = px(800.);
/// 목록 한 줄의 높이.
const ROW_HEIGHT: f32 = 28.;
/// 목록에 한 번에 보이는 줄. 넘으면 스크롤한다.
const SHOWN_ROWS: u8 = 7;

const NO_TREE_TEXT: Text = Text::new(
    "트리 연결이 없어 읽을 수 없습니다",
    "This cannot be read because there is no tree connection",
);
const TABLE_GONE_TEXT: Text = Text::new(
    "테이블을 찾지 못했습니다. 트리를 새로고침하세요",
    "The table was not found. Refresh the tree",
);
const NAME: Text = Text::new("테이블 이름", "Table name");
const COMMENT: Text = Text::new("주석", "Comment");

/// 테이블을 만들거나 구조를 바꾸라는 요청. 트리 메뉴가 낸다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignRequest {
    pub live: LiveKey,
    pub schema: Arc<str>,
    /// 구조를 바꿀 테이블. 새 테이블이면 `None`이다.
    pub table: Option<Arc<str>>,
}

/// 창이 하는 일.
enum Work {
    Create,
    Change {
        table: Arc<str>,
        /// 창을 열 때의 구조.
        design: Asked<Box<TableDesign>>,
    },
}

/// 고르는 화면의 탭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DesignTab {
    Columns,
    Keys,
}

impl DesignTab {
    const ALL: [Self; 2] = [Self::Columns, Self::Keys];
}

/// 확인하는 화면.
struct Review {
    change: TableChange,
    editor: Entity<EditorState>,
}

/// 창의 내용.
pub struct TableForm {
    place: AlterPlace,
    schema: Arc<str>,
    work: Work,
    catalog: Option<Entity<CatalogModel>>,
    draft: TableDraft,
    /// 고치기 전의 사본. 바꾼 열을 가릴 때 쓴다.
    original: TableDraft,
    name: Entity<InputState>,
    comment: Entity<InputState>,
    tab: DesignTab,
    columns: ColumnEditor,
    keys: KeyEditor,
    review: Option<Review>,
    execution: Execution,
    _subscriptions: Vec<Subscription>,
}

impl TableForm {
    pub fn new(
        place: AlterPlace,
        request: DesignRequest,
        catalog: Option<Entity<CatalogModel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let DesignRequest { schema, table, .. } = request;
        let (name, on_name) = text_input(|form| &mut form.draft.name, window, cx);
        let (comment, on_comment) = text_input(|form| &mut form.draft.comment, window, cx);
        let (columns, on_columns) = ColumnEditor::new(window, cx);
        let (keys, on_keys) = KeyEditor::new(place.dialect, window, cx);
        let work = match table {
            None => Work::Create,
            Some(table) => {
                let load = LoadTarget::TableDesign {
                    schema: Arc::clone(&schema),
                    relation: Arc::clone(&table),
                };
                let arrived = Self::design_arrived;
                let design = Asked::ask(catalog.as_ref(), load, NO_TREE_TEXT, arrived, window, cx);
                Work::Change { table, design }
            }
        };
        cx.on_release(|form, cx| {
            if let Work::Change { design, .. } = &mut form.work {
                design.withdraw(cx);
            }
            form.keys.withdraw(cx);
        })
        .detach();
        let mut form = Self {
            place,
            schema,
            work,
            catalog,
            draft: TableDraft::default(),
            original: TableDraft::default(),
            name,
            comment,
            tab: DesignTab::Columns,
            columns,
            keys,
            review: None,
            execution: Execution::default(),
            _subscriptions: [on_name, on_comment]
                .into_iter()
                .chain(on_columns)
                .chain(on_keys)
                .collect(),
        };
        if form.is_new() {
            // 새 테이블은 빈 열 하나로 시작한다.
            let first = form.draft.add_column();
            form.original = form.draft.clone();
            form.select_column(Some(first), window, cx);
        }
        form
    }

    fn is_new(&self) -> bool {
        matches!(self.work, Work::Create)
    }

    fn dialect(&self) -> SqlDialect {
        self.place.dialect
    }

    fn supports(&self, feature: DesignFeature) -> bool {
        supports(self.dialect(), feature)
    }

    /// 창을 열 때의 구조. 새 테이블이거나 아직 읽지 못했으면 `None`이다.
    fn design(&self) -> Option<&TableDesign> {
        match &self.work {
            Work::Create => None,
            Work::Change { design, .. } => design.ready().map(|design| &**design),
        }
    }

    /// 이미 있는 테이블의 제약을 바꿀 수 없는 DB인지.
    fn constraints_locked(&self) -> bool {
        !self.is_new() && !self.supports(DesignFeature::ChangeConstraints)
    }

    fn design_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Work::Change { design, .. } = &mut self.work else {
            return;
        };
        if !design.waits_for(id) {
            return;
        }
        *design = match answer {
            Ok(Loaded::TableDesign(Some(design))) => {
                self.draft = design.draft();
                self.original = self.draft.clone();
                Asked::Ready(design)
            }
            Ok(_) => Asked::Failed(TABLE_GONE_TEXT.get().into()),
            Err(error) => failed(&error),
        };
        for (input, text) in [
            (&self.name, &self.draft.name),
            (&self.comment, &self.draft.comment),
        ] {
            let text = text.clone();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        let first = self.draft.columns.first().map(|column| column.id);
        self.select_column(first, window, cx);
        cx.notify();
    }

    /// 사용자가 무엇이든 바꿨다. 앞서 알린 문제를 지운다.
    fn edited(&mut self, cx: &mut Context<Self>) {
        self.execution.clear_problem();
        cx.notify();
    }

    fn set_tab(&mut self, tab: DesignTab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    /// 고친 내용으로 만든 문장.
    fn change(&self) -> Result<TableChange, DraftProblem> {
        match self.design() {
            Some(design) => alter_table_sql(design, &self.draft, self.dialect()),
            None => create_table_sql(&self.schema, &self.draft, self.dialect()),
        }
    }

    /// 확인하는 화면으로 간다. 문장을 만들 수 없으면 이유를 보이고, 고칠 곳이 있는 탭과 열을 고른다.
    fn go_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_continue() {
            return;
        }
        match self.change() {
            Err(problem) => {
                if let Some(column) = columns::troubled(&self.draft, &problem) {
                    self.tab = DesignTab::Columns;
                    self.select_column(Some(column), window, cx);
                } else if keys::is_about_keys(&problem) {
                    self.tab = DesignTab::Keys;
                }
                self.set_problem(problem.text(), cx);
            }
            Ok(change) if change.statements.is_empty() => {
                self.set_problem(tr!("바꾼 내용이 없습니다", "Nothing has been changed"), cx);
            }
            Ok(change) => {
                let sql = script(&change.statements);
                let editor = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language("sql")
                        .line_number(true)
                        .default_value(sql)
                });
                self.execution.clear_problem();
                self.review = Some(Review { change, editor });
                cx.notify();
            }
        }
    }

    /// 고르는 화면으로 돌아간다.
    fn go_back(&mut self, cx: &mut Context<Self>) {
        self.review = None;
        self.edited(cx);
    }

    /// 고를 수 있는 상태인지. 구조를 읽는 중이거나 읽지 못했으면 아니다.
    fn can_continue(&self) -> bool {
        self.is_new() || self.design().is_some()
    }

    /// 테이블 이름과 주석, 열이나 제약의 화면.
    fn render_design(&self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = TabBar::new("design-tabs")
            .selected_index(usize::from(self.tab == DesignTab::Keys))
            .children(DesignTab::ALL.map(|tab| tab_item().label(self.tab_text(tab))))
            .on_click(cx.listener(|form, index: &usize, _, cx| {
                if let Some(tab) = DesignTab::ALL.get(*index) {
                    form.set_tab(*tab, cx);
                }
            }));
        let comment = self.supports(DesignFeature::Comments).then(|| {
            half(
                COMMENT.get(),
                single_line_input(&self.comment).id("design-comment"),
            )
        });
        let content = match self.tab {
            DesignTab::Columns => self.render_columns(cx),
            DesignTab::Keys => self.render_keys(cx),
        };
        dialog_body()
            .child(
                pair_row()
                    .child(half(
                        NAME.get(),
                        single_line_input(&self.name).id("design-name"),
                    ))
                    .children(comment),
            )
            .child(div().id("design-tab-bar").test_support().child(tabs))
            .child(content)
            .into_any_element()
    }

    fn tab_text(&self, tab: DesignTab) -> String {
        match tab {
            DesignTab::Columns => {
                let count = self.draft.columns.len();
                tr_format!("열 {count}", "Columns {count}")
            }
            DesignTab::Keys => {
                let kept = self.design().map_or(0, |design| {
                    (design.constraints.len() - self.draft.dropped_constraints.len())
                        + (design.indexes.len() - self.draft.dropped_indexes.len())
                });
                let count = kept + self.draft.keys.len();
                tr_format!("제약과 인덱스 {count}", "Constraints and indexes {count}")
            }
        }
    }
}

impl AlterForm for TableForm {
    fn place(&self) -> &AlterPlace {
        &self.place
    }

    fn title(&self) -> SharedString {
        if self.is_new() {
            tr!("테이블 만들기", "Create table").into()
        } else {
            tr!("구조 바꾸기", "Change structure").into()
        }
    }

    fn execution(&self) -> &Execution {
        &self.execution
    }

    fn execution_mut(&mut self) -> &mut Execution {
        &mut self.execution
    }

    /// 확인하는 화면에서 본 문장 그대로다.
    fn job(&self) -> Option<AlterJob> {
        let review = self.review.as_ref()?;
        Some(AlterJob {
            statements: review.change.statements.clone(),
            seen: self.design().map(|design| Box::new(design.clone())),
        })
    }

    fn run_button(&self) -> RunButton {
        let loses = self.review.as_ref().is_some_and(|review| {
            !review.change.dropped_columns.is_empty() || !review.change.dropped_keys.is_empty()
        });
        RunButton {
            label: if self.is_new() {
                tr!("만들기", "Create")
            } else {
                tr!("바꾸기", "Apply")
            },
            tone: if loses {
                RunTone::Danger
            } else {
                RunTone::Plain
            },
        }
    }

    fn done_text(&self) -> String {
        let (schema, name) = (&self.schema, self.draft.name.trim());
        match &self.work {
            Work::Create => tr_format!(
                "테이블을 만들었습니다: {schema}.{name}",
                "Created table: {schema}.{name}"
            ),
            Work::Change { .. } => tr_format!(
                "테이블의 구조를 바꿨습니다: {schema}.{name}",
                "Changed table structure: {schema}.{name}"
            ),
        }
    }

    fn first_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.is_new().then(|| self.name.focus_handle(cx))
    }

    fn footer(form: &Entity<Self>, actions: &AlterActions<Self>, cx: &App) -> DialogFooter {
        let state = form.read(cx);
        if state.review.is_some() {
            let form_back = form.clone();
            let back = Button::new("design-back")
                .label(tr!("이전", "Back"))
                .on_click(move |_, _, cx| form_back.update(cx, Self::go_back));
            return run_footer(form, actions, Some(back), cx);
        }
        let next = form.clone();
        DialogFooter::new()
            .child(
                Button::new("alter-cancel")
                    .label(tr!("취소", "Cancel"))
                    .on_click(|_, window, cx| {
                        close_finished(window, cx);
                    }),
            )
            .child(
                Button::new("design-next")
                    .primary()
                    .label(tr!("다음", "Next"))
                    .disabled(!state.can_continue())
                    .on_click(move |_, window, cx| {
                        next.update(cx, |form, cx| form.go_review(window, cx));
                    }),
            )
    }

    /// 확인하는 화면에서는 앞 화면으로 돌아간다. 고친 것이 있으면 한 번 눌러서는 닫지 않는다.
    fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.execution.is_running() {
            self.cancel(cx);
            return false;
        }
        if self.review.is_some() {
            self.go_back(cx);
            return false;
        }
        if self.draft != self.original {
            self.set_problem(
                tr!(
                    "바꾼 내용이 있습니다. 버리려면 취소를 누르세요",
                    "You have changes. Choose Cancel to discard them"
                ),
                cx,
            );
            return false;
        }
        true
    }
}

impl Render for TableForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.execution.is_running() {
            return render_running(&self.execution, cx);
        }
        let (connection, schema) = (&self.place.connection, &self.schema);
        let place = match &self.work {
            Work::Create => format!("{connection} · {schema}"),
            Work::Change { table, .. } => format!("{connection} · {schema}.{table}"),
        };
        let theme = cx.theme();
        let state = |text: SharedString, color| {
            Label::new(text)
                .id("design-state")
                .text_color(color)
                .into_any_element()
        };
        let content = match (&self.review, &self.work) {
            (Some(review), _) => self.render_review(review, cx),
            (
                None,
                Work::Change {
                    design: Asked::Failed(reason),
                    ..
                },
            ) => state(reason.clone(), theme.danger),
            (None, Work::Change { design, .. }) if design.ready().is_none() => state(
                tr!("테이블의 구조를 읽는 중…", "Reading the table structure…").into(),
                theme.muted_foreground,
            ),
            (None, _) => self.render_design(cx),
        };
        dialog_body()
            .child(place_line(
                ("alter-place", "alter-tag"),
                self.place.tag,
                place,
                cx,
            ))
            .child(content)
            .children(render_problem(self.execution.problem(), cx))
            .into_any_element()
    }
}

/// 창을 연다.
pub fn open_table(
    form: &Entity<TableForm>,
    actions: AlterActions<TableForm>,
    window: &mut Window,
    cx: &mut App,
) {
    open_alter(form, actions, WIDTH, window, cx);
}

/// 한 줄 입력칸과, 사용자가 치면 `slot`에 옮겨 적는 구독.
fn text_input(
    slot: fn(&mut TableForm) -> &mut String,
    window: &mut Window,
    cx: &mut Context<TableForm>,
) -> (Entity<InputState>, Subscription) {
    typed_input(move |form, text| *slot(form) = text, window, cx)
}

/// 한 줄 입력칸과, 사용자가 치면 `write`를 부르는 구독. 앱이 채울 때는 부르지 않는다.
fn typed_input(
    write: impl Fn(&mut TableForm, String) + 'static,
    window: &mut Window,
    cx: &mut Context<TableForm>,
) -> (Entity<InputState>, Subscription) {
    let input = cx.new(|cx| InputState::new(window, cx));
    let subscription = cx.subscribe(&input, move |form, input, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            write(form, input.read(cx).value().to_string());
            form.edited(cx);
        }
    });
    (input, subscription)
}

/// 두 칸을 나란히 두는 줄.
fn pair_row() -> Div {
    gpui_kit::component::h_flex().gap_4().items_center()
}

/// 이름표가 있는 칸 하나. 줄의 반을 차지한다.
fn half(label: &'static str, field: impl IntoElement) -> Div {
    labeled_row(label)
        .flex_1()
        .min_w_0()
        .child(div().flex_1().min_w_0().child(field))
}

fn failed<T>(error: &InquiryError) -> Asked<T> {
    Asked::Failed(error.text(str::to_owned, NO_TREE_TEXT).into())
}
