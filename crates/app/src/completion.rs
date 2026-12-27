//! 에디터의 자동완성 공급자. GPUI Kit 에디터가 글자를 칠 때와 Ctrl+Space를 누를 때 부른다.
//!
//! 후보는 [`suggest_in`]가 만든다. 이름은 지금 연결의 스키마 트리 저장소에서 읽고, 아직 불러오지 않은 자리는 같은
//! 저장소의 불러오기로 요청한다(관심은 자동완성 몫으로 센다). 메뉴는 불러오기를 기다리지 않는다. 지금 있는
//! 후보로 바로 보이고, 기다리던 자리가 오면 글과 커서가 그대로일 때 다시 채운다([`SqlCompletion::refill`]).
//!
//! 자동완성 설정(#84)은 쓸 때마다 전역 설정([`AppSettings`])에서 읽는다. 바꾸면 열린 모든 에디터에 바로 쓰인다.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::time::{Duration, Instant};

use dadb_core::{ExpandedSnippet, NameSite, SqlDialect, StatementIndex, name_at};
use gpui_kit::component::input::{CompletionProvider, EditorState, Rope};
use gpui_kit::{App, Entity, EntityInputHandler as _, Task, Window};
use lsp_types::{CompletionContext, CompletionResponse, CompletionTriggerKind};

use crate::catalog_model::{CatalogModel, CatalogStatus};
use crate::catalog_tree::{LoadState, Parent};
use crate::completion_items::{Suggestions, Trigger, rope_text, suggest_in};
use crate::settings::AppSettings;

/// 닫혀 있던 메뉴를 늦게 온 이름으로 여는 한도. 그보다 늦으면 열지 않는다. 사용자가 그사이 줄을 바꾸려고 친
/// Enter를 늦게 뜬 메뉴가 가로채지 않게 하려는 것이다. 이미 열린 메뉴는 늦어도 채운다.
pub const LATE_OPEN_LIMIT: Duration = Duration::from_secs(1);

/// SQL 에디터의 자동완성 공급자.
#[derive(Default)]
pub struct SqlCompletion {
    state: RefCell<CompletionState>,
    /// 에디터의 자동완성 메뉴가 열려 있는지(에디터를 지켜보는 쪽이 적는다). 저절로 띄우기를 껐을 때 Ctrl+Space로
    /// 연 메뉴를 이어 치는 글자로 채우려고 본다. [`CompletionProvider::is_completion_trigger`]를 부를 때는 에디터를
    /// 빌려 쓰는 중이라 읽을 수 없다.
    menu_open: Cell<bool>,
    /// 글자에 메뉴를 요청했고 아직 에디터가 바뀐 것을 적지 않았다. GPUI Kit은 요청한 메뉴를 따로 띄운 작업에서 열고,
    /// 다음 편집은 그 작업을 버린다. 그사이 적는 "닫힘"으로 다음 글자가 메뉴를 놓치지 않게 한다.
    requested: Cell<bool>,
}

#[derive(Default)]
struct CompletionState {
    /// 지금 연결의 스키마 트리. 연결이 없으면 `None`이고 키워드만 낸다.
    catalog: Option<Entity<CatalogModel>>,
    /// 이름을 기다리는 요청.
    pending: Option<Pending>,
    /// 지난번 후보를 만든 글과 그 문장 검사점(#65 25-4). 키마다 글 전체를 나누지 않게 한다. 방언이 바뀌면 새로
    /// 만든다.
    index: Option<(Rope, StatementIndex)>,
    /// 마지막 후보에 든 템플릿(#178). GPUI Kit은 후보를 넣고 알려 주지 않아, 바뀐 글과 견줘 넣은 것을 알아본다.
    offered: Option<Offered>,
}

/// 메뉴에 낸 템플릿.
struct Offered {
    /// 후보로 바뀔 글(친 이름)과 그때 글 전체의 길이.
    typed: Range<usize>,
    len: usize,
    snippets: Vec<ExpandedSnippet>,
}

/// 불러오기를 기다리는 자동완성 요청 하나.
struct Pending {
    /// 요청할 때의 글과 커서. 다시 채울 때 그대로인지 본다.
    text: Rope,
    cursor: usize,
    trigger: Trigger,
    /// 자동완성이 관심을 더한 자리. 끝나거나 요청이 바뀌면 거둔다.
    waiting: Vec<Parent>,
    started: Instant,
}

impl SqlCompletion {
    pub fn new() -> Self {
        Self::default()
    }

    /// 연결의 스키마 트리를 바꾼다(연결하거나 끊을 때). 옛 트리에 더한 관심은 거둔다.
    pub fn set_catalog(&self, catalog: Option<Entity<CatalogModel>>, cx: &mut App) {
        let (old, pending) = {
            let mut state = self.state.borrow_mut();
            (
                std::mem::replace(&mut state.catalog, catalog),
                state.pending.take(),
            )
        };
        if let (Some(old), Some(pending)) = (old, pending) {
            withdraw(&old, &pending.waiting, cx);
        }
    }

    /// 에디터의 자동완성 메뉴가 열렸는지 닫혔는지 적는다. 에디터가 바뀔 때마다 부른다. 방금 글자로 메뉴를 요청했으면
    /// 아직 열리지 않았어도 열린 것으로 둔다(요청한 메뉴가 열리기 전에 친 다음 글자도 메뉴를 이어 간다). 후보가 없어
    /// 열지 않았거나 Esc로 닫으면 다음에 적을 때 닫힌다.
    pub fn note_menu_open(&self, open: bool) {
        let requested = self.requested.take();
        self.menu_open.set(open || requested);
    }

    /// 지금 있는 후보. 불러오기를 요청하지 않는다(Ctrl+Space에서 후보가 하나인지 볼 때 쓴다).
    pub fn suggest_now(
        &self,
        text: &Rope,
        cursor: usize,
        trigger: Trigger,
        cx: &App,
    ) -> Suggestions {
        let catalog = self.state.borrow().catalog.clone();
        self.suggest_with(catalog.as_ref(), text, cursor, trigger, cx)
    }

    /// 스키마 트리가 바뀌었을 때 부른다. 기다리던 자리가 오면 후보를 다시 만들어 메뉴를 채운다.
    ///
    /// 글이나 커서가 요청 때와 다르면 기다리기를 버린다. 메뉴가 열려 있으면 늘 채우고, 닫혀 있으면 요청한 지
    /// [`LATE_OPEN_LIMIT`] 안일 때만 연다. 에디터에 포커스가 없거나 한글을 조합하는 중이면 보이지 않는다.
    pub fn refill(&self, editor: &Entity<EditorState>, window: &mut Window, cx: &mut App) {
        let (catalog, pending) = {
            let mut state = self.state.borrow_mut();
            (state.catalog.clone(), state.pending.take())
        };
        let (Some(catalog), Some(mut pending)) = (catalog, pending) else {
            return;
        };

        let (unchanged, open, can_show) = editor.update(cx, |state, cx| {
            let unchanged = state.text() == &pending.text && state.cursor() == pending.cursor;
            let can_show = gpui_kit::Focusable::focus_handle(&*state, cx).is_focused(window)
                && state.marked_text_range(window, cx).is_none();
            (unchanged, state.completion_menu_state().open, can_show)
        });
        if !unchanged {
            withdraw(&catalog, &pending.waiting, cx);
            return;
        }

        let (finished, in_flight, arrived) = {
            let tree = catalog.read(cx).tree();
            let (finished, in_flight): (Vec<Parent>, Vec<Parent>) = pending
                .waiting
                .iter()
                .partition(|parent| !is_loading(tree.state(**parent)));
            let arrived = finished
                .iter()
                .any(|parent| !matches!(tree.state(*parent), LoadState::Failed(_)));
            (finished, in_flight, arrived)
        };
        if finished.is_empty() {
            self.state.borrow_mut().pending = Some(pending);
            return;
        }
        withdraw(&catalog, &finished, cx);
        pending.waiting = in_flight;
        if !arrived {
            // 끝난 자리가 모두 실패했다. 새 이름이 없으니 메뉴를 다시 채우지 않는다. 채우면 고른 줄이 첫 행으로
            // 돌아간다(#65 25-8).
            if !pending.waiting.is_empty() {
                self.state.borrow_mut().pending = Some(pending);
            }
            return;
        }

        if !open && pending.started.elapsed() > LATE_OPEN_LIMIT {
            withdraw(&catalog, &pending.waiting, cx);
            return;
        }
        let suggestions = self.suggest_with(
            Some(&catalog),
            &pending.text,
            pending.cursor,
            pending.trigger,
            cx,
        );
        let fresh: Vec<Parent> = suggestions
            .missing
            .iter()
            .copied()
            .filter(|parent| !pending.waiting.contains(parent))
            .collect();
        request(&catalog, &fresh, cx);
        pending.waiting.extend(fresh);

        if can_show {
            let typed = suggestions.typed.clone();
            let query = pending.text.slice(typed.clone()).to_string();
            editor.update(cx, |state, cx| {
                let menu = state.completion_menu_state();
                let (start, query) = match menu.trigger_start_offset {
                    Some(start) => (start, menu.query.clone()),
                    None => (typed.start, query),
                };
                // GPUI Kit은 처음 후보를 따로 띄운 작업에서 메뉴에 넣는다. 아직 돌지 않았으면 버린다. 두면 지금 채운
                // 메뉴를 이름이 없는 처음 후보로 덮어쓴다(#114).
                state.dismiss_lsp_overlays(cx);
                state.present_completion_items(start, query, suggestions.items, cx);
            });
        }
        if !pending.waiting.is_empty() {
            self.state.borrow_mut().pending = Some(pending);
        }
    }

    /// 기다리던 요청을 버린다. 사용자가 메뉴를 닫았거나(Esc) 실행했을 때(Ctrl+Enter) 부른다. 그 뒤에 이름이 와도
    /// 메뉴를 다시 열지 않는다. 닫은 메뉴가 늦게 다시 뜨면 줄을 바꾸려던 Enter가 후보를 넣는다.
    pub fn abandon(&self, cx: &mut App) {
        let (catalog, pending) = {
            let mut state = self.state.borrow_mut();
            (state.catalog.clone(), state.pending.take())
        };
        if let (Some(catalog), Some(pending)) = (catalog, pending) {
            withdraw(&catalog, &pending.waiting, cx);
        }
    }

    /// 새 요청. 이번에 없는 자리를 요청한 뒤 앞 요청이 기다리던 자리의 관심을 거둔다.
    ///
    /// 요청을 먼저 한다. 같은 문장을 이어 치면 앞 요청과 같은 자리를 다시 원하는데, 거두기를 먼저 하면 관심이 잠깐
    /// 0이 되어 불러오던 조회를 취소하고 처음부터 다시 불러온다(키마다 서버에 취소를 보낸다).
    fn start_waiting(
        &self,
        text: &Rope,
        cursor: usize,
        trigger: Trigger,
        missing: &[Parent],
        cx: &mut App,
    ) {
        let (catalog, previous) = {
            let mut state = self.state.borrow_mut();
            (state.catalog.clone(), state.pending.take())
        };
        let Some(catalog) = catalog else {
            return;
        };
        request(&catalog, missing, cx);
        if let Some(previous) = previous {
            withdraw(&catalog, &previous.waiting, cx);
        }
        if missing.is_empty() {
            return;
        }
        self.state.borrow_mut().pending = Some(Pending {
            text: text.clone(),
            cursor,
            trigger,
            waiting: missing.to_vec(),
            started: Instant::now(),
        });
    }

    /// 지금 연결의 방언. 연결이 없으면 `None`이다.
    pub fn dialect(&self, cx: &App) -> Option<SqlDialect> {
        let state = self.state.borrow();
        state
            .catalog
            .as_ref()
            .map(|catalog| catalog.read(cx).dialect())
    }

    /// 트리 연결을 쓸 수 있으면(열렸거나 맺는 중) 그 트리의 이름으로, 아니면 키워드만으로 후보를 만든다. 커서의
    /// 문장만 나누도록 지난 글과의 같은 앞부분으로 검사점을 맞춘다.
    fn suggest_with(
        &self,
        catalog: Option<&Entity<CatalogModel>>,
        text: &Rope,
        cursor: usize,
        trigger: Trigger,
        cx: &App,
    ) -> Suggestions {
        let model = catalog.map(|catalog| catalog.read(cx));
        let (names, dialect) = match model {
            None => (None, SqlDialect::Postgres),
            Some(model) => {
                let names = match model.status() {
                    CatalogStatus::Open | CatalogStatus::Connecting => Some(model.tree()),
                    CatalogStatus::Unavailable(_) | CatalogStatus::Lost(_) => None,
                };
                (names, model.dialect())
            }
        };
        let settings = AppSettings::completion(cx);
        let snippets = AppSettings::snippets(cx);
        let mut found = self.with_index(text, dialect, |index| {
            suggest_in(text, cursor, trigger, names, index, settings, &snippets)
        });
        let snippets = std::mem::take(&mut found.snippets);
        self.state.borrow_mut().offered = (!snippets.is_empty()).then(|| Offered {
            typed: found.typed.clone(),
            len: text.len(),
            snippets,
        });
        found
    }

    /// 방금 바뀐 글이 메뉴에서 고른 템플릿을 넣은 것이면 넣은 자리와 그 템플릿(#178).
    pub fn inserted_snippet(&self, text: &Rope, cursor: usize) -> Option<(usize, ExpandedSnippet)> {
        let mut state = self.state.borrow_mut();
        let offered = state.offered.as_mut()?;
        let (start, typed) = (offered.typed.start, offered.typed.len());
        let found = offered.snippets.iter().position(|snippet| {
            let added = &snippet.text;
            // 한 글자만 는 글은 사용자가 친 것일 수 있다.
            added.len() > typed + 1
                && text.len() == offered.len - typed + added.len()
                && cursor == start + added.len()
                && text.slice(start..cursor) == **added
        })?;
        let snippet = offered.snippets.swap_remove(found);
        state.offered = None;
        Some((start, snippet))
    }

    /// 글에 맞춘 문장 검사점을 `read`에 빌려준다. 지난 글과 같은 앞부분은 다시 나누지 않는다.
    fn with_index<R>(
        &self,
        text: &Rope,
        dialect: SqlDialect,
        read: impl FnOnce(&mut StatementIndex) -> R,
    ) -> R {
        let previous = self.state.borrow_mut().index.take();
        let mut index = match previous {
            Some((old, mut index)) if index.dialect() == dialect => {
                index.keep_prefix(same_prefix(&old, text));
                index
            }
            _ => StatementIndex::new(dialect),
        };
        let found = read(&mut index);
        self.state.borrow_mut().index = Some((text.clone(), index));
        found
    }

    /// 지금 연결의 스키마 트리.
    pub fn catalog(&self) -> Option<Entity<CatalogModel>> {
        self.state.borrow().catalog.clone()
    }

    /// `offset`(바이트)에 있는 이름(#167). 범위는 글 전체의 자리다. 연결이 없으면 방언을 몰라 찾지 않는다.
    pub fn name_at(&self, text: &Rope, offset: usize, cx: &App) -> Option<NameSite> {
        let dialect = self.dialect(cx)?;
        self.with_index(text, dialect, |index| {
            let statement = index.statement_at(text.len(), offset, |range| rope_text(text, range));
            let base = statement.range.start;
            let mut site = name_at(&statement.text, offset.checked_sub(base)?, dialect)?;
            site.span = site.span.start + base..site.span.end + base;
            Some(site)
        })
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
        self.start_waiting(text, offset, trigger, &suggestions.missing, cx);
        Task::ready(Ok(CompletionResponse::Array(suggestions.items)))
    }

    /// 영문 글자, 숫자, `_`, `.`을 하나 칠 때만 띄운다. 한글은 띄우지 않는다. 한국어 IME는 조합을 확정하면서 Enter도
    /// 넘기는데, 그때 메뉴가 열려 있으면 줄을 바꾸려던 Enter가 후보를 넣는다(Task #25 수행계획서 3.6절). 숫자는 단어를
    /// 이어 칠 때(`c01`) 메뉴를 이어 가려고 받고, 숫자로 시작하는 단어는 [`suggest_in`]가 후보를 내지 않는다.
    ///
    /// 저절로 띄우기를 끄면(#84) 메뉴가 열려 있을 때만 받는다. Ctrl+Space로 연 메뉴는 이어 치는 글자로 좁혀지고,
    /// 닫힌 메뉴는 글자로 열리지 않는다. GPUI Kit은 글을 고칠 때마다 메뉴를 닫은 뒤 이 함수를 부르므로, 열려 있는지는
    /// 고치기 전에 적어 둔 값([`Self::note_menu_open`])으로 본다.
    fn is_completion_trigger(&self, _offset: usize, new_text: &str, cx: &mut App) -> bool {
        let mut chars = new_text.chars();
        let word = matches!(
            (chars.next(), chars.next()),
            (Some(c), None) if c.is_ascii_alphanumeric() || c == '_' || c == '.'
        );
        let trigger = word && (AppSettings::completion(cx).auto_popup || self.menu_open.get());
        self.requested.set(trigger);
        trigger
    }
}

/// 두 글이 앞에서부터 같은 바이트 수. 고친 글은 고치지 않은 조각을 지난 글과 함께 쓰므로(로프), 같은 조각은
/// 주소만 보고 넘어간다. 글 크기만큼 비교하지 않는다.
pub fn same_prefix(old: &Rope, new: &Rope) -> usize {
    let (mut olds, mut news) = (old.chunks(), new.chunks());
    let (mut a, mut b): (&[u8], &[u8]) = (&[], &[]);
    let mut same = 0;
    loop {
        if a.is_empty() {
            match olds.next() {
                Some(chunk) => a = chunk.as_bytes(),
                None => return same,
            }
            continue;
        }
        if b.is_empty() {
            match news.next() {
                Some(chunk) => b = chunk.as_bytes(),
                None => return same,
            }
            continue;
        }
        let n = a.len().min(b.len());
        let equal = std::ptr::eq(a.as_ptr(), b.as_ptr()) || a[..n] == b[..n];
        if !equal {
            return same + a.iter().zip(b).take_while(|(x, y)| x == y).count();
        }
        same += n;
        a = &a[n..];
        b = &b[n..];
    }
}

/// 아직 오지 않은 자리. 새로고침 중인 자리는 이미 자식이 있어 후보를 냈지만, 새 자식이 오면 다시 채운다.
fn is_loading(state: &LoadState) -> bool {
    matches!(state, LoadState::Loading(_) | LoadState::Refreshing(_))
}

pub fn request(catalog: &Entity<CatalogModel>, parents: &[Parent], cx: &mut App) {
    if parents.is_empty() {
        return;
    }
    catalog.update(cx, |model, cx| {
        for parent in parents {
            model.request(*parent, cx);
        }
    });
}

pub fn withdraw(catalog: &Entity<CatalogModel>, parents: &[Parent], cx: &mut App) {
    if parents.is_empty() {
        return;
    }
    catalog.update(cx, |model, cx| {
        for parent in parents {
            model.withdraw(*parent, cx);
        }
    });
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::input::Rope;

    use super::same_prefix;

    /// 같은 앞부분은 고친 자리까지다. 조각이 나뉜 큰 글에서도 같다.
    #[test]
    fn same_prefix_stops_at_first_change() {
        let text = "SELECT 12345;\n".repeat(20_000);
        let old = Rope::from(text.as_str());
        let mut new = old.clone();
        new.insert(150_000, "x");
        assert_eq!(same_prefix(&old, &new), 150_000);
        assert_eq!(same_prefix(&old, &old.clone()), text.len());
        let shorter = Rope::from(&text[..1000]);
        assert_eq!(same_prefix(&old, &shorter), 1000);
        // 바이트 수라 글자 중간일 수 있다(`글`과 `국`은 첫 바이트가 같다). 검사점은 `;` 바로 뒤라 상관없다.
        assert_eq!(same_prefix(&Rope::from("한글"), &Rope::from("한국")), 4);
    }
}
