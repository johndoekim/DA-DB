use gpui_kit::{Context, IntoElement, Render, Styled as _, Window, div};

/// 창 하나의 루트 뷰.
pub struct MainView;

impl MainView {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self
    }
}

impl Render for MainView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}
