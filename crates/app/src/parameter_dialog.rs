//! `매개변수 값` 창(#165): 실행할 SQL의 매개변수마다 값과 넣는 방식을 받고, SQL에 들어갈 글을 바로 보인다.
//!
//! Enter와 실행 단추가 실행한다. 한국어 IME가 조합을 확정하며 넘기는 Enter에도 마지막 글자가 들어간 뒤 실행한다(폴더
//! 대화상자와 같다). 넣을 수 없는 값이 있으면 까닭을 보이고 그 칸으로 간다. 바깥을 눌러도 닫지 않는다(친 값이 사라진다).

use std::rc::Rc;

use dadb_core::{
    BoundSql, Parameter, ParameterError, ParameterKind, ParameterScope, ParameterValue, Parameters,
    SqlDialect, tr,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
    px,
};

use crate::confirm_dialog::close_finished;
use crate::dialog_style::{main_action, open_dialog};
use crate::run_guard::statement_preview;
use crate::run_text::RunText;
use crate::single_line::single_line_input;

/// 한 번에 값을 묻는 매개변수의 수. 넘으면 묻지 않고 실행하지 않는다.
pub const MAX_PARAMETERS: usize = 100;

/// 이름 칸의 폭.
const NAME_WIDTH: Pixels = px(120.);
/// 방식 칸의 폭.
const KIND_WIDTH: Pixels = px(128.);
/// 목록의 가장 큰 높이. 넘으면 스크롤한다.
const LIST_HEIGHT: Pixels = px(360.);

type KindSelect = SelectState<SearchableVec<&'static str>>;
type KindSelectEvent = SelectEvent<SearchableVec<&'static str>>;

/// 고르는 상자의 순서.
const KINDS: [ParameterKind; 4] = [
    ParameterKind::Auto,
    ParameterKind::Text,
    ParameterKind::Null,
    ParameterKind::Sql,
];

/// 넣는 방식의 이름.
pub fn kind_label(kind: ParameterKind) -> &'static str {
    match kind {
        ParameterKind::Auto => tr!("자동", "Auto"),
        ParameterKind::Text => tr!("글자", "Text"),
        ParameterKind::Null => "NULL",
        ParameterKind::Sql => tr!("SQL 그대로", "Raw SQL"),
    }
}

/// 창 하나의 내용.
pub struct ParameterRequest {
    pub text: RunText,
    /// `text`에서 찾은 것. 비어 있지 않다.
    pub parameters: Parameters,
    /// 칸의 처음 값. `parameters`의 목록과 같은 순서다.
    pub values: Vec<ParameterValue>,
    pub dialect: SqlDialect,
    /// 예상 실행 계획만 물으려는 것인지. 단추의 이름이 달라진다.
    pub estimates: bool,
}

/// 실행을 눌렀다. 넣은 값들과 값을 끼운 글을 받는다.
pub type OnRun = Rc<dyn Fn(Vec<(Parameter, ParameterValue)>, BoundSql, &mut Window, &mut App)>;

/// 매개변수 하나의 줄.
struct Row {
    /// `parameters` 목록의 번호.
    index: usize,
    /// 줄 위에 보일 문장. 문장마다 뜻이 다른 번호에서, 앞줄과 문장이 다를 때만 있다.
    statement: Option<SharedString>,
    name: SharedString,
    value: Entity<InputState>,
    kind_select: Entity<KindSelect>,
    kind: ParameterKind,
}

impl Row {
    fn entered(&self, cx: &App) -> ParameterValue {
        ParameterValue {
            kind: self.kind,
            text: self.value.read(cx).value().to_string(),
        }
    }
}

/// 값 칸들.
pub struct ParameterForm {
    request: ParameterRequest,
    rows: Vec<Row>,
    /// 넣을 수 없는 값이 있는데 실행을 눌렀는지. 그 전에는 빈 칸을 오류로 보이지 않는다.
    tried: bool,
    /// 칸 하나의 탓이 아닌 오류.
    error: Option<SharedString>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl ParameterForm {
    fn new(request: ParameterRequest, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        let rows = row_order(&request)
            .into_iter()
            .enumerate()
            .map(|(at, (index, statement))| {
                let known = request.values.get(index).cloned().unwrap_or_default();
                let ParameterValue { kind, text } = known;
                let value = cx.new(|cx| InputState::new(window, cx).default_value(text));
                subscriptions.push(cx.subscribe_in(
                    &value,
                    window,
                    move |form, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => form.changed(cx),
                        // Tab으로 옮겨 가면 보이지 않는 칸일 수 있다.
                        InputEvent::Focus => form.scroll.scroll_to_item(at),
                        InputEvent::PressEnter { .. } | InputEvent::Blur => {}
                    },
                ));
                let labels: Vec<&'static str> = KINDS.map(kind_label).to_vec();
                let selected = KINDS.iter().position(|item| *item == kind);
                let kind_select = cx.new(|cx| {
                    let selected = selected.map(IndexPath::new);
                    SelectState::new(SearchableVec::new(labels), selected, window, cx)
                });
                subscriptions.push(cx.subscribe_in(
                    &kind_select,
                    window,
                    move |form, _, event: &KindSelectEvent, _, cx| {
                        let SelectEvent::Confirm(Some(chosen)) = event else {
                            return;
                        };
                        if let Some(kind) =
                            KINDS.into_iter().find(|kind| kind_label(*kind) == *chosen)
                        {
                            form.rows[at].kind = kind;
                            form.changed(cx);
                        }
                    },
                ));
                Row {
                    index,
                    statement,
                    name: request.parameters.list()[index].name.clone().into(),
                    value,
                    kind_select,
                    kind,
                }
            })
            .collect();
        Self {
            request,
            rows,
            tried: false,
            error: None,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
    }

    /// `row`의 값이 SQL에 들어갈 글.
    fn sql_of(&self, row: &Row, cx: &App) -> Result<String, ParameterError> {
        row.entered(cx).to_sql(self.request.dialect)
    }

    /// 모든 값을 끼운다. 넣을 수 없는 값이 있으면 까닭을 보이고 그 칸으로 간 뒤 `None`이다.
    fn bind(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<BoundSql> {
        let mut values = vec![String::new(); self.rows.len()];
        for (at, row) in self.rows.iter().enumerate() {
            if let Ok(sql) = self.sql_of(row, cx) {
                values[row.index] = sql;
            } else {
                row.value.update(cx, |state, cx| state.focus(window, cx));
                self.scroll.scroll_to_item(at);
                self.tried = true;
                cx.notify();
                return None;
            }
        }
        let ParameterRequest {
            text,
            parameters,
            dialect,
            ..
        } = &self.request;
        match parameters.bind(text.source(), text.ranges(), &values, *dialect) {
            Ok(bound) => Some(bound),
            Err(error) => {
                self.error = Some(error.to_string().into());
                cx.notify();
                None
            }
        }
    }

    /// 넣은 값들.
    fn entered(&self, cx: &App) -> Vec<(Parameter, ParameterValue)> {
        let list = self.request.parameters.list();
        self.rows
            .iter()
            .map(|row| (list[row.index].clone(), row.entered(cx)))
            .collect()
    }

    /// `at`번째 줄의 방식을 고른 것처럼 한다. 고를 때처럼 `Confirm`을 보낸다.
    #[cfg(test)]
    pub fn choose_kind(
        &mut self,
        at: usize,
        kind: ParameterKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = KINDS.iter().position(|item| *item == kind);
        self.rows[at].kind_select.update(cx, |select, cx| {
            select.set_selected_index(index.map(IndexPath::new), window, cx);
            cx.emit(SelectEvent::Confirm(Some(kind_label(kind))));
        });
    }

    /// `at`번째 칸을 채운다.
    #[cfg(test)]
    pub fn fill(&mut self, at: usize, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = SharedString::from(text.to_owned());
        self.rows[at].value.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            cx.emit(InputEvent::Change);
        });
    }

    /// 줄마다 이름과 칸의 글.
    #[cfg(test)]
    pub fn shown(&self, cx: &App) -> Vec<(String, String)> {
        self.rows
            .iter()
            .map(|row| (row.name.to_string(), row.value.read(cx).value().to_string()))
            .collect()
    }

    fn render_row(&self, at: usize, row: &Row, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let (note, color) = match self.sql_of(row, cx) {
            Ok(sql) => (statement_preview(&sql).into(), muted),
            Err(ParameterError::Empty) if !self.tried => (SharedString::default(), muted),
            Err(error) => (error.to_string().into(), danger),
        };
        let fields = h_flex()
            .gap_2()
            .items_center()
            .child(
                div().w(NAME_WIDTH).flex_none().child(
                    Label::new(row.name.clone())
                        .id(("parameter-name", at))
                        .truncate(),
                ),
            )
            .child(
                div()
                    .id(("parameter-value", at))
                    .flex_1()
                    .min_w_0()
                    .child(
                        single_line_input(&row.value)
                            .aria_label(row.name.clone())
                            .disabled(row.kind == ParameterKind::Null),
                    )
                    .test_support(),
            )
            .child(
                div().w(KIND_WIDTH).flex_none().child(
                    Select::new(&row.kind_select)
                        .id(("parameter-kind", at))
                        .accessibility_label(tr!("넣는 방식", "How to insert it")),
                ),
            );
        v_flex()
            .gap_1()
            .when_some(row.statement.clone(), |list, statement| {
                list.child(
                    Label::new(statement)
                        .id(("parameter-statement", at))
                        .text_xs()
                        .text_color(muted)
                        .when(at > 0, Label::pt_2),
                )
            })
            .child(fields)
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w(NAME_WIDTH).flex_none())
                    .child(
                        div().flex_1().min_w_0().min_h_4().child(
                            Label::new(note)
                                .id(("parameter-sql", at))
                                .text_xs()
                                .text_color(color),
                        ),
                    ),
            )
            .into_any_element()
    }
}

/// 줄의 순서와 줄 위에 보일 문장. 이름이 있는 것이 먼저이고, 번호는 문장끼리 모은다. 문장이 하나면 나온 순서 그대로다.
fn row_order(request: &ParameterRequest) -> Vec<(usize, Option<SharedString>)> {
    let list = request.parameters.list();
    let mut order: Vec<usize> = (0..list.len()).collect();
    if request.text.ranges().len() < 2 {
        return order.into_iter().map(|index| (index, None)).collect();
    }
    let start = |index: usize| match &list[index].scope {
        ParameterScope::Shared => None,
        ParameterScope::Statement(range) => Some(range.start),
    };
    order.sort_by_key(|&index| start(index));
    let mut before = None;
    order
        .into_iter()
        .map(|index| {
            let changed = start(index) != before;
            before = start(index);
            let statement = match &list[index].scope {
                ParameterScope::Statement(range) if changed => request
                    .text
                    .source()
                    .get(range.clone())
                    .map(|sql| statement_preview(sql).into()),
                _ => None,
            };
            (index, statement)
        })
        .collect()
}

impl Render for ParameterForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let danger = cx.theme().danger;
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .enumerate()
            .map(|(at, row)| self.render_row(at, row, cx))
            .collect();
        v_flex()
            .gap_2()
            .child(
                div()
                    .id("parameter-list")
                    .max_h(LIST_HEIGHT)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
            .when_some(self.error.clone(), |form, error| {
                form.child(Label::new(error).id("parameter-error").text_color(danger))
            })
    }
}

/// 창을 열고 그 폼을 돌려준다. 실행(Enter 포함)을 누르고 모든 값을 끼울 수 있으면 창을 닫고 `on_run`을 부른다. 취소와
/// Esc는 아무것도 하지 않는다.
pub fn open_parameter_dialog(
    window: &mut Window,
    cx: &mut App,
    request: ParameterRequest,
    on_run: OnRun,
) -> Entity<ParameterForm> {
    let run = if request.estimates {
        tr!("계획 보기", "Show plan")
    } else {
        tr!("실행", "Run")
    };
    let form = cx.new(|cx| ParameterForm::new(request, window, cx));
    let content = form.clone();
    open_dialog(window, cx, move |dialog, _, _| {
        let form = content.clone();
        let on_run = Rc::clone(&on_run);
        dialog
            .title(tr!("매개변수 값", "Parameter values"))
            .overlay_closable(false)
            .w(px(560.))
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("parameter-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(main_action(
                        Button::new("parameter-run").primary().label(run),
                    )),
            )
            .on_ok(move |_, window, cx| {
                let Some(bound) = form.update(cx, |form, cx| form.bind(window, cx)) else {
                    return false;
                };
                // 이어서 확인 창이 열릴 수 있다.
                let closed = close_finished(window, cx);
                let entered = form.read(cx).entered(cx);
                on_run(entered, bound, window, cx);
                closed
            })
    });
    if let Some(first) = form.read(cx).rows.first().map(|row| row.value.clone()) {
        first.update(cx, |state, cx| {
            state.focus(window, cx);
            // 앞에 넣은 값이 있으면 그대로 실행하거나 바로 새로 친다.
            state.select_all(window, cx);
        });
    }
    form
}
