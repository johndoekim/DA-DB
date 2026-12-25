//! 화면 없는 테스트의 창 열기와 표 셀 찾기.

use gpui_kit::base::Root;
use gpui_kit::{
    AnyWindowHandle, App, Context, ElementId, Entity, Global, Pixels, Render, Size, TestAppContext,
    VisualTestContext, Window, px, size,
};

/// 앱 창의 처음 크기. 크기를 정하지 않는 테스트가 쓴다.
pub const WINDOW_SIZE: Size<Pixels> = size(px(1280.), px(800.));

/// 실제 앱처럼 `Root`로 감싼 창을 바로 연다. `gpui_kit::open_window`는 다음 차례에 창을 열고 지역 변수를 빌리지
/// 못해, 창을 연 바로 그때(되살리기가 끝나기 전, 첫 프레임 전)를 보는 테스트에 쓸 수 없다. 뿌리는 같다.
pub fn open_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (AnyWindowHandle, Entity<V>) {
    let mut content = None;
    let handle = cx.open_window(
        WINDOW_SIZE,
        |window: &mut Window, cx: &mut Context<Root>| {
            let view = build(window, cx);
            content = Some(view.clone());
            Root::new(view, window, cx)
        },
    );
    (handle.into(), content.expect("창을 열면 만든다"))
}

/// 스크린 리더가 붙은 것처럼 접근성 트리를 만들게 한다. 이때부터 같은 자리에 id가 같은 요소가 둘이면 패닉한다. 릴리스
/// 빌드에서는 그런 요소가 스크린 리더에 보이지 않는다(#147).
pub fn attach_screen_reader(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    if !cx.has_global::<NoScreenReader>() {
        VisualTestContext::from_window(handle, cx).simulate_accessibility_activation();
    }
}

struct NoScreenReader;

impl Global for NoScreenReader {}

/// 이 테스트에서 여는 창에는 스크린 리더를 붙이지 않는다. 스크린 리더가 붙으면 GPUI는 지난 프레임을 다시 쓰지 않으므로,
/// 다시 쓰기를 보는 테스트는 창을 열기 전에 부른다.
pub fn without_screen_reader(cx: &mut TestAppContext) {
    cx.set_global(NoScreenReader);
}

/// 결과 표에서 보이는 `row`행 `col`열 셀의 id. GPUI Kit이 행과 열을 32비트씩 묶어 붙인다. 앞에 고정한 열의 셀은 셈이
/// 같고, 행이나 열이 32비트를 넘을 때만 글자 id다(여기서는 쓰지 않는다).
pub fn cell_id(row: usize, col: usize) -> ElementId {
    let part = |index: usize| u64::from(u32::try_from(index).expect("테스트의 행과 열은 작다"));
    ElementId::from(("table-cell", (part(row) << 32) | part(col)))
}
