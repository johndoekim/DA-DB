//! 탭 줄에 넣는 탭.

use gpui_kit::InteractiveElement as _;
use gpui_kit::component::tab::Tab;

/// 마우스로 눌러도 포커스를 가져가지 않는 탭. 앱의 탭은 모두 이것으로 만든다.
///
/// GPUI Kit 1.1.0의 탭은 누르면 포커스를 가져간다(0.10.0은 그러지 않았다). 그러면 결과 탭을 눌러 보고 이어서 친 글자가
/// 에디터에 들어가지 않고, 연결 창에서 탭을 누른 뒤의 Enter가 저장이 아니라 탭을 다시 누른다(#129). 키보드로는 그대로
/// 탭 줄에 갈 수 있다.
pub fn tab_item() -> Tab {
    // 탭은 기본 동작이 막혀 있으면 포커스를 옮기지 않는다. 탭의 처리기보다 먼저 막으려고 캡처 단계에서 받는다.
    Tab::new().capture_any_mouse_down(|_, window, _| window.prevent_default())
}
