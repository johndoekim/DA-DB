use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::{App, AppContext as _, Context, Entity, IntoElement, Render, Styled as _, Window};

/// 안내 문구. 한글로 두어 입력하기 전에도 한글 글꼴이 제대로 그려지는지 보이게 한다.
const PLACEHOLDER: &str = "여기에 SQL을 입력한다";

/// SQL 문법 강조가 켜진 코드 에디터.
pub struct SqlEditor {
    state: Entity<EditorState>,
}

impl SqlEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .line_number(true)
                .placeholder(PLACEHOLDER)
        });
        Self { state }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    #[cfg(test)]
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        gpui_kit::Focusable::focus_handle(self.state.read(cx), cx).is_focused(window)
    }

    #[cfg(test)]
    pub fn text(&self, cx: &App) -> gpui_kit::SharedString {
        self.state.read(cx).value()
    }
}

impl Render for SqlEditor {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Editor::new(&self.state).size_full()
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use gpui_kit::component::input::EditorState;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Entity, EntityInputHandler as _, TestAppContext, VisualTestContext};

    use super::SqlEditor;

    /// IME가 조합 중인 글자를 바꿀 때처럼 표시된 조합 문자열을 교체한다.
    fn compose(state: &Entity<EditorState>, text: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            state.update(cx, |state, cx| {
                state.replace_and_mark_text_in_range(None, text, None, window, cx);
            });
            window.render_frame(cx);
        });
    }

    /// IME가 조합을 끝내고 글자를 확정하거나, 조합 없이 글자를 넣을 때처럼 입력한다.
    fn commit(state: &Entity<EditorState>, text: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            state.update(cx, |state, cx| {
                state.replace_text_in_range(None, text, window, cx);
            });
            window.render_frame(cx);
        });
    }

    fn marked_range(
        state: &Entity<EditorState>,
        cx: &mut VisualTestContext,
    ) -> Option<Range<usize>> {
        cx.update(|window, cx| state.update(cx, |state, cx| state.marked_text_range(window, cx)))
    }

    /// Microsoft IME로 "한글 "을 칠 때 에디터가 받는 호출 순서를 흉내 낸다.
    /// 실제 IME와 후보창은 거치지 않으므로 수동 확인을 대신하지 않는다.
    #[gpui_kit::test]
    fn hangul_composition_commits_every_syllable(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(SqlEditor::new);
        let state = cx.update(|_, cx| view.read(cx).state.clone());

        for jamo in ["ㅎ", "하", "한"] {
            compose(&state, jamo, cx);
        }
        assert_eq!(cx.update(|_, cx| view.read(cx).text(cx)).as_ref(), "한");
        assert_eq!(marked_range(&state, cx), Some(0..1));

        commit(&state, "한", cx);
        for jamo in ["ㄱ", "그", "글"] {
            compose(&state, jamo, cx);
        }
        commit(&state, "글", cx);
        commit(&state, " ", cx);

        assert_eq!(cx.update(|_, cx| view.read(cx).text(cx)).as_ref(), "한글 ");
        assert_eq!(marked_range(&state, cx), None);
    }
}
