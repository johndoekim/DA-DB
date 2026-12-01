//! 자동완성 후보를 만든다. GPUI 엔티티 없이 테스트하는 순수 함수다.
//!
//! GPUI Kit 메뉴는 받은 후보를 거르지 않고 그대로 보인다. 그래서 거르기와 줄 세우기는 여기서 한다(core
//! [`rank_candidates`]). 넣을 범위는 `text_edit`로 정확히 준다. GPUI Kit이 넘기는 범위는 메뉴를 처음 띄운 자리에
//! 묶여 있어 친 단어와 다를 수 있다.

use std::ops::Range;

use dadb_core::{
    CandidateGroup, Place, SqlDialect, completion_keywords, completion_site, is_exact_match,
    rank_candidates,
};
use gpui_kit::component::input::{Rope, RopeExt as _, highlight_contains};
use lsp_types::{CompletionItem, CompletionTextEdit, TextEdit};

use crate::catalog_tree::{CatalogTree, Parent};

/// 메뉴에 남기는 후보 수. 관계가 1만 개인 스키마에서 `FROM t`처럼 거의 모두 맞아도 키마다 만드는 글자와 메뉴를
/// 이만큼으로 묶는다. 더 많으면 고르기보다 더 쳐서 거르는 편이 빠르다.
pub const MAX_ITEMS: usize = 500;

/// 키워드 후보의 설명 글자.
const KEYWORD_DETAIL: &str = "키워드";

/// 메뉴를 띄운 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// 글자를 쳐서 저절로 띄웠다. 친 단어가 후보와 똑같으면 띄우지 않는다.
    Typed,
    /// Ctrl+Space로 띄웠다.
    Invoked,
}

/// 커서 자리의 후보.
#[derive(Debug, Clone, Default)]
pub struct Suggestions {
    /// 바꿀 범위(커서 앞의 친 단어). 바이트 범위다.
    pub typed: Range<usize>,
    /// 메뉴에 보일 후보. 줄 세운 순서다.
    pub items: Vec<CompletionItem>,
    /// 아직 불러오지 않아 후보에 넣지 못한 트리 자리.
    pub missing: Vec<Parent>,
}

/// `cursor`(바이트) 자리의 후보를 만든다. `names`가 없으면 키워드만 낸다.
pub fn suggest(
    text: &Rope,
    cursor: usize,
    trigger: Trigger,
    _names: Option<&CatalogTree>,
    dialect: SqlDialect,
) -> Suggestions {
    let sql = text.to_string();
    let site = completion_site(&sql, cursor, dialect);
    let typed = site.typed;
    let empty = Suggestions {
        typed: typed.clone(),
        ..Suggestions::default()
    };
    match site.place {
        // `이름.` 뒤에는 이름만 온다. 이름은 연결의 스키마 트리에서 모은다.
        Place::Nothing | Place::Member { .. } => return empty,
        Place::Relation(_) | Place::General => {}
    }
    // 글자를 쳐서 띄웠는데 친 단어가 없으면(`1.` 뒤 등) 띄우지 않는다.
    if trigger == Trigger::Typed && typed.is_empty() {
        return empty;
    }
    let word = &sql[typed.clone()];

    let mut keywords: Vec<&str> = completion_keywords(dialect).to_vec();
    rank_candidates(
        &mut keywords,
        word,
        |keyword| keyword,
        |_| CandidateGroup::Keyword,
        MAX_ITEMS,
    );
    if trigger == Trigger::Typed && keywords.iter().any(|keyword| is_exact_match(keyword, word)) {
        return empty;
    }

    let range = lsp_types::Range {
        start: text.offset_to_position(typed.start),
        end: text.offset_to_position(cursor),
    };
    let space = if needs_space_after(&sql[cursor..]) {
        " "
    } else {
        ""
    };
    let items = keywords
        .into_iter()
        .map(|keyword| CompletionItem {
            label: keyword.to_owned(),
            detail: Some(KEYWORD_DETAIL.to_owned()),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                range,
                new_text: format!("{keyword}{space}"),
            })),
            ..CompletionItem::default()
        })
        .collect();
    Suggestions {
        typed,
        items,
        missing: Vec::new(),
    }
}

/// 메뉴에서 친 글자와 맞는 부분을 칠한다. GPUI Kit이 넘기는 `query`에는 `o.i`처럼 메뉴를 처음 띄운 자리부터의
/// 글자가 들어 있어, 마지막 `.`이나 공백 뒤의 글자로 찾는다.
pub fn highlight_typed(query: &str, item: &CompletionItem) -> Vec<Range<usize>> {
    let tail = query
        .rfind(|c: char| c == '.' || c.is_whitespace())
        .map_or(query, |at| &query[at + 1..]);
    highlight_contains(tail, item)
}

/// 넣은 뒤 공백을 붙일지. 커서 바로 뒤가 공백이나 닫는 글자면 붙이지 않는다(`count(id)`, `a, b`).
fn needs_space_after(rest: &str) -> bool {
    rest.chars()
        .next()
        .is_none_or(|next| !(next.is_whitespace() || matches!(next, ')' | ',' | ';')))
}

#[cfg(test)]
mod tests {
    use dadb_core::SqlDialect;
    use gpui_kit::component::input::Rope;
    use lsp_types::{CompletionItem, CompletionTextEdit, Position};

    use super::{Trigger, highlight_typed, suggest};

    fn items(text: &str, cursor: usize, trigger: Trigger) -> Vec<CompletionItem> {
        suggest(
            &Rope::from(text),
            cursor,
            trigger,
            None,
            SqlDialect::Postgres,
        )
        .items
    }

    fn edit(item: &CompletionItem) -> (Position, Position, &str) {
        match item.text_edit.as_ref() {
            Some(CompletionTextEdit::Edit(edit)) => {
                (edit.range.start, edit.range.end, edit.new_text.as_str())
            }
            other => panic!("text_edit가 Edit이어야 한다: {other:?}"),
        }
    }

    #[test]
    fn keywords_replace_typed_word_in_upper_case() {
        let items = items("sel", 3, Trigger::Typed);
        let first = &items[0];
        assert_eq!(first.label, "SELECT");
        assert_eq!(first.detail.as_deref(), Some("키워드"));
        assert_eq!(
            edit(first),
            (Position::new(0, 0), Position::new(0, 3), "SELECT ")
        );
    }

    #[test]
    fn exact_word_gives_no_items_when_typed() {
        assert!(items("from", 4, Trigger::Typed).is_empty());
        assert!(
            items("from", 4, Trigger::Invoked)
                .iter()
                .any(|item| item.label == "FROM")
        );
    }

    #[test]
    fn no_space_before_whitespace_or_closer() {
        let before_space = items("sel x", 3, Trigger::Typed);
        assert_eq!(edit(&before_space[0]).2, "SELECT");
        let before_paren = items("count(i)", 7, Trigger::Typed);
        assert!(!before_paren.is_empty());
        assert!(before_paren.iter().all(|item| !edit(item).2.ends_with(' ')));
    }

    #[test]
    fn number_gives_no_items() {
        assert!(items("LIMIT 20", 8, Trigger::Typed).is_empty());
        assert!(items("LIMIT 20", 8, Trigger::Invoked).is_empty());
    }

    #[test]
    fn positions_count_characters() {
        let text = "한글 sel";
        let items = items(text, text.len(), Trigger::Typed);
        assert_eq!(
            (edit(&items[0]).0, edit(&items[0]).1),
            (Position::new(0, 3), Position::new(0, 6))
        );
    }

    #[test]
    fn no_items_inside_string() {
        let text = "SELECT 'sel";
        assert!(items(text, text.len(), Trigger::Invoked).is_empty());
        let text = "SELECT 1 -- sel";
        assert!(items(text, text.len(), Trigger::Typed).is_empty());
    }

    #[test]
    fn dot_without_names_gives_no_keywords() {
        let text = "SELECT o.";
        assert!(items(text, text.len(), Trigger::Typed).is_empty());
        let text = "SELECT 1.";
        assert!(items(text, text.len(), Trigger::Typed).is_empty());
        let text = "SELECT o.na";
        assert!(items(text, text.len(), Trigger::Invoked).is_empty());
    }

    #[test]
    fn highlight_uses_word_after_dot() {
        let item = CompletionItem {
            label: "id".to_owned(),
            ..Default::default()
        };
        let ranges = highlight_typed("o.i", &item);
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0], 0..1);
        assert!(highlight_typed("sel", &item).is_empty());
    }
}
