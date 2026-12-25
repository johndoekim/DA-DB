//! 결과 거르기 줄(#67): 열·조건을 고르고 값을 넣어 조건을 더한다. 줄은 고른 것만 들고, 건 조건은 결과 패널이
//! 보이는 탭의 표에 든다(칩도 결과 패널이 그린다). 줄 뷰는 처음 열 때 만든다.

use dadb_core::{ColumnKind, FilterError, FilterOp, RowFilter, Text, tr};
use gpui_kit::component::IndexPath;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};

use crate::language::width_by_language;
use crate::single_line::single_line_input;

/// 값 칸의 접근성 이름. 한글 입력 확인(`check_ime.ps1`)이 이 이름으로 칸을 찾는다.
pub const VALUE_LABEL: Text = Text::new("필터 값", "Filter value");
/// 열 고르기의 접근성 이름.
pub const COLUMN_LABEL: Text = Text::new("필터 열", "Filter column");
/// 조건 고르기의 접근성 이름.
pub const OP_LABEL: Text = Text::new("필터 조건", "Filter condition");

/// 칩에 보일 넣은 값의 최대 글자 수. 넘으면 자르고 `…`를 붙인다.
const CHIP_OPERAND_MAX_CHARS: usize = 30;

/// 줄이 결과 패널에 바라는 일.
#[derive(Debug, Clone)]
pub enum FilterBarEvent {
    /// 조건을 더한다.
    Add(RowFilter),
}

/// 열 고르기의 한 항목이 가리키는 열.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnChoice {
    /// 결과 열 번호.
    pub col: usize,
    pub kind: ColumnKind,
}

/// 열 고르기의 한 항목. 이름이 같은 열이 있어도 결과 열 번호로 가린다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnItem {
    pub name: SharedString,
    pub choice: ColumnChoice,
}

impl SelectItem for ColumnItem {
    type Value = ColumnChoice;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.choice
    }
}

/// 조건 고르기의 한 항목.
#[derive(Debug, Clone, Copy)]
struct OpItem(FilterOp);

impl SelectItem for OpItem {
    type Value = FilterOp;

    fn title(&self) -> SharedString {
        SharedString::new_static(self.0.label())
    }

    fn value(&self) -> &Self::Value {
        &self.0
    }
}

type ColumnSelect = SelectState<SearchableVec<ColumnItem>>;
type OpSelect = SelectState<SearchableVec<OpItem>>;

/// 거르기 줄.
pub struct FilterBar {
    column: Entity<ColumnSelect>,
    /// 열 고르기 항목(보이는 열 순서). 이름까지 같은 목록이면 다시 채우지 않는다.
    columns: Vec<ColumnItem>,
    op: Entity<OpSelect>,
    value: Entity<InputState>,
    /// 조건을 만들지 못한 까닭.
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FilterBarEvent> for FilterBar {}

impl FilterBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let column = cx.new(|cx| {
            SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true)
        });
        let op = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(FilterOp::ALL.map(OpItem).to_vec()),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let value = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("값", "Value")));
        let subscriptions = vec![
            cx.subscribe_in(
                &value,
                window,
                |bar, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => bar.add(window, cx),
                    InputEvent::Change => bar.clear_error(cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            ),
            cx.subscribe(&op, |bar, _, _: &SelectEvent<SearchableVec<OpItem>>, cx| {
                bar.clear_error(cx);
                // 값 칸을 쓸 수 있는지가 바뀐다.
                cx.notify();
            }),
            cx.subscribe(
                &column,
                |bar, _, _: &SelectEvent<SearchableVec<ColumnItem>>, cx| bar.clear_error(cx),
            ),
        ];
        Self {
            column,
            columns: Vec::new(),
            op,
            value,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// 열 고르기를 `items`(보이는 열 순서)로 채운다. 고른 열이 남아 있으면 그대로 두고, 없으면 첫 열을 고른다.
    pub fn set_columns(
        &mut self,
        items: Vec<ColumnItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 열 번호와 종류가 같아도 이름이 바뀌었으면(다른 쿼리) 다시 채운다.
        if items == self.columns {
            return;
        }
        let kept = self.picked_column(cx);
        let pick = kept
            .filter(|kept| items.iter().any(|item| item.choice == *kept))
            .or_else(|| items.first().map(|item| item.choice));
        self.columns.clone_from(&items);
        self.column.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(items), window, cx);
            match pick {
                Some(choice) => select.set_selected_value(&choice, window, cx),
                None => select.set_selected_index(None, window, cx),
            }
        });
    }

    /// 결과 열 `col`을 고른다. 열 고르기에 없으면 그대로 둔다.
    pub fn pick_column(&mut self, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(choice) = self
            .columns
            .iter()
            .map(|item| item.choice)
            .find(|choice| choice.col == col)
        {
            self.column.update(cx, |select, cx| {
                select.set_selected_value(&choice, window, cx);
            });
        }
    }

    /// 값 칸에 포커스를 준다.
    pub fn focus_value(&self, window: &mut Window, cx: &mut App) {
        self.value.update(cx, |value, cx| value.focus(window, cx));
    }

    /// 조건 고르기에서 `op`를 고른다(테스트용, 목록을 열지 않는다).
    #[cfg(test)]
    pub fn choose_op(&mut self, op: FilterOp, window: &mut Window, cx: &mut Context<Self>) {
        self.op
            .update(cx, |select, cx| select.set_selected_value(&op, window, cx));
        cx.notify();
    }

    /// 고른 열(결과 열 번호)과 조건.
    #[cfg(test)]
    pub fn picked(&self, cx: &App) -> (Option<usize>, FilterOp) {
        (
            self.picked_column(cx).map(|choice| choice.col),
            self.picked_op(cx),
        )
    }

    /// 값 칸의 글.
    #[cfg(test)]
    pub fn value_text(&self, cx: &App) -> String {
        self.value.read(cx).value().to_string()
    }

    fn picked_column(&self, cx: &App) -> Option<ColumnChoice> {
        self.column.read(cx).selected_value().copied()
    }

    fn picked_op(&self, cx: &App) -> FilterOp {
        self.op
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(FilterOp::Equal)
    }

    fn clear_error(&mut self, cx: &mut Context<Self>) {
        if self.error.take().is_some() {
            cx.notify();
        }
    }

    /// 고른 열·조건과 값으로 조건을 만들어 결과 패널에 보낸다. 만들지 못하면 까닭을 보인다.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = self.picked_column(cx) else {
            return;
        };
        let op = self.picked_op(cx);
        let operand = self.value.read(cx).value();
        // 줄에서 값을 비운 채 더하면 실수로 본다. 빈 글자로 거르기는 빈 셀의 우클릭 메뉴로 한다.
        let made = if op.needs_operand() && operand.is_empty() {
            Err(FilterError::Empty)
        } else {
            RowFilter::new(choice.col, op, &operand, choice.kind)
        };
        match made {
            Ok(filter) => {
                self.error = None;
                self.value
                    .update(cx, |value, cx| value.set_value("", window, cx));
                cx.emit(FilterBarEvent::Add(filter));
            }
            Err(error) => self.error = Some(error.to_string().into()),
        }
        cx.notify();
    }
}

impl Render for FilterBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let needs_operand = self.picked_op(cx).needs_operand();
        h_flex()
            .id("filter-bar")
            .gap_2()
            .items_center()
            .child(
                div()
                    .w(px(160.))
                    .child(Select::new(&self.column).accessibility_label(COLUMN_LABEL.get())),
            )
            .child(
                div()
                    .w(width_by_language(110., 156.))
                    .child(Select::new(&self.op).accessibility_label(OP_LABEL.get())),
            )
            .child(
                div().w(px(200.)).child(
                    single_line_input(&self.value)
                        .aria_label(VALUE_LABEL.get())
                        .disabled(!needs_operand),
                ),
            )
            .child(
                Button::new("filter-add")
                    .label(tr!("추가", "Add"))
                    .on_click(cx.listener(|bar, _, window, cx| bar.add(window, cx))),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    Label::new(error)
                        .id("filter-error")
                        .text_color(cx.theme().danger),
                )
            })
    }
}

/// 칩 글자: `이름 조건 값`. 수 열이 아니거나 값이 빈 글자면 값을 따옴표로 감싼다. 줄바꿈 같은 제어 글자는
/// 빈칸으로 바꾸고, 긴 값은 자른다.
pub fn chip_text(name: &str, filter: &RowFilter, kind: ColumnKind) -> String {
    let mut text = format!("{name} {}", filter.op().label());
    if !filter.op().needs_operand() {
        return text;
    }
    let quote = filter.operand().is_empty()
        || !matches!(
            kind,
            ColumnKind::Int | ColumnKind::Float | ColumnKind::Decimal
        );
    text.push(' ');
    if quote {
        text.push('"');
    }
    let mut chars = filter.operand().chars();
    for ch in chars.by_ref().take(CHIP_OPERAND_MAX_CHARS) {
        text.push(if ch.is_control() { ' ' } else { ch });
    }
    if chars.next().is_some() {
        text.push('…');
    }
    if quote {
        text.push('"');
    }
    text
}

#[cfg(test)]
mod tests {
    use dadb_core::{ColumnKind, FilterOp, RowFilter};

    use super::chip_text;

    #[test]
    fn chip_text_quotes_text_and_cuts_long_values() {
        let contains = RowFilter::new(1, FilterOp::Contains, "김", ColumnKind::Text).unwrap();
        assert_eq!(
            chip_text("이름", &contains, ColumnKind::Text),
            "이름 포함 \"김\""
        );

        let greater = RowFilter::new(0, FilterOp::Greater, "7", ColumnKind::Int).unwrap();
        assert_eq!(chip_text("id", &greater, ColumnKind::Int), "id > 7");

        let null = RowFilter::new(0, FilterOp::IsNull, "", ColumnKind::Text).unwrap();
        assert_eq!(chip_text("메모", &null, ColumnKind::Text), "메모 NULL");

        let long = "가".repeat(40) + "\n끝";
        let equal = RowFilter::new(0, FilterOp::Equal, &long, ColumnKind::Text).unwrap();
        assert_eq!(
            chip_text("메모", &equal, ColumnKind::Text),
            format!("메모 = \"{}…\"", "가".repeat(30))
        );

        let line = RowFilter::new(0, FilterOp::Equal, "a\nb", ColumnKind::Text).unwrap();
        assert_eq!(chip_text("메모", &line, ColumnKind::Text), "메모 = \"a b\"");

        // 빈 글자는 수 열이어도 따옴표로 보인다(값이 없어 보이지 않게).
        let empty = RowFilter::new(0, FilterOp::NotEqual, "", ColumnKind::Int).unwrap();
        assert_eq!(chip_text("id", &empty, ColumnKind::Int), "id ≠ \"\"");
    }
}
