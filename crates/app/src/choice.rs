//! 정해진 것 가운데 하나를 고르는 상자. 내보내기(#83)와 CSV 가져오기(#169) 창이 쓴다.

use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, h_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels, Styled as _,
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

/// 이름표와 선택 상자 한 줄.
pub fn select_row(
    label: &'static str,
    id: &'static str,
    select: &Entity<LabelSelect>,
) -> impl IntoElement {
    h_flex()
        .gap_2()
        .items_center()
        .child(div().w(LABEL_WIDTH).flex_none().child(label))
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
