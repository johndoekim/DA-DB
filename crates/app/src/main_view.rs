use std::path::PathBuf;
use std::time::SystemTime;

use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div,
};

use crate::sql_editor::SqlEditor;
use crate::startup_probe::{STARTUP_PROBE_ENV, probe_path, record_ready};

/// 창 하나의 루트 뷰.
pub struct MainView {
    editor: Entity<SqlEditor>,
    /// 콜드 스타트 측정 중이면 준비 시각을 쓸 파일. 첫 렌더에서 꺼내 한 번만 쓴다.
    startup_probe: Option<PathBuf>,
}

impl MainView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| SqlEditor::new(window, cx));
        // 창이 뜨자마자 입력할 수 있어야 한다(콜드 스타트의 끝점이 "입력할 수 있을 때"다).
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        Self {
            editor,
            startup_probe: probe_path(std::env::var_os(STARTUP_PROBE_ENV)),
        }
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(path) = self.startup_probe.take() {
            schedule_ready_record(window, self.editor.clone(), path);
        }
        div().size_full().child(self.editor.clone())
    }
}

/// 이번 프레임을 그린 직후 에디터에 포커스가 있으면 준비 시각을 쓰고 앱을 끝낸다.
/// 포커스가 아직 없으면 다음 프레임으로 미룬다. 포커스 전 프레임을 준비 시각으로 잡으면 실제보다 짧게 나온다.
fn schedule_ready_record(window: &Window, editor: Entity<SqlEditor>, path: PathBuf) {
    window.on_next_frame(move |window, cx| {
        if editor.read(cx).is_focused(window, cx) {
            // 쓰기에 실패해도 끝낸다. 스크립트가 결과 파일이 없는 것으로 실패를 알아챈다.
            let _ = record_ready(&path, SystemTime::now());
            cx.quit();
        } else {
            schedule_ready_record(window, editor, path);
        }
    });
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Entity, TestAppContext, VisualTestContext};

    use super::MainView;

    fn open_main_view(cx: &mut TestAppContext) -> (Entity<MainView>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        cx.add_window_view(MainView::new)
    }

    #[gpui_kit::test]
    fn editor_is_focused_on_start(cx: &mut TestAppContext) {
        let (view, cx) = open_main_view(cx);

        let focused = cx.update(|window, cx| view.read(cx).editor.read(cx).is_focused(window, cx));

        assert!(focused);
    }

    #[gpui_kit::test]
    fn typed_text_goes_into_editor(cx: &mut TestAppContext) {
        let (view, cx) = open_main_view(cx);

        cx.update(|window, cx| window.input("SELECT 1", cx));

        let text = cx.update(|_, cx| view.read(cx).editor.read(cx).text(cx));
        assert_eq!(text.as_ref(), "SELECT 1");
    }
}
