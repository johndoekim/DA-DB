//! 바뀌지 않은 뷰를 다시 그리지 않고 지난 프레임을 다시 쓰기. 결과 표를 스크롤할 때 둘레의 패널 비용을 없앤다(#30).

use gpui_kit::{
    AnyElement, Entity, IntoElement as _, Render, StyleRefinement, Styled as _, Window,
};

/// `view`를 부모에 꽉 차게 둔다. `view`가 바뀌었다고 알리지(`notify`) 않았으면 지난 프레임을 다시 쓴다. 뷰의 맨
/// 바깥 요소는 `size_full`이어야 한다.
///
/// 다시 쓴 뷰는 화면 읽기(UI Automation)에서 사라진다. GPUI는 접근성 트리를 프레임마다 요소를 배치하면서 새로
/// 만드는데 다시 쓴 뷰는 배치하지 않기 때문이다. 그래서 화면 읽기가 켜진 동안에는 늘 새로 그린다. 켜지거나 꺼지면
/// GPUI가 창을 다시 그려 이 판단도 다시 한다.
pub fn reuse_unchanged<V: Render>(view: Entity<V>, window: &Window) -> AnyElement {
    if window.is_a11y_active() {
        view.into_any_element()
    } else {
        view.cached(StyleRefinement::default().size_full())
            .into_any_element()
    }
}
