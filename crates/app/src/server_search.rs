//! 서버에서 찾기 창(#168). 이름을 서버의 카탈로그에서 찾는다. 트리에 펼치지 않은 것도 나온다.
//!
//! 조회는 그 연결의 트리 작업에 보낸다([`Inquiry`]). Enter를 눌러야 묻고, 창을 닫으면 거둔다. 고른 것을 객체 패널이나 새 탭에
//! 여는 일은 [`OnFound`]로 `MainView`에 넘긴다.

use std::ops::Range;
use std::rc::Rc;

use dadb_core::{FoundKind, FoundName, Text, plural, table_select, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{InputState, MoveDown, MoveUp};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, UniformListScrollHandle,
    WeakEntity, Window, div, px, uniform_list,
};

use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::catalog_tree::GroupTable;
use crate::confirm_dialog::{close_finished, production_tag};
use crate::dialog_style::{dialog_body, open_dialog};
use crate::inquiry::{Answer, Inquiry};
use crate::language::width_by_language;
use crate::live::{ConnectionPlace, LiveKey};
use crate::object_panel::InspectRequest;
use crate::panel_rows::{group_item_text, relation_kind_text, routine_group};
use crate::query_state::with_commas;
use crate::single_line::single_line_input;

/// 한 번에 보이는 이름의 최대 개수. 더 있으면 알리고, 더 길게 입력해 좁히게 한다.
pub const NAME_LIMIT: usize = 500;
/// 목록 한 줄의 높이.
const ROW_HEIGHT: f32 = 26.;
/// 목록의 높이. 찾기 전에도 자리를 잡아 창이 움직이지 않게 한다.
const LIST_HEIGHT: f32 = 364.;

const TITLE: Text = Text::new("서버에서 찾기", "Find on server");
const NAME_HINT: Text = Text::new(
    "테이블, 열, 함수 이름의 일부",
    "Part of a table, column or function name",
);
/// 찾기 전의 안내.
pub const START_TEXT: Text = Text::new(
    "이름의 일부를 입력하고 Enter를 누르세요. 대소문자는 가리지 않습니다",
    "Type part of a name and press Enter. Case does not matter",
);
pub const SEARCHING_TEXT: Text = Text::new("찾는 중…", "Searching…");
/// 트리 연결을 잃었을 때.
const NO_CATALOG_TEXT: Text = Text::new(
    "연결이 끊겨 찾지 못했습니다. 다시 연결하세요",
    "Could not search because the connection was closed. Reconnect",
);

/// 고른 것을 어떻게 할지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// 객체 패널에 연다.
    Inspect(InspectRequest),
    /// 데이터를 새 탭에 연다.
    OpenData {
        live: LiveKey,
        name: String,
        sql: String,
    },
}

/// 고른 것을 열 때 부른다. 창은 이미 닫혔다.
pub type OnFound = Rc<dyn Fn(Found, &mut Window, &mut App)>;

/// 이름 찾기의 상태.
enum Names {
    /// 아직 찾지 않았다.
    Idle,
    Searching {
        text: String,
        inquiry: Inquiry,
    },
    Done {
        text: String,
        found: Vec<FoundName>,
        /// [`NAME_LIMIT`]보다 많았다.
        more: bool,
    },
    Failed(String),
}

/// 찾기 창의 본문.
pub struct ServerSearch {
    place: ConnectionPlace,
    model: WeakEntity<CatalogModel>,
    text: Entity<InputState>,
    names: Names,
    selected: usize,
    scroll: UniformListScrollHandle,
    on_found: OnFound,
}

impl ServerSearch {
    pub fn new(
        place: ConnectionPlace,
        model: &Entity<CatalogModel>,
        on_found: OnFound,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx).placeholder(NAME_HINT.get()));
        // 글이 찾은 것과 달라지면 Enter가 하는 일이 바뀐다.
        cx.observe(&text, |_, _, cx| cx.notify()).detach();
        Self {
            place,
            model: model.downgrade(),
            text,
            names: Names::Idle,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            on_found,
        }
    }

    /// `model`의 연결에서 찾는 창인지. 다시 연결했으면 모델이 달라져 앞의 결과를 쓰지 않는다.
    pub fn searches(&self, model: &Entity<CatalogModel>) -> bool {
        self.model == model.downgrade()
    }

    fn typed(&self, cx: &App) -> String {
        self.text.read(cx).value().trim().to_owned()
    }

    /// 입력한 글을 이미 찾았거나 찾는 중인지.
    fn is_current(&self, cx: &App) -> bool {
        match &self.names {
            Names::Searching { text, .. } | Names::Done { text, .. } => *text == self.typed(cx),
            Names::Idle | Names::Failed(_) => false,
        }
    }

    fn is_searching(&self) -> bool {
        matches!(self.names, Names::Searching { .. })
    }

    /// 입력한 글로 찾는다. 찾던 것이 있으면 거둔다.
    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
        let text = self.typed(cx);
        if text.is_empty() {
            self.names = Names::Idle;
            cx.notify();
            return;
        }
        let load = LoadTarget::Names {
            text: text.as_str().into(),
            // 하나 더 물어 더 있는지 안다.
            limit: NAME_LIMIT + 1,
        };
        self.names = match self.model.upgrade() {
            None => Names::Failed(NO_CATALOG_TEXT.get().to_owned()),
            Some(model) => match Inquiry::send(&model, load, window, cx, Self::names_arrived) {
                Ok(inquiry) => Names::Searching { text, inquiry },
                Err(error) => Names::Failed(error.text(failed_text, NO_CATALOG_TEXT)),
            },
        };
        cx.notify();
    }

    /// 찾던 것을 멈춘다. 서버에서 돌고 있으면 취소한다. 찾은 것은 남는다.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.is_searching()
            && let Names::Searching { inquiry, .. } =
                std::mem::replace(&mut self.names, Names::Idle)
        {
            inquiry.withdraw(cx);
            cx.notify();
        }
    }

    fn names_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = match &mut self.names {
            Names::Searching { text, inquiry } if inquiry.id() == id => std::mem::take(text),
            _ => return,
        };
        self.names = match answer {
            Ok(Loaded::Names(mut found)) => {
                let more = found.len() > NAME_LIMIT;
                found.truncate(NAME_LIMIT);
                Names::Done { text, found, more }
            }
            Ok(_) => return,
            Err(error) => Names::Failed(error.text(failed_text, NO_CATALOG_TEXT)),
        };
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn found(&self) -> &[FoundName] {
        match &self.names {
            Names::Done { found, .. } => found,
            Names::Idle | Names::Searching { .. } | Names::Failed(_) => &[],
        }
    }

    fn picked(&self) -> Option<&FoundName> {
        self.found().get(self.selected)
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        self.selected = row.min(self.found().len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// 고른 것을 객체 패널에 여는 요청. 열이면 그 테이블이다.
    fn inspect_request(&self, cx: &App) -> Option<Found> {
        let picked = self.picked()?;
        let groups = self.model.upgrade()?.read(cx).tree().groups();
        Some(Found::Inspect(inspect_request(
            self.place.key,
            picked,
            groups,
        )))
    }

    /// 고른 테이블의 데이터를 여는 요청. 함수면 없다.
    fn data_request(&self, cx: &App) -> Option<Found> {
        let picked = self.picked()?;
        let relation = relation_of(picked)?;
        let dialect = self.model.upgrade()?.read(cx).dialect();
        Some(Found::OpenData {
            live: self.place.key,
            name: relation.to_owned(),
            sql: table_select(&picked.schema, relation, dialect),
        })
    }

    /// 목록 위의 한 줄: 안내, 찾는 중, 개수, 못 찾은 이유.
    fn status(&self) -> String {
        match &self.names {
            Names::Idle => START_TEXT.get().to_owned(),
            Names::Searching { .. } => SEARCHING_TEXT.get().to_owned(),
            Names::Failed(message) => message.clone(),
            Names::Done { text, found, .. } if found.is_empty() => tr_format!(
                "{text} 글자가 든 이름이 없습니다",
                "No name contains {text}"
            ),
            Names::Done { more: true, .. } => {
                let shown = with_commas(NAME_LIMIT);
                tr_format!(
                    "{shown}개까지만 보입니다. 더 있으니 이름을 더 입력해 좁히세요",
                    "Showing the first {shown}. Type more of the name to narrow it down"
                )
            }
            Names::Done { found, .. } => {
                let (count, names_en) = (found.len(), plural(found.len(), "name", "names"));
                tr_format!("{count}개를 찾았습니다", "Found {count} {names_en}")
            }
        }
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (selected_bg, muted) = (theme.accent, theme.muted_foreground);
        range
            .filter_map(|ix| {
                let found = self.found().get(ix)?;
                let line = found_line(found);
                Some(
                    h_flex()
                        .id(("find-row", ix))
                        .test_support()
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .px_2()
                        .gap_3()
                        .items_center()
                        .when(self.selected == ix, |row| row.bg(selected_bg))
                        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                            view.clicked(ix, event, window, cx);
                        }))
                        .child(
                            Label::new(line.kind)
                                .id(("find-kind", ix))
                                .text_xs()
                                .text_color(muted)
                                .flex_none()
                                .w(kind_width())
                                .truncate(),
                        )
                        .child(
                            Label::new(line.name)
                                .id(("find-name", ix))
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            Label::new(line.place)
                                .id(("find-place", ix))
                                .text_xs()
                                .text_color(muted)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn clicked(
        &mut self,
        row: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(row, cx);
        // 누른 뒤에도 ↑·↓와 Enter가 목록에 닿게 입력란에 포커스를 둔다.
        self.text.update(cx, |text, cx| text.focus(window, cx));
        if event.click_count() >= 2 {
            let view = cx.entity();
            window.defer(cx, move |window, cx| {
                open_picked(&view, Self::inspect_request, window, cx);
            });
        }
    }

    /// 입력란에 글을 넣는다(화면 테스트).
    #[cfg(test)]
    pub fn type_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.text
            .update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    }

    /// 보이는 줄들(화면 테스트).
    #[cfg(test)]
    pub fn lines(&self) -> Vec<String> {
        self.found()
            .iter()
            .map(|found| {
                let line = found_line(found);
                format!("{} {} {}", line.kind, line.name, line.place)
            })
            .collect()
    }
}

impl Render for ServerSearch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted, danger) = (theme.border, theme.muted_foreground, theme.danger);
        let failed = matches!(self.names, Names::Failed(_));
        let production = self.place.is_production();
        let search = if self.is_searching() {
            Button::new("find-stop")
                .label(tr!("멈추기", "Stop"))
                .on_click(cx.listener(|view, _, _, cx| view.stop(cx)))
        } else {
            Button::new("find-start")
                .label(tr!("찾기", "Find"))
                .disabled(self.typed(cx).is_empty())
                .on_click(cx.listener(|view, _, window, cx| view.search(window, cx)))
        };
        dialog_body()
            // 한 줄 입력란은 ↑·↓에 할 일이 없다. 목록에서 고르는 데 쓴다.
            .capture_action(cx.listener(|view, _: &MoveUp, _, cx| {
                view.select(view.selected.saturating_sub(1), cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|view, _: &MoveDown, _, cx| {
                view.select(view.selected + 1, cx);
                cx.stop_propagation();
            }))
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .when(production, |row| row.child(production_tag("find-tag", cx)))
                    .child(
                        Label::new(self.place.name.clone())
                            .id("find-connection")
                            .text_color(muted),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(single_line_input(&self.text).aria_label(NAME_HINT.get())),
                    )
                    .child(search),
            )
            .child(
                Label::new(self.status())
                    .id("find-status")
                    .text_xs()
                    .text_color(if failed { danger } else { muted }),
            )
            .child(
                div().border_1().border_color(border).rounded_sm().child(
                    uniform_list(
                        "find-rows",
                        self.found().len(),
                        cx.processor(|view, range: Range<usize>, _, cx| {
                            view.render_rows(range, cx)
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .h(px(LIST_HEIGHT)),
                ),
            )
    }
}

/// 종류 칸의 너비.
fn kind_width() -> Pixels {
    width_by_language(80., 120.)
}

fn failed_text(message: &str) -> String {
    tr_format!("찾지 못했습니다: {message}", "Could not search: {message}")
}

/// 찾은 것이 든 테이블이나 뷰. 함수면 없다.
fn relation_of(found: &FoundName) -> Option<&str> {
    match &found.kind {
        FoundKind::Relation(_) => Some(&found.name),
        FoundKind::Column { relation, .. } => Some(relation),
        FoundKind::Routine { .. } => None,
    }
}

/// 목록 한 줄의 글.
struct FoundLine {
    kind: &'static str,
    name: SharedString,
    place: SharedString,
}

fn found_line(found: &FoundName) -> FoundLine {
    let FoundName { schema, name, kind } = found;
    let (kind, name, place) = match kind {
        FoundKind::Relation(kind) => (
            relation_kind_text(*kind),
            name.to_string(),
            schema.to_string(),
        ),
        FoundKind::Routine { kind, arguments } => {
            let shown = match arguments {
                Some(arguments) => format!("{name}({arguments})"),
                None => name.to_string(),
            };
            (
                group_item_text(routine_group(*kind)),
                shown,
                schema.to_string(),
            )
        }
        FoundKind::Column {
            relation,
            type_name,
            ..
        } => (
            tr!("열", "Column"),
            name.to_string(),
            format!("{schema}.{relation} · {type_name}"),
        ),
    };
    FoundLine {
        kind,
        name: name.into(),
        place: place.into(),
    }
}

/// 찾은 것을 객체 패널에 열 요청. 열이면 그 테이블의 열 탭이다.
fn inspect_request(live: LiveKey, found: &FoundName, groups: GroupTable) -> InspectRequest {
    let FoundName { schema, name, kind } = found;
    match kind {
        FoundKind::Relation(kind) => {
            InspectRequest::of_relation(live, (schema, name), *kind, groups)
        }
        FoundKind::Column {
            relation,
            relation_kind,
            ..
        } => InspectRequest::of_relation(live, (schema, relation), *relation_kind, groups),
        FoundKind::Routine { kind, arguments } => InspectRequest::of_routine(
            live,
            (schema, name),
            routine_group(*kind),
            arguments.as_deref(),
        ),
    }
}

/// 고른 것을 연다. 고른 것이 없거나 `request`를 만들 수 없으면 창을 그대로 둔다.
fn open_picked(
    view: &Entity<ServerSearch>,
    request: impl Fn(&ServerSearch, &App) -> Option<Found>,
    window: &mut Window,
    cx: &mut App,
) {
    let (request, on_found) = {
        let view = view.read(cx);
        (request(view, cx), Rc::clone(&view.on_found))
    };
    if let Some(request) = request {
        // 여는 일이 확인 창을 띄울 수 있어 이 창을 먼저 닫는다.
        close_finished(window, cx);
        on_found(request, window, cx);
    }
}

/// `view`를 창으로 띄우고 입력란에 포커스를 준다. 앞에서 찾은 글은 골라 두어 바로 새로 입력할 수 있다.
pub fn open_server_search(view: &Entity<ServerSearch>, window: &mut Window, cx: &mut App) {
    let content = view.clone();
    open_dialog(window, cx, move |dialog, _, cx| {
        let (inspectable, readable) = {
            let search = content.read(cx);
            (
                search.picked().is_some(),
                search
                    .picked()
                    .is_some_and(|found| relation_of(found).is_some()),
            )
        };
        let (enter, closed) = (content.clone(), content.clone());
        let (data, inspect) = (content.clone(), content.clone());
        dialog
            .title(TITLE.get())
            .w(px(760.))
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("find-close")
                            .label(tr!("닫기", "Close"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("find-data")
                            .label(tr!("데이터 보기", "View data"))
                            .disabled(!readable)
                            .on_click(move |_, window, cx| {
                                open_picked(&data, ServerSearch::data_request, window, cx);
                            }),
                    )
                    .child(
                        Button::new("find-inspect")
                            .primary()
                            .label(tr!("정의 보기", "Show definition"))
                            .disabled(!inspectable)
                            .on_click(move |_, window, cx| {
                                open_picked(&inspect, ServerSearch::inspect_request, window, cx);
                            }),
                    ),
            )
            // Enter: 새로 입력한 글이면 찾고, 이미 찾은 글이면 고른 것을 연다.
            .on_ok(move |_, window, cx| {
                if enter.read(cx).is_current(cx) {
                    open_picked(&enter, ServerSearch::inspect_request, window, cx);
                } else {
                    enter.update(cx, |view, cx| view.search(window, cx));
                }
                false
            })
            .on_close(move |_, _, cx| closed.update(cx, ServerSearch::stop))
    });
    view.read(cx).text.clone().update(cx, |text, cx| {
        text.focus(window, cx);
        text.select_all(window, cx);
    });
}
