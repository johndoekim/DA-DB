//! 서버에서 찾기 창의 데이터 탭(#168). 스키마 하나에서 고른 테이블들을 차례로 찾아본다.
//!
//! 테이블마다 조회 하나를 보내고 답을 받은 뒤 다음을 보낸다. 그 사이에 같은 연결의 다른 조회가 끼어들 수 있고, 멈추면 지금
//! 것만 취소하면 된다. 값은 가져오지 않고 맞은 열과 행 수만 받는다(core `find_value` 모듈).

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use dadb_core::{RelationInfo, RelationKind, Text, plural, tr, tr_format};
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IndexPath, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollStrategy, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, UniformListScrollHandle, WeakEntity, Window, div, px, uniform_list,
};

use super::run::{Outcome, Run, TABLE_SECONDS, outcome_text};
use super::{Found, NO_CATALOG_TEXT, OpenPicked, ROW_HEIGHT, failed_text};
use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::inquiry::{Answer, Inquiry, InquiryError};
use crate::live::LiveKey;
use crate::panel_rows::relation_kind_text;
use crate::query_state::{query_error_text, with_commas};
use crate::single_line::single_line_input;

/// 목록의 높이. 위에 고르는 줄이 더 있어 이름 탭보다 낮다.
const LIST_HEIGHT: f32 = 286.;

const VALUE_HINT: Text = Text::new("찾을 값", "Value to find");
const FILTER_HINT: Text = Text::new("테이블 이름으로 거르기", "Filter tables by name");
const SCHEMA_LABEL: Text = Text::new("스키마", "Schema");
/// 어느 열을 보는지.
const COLUMNS_TEXT: Text = Text::new(
    "텍스트와 숫자 열에서 찾습니다. 날짜, 참·거짓, 바이너리 열은 보지 않습니다",
    "Searches text and number columns. Date, boolean and binary columns are skipped",
);
const LOADING_TEXT: Text = Text::new("테이블 목록을 불러오는 중…", "Loading tables…");
const NO_TABLES_TEXT: Text = Text::new(
    "이 스키마에는 테이블이 없습니다",
    "This schema has no tables",
);
pub const CHOOSE_TEXT: Text = Text::new("찾아볼 테이블을 고르세요", "Choose the tables to search");

type SchemaSelect = SelectState<SearchableVec<SharedString>>;

/// 데이터 탭을 열 때 고를 곳(스키마나 테이블의 메뉴).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataStart {
    pub schema: Arc<str>,
    /// 이 테이블만 고른다. `None`이면 스키마의 테이블을 모두 고른다.
    pub relation: Option<Arc<str>>,
}

/// 불러오는 목록.
enum Listing<T> {
    NotAsked,
    Loading(Inquiry),
    Failed(String),
    Ready(T),
}

impl<T> Listing<T> {
    /// 불러오던 것이 있으면 거둔다.
    fn withdraw(&mut self, cx: &mut App) {
        if let Self::Loading(inquiry) = std::mem::replace(self, Self::NotAsked) {
            inquiry.withdraw(cx);
        }
    }

    fn waits_for(&self, id: LoadId) -> bool {
        matches!(self, Self::Loading(inquiry) if inquiry.id() == id)
    }
}

struct Table {
    name: Arc<str>,
    kind: RelationKind,
    chosen: bool,
}

/// 데이터 탭의 본문.
pub struct DataSearch {
    live: LiveKey,
    model: WeakEntity<CatalogModel>,
    text: Entity<InputState>,
    filter: Entity<InputState>,
    schema_select: Entity<SchemaSelect>,
    schemas: Listing<()>,
    /// 고른 스키마.
    schema: Option<Arc<str>>,
    tables: Listing<Vec<Table>>,
    /// 테이블 목록이 오면 이것만 고른다.
    wanted: Option<Arc<str>>,
    /// 이름으로 거른 뒤 보이는 테이블의 자리.
    shown: Vec<usize>,
    /// 찾는 중이거나 찾은 것. 있으면 테이블 대신 결과를 보인다.
    run: Option<Run>,
    /// 지금 테이블의 조회와 시간 제한.
    asked: Option<(Inquiry, Option<Task<()>>)>,
    selected: usize,
    table_scroll: UniformListScrollHandle,
    row_scroll: UniformListScrollHandle,
    _changes: [Subscription; 3],
}

impl EventEmitter<OpenPicked> for DataSearch {}

impl DataSearch {
    pub fn new(
        live: LiveKey,
        model: &Entity<CatalogModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx).placeholder(VALUE_HINT.get()));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(FILTER_HINT.get()));
        let schema_select = cx.new(|cx| {
            SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true)
        });
        let changes = [
            // 글이 찾은 것과 달라지면 Enter가 하는 일이 바뀐다.
            cx.observe(&text, |_, _, cx| cx.notify()),
            cx.subscribe(&filter, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.refilter(cx);
                }
            }),
            cx.subscribe_in(
                &schema_select,
                window,
                |view, _, event: &SelectEvent<SearchableVec<SharedString>>, window, cx| {
                    if let SelectEvent::Confirm(Some(schema)) = event {
                        view.wanted = None;
                        view.choose_schema(schema.as_ref().into(), window, cx);
                    }
                },
            ),
        ];
        Self {
            live,
            model: model.downgrade(),
            text,
            filter,
            schema_select,
            schemas: Listing::NotAsked,
            schema: None,
            tables: Listing::NotAsked,
            wanted: None,
            shown: Vec::new(),
            run: None,
            asked: None,
            selected: 0,
            table_scroll: UniformListScrollHandle::new(),
            row_scroll: UniformListScrollHandle::new(),
            _changes: changes,
        }
    }

    pub fn input(&self) -> &Entity<InputState> {
        &self.text
    }

    fn typed(&self, cx: &App) -> String {
        self.text.read(cx).value().trim().to_owned()
    }

    /// 입력한 글을 이미 찾았거나 찾는 중인지. 아니면 Enter가 찾는다.
    pub fn is_current(&self, cx: &App) -> bool {
        self.run.as_ref().is_some_and(|run| {
            *run.text == *self.typed(cx) && !run.is_lost() && !run.is_abandoned()
        })
    }

    fn is_searching(&self) -> bool {
        self.run.as_ref().is_some_and(Run::is_running)
    }

    /// 조회 하나를 보낸다. 트리 연결을 쓸 수 없으면 화면에 보일 이유를 돌려준다.
    fn ask(
        &self,
        load: LoadTarget,
        answered: impl Fn(&mut Self, LoadId, Answer, &mut Window, &mut Context<Self>) + Clone + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Inquiry, InquiryError> {
        let model = self.model.upgrade().ok_or(InquiryError::Closed)?;
        Inquiry::send(&model, load, window, cx, answered)
    }

    // ---- 스키마와 테이블 고르기

    /// 탭을 처음 보일 때 스키마 목록을 읽는다. 읽지 못했으면 다시 읽는다.
    pub fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.schemas, Listing::NotAsked | Listing::Failed(_)) {
            self.schemas = match self.ask(LoadTarget::Schemas, Self::schemas_arrived, window, cx) {
                Ok(inquiry) => Listing::Loading(inquiry),
                Err(error) => Listing::Failed(list_error_text(&error)),
            };
        }
        if matches!(self.tables, Listing::NotAsked | Listing::Failed(_))
            && let Some(schema) = self.schema.clone()
        {
            self.choose_schema(schema, window, cx);
        }
        cx.notify();
    }

    /// `start`의 스키마와 테이블을 고른다. 앞에서 찾은 것은 치운다.
    pub fn start_at(&mut self, start: DataStart, window: &mut Window, cx: &mut Context<Self>) {
        self.filter
            .update(cx, |filter, cx| filter.set_value("", window, cx));
        self.wanted = start.relation;
        self.choose_schema(Arc::clone(&start.schema), window, cx);
        let schema: SharedString = start.schema.into();
        self.schema_select.update(cx, |select, cx| {
            select.set_selected_value(&schema, window, cx);
        });
    }

    fn schemas_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.schemas.waits_for(id) {
            return;
        }
        let names: Vec<SharedString> = match answer {
            Ok(Loaded::Schemas(schemas)) => schemas
                .into_iter()
                .map(|schema| schema.name.to_string().into())
                .collect(),
            Ok(_) => return,
            Err(error) => {
                self.schemas = Listing::Failed(list_error_text(&error));
                cx.notify();
                return;
            }
        };
        self.schemas = Listing::Ready(());
        let first = self.schema.is_none().then(|| self.first_schema(&names, cx));
        let chosen = match &self.schema {
            Some(schema) => Some(SharedString::from(Arc::clone(schema))),
            None => first.clone().flatten(),
        };
        let at = chosen.and_then(|chosen| names.iter().position(|name| *name == chosen));
        self.schema_select.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(names), window, cx);
            select.set_selected_index(at.map(IndexPath::new), window, cx);
        });
        if let Some(Some(schema)) = first {
            self.choose_schema(schema.as_ref().into(), window, cx);
        }
        cx.notify();
    }

    /// 처음 고를 스키마: 서버가 이름을 찾는 첫 스키마, 없으면 목록의 첫 스키마.
    fn first_schema(&self, names: &[SharedString], cx: &App) -> Option<SharedString> {
        let model = self.model.upgrade()?;
        let path = model.read(cx).tree().search_path();
        path.iter()
            .find_map(|schema| names.iter().find(|name| ***name == **schema))
            .or_else(|| names.first())
            .cloned()
    }

    /// `schema`의 테이블 목록을 읽는다. 앞에서 찾은 것은 치운다.
    fn choose_schema(&mut self, schema: Arc<str>, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
        self.run = None;
        self.tables.withdraw(cx);
        self.shown.clear();
        let load = LoadTarget::Relations {
            schema: Arc::clone(&schema),
        };
        self.schema = Some(schema);
        self.tables = match self.ask(load, Self::tables_arrived, window, cx) {
            Ok(inquiry) => Listing::Loading(inquiry),
            Err(error) => Listing::Failed(list_error_text(&error)),
        };
        cx.notify();
    }

    fn tables_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tables.waits_for(id) {
            return;
        }
        self.tables = match answer {
            Ok(Loaded::Relations(relations)) => {
                let wanted = self.wanted.take();
                Listing::Ready(
                    relations
                        .into_iter()
                        .map(|relation| listed(relation, wanted.as_deref()))
                        .collect(),
                )
            }
            Ok(_) => return,
            Err(error) => Listing::Failed(list_error_text(&error)),
        };
        self.refilter(cx);
        // 메뉴에서 고른 테이블이 보이게 한다. 모두 고른 목록에서는 처음이다.
        let first = self
            .shown
            .iter()
            .position(|ix| self.tables().get(*ix).is_some_and(|table| table.chosen));
        self.table_scroll
            .scroll_to_item(first.unwrap_or(0), ScrollStrategy::Center);
    }

    fn tables(&self) -> &[Table] {
        match &self.tables {
            Listing::Ready(tables) => tables,
            Listing::NotAsked | Listing::Loading(_) | Listing::Failed(_) => &[],
        }
    }

    /// 입력한 이름이 든 테이블만 보인다.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value().trim().to_lowercase();
        self.shown = self
            .tables()
            .iter()
            .enumerate()
            .filter(|(_, table)| filter.is_empty() || table.name.to_lowercase().contains(&filter))
            .map(|(ix, _)| ix)
            .collect();
        cx.notify();
    }

    fn set_chosen(&mut self, ix: usize, chosen: bool, cx: &mut Context<Self>) {
        if let Listing::Ready(tables) = &mut self.tables
            && let Some(table) = tables.get_mut(ix)
        {
            table.chosen = chosen;
            cx.notify();
        }
    }

    /// 보이는 테이블을 모두 고르거나 뺀다.
    fn set_all(&mut self, chosen: bool, cx: &mut Context<Self>) {
        if let Listing::Ready(tables) = &mut self.tables {
            for ix in &self.shown {
                if let Some(table) = tables.get_mut(*ix) {
                    table.chosen = chosen;
                }
            }
            cx.notify();
        }
    }

    /// 고른 테이블들. 걸러져 보이지 않는 것도 든다.
    fn chosen(&self) -> impl Iterator<Item = &Table> {
        self.tables().iter().filter(|table| table.chosen)
    }

    // ---- 찾기

    /// 입력한 글로 고른 테이블들을 찾는다. 찾던 것이 있으면 거둔다.
    pub fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.typed(cx);
        let tables: Vec<Arc<str>> = self.chosen().map(|table| Arc::clone(&table.name)).collect();
        let Some(schema) = self.schema.clone() else {
            return;
        };
        if text.is_empty() || tables.is_empty() {
            return;
        }
        self.stop(cx);
        self.run = Some(Run::new(schema, &text, tables));
        self.selected = 0;
        self.row_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.ask_next(window, cx);
    }

    /// 다음 테이블을 묻는다. 남은 테이블이 없으면 아무것도 하지 않는다.
    fn ask_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(run) = &self.run else {
            return;
        };
        let Some(relation) = run.current().cloned() else {
            return;
        };
        let limited = run.is_limited();
        let Some(model) = self.model.upgrade() else {
            self.lose(&InquiryError::Closed);
            return;
        };
        let load = LoadTarget::Value {
            schema: Arc::clone(&run.schema),
            relation,
            text: Arc::clone(&run.text),
            dialect: model.read(cx).dialect(),
        };
        match self.ask(load, Self::value_arrived, window, cx) {
            Ok(inquiry) => {
                let id = inquiry.id();
                let limit = limited.then(|| Self::limit(id, window, cx));
                self.asked = Some((inquiry, limit));
            }
            Err(error) => self.lose(&error),
        }
    }

    /// [`TABLE_SECONDS`]가 지나면 `id` 조회를 건너뛴다.
    fn limit(id: LoadId, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let timer = cx
            .background_executor()
            .timer(Duration::from_secs(TABLE_SECONDS));
        cx.spawn_in(window, async move |view, cx| {
            timer.await;
            view.update_in(cx, |view, window, cx| view.skip(id, window, cx))
                .ok();
        })
    }

    fn skip(&mut self, id: LoadId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((inquiry, _)) = self.asked.take_if(|(asked, _)| asked.id() == id) {
            inquiry.withdraw(cx);
            if let Some(run) = &mut self.run {
                run.advance(Some(Outcome::TimedOut));
            }
            self.ask_next(window, cx);
        }
    }

    fn value_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.asked.take_if(|(asked, _)| asked.id() == id).is_none() {
            return;
        }
        let Some(run) = &mut self.run else {
            return;
        };
        match answer {
            Ok(Loaded::Value(found)) => run.answered(found),
            Ok(_) => return,
            Err(InquiryError::Query(error)) => {
                run.advance(Some(Outcome::Failed(query_error_text(&error))));
            }
            Err(error) => {
                self.lose(&error);
                cx.notify();
                return;
            }
        }
        self.ask_next(window, cx);
    }

    fn lose(&mut self, error: &InquiryError) {
        if let Some(run) = &mut self.run {
            run.lose(error.text(failed_text, NO_CATALOG_TEXT));
        }
    }

    /// 찾던 것을 멈춘다. 서버에서 돌고 있으면 취소한다. 찾은 것은 남는다.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some((inquiry, _)) = self.asked.take() {
            inquiry.withdraw(cx);
        }
        if let Some(run) = &mut self.run {
            run.stop();
            cx.notify();
        }
    }

    /// 결과를 치우고 테이블을 다시 고르게 한다. 고른 테이블은 그대로다.
    fn choose_again(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        self.run = None;
        cx.notify();
    }

    /// 고른 테이블에서 맞는 행을 모두 여는 요청. 찾지 못한 테이블이면 없다.
    pub fn rows_request(&self) -> Option<Found> {
        let row = self.run.as_ref()?.rows().get(self.selected)?;
        let Outcome::Found(found) = &row.outcome else {
            return None;
        };
        Some(Found::OpenData {
            live: self.live,
            name: row.table.to_string(),
            sql: found.open_sql.clone(),
        })
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        let last = self
            .run
            .as_ref()
            .map_or(0, |run| run.rows().len().saturating_sub(1));
        self.selected = row.min(last);
        self.row_scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    // ---- 그리기

    /// 목록 위의 한 줄.
    fn status(&self) -> Status {
        if let Some(run) = &self.run {
            return Status {
                text: run.summary(),
                failed: run.is_lost(),
            };
        }
        let quiet = |text: String| Status {
            text,
            failed: false,
        };
        match (&self.schemas, &self.tables) {
            (_, Listing::Failed(message)) | (Listing::Failed(message), Listing::NotAsked) => {
                Status {
                    text: message.clone(),
                    failed: true,
                }
            }
            (_, Listing::Ready(tables)) if tables.is_empty() => {
                quiet(NO_TABLES_TEXT.get().to_owned())
            }
            (_, Listing::Ready(_)) => quiet(chosen_text(self.chosen().count())),
            (_, Listing::Loading(_)) | (Listing::NotAsked | Listing::Loading(_), _) => {
                quiet(LOADING_TEXT.get().to_owned())
            }
            // 스키마가 하나도 없는 서버다.
            (Listing::Ready(()), Listing::NotAsked) => quiet(NO_TABLES_TEXT.get().to_owned()),
        }
    }

    fn render_tables(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.theme().muted_foreground;
        range
            .filter_map(|at| {
                let ix = *self.shown.get(at)?;
                let table = self.tables().get(ix)?;
                Some(
                    list_row(("find-table-row", at))
                        .test_support()
                        .child(
                            Checkbox::new(("find-table", at))
                                .label(table.name.to_string())
                                .checked(table.chosen)
                                .on_click(cx.listener(move |view, chosen: &bool, _, cx| {
                                    view.set_chosen(ix, *chosen, cx);
                                })),
                        )
                        .child(
                            Label::new(relation_kind_text(table.kind))
                                .id(("find-table-kind", at))
                                .text_xs()
                                .text_color(muted),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn render_results(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (selected_bg, muted, danger) = (theme.accent, theme.muted_foreground, theme.danger);
        let rows = self.run.as_ref().map_or(&[][..], Run::rows);
        range
            .filter_map(|ix| {
                let row = rows.get(ix)?;
                let color = match row.outcome {
                    Outcome::Found(_) => muted,
                    Outcome::Failed(_) | Outcome::TimedOut => danger,
                };
                Some(
                    list_row(("find-result", ix))
                        .test_support()
                        .when(self.selected == ix, |row| row.bg(selected_bg))
                        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                            view.clicked(ix, event, window, cx);
                        }))
                        .child(
                            Label::new(row.table.to_string())
                                .id(("find-result-table", ix))
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            Label::new(outcome_text(&row.outcome))
                                .id(("find-result-detail", ix))
                                .text_xs()
                                .text_color(color)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn clicked(
        &mut self,
        row: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(row, cx);
        // 누른 뒤에도 ↑·↓와 Enter가 목록에 닿게 입력란에 포커스를 둔다.
        self.text.update(cx, |text, cx| text.focus(window, cx));
        if event.click_count() >= 2 {
            cx.emit(OpenPicked);
        }
    }

    /// 찾기나 멈추기 단추.
    fn search_button(&self, cx: &mut Context<Self>) -> Button {
        if self.is_searching() {
            Button::new("find-stop")
                .label(tr!("멈추기", "Stop"))
                .on_click(cx.listener(|view, _, _, cx| view.stop(cx)))
        } else {
            Button::new("find-start")
                .label(tr!("찾기", "Find"))
                .disabled(self.typed(cx).is_empty() || self.chosen().next().is_none())
                .on_click(cx.listener(|view, _, window, cx| view.search(window, cx)))
        }
    }

    /// 스키마와 테이블 이름을 고르는 줄. 결과가 보이는 동안에는 다시 고르는 단추만 둔다.
    fn choosing_row(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.run.is_some() {
            return h_flex()
                .child(
                    Button::new("find-choose")
                        .label(tr!("테이블 다시 고르기", "Choose tables again"))
                        .on_click(cx.listener(|view, _, _, cx| view.choose_again(cx))),
                )
                .into_any_element();
        }
        let all = !self.shown.is_empty()
            && self
                .shown
                .iter()
                .all(|ix| self.tables().get(*ix).is_some_and(|table| table.chosen));
        h_flex()
            .gap_2()
            .items_center()
            .child(
                div().w(px(220.)).flex_none().child(
                    Select::new(&self.schema_select)
                        .id("find-schema")
                        .accessibility_label(SCHEMA_LABEL.get()),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .child(single_line_input(&self.filter).aria_label(FILTER_HINT.get())),
            )
            .child(
                Checkbox::new("find-all-tables")
                    .label(tr!("보이는 테이블 모두", "All listed"))
                    .checked(all)
                    .disabled(self.shown.is_empty())
                    .on_click(cx.listener(|view, chosen: &bool, _, cx| {
                        view.set_all(*chosen, cx);
                    })),
            )
            .into_any_element()
    }

    /// 상태 한 줄. 목록을 읽지 못했으면 다시 읽는 단추가 붙는다.
    fn status_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status();
        let theme = cx.theme();
        let color = if status.failed {
            theme.danger
        } else {
            theme.muted_foreground
        };
        h_flex()
            .gap_2()
            .items_center()
            .child(
                Label::new(status.text)
                    .id("find-status")
                    .text_xs()
                    .text_color(color),
            )
            .when(status.failed && self.run.is_none(), |row| {
                row.child(
                    Button::new("find-reload")
                        .label(tr!("다시 불러오기", "Load again"))
                        .on_click(cx.listener(|view, _, window, cx| view.prepare(window, cx))),
                )
            })
    }

    /// 입력란에 글을 넣는다(화면 테스트).
    #[cfg(test)]
    pub fn type_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.text
            .update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    }

    /// 테이블 이름을 거르는 입력란에 포커스를 준다(화면 테스트).
    #[cfg(test)]
    pub fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter
            .update(cx, |filter, cx| filter.focus(window, cx));
    }

    /// 스키마 상자에서 `schema`를 고른 것처럼 한다(화면 테스트).
    #[cfg(test)]
    pub fn pick_schema(&mut self, schema: &str, window: &mut Window, cx: &mut Context<Self>) {
        let schema = SharedString::from(schema.to_owned());
        self.schema_select.update(cx, |select, cx| {
            select.set_selected_value(&schema, window, cx);
            cx.emit(SelectEvent::Confirm(Some(schema)));
        });
    }

    /// 고른 스키마(화면 테스트).
    #[cfg(test)]
    pub fn picked_schema(&self, cx: &App) -> Option<String> {
        self.schema_select
            .read(cx)
            .selected_value()
            .map(ToString::to_string)
    }

    /// 보이는 줄들(화면 테스트). 고르는 동안에는 `[x] 이름`, 그 뒤에는 `이름 결과`다.
    #[cfg(test)]
    pub fn lines(&self) -> Vec<String> {
        match &self.run {
            Some(run) => run
                .rows()
                .iter()
                .map(|row| format!("{} {}", row.table, outcome_text(&row.outcome)))
                .collect(),
            None => self
                .shown
                .iter()
                .filter_map(|ix| self.tables().get(*ix))
                .map(|table| format!("[{}] {}", if table.chosen { "x" } else { " " }, table.name))
                .collect(),
        }
    }
}

/// 상태 줄의 글.
struct Status {
    text: String,
    failed: bool,
}

impl Render for DataSearch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let list = match &self.run {
            Some(run) => uniform_list(
                "find-results",
                run.rows().len(),
                cx.processor(|view, range: Range<usize>, _, cx| view.render_results(range, cx)),
            )
            .track_scroll(&self.row_scroll),
            None => uniform_list(
                "find-tables",
                self.shown.len(),
                cx.processor(|view, range: Range<usize>, _, cx| view.render_tables(range, cx)),
            )
            .track_scroll(&self.table_scroll),
        };
        v_flex()
            .gap_3()
            // 한 줄 입력란은 ↑·↓에 할 일이 없다. 결과에서 고르는 데 쓴다.
            .capture_action(cx.listener(|view, _: &MoveUp, _, cx| {
                view.select(view.selected.saturating_sub(1), cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|view, _: &MoveDown, _, cx| {
                view.select(view.selected + 1, cx);
                cx.stop_propagation();
            }))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(single_line_input(&self.text).aria_label(VALUE_HINT.get())),
                    )
                    .child(self.search_button(cx)),
            )
            .child(
                Label::new(COLUMNS_TEXT.get())
                    .id("find-columns-note")
                    .text_xs()
                    .text_color(muted),
            )
            .child(self.choosing_row(cx))
            .child(self.status_row(cx))
            .child(
                div()
                    .border_1()
                    .border_color(border)
                    .rounded_sm()
                    .child(list.h(px(LIST_HEIGHT))),
            )
    }
}

/// 목록 한 줄의 틀.
fn list_row(id: (&'static str, usize)) -> Stateful<Div> {
    h_flex()
        .id(id)
        .w_full()
        .h(px(ROW_HEIGHT))
        .px_2()
        .gap_3()
        .items_center()
}

/// 목록에 넣을 테이블. 뷰와 외부 테이블은 읽는 비용을 알 수 없어 처음에는 고르지 않는다.
fn listed(relation: RelationInfo, wanted: Option<&str>) -> Table {
    let chosen = match wanted {
        Some(wanted) => *relation.name == *wanted,
        None => matches!(
            relation.kind,
            RelationKind::Table | RelationKind::PartitionedTable
        ),
    };
    Table {
        name: relation.name.into(),
        kind: relation.kind,
        chosen,
    }
}

fn chosen_text(count: usize) -> String {
    if count == 0 {
        return CHOOSE_TEXT.get().to_owned();
    }
    let (shown, tables_en) = (with_commas(count), plural(count, "table", "tables"));
    tr_format!(
        "테이블 {shown}개에서 찾습니다. 큰 테이블은 끝까지 읽어야 해서 서버에 부담을 줄 수 있습니다",
        "Searches {shown} {tables_en}. Large ones are read to the end, which can load the server"
    )
}

fn list_error_text(error: &InquiryError) -> String {
    error.text(
        |message| {
            tr_format!(
                "테이블 목록을 불러오지 못했습니다: {message}",
                "Could not load the tables: {message}"
            )
        },
        NO_CATALOG_TEXT,
    )
}
