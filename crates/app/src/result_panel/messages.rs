//! `메시지` 탭(#155). 지금 실행에서 서버가 보낸 글(`NOTICE`, `PRINT`, 경고)을 온 순서대로 보인다.
//!
//! 글은 읽기 전용 에디터에 넣는다. 긁어 복사하기와 찾기(Ctrl+F)를 그대로 쓴다. 탭이 보일 때만 넣으므로 메시지가 쏟아져도
//! 보지 않는 탭은 상한([`dadb_core::MAX_MESSAGE_BYTES`]) 안의 글만 든다.

use dadb_core::{MessageTail, tr, tr_format};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div,
};

use super::{ResultPanel, ShownTab};
use crate::query_state::with_commas_u64;
use crate::session::RunId;

/// 지금 실행의 메시지와 그것을 보이는 에디터.
#[derive(Default)]
pub(super) struct Messages {
    tail: MessageTail,
    /// 탭을 처음 보일 때 만든다.
    view: Option<View>,
}

struct View {
    editor: Entity<EditorState>,
    /// 에디터에 넣은 때의 메시지 수([`MessageTail::total`]). 그 뒤로 늘었으면 다시 넣는다.
    filled: u64,
}

impl Messages {
    fn text(&self) -> String {
        self.tail.iter().fold(String::new(), |mut text, message| {
            if !text.is_empty() {
                text.push('\n');
            }
            message.write_to(&mut text);
            text
        })
    }
}

impl View {
    fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            editor: cx.new(|cx| {
                EditorState::new(window, cx)
                    .line_number(false)
                    .soft_wrap(true)
                    .searchable(true)
            }),
            filled: 0,
        }
    }

    /// 끝을 보고 있었으면 새 글의 끝을, 위로 올려 읽고 있었으면 그 자리를 보인다.
    fn fill(&mut self, text: String, total: u64, window: &mut Window, cx: &mut App) {
        self.filled = total;
        self.editor.update(cx, |editor, cx| {
            let top = editor.scroll_y_f64();
            let shown = f64::from(f32::from(editor.input_bounds().size.height));
            let line = editor
                .line_height()
                .map_or(0., |height| f64::from(f32::from(height)));
            let at_end = shown - top + line >= editor.content_height_f64();
            editor.set_value(text, window, cx);
            // 넘는 값은 에디터가 글의 끝으로 맞춘다.
            editor.set_scroll_y_f64(if at_end { f64::from(f32::MIN) } else { top }, cx);
        });
    }
}

impl ResultPanel {
    /// `run`이 이 패널이 마지막으로 시작한 실행인지. 그 뒤에 온 메시지는 이 패널의 것이다.
    pub fn started_run(&self, run: RunId) -> bool {
        self.started == Some(run)
    }

    /// 지금 실행의 메시지를 뒤에 잇는다.
    pub fn add_messages(&mut self, messages: MessageTail, cx: &mut Context<Self>) {
        self.messages.tail.append(messages);
        cx.notify();
    }

    /// 메시지 탭의 이름. 메시지가 없으면 탭도 없다.
    pub fn messages_label(&self) -> Option<SharedString> {
        (!self.messages.tail.is_empty()).then(|| {
            tr_format!(
                "메시지 ({})",
                "Messages ({})",
                with_commas_u64(self.messages.tail.total())
            )
            .into()
        })
    }

    /// 메시지를 보이는 중인지. 탭을 골랐거나, 결과 표가 없는 실행(`DO`, `VACUUM VERBOSE`, `PRINT`)이다. 빈 표 대신
    /// 메시지를 바로 보인다.
    pub(super) fn showing_messages(&self, cx: &App) -> bool {
        !self.messages.tail.is_empty()
            && match self.shown {
                ShownTab::Messages => true,
                ShownTab::Live => !self.live_has_columns(cx),
                ShownTab::Pinned(_) | ShownTab::Earlier(_) | ShownTab::Plan => false,
            }
    }

    /// 상한을 넘어 지운 메시지가 있으면 그 안내.
    pub(super) fn dropped_messages_text(&self) -> Option<String> {
        let dropped = self.messages.tail.dropped();
        (dropped > 0).then(|| {
            tr_format!(
                "메시지가 많아 앞의 {}개를 지우고 마지막 {}개만 남겼습니다",
                "Too many messages: removed the first {} and kept the last {}",
                with_commas_u64(dropped),
                with_commas_u64(self.messages.tail.total() - dropped)
            )
        })
    }

    /// 메시지 탭의 내용.
    pub(super) fn render_message_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let total = self.messages.tail.total();
        let mut view = self
            .messages
            .view
            .take()
            .unwrap_or_else(|| View::new(window, cx));
        if view.filled != total {
            view.fill(self.messages.text(), total, window, cx);
        }
        let editor = Editor::new(&view.editor)
            .readonly(true)
            .bordered(false)
            .h_full()
            .aria_label(tr!("서버 메시지", "Server messages"));
        self.messages.view = Some(view);
        div().flex_1().min_h_0().child(editor).into_any_element()
    }

    /// 메시지 탭 에디터의 글. 아직 보이지 않았으면 `None`.
    #[cfg(test)]
    pub fn messages_text(&self, cx: &App) -> Option<String> {
        let view = self.messages.view.as_ref()?;
        Some(view.editor.read(cx).value().to_string())
    }

    #[cfg(test)]
    pub fn messages_editor(&self) -> Option<&Entity<EditorState>> {
        self.messages.view.as_ref().map(|view| &view.editor)
    }
}
