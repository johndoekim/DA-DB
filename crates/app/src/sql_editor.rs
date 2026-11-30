use std::ops::Range;

use dadb_core::{SqlDialect, insert_after_statement};
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityInputHandler as _, EventEmitter, IntoElement,
    Render, Styled as _, Subscription, Window,
};

/// 안내 문구. 한글로 두어 입력하기 전에도 한글 글꼴이 제대로 그려지는지 보이게 한다.
const PLACEHOLDER: &str = "여기에 SQL을 입력한다";

/// 사용자가 실행을 요청했다(Ctrl+Enter).
pub struct RunRequested;

/// SQL 문법 강조가 켜진 코드 에디터.
pub struct SqlEditor {
    state: Entity<EditorState>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<RunRequested> for SqlEditor {}

impl SqlEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .line_number(true)
                .placeholder(PLACEHOLDER)
        });
        // 에디터는 Ctrl+Enter를 줄바꿈 없이 "제출"(PressEnter { secondary: true })로 보낸다.
        let run = cx.subscribe(&state, |_, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter {
                secondary: true, ..
            } = event
            {
                cx.emit(RunRequested);
            }
        });
        Self {
            state,
            _subscriptions: vec![run],
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        gpui_kit::Focusable::focus_handle(self.state.read(cx), cx).is_focused(window)
    }

    pub fn text(&self, cx: &App) -> gpui_kit::SharedString {
        self.state.read(cx).value()
    }

    /// 선택 영역의 바이트 범위. 선택이 없으면 커서 위치의 빈 범위다. 커서가 여럿이면 활성 선택이다.
    /// 한글 조합 중이면 조합 중인 글자까지 넣는다.
    pub fn selection(&self, cx: &App) -> Range<usize> {
        let state = self.state.read(cx);
        let range = state.selected_range();
        if range.is_empty() {
            let cursor = state.cursor();
            cursor..cursor
        } else {
            range
        }
    }

    /// 커서를 (줄, 글자) 위치로 옮긴다. 둘 다 0부터 센다.
    pub fn move_cursor_to(&self, line: u32, column: u32, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| {
            state.set_cursor_position(
                gpui_kit::component::input::Position {
                    line,
                    character: column,
                },
                window,
                cx,
            );
        });
    }

    /// 선택 영역이 있으면 `text`로 바꾸고, 없으면 커서 자리에 넣는다. 커서는 넣은 글 끝에 둔다.
    ///
    /// 한글을 조합하는 중이면 조합 중인 글자를 먼저 확정한다. 확정하지 않으면 그 글자가 넣는 글로 바뀌어
    /// 사라진다. 한 번의 되돌리기로 되돌아간다.
    pub fn insert_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        let text = text.to_owned();
        self.state.update(cx, |state, cx| {
            commit_composition(state, window, cx);
            if state.selected_range().is_empty() {
                state.insert(text, window, cx);
            } else {
                state.replace(text, window, cx);
            }
        });
    }

    /// 커서가 있는 문장의 끝 뒤에 새 줄로 `statement`를 넣고 커서를 그 문장 끝에 둔다(core
    /// [`insert_after_statement`]). 그래서 바로 Ctrl+Enter로 넣은 문장을 실행한다.
    pub fn insert_statement(
        &self,
        statement: &str,
        dialect: SqlDialect,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.state.update(cx, |state, cx| {
            commit_composition(state, window, cx);
            let insertion =
                insert_after_statement(&state.value(), state.cursor(), statement, dialect);
            state.set_selected_range(insertion.at..insertion.at, cx);
            state.insert(insertion.text, window, cx);
        });
    }

    /// 커서 위치(줄, 글자).
    #[cfg(test)]
    pub fn cursor(&self, cx: &App) -> (u32, u32) {
        let position = self.state.read(cx).cursor_position();
        (position.line, position.character)
    }
}

/// 조합 중인 글자가 있으면 그대로 확정한다.
fn commit_composition(state: &mut EditorState, window: &mut Window, cx: &mut Context<EditorState>) {
    if state.marked_text_range(window, cx).is_some() {
        state.unmark_text(window, cx);
    }
}

impl Render for SqlEditor {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Editor::new(&self.state)
            .aria_label("SQL 에디터")
            .size_full()
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use dadb_core::SqlDialect;
    use gpui_kit::component::input::EditorState;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Entity, EntityInputHandler as _, TestAppContext,
        WindowOptions,
    };

    use super::SqlEditor;

    /// 실제 앱처럼 `gpui_kit::open_window`(Root 포함)로 에디터 창을 연다.
    struct Harness {
        handle: AnyWindowHandle,
        view: Entity<SqlEditor>,
        state: Entity<EditorState>,
    }

    impl Harness {
        fn open(cx: &mut TestAppContext) -> Self {
            cx.update(gpui_kit::init);
            let (handle, view) = cx.update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| SqlEditor::new(window, cx))
                })
                .unwrap()
            });
            let state = cx.update(|cx| view.read(cx).state.clone());
            Self {
                handle,
                view,
                state,
            }
        }

        /// IME가 조합 중인 글자를 바꿀 때처럼 표시된 조합 문자열을 교체한다.
        fn compose(&self, text: &str, cx: &mut TestAppContext) {
            cx.update_window(self.handle, |_, window, cx| {
                self.state.update(cx, |state, cx| {
                    state.replace_and_mark_text_in_range(None, text, None, window, cx);
                });
                window.render_frame(cx);
            })
            .unwrap();
        }

        /// IME가 조합을 끝내고 글자를 확정하거나, 조합 없이 글자를 넣을 때처럼 입력한다.
        fn commit(&self, text: &str, cx: &mut TestAppContext) {
            cx.update_window(self.handle, |_, window, cx| {
                self.state.update(cx, |state, cx| {
                    state.replace_text_in_range(None, text, window, cx);
                });
                window.render_frame(cx);
            })
            .unwrap();
        }

        fn marked_range(&self, cx: &mut TestAppContext) -> Option<Range<usize>> {
            cx.update_window(self.handle, |_, window, cx| {
                self.state
                    .update(cx, |state, cx| state.marked_text_range(window, cx))
            })
            .unwrap()
        }

        fn text(&self, cx: &mut TestAppContext) -> String {
            cx.update(|cx| self.view.read(cx).text(cx).to_string())
        }

        /// 글을 `text`로 바꾸고 `selection`(바이트 범위)을 고른다.
        fn set(&self, text: &str, selection: Range<usize>, cx: &mut TestAppContext) {
            cx.update_window(self.handle, |_, window, cx| {
                self.state.update(cx, |state, cx| {
                    state.set_value(text.to_owned(), window, cx);
                    state.set_selected_range(selection, cx);
                });
            })
            .unwrap();
        }

        fn cursor_offset(&self, cx: &mut TestAppContext) -> usize {
            cx.update(|cx| self.state.read(cx).cursor())
        }

        fn insert_text(&self, text: &str, cx: &mut TestAppContext) {
            cx.update_window(self.handle, |_, window, cx| {
                self.view
                    .update(cx, |editor, cx| editor.insert_text(text, window, cx));
                window.render_frame(cx);
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn insert_text_at_cursor(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.set("SELECT  FROM x", 7..7, cx);

        editor.insert_text("public.orders", cx);

        assert_eq!(editor.text(cx), "SELECT public.orders FROM x");
        assert_eq!(editor.cursor_offset(cx), 20);
    }

    #[gpui_kit::test]
    fn insert_text_replaces_selection(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.set("SELECT a FROM x", 7..8, cx);

        editor.insert_text("id", cx);

        assert_eq!(editor.text(cx), "SELECT id FROM x");
    }

    #[gpui_kit::test]
    fn insert_text_keeps_composed_syllable(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.compose("한", cx);

        editor.insert_text("x", cx);

        assert_eq!(editor.text(cx), "한x");
        assert_eq!(editor.marked_range(cx), None);
    }

    #[gpui_kit::test]
    fn insert_statement_goes_after_current_statement(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);
        editor.set("SELECT 1", 0..0, cx);

        cx.update_window(editor.handle, |_, window, cx| {
            editor.view.update(cx, |view, cx| {
                view.insert_statement(
                    "SELECT * FROM public.users LIMIT 200;",
                    SqlDialect::Postgres,
                    window,
                    cx,
                );
            });
        })
        .unwrap();

        let expected = "SELECT 1;\nSELECT * FROM public.users LIMIT 200;";
        assert_eq!(editor.text(cx), expected);
        assert_eq!(editor.cursor_offset(cx), expected.len());
    }

    /// Microsoft IME로 "한글 "을 칠 때 에디터가 받는 호출 순서를 흉내 낸다.
    /// 실제 IME와 후보창은 거치지 않으므로 수동 확인을 대신하지 않는다.
    #[gpui_kit::test]
    fn hangul_composition_commits_every_syllable(cx: &mut TestAppContext) {
        let editor = Harness::open(cx);

        for jamo in ["ㅎ", "하", "한"] {
            editor.compose(jamo, cx);
        }
        assert_eq!(editor.text(cx), "한");
        assert_eq!(editor.marked_range(cx), Some(0..1));

        editor.commit("한", cx);
        for jamo in ["ㄱ", "그", "글"] {
            editor.compose(jamo, cx);
        }
        editor.commit("글", cx);
        editor.commit(" ", cx);

        assert_eq!(editor.text(cx), "한글 ");
        assert_eq!(editor.marked_range(cx), None);
    }
}
