//! 정해진 것 가운데 하나를 고르는 상자. 내보내기(#83), CSV 가져오기(#169), DB 간 복사(#170) 창이 쓴다.

use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{IndexPath, h_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};

/// 이름표 칸의 폭.
pub const LABEL_WIDTH: Pixels = px(88.);

pub type LabelSelect = SelectState<SearchableVec<&'static str>>;
type LabelSelectEvent = SelectEvent<SearchableVec<&'static str>>;

/// `items`를 이름표(`label`)로 고르는 상자와, 고르면 `choose`를 부르는 구독. `selected`가 처음 고른 것이다.
pub fn choice_select<F: 'static, T: Copy + PartialEq + 'static>(
    items: &'static [T],
    selected: Option<T>,
    label: fn(T) -> &'static str,
    choose: fn(&mut F, T, &mut Window, &mut Context<F>),
    window: &mut Window,
    cx: &mut Context<F>,
) -> (Entity<LabelSelect>, Subscription) {
    let labels: Vec<&'static str> = items.iter().map(|item| label(*item)).collect();
    let index = selected.and_then(|selected| items.iter().position(|item| *item == selected));
    let select = cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(labels),
            index.map(IndexPath::new),
            window,
            cx,
        )
    });
    let subscription = cx.subscribe_in(
        &select,
        window,
        move |form, _, event: &LabelSelectEvent, window, cx| {
            if let SelectEvent::Confirm(Some(chosen)) = event
                && let Some(item) = items.iter().copied().find(|item| label(*item) == *chosen)
            {
                choose(form, item, window, cx);
                cx.notify();
            }
        },
    );
    (select, subscription)
}

/// 서버에서 읽은 이름 하나. 차례로 가리므로 이름이 같은 것이 있어도 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    index: usize,
    name: SharedString,
}

impl SelectItem for Named {
    type Value = usize;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.index
    }
}

pub type NameSelect = SelectState<SearchableVec<Named>>;

/// 이름을 찾아 고르는 상자와, 고르면 그 차례로 `choose`를 부르는 구독. [`fill_names`]로 채운다.
pub fn name_select<F: 'static>(
    choose: fn(&mut F, usize, &mut Window, &mut Context<F>),
    window: &mut Window,
    cx: &mut Context<F>,
) -> (Entity<NameSelect>, Subscription) {
    let select = cx.new(|cx| {
        SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true)
    });
    let subscription = cx.subscribe_in(
        &select,
        window,
        move |form, _, event: &SelectEvent<SearchableVec<Named>>, window, cx| {
            if let SelectEvent::Confirm(Some(index)) = event {
                choose(form, *index, window, cx);
                cx.notify();
            }
        },
    );
    (select, subscription)
}

/// 상자를 `names`로 채우고 `chosen`번째를 고른 것으로 보인다. 고르기의 구독은 부르지 않는다.
pub fn fill_names(
    select: &Entity<NameSelect>,
    names: impl IntoIterator<Item = SharedString>,
    chosen: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    let items: Vec<Named> = names
        .into_iter()
        .enumerate()
        .map(|(index, name)| Named { index, name })
        .collect();
    select.update(cx, |select, cx| {
        select.set_items(SearchableVec::new(items), window, cx);
        select.set_selected_index(chosen.map(IndexPath::new), window, cx);
    });
}

/// 왼쪽의 이름표 칸.
pub fn form_label(label: &'static str) -> impl IntoElement {
    div().w(LABEL_WIDTH).flex_none().child(label)
}

/// 한 줄로 줄여 보이는 값. 올려 두면 모두 보인다.
pub fn value_line(id: &'static str, text: SharedString, full: SharedString) -> impl IntoElement {
    div()
        .id((id, 0_usize))
        .flex_1()
        .min_w_0()
        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        .child(Label::new(text).id(id).truncate())
}

/// 이름표와 선택 상자 한 줄.
pub fn select_row(
    label: &'static str,
    id: &'static str,
    select: &Entity<LabelSelect>,
) -> impl IntoElement {
    h_flex()
        .gap_2()
        .items_center()
        .child(form_label(label))
        .child(
            div()
                .flex_1()
                .child(Select::new(select).id(id).accessibility_label(label)),
        )
}

/// 선택 상자에서 `item`을 고른 것처럼 한다. 고를 때처럼 `Confirm`을 보내므로 창은 실제와 같은 구독으로 받는다.
#[cfg(test)]
pub fn confirm<T: Copy + PartialEq>(
    select: &Entity<LabelSelect>,
    items: &[T],
    item: T,
    label: fn(T) -> &'static str,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    let index = items.iter().position(|other| *other == item);
    select.update(cx, |select, cx| {
        select.set_selected_index(index.map(IndexPath::new), window, cx);
        cx.emit(SelectEvent::Confirm(Some(label(item))));
    });
}
