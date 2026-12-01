//! 에디터의 자동완성 공급자. GPUI Kit 에디터가 글자를 칠 때와 Ctrl+Space를 누를 때 부른다.
//!
//! 후보는 [`suggest`]가 만든다. 여기서는 GPUI Kit의 `CompletionProvider` 모양에 맞춰 넘긴다.

use dadb_core::SqlDialect;
use gpui_kit::component::input::{CompletionProvider, Rope};
use gpui_kit::{App, Task, Window};
use lsp_types::{CompletionContext, CompletionResponse, CompletionTriggerKind};

use crate::completion_items::{Suggestions, Trigger, suggest};

/// SQL 에디터의 자동완성 공급자.
#[derive(Default)]
pub struct SqlCompletion;

impl SqlCompletion {
    pub fn new() -> Self {
        Self
    }

    /// 지금 있는 후보. 불러오기를 요청하지 않는다(Ctrl+Space에서 후보가 하나인지 볼 때 쓴다).
    #[expect(
        clippy::unused_self,
        reason = "연결의 스키마 트리를 이 공급자가 들게 되면(구현계획서 3단계) 그것을 읽는다"
    )]
    pub fn suggest_now(
        &self,
        text: &Rope,
        cursor: usize,
        trigger: Trigger,
        _cx: &App,
    ) -> Suggestions {
        suggest(text, cursor, trigger, None, SqlDialect::Postgres)
    }
}

impl CompletionProvider for SqlCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let trigger = if trigger.trigger_kind == CompletionTriggerKind::INVOKED {
            Trigger::Invoked
        } else {
            Trigger::Typed
        };
        let suggestions = self.suggest_now(text, offset, trigger, cx);
        Task::ready(Ok(CompletionResponse::Array(suggestions.items)))
    }

    /// 영문 글자, 숫자, `_`, `.`을 하나 칠 때만 띄운다. 한글은 띄우지 않는다. 한국어 IME는 조합을 확정하면서 Enter도
    /// 넘기는데, 그때 메뉴가 열려 있으면 줄을 바꾸려던 Enter가 후보를 넣는다(Task #25 수행계획서 3.6절). 숫자는 단어를
    /// 이어 칠 때(`c01`) 메뉴를 이어 가려고 받고, 숫자로 시작하는 단어는 [`suggest`]가 후보를 내지 않는다.
    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _cx: &mut App) -> bool {
        let mut chars = new_text.chars();
        matches!(
            (chars.next(), chars.next()),
            (Some(c), None) if c.is_ascii_alphanumeric() || c == '_' || c == '.'
        )
    }
}
