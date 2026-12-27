//! 설정 창의 `SQL 템플릿`(#178). 왼쪽은 이름 목록, 오른쪽은 고른 템플릿의 이름, 설명, 내용이다.
//!
//! 기본 템플릿 그대로면 설정에 아무것도 남기지 않는다. 앱이 기본 템플릿을 고치면 따라간다.

use dadb_core::{
    Snippet, SnippetNameProblem, builtin_snippets, snippet_name_problem, tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
    px,
};

use crate::single_line::single_line_input;

const LIST_WIDTH: Pixels = px(176.);
const LIST_HEIGHT: Pixels = px(300.);

/// 저장할 수 없는 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnippetProblem {
    Name(SnippetNameProblem),
    /// 앞에 같은 이름이 있다. 자동완성은 대소문자를 가리지 않는다.
    Taken,
    /// 내용이 비었다.
    Body,
}

/// 저장할 수 없는 첫 템플릿과 그 이유.
fn first_problem(snippets: &[Snippet]) -> Option<(&Snippet, SnippetProblem)> {
    snippets.iter().enumerate().find_map(|(ix, snippet)| {
        let taken = || {
            snippets[..ix]
                .iter()
                .any(|other| other.name.eq_ignore_ascii_case(&snippet.name))
        };
        let problem = if let Some(problem) = snippet_name_problem(&snippet.name) {
            SnippetProblem::Name(problem)
        } else if taken() {
            SnippetProblem::Taken
        } else if snippet.body.trim().is_empty() {
            SnippetProblem::Body
        } else {
            return None;
        };
        Some((snippet, problem))
    })
}

fn problem_text(name: &str, problem: SnippetProblem) -> String {
    match problem {
        SnippetProblem::Name(SnippetNameProblem::Empty) => {
            tr!("템플릿 이름을 입력하세요", "Enter a name for the snippet").to_owned()
        }
        SnippetProblem::Name(SnippetNameProblem::Letters) => tr_format!(
            "템플릿 이름은 영문자로 시작하고 영문자, 숫자, 밑줄(_)만 쓸 수 있습니다: {name}",
            "Snippet names start with a letter and use only letters, digits, and underscores: {name}"
        ),
        SnippetProblem::Taken => tr_format!(
            "이름이 같은 템플릿이 있습니다: {name}",
            "Another snippet has the same name: {name}"
        ),
        SnippetProblem::Body => tr_format!(
            "템플릿 내용을 입력하세요: {name}",
            "Enter the text of the snippet: {name}"
        ),
    }
}

/// `SQL 템플릿`의 내용.
pub struct SnippetForm {
    snippets: Vec<Snippet>,
    chosen: Option<usize>,
    name: Entity<InputState>,
    about: Entity<InputState>,
    body: Entity<TextareaState>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 3],
}

impl SnippetForm {
    /// `saved`는 저장한 템플릿이다. 없으면 기본 템플릿이다.
    pub fn new(saved: Option<Vec<Snippet>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let about = cx.new(|cx| InputState::new(window, cx));
        let body = cx.new(|cx| TextareaState::new(window, cx));
        let subscriptions = [
            cx.subscribe(&name, |form, input, event: &InputEvent, cx| {
                let text = input.read(cx).value();
                form.edited(event, |snippet| snippet.name = text.as_str().into(), cx);
            }),
            cx.subscribe(&about, |form, input, event: &InputEvent, cx| {
                let text = input.read(cx).value();
                form.edited(event, |snippet| snippet.about = text.as_str().into(), cx);
            }),
            cx.subscribe(&body, |form, input, event: &InputEvent, cx| {
                let text = input.read(cx).value();
                form.edited(event, |snippet| snippet.body = text.as_str().into(), cx);
            }),
        ];
        let mut form = Self {
            snippets: Vec::new(),
            chosen: None,
            name,
            about,
            body,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        form.set(saved, window, cx);
        form
    }

    /// 다른 목록으로 바꾸고 첫 템플릿을 고른다.
    pub fn set(
        &mut self,
        saved: Option<Vec<Snippet>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.snippets = saved.unwrap_or_else(builtin_snippets);
        self.choose(0, window, cx);
    }

    /// 저장할 템플릿. 기본 템플릿 그대로면 `None`이다.
    pub fn snippets(&self) -> Option<Vec<Snippet>> {
        (!self.is_builtin()).then(|| self.snippets.clone())
    }

    /// 저장할 수 없는 이유.
    pub fn problem(&self) -> Option<String> {
        let (snippet, problem) = first_problem(&self.snippets)?;
        Some(problem_text(&snippet.name, problem))
    }

    fn is_builtin(&self) -> bool {
        self.snippets == builtin_snippets()
    }

    /// 칸에 친 것을 고른 템플릿에 적는다.
    fn edited(
        &mut self,
        event: &InputEvent,
        write: impl FnOnce(&mut Snippet),
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::Change)
            && let Some(snippet) = self.chosen.and_then(|ix| self.snippets.get_mut(ix))
        {
            write(snippet);
            cx.notify();
        }
    }

    /// `ix`의 템플릿을 칸에 보인다. 없으면 칸을 비운다.
    fn choose(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let snippet = self.snippets.get(ix);
        self.chosen = snippet.map(|_| ix);
        let [name, about, body] = snippet.map_or([""; 3], |snippet| {
            [&*snippet.name, &*snippet.about, &*snippet.body]
        });
        self.name
            .update(cx, |input, cx| input.set_value(name.to_owned(), window, cx));
        self.about.update(cx, |input, cx| {
            input.set_value(about.to_owned(), window, cx);
        });
        self.body
            .update(cx, |input, cx| input.set_value(body.to_owned(), window, cx));
        self.scroll.scroll_to_item(ix);
        cx.notify();
    }

    /// 빈 템플릿을 끝에 추가하고 이름 칸에 커서를 둔다.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.snippets.push(Snippet {
            name: "".into(),
            about: "".into(),
            body: "".into(),
        });
        self.choose(self.snippets.len() - 1, window, cx);
        self.name.update(cx, |input, cx| input.focus(window, cx));
    }

    /// 고른 템플릿을 지우고 그 자리의 다음 것(끝이면 앞의 것)을 고른다.
    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.chosen {
            self.snippets.remove(ix);
            self.choose(ix.min(self.snippets.len().saturating_sub(1)), window, cx);
        }
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (border, muted) = (cx.theme().border, cx.theme().muted_foreground);
        let rows = self.snippets.iter().enumerate().map(|(ix, snippet)| {
            let name: SharedString = if snippet.name.is_empty() {
                tr!("(이름 없음)", "(no name)").into()
            } else {
                snippet.name.to_string().into()
            };
            let about: SharedString = snippet.about.to_string().into();
            Button::new(("settings-snippet", ix))
                .ghost()
                .small()
                .w_full()
                .accessibility_label(format!("{name} {about}"))
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(
                            Label::new(name)
                                .id(("settings-snippet-row", ix))
                                .flex_none(),
                        )
                        .child(
                            Label::new(about)
                                .id(("settings-snippet-note", ix))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted),
                        ),
                )
                .selected(self.chosen == Some(ix))
                .on_click(cx.listener(move |form, _, window, cx| form.choose(ix, window, cx)))
        });
        v_flex()
            .id("settings-snippets")
            .test_support()
            .w(LIST_WIDTH)
            .h(LIST_HEIGHT)
            .flex_none()
            .p_1()
            .gap_0p5()
            .border_1()
            .border_color(border)
            .rounded_md()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows)
    }

    fn render_fields(&self, cx: &mut Context<Self>) -> Div {
        let empty = self.chosen.is_none();
        let mono = cx.theme().mono_font_family.clone();
        // 라벨 셋을 한 자리에서 만들어 저마다 id가 있어야 한다(접근성 트리).
        let field = |label: &'static str, input| {
            v_flex()
                .gap_1()
                .child(Label::new(label).id(label).text_xs())
                .child(input)
        };
        let (name, about) = (tr!("이름", "Name"), tr!("설명", "Description"));
        let body = tr!("내용", "Text");
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(field(
                name,
                div().id("settings-snippet-name").test_support().child(
                    single_line_input(&self.name)
                        .small()
                        .disabled(empty)
                        .aria_label(tr!("템플릿 이름", "Snippet name")),
                ),
            ))
            .child(field(
                about,
                div().id("settings-snippet-about").test_support().child(
                    single_line_input(&self.about)
                        .small()
                        .disabled(empty)
                        .aria_label(tr!("템플릿 설명", "Snippet description")),
                ),
            ))
            .child(field(
                body,
                div()
                    .id("settings-snippet-body")
                    .test_support()
                    .font_family(mono)
                    .child(
                        Textarea::new(&self.body)
                            .h(px(172.))
                            .disabled(empty)
                            .aria_label(tr!("템플릿 내용", "Snippet text")),
                    ),
            ))
    }
}

impl Render for SnippetForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let help = tr!(
            "SQL 에디터에서 이름을 입력하고 자동완성 메뉴에서 고르면 내용이 들어갑니다. ${열}처럼 쓴 곳은 채울 자리이고 \
             Tab으로 다음 자리로 갑니다. ${cursor}는 다 채운 뒤 커서가 갈 자리입니다",
            "Type a name in the SQL editor and pick it from the autocomplete menu to insert the \
             text. ${column} marks a place to fill in, and Tab moves to the next one. ${cursor} is \
             where the cursor goes when you are done"
        );
        v_flex()
            .gap_2()
            .child(Label::new(help).text_xs().text_color(muted))
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(self.render_list(cx))
                    .child(self.render_fields(cx)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("settings-snippet-add")
                            .small()
                            .label(tr!("추가", "Add"))
                            .accessibility_label(tr!("템플릿 추가", "Add snippet"))
                            .on_click(cx.listener(|form, _, window, cx| form.add(window, cx))),
                    )
                    .child(
                        Button::new("settings-snippet-remove")
                            .small()
                            .label(tr!("삭제", "Delete"))
                            .accessibility_label(tr!("템플릿 삭제", "Delete snippet"))
                            .disabled(self.chosen.is_none())
                            .on_click(cx.listener(|form, _, window, cx| form.remove(window, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("settings-snippet-reset")
                            .small()
                            .ghost()
                            .label(tr!("기본값으로 되돌리기", "Restore defaults"))
                            .disabled(self.is_builtin())
                            .on_click(cx.listener(|form, _, window, cx| {
                                form.set(None, window, cx);
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{Snippet, SnippetNameProblem, builtin_snippets};

    use super::{SnippetProblem, first_problem};

    fn problem(snippets: &[(&str, &str)]) -> Option<(String, SnippetProblem)> {
        let snippets: Vec<Snippet> = snippets
            .iter()
            .map(|(name, body)| Snippet {
                name: (*name).into(),
                about: "".into(),
                body: (*body).into(),
            })
            .collect();
        first_problem(&snippets).map(|(snippet, problem)| (snippet.name.to_string(), problem))
    }

    #[test]
    fn first_problem_is_named() {
        assert_eq!(first_problem(&builtin_snippets()), None);
        assert_eq!(problem(&[]), None);
        assert_eq!(
            problem(&[("a", "x"), ("A", "y")]),
            Some(("A".into(), SnippetProblem::Taken))
        );
        assert_eq!(
            problem(&[("a", " \n")]),
            Some(("a".into(), SnippetProblem::Body))
        );
        assert_eq!(
            problem(&[("a", "x"), ("", "y"), ("b c", "")]),
            Some((
                String::new(),
                SnippetProblem::Name(SnippetNameProblem::Empty)
            ))
        );
        assert_eq!(
            problem(&[("b c", "x")]),
            Some((
                "b c".into(),
                SnippetProblem::Name(SnippetNameProblem::Letters)
            ))
        );
    }
}
