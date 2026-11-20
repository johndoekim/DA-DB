use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div,
};

use crate::sql_editor::SqlEditor;

/// 창 하나의 루트 뷰.
pub struct MainView {
    editor: Entity<SqlEditor>,
}

impl MainView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| SqlEditor::new(window, cx));
        // 창이 뜨자마자 입력할 수 있어야 한다(콜드 스타트의 끝점이 "입력할 수 있을 때"다).
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        Self { editor }
    }
}

impl Render for MainView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.editor.clone())
    }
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
