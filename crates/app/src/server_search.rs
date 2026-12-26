//! 서버에서 찾기 창(#168). 탭이 둘이다. [`names`]는 이름을, [`data`]는 고른 테이블의 값을 찾는다.
//!
//! 조회는 그 연결의 트리 작업에 보낸다([`Inquiry`]). Enter를 눌러야 묻고, 창을 닫으면 거둔다. 고른 것을 객체 패널이나 새 탭에
//! 여는 일은 [`OnFound`]로 `MainView`에 넘긴다.
//!
//! [`Inquiry`]: crate::inquiry::Inquiry

pub mod data;
pub mod names;
mod run;

use std::rc::Rc;

use dadb_core::{Text, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, TestSupportExt as _, WeakEntity, Window,
    div, px,
};

use self::data::{DataSearch, DataStart};
use self::names::{NameSearch, relation_of};
use crate::catalog_model::CatalogModel;
use crate::confirm_dialog::{close_finished, production_tag};
use crate::dialog_style::{dialog_body, open_dialog};
use crate::live::{ConnectionPlace, LiveKey};
use crate::object_panel::InspectRequest;
use crate::tab_item::tab_item;

/// 목록 한 줄의 높이.
const ROW_HEIGHT: f32 = 26.;

const TITLE: Text = Text::new("서버에서 찾기", "Find on server");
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

/// 목록의 줄을 두 번 눌렀다. 고른 것을 연다.
pub struct OpenPicked;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchTab {
    Names,
    Data,
}

const TABS: [SearchTab; 2] = [SearchTab::Names, SearchTab::Data];

impl SearchTab {
    fn label(self) -> &'static str {
        match self {
            Self::Names => tr!("이름", "Names"),
            Self::Data => tr!("데이터", "Data"),
        }
    }
}

/// 찾기 창의 본문.
pub struct ServerSearch {
    place: ConnectionPlace,
    model: WeakEntity<CatalogModel>,
    tab: SearchTab,
    names: Entity<NameSearch>,
    data: Entity<DataSearch>,
    on_found: OnFound,
    _opens: [Subscription; 2],
}

impl ServerSearch {
    pub fn new(
        place: ConnectionPlace,
        model: &Entity<CatalogModel>,
        on_found: OnFound,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let names = cx.new(|cx| NameSearch::new(place.key, model, window, cx));
        let data = cx.new(|cx| DataSearch::new(place.key, model, window, cx));
        let opens = [
            cx.subscribe_in(&names, window, |_, _, _: &OpenPicked, window, cx| {
                Self::open_later(window, cx);
            }),
            cx.subscribe_in(&data, window, |_, _, _: &OpenPicked, window, cx| {
                Self::open_later(window, cx);
            }),
        ];
        Self {
            place,
            model: model.downgrade(),
            tab: SearchTab::Names,
            names,
            data,
            on_found,
            _opens: opens,
        }
    }

    /// `model`의 연결에서 찾는 창인지. 다시 연결했으면 모델이 달라져 앞의 결과를 쓰지 않는다.
    pub fn searches(&self, model: &Entity<CatalogModel>) -> bool {
        self.model == model.downgrade()
    }

    fn open_later(window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        window.defer(cx, move |window, cx| {
            open_picked(&view, Self::main_request, window, cx);
        });
    }

    /// `tab`을 보이고 그 입력란에 포커스를 준다.
    fn show(&mut self, tab: SearchTab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        if tab == SearchTab::Data {
            self.data.update(cx, |data, cx| data.prepare(window, cx));
        }
        self.focus(window, cx);
        cx.notify();
    }

    /// 데이터 탭을 보이고 `start`의 테이블을 고른다.
    pub fn show_data(&mut self, start: DataStart, window: &mut Window, cx: &mut Context<Self>) {
        self.data
            .update(cx, |data, cx| data.start_at(start, window, cx));
        self.show(SearchTab::Data, window, cx);
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.tab {
            SearchTab::Names => self.names.read(cx).input().clone(),
            SearchTab::Data => self.data.read(cx).input().clone(),
        }
        .update(cx, |text, cx| {
            text.focus(window, cx);
            text.select_all(window, cx);
        });
    }

    /// 찾던 것을 모두 멈춘다.
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.names.update(cx, NameSearch::stop);
        self.data.update(cx, DataSearch::stop);
    }

    /// Enter: 새로 입력한 글이면 찾고, 이미 찾은 글이면 고른 것을 연다.
    fn enter(view: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let (current, names, data) = {
            let search = view.read(cx);
            let current = match search.tab {
                SearchTab::Names => search.names.read(cx).is_current(cx),
                SearchTab::Data => search.data.read(cx).is_current(cx),
            };
            (current, search.names.clone(), search.data.clone())
        };
        match view.read(cx).tab {
            _ if current => open_picked(view, Self::main_request, window, cx),
            SearchTab::Names => names.update(cx, |names, cx| names.search(window, cx)),
            SearchTab::Data => data.update(cx, |data, cx| data.search(window, cx)),
        }
    }

    /// Enter와 두 번 누르기가 여는 것.
    fn main_request(&self, cx: &App) -> Option<Found> {
        match self.tab {
            SearchTab::Names => self.names.read(cx).inspect_request(cx),
            SearchTab::Data => self.data.read(cx).rows_request(),
        }
    }

    fn name_data_request(&self, cx: &App) -> Option<Found> {
        self.names.read(cx).data_request(cx)
    }

    /// 탭마다의 단추. 닫기는 늘 있다.
    fn footer(view: &Entity<Self>, cx: &App) -> DialogFooter {
        let search = view.read(cx);
        let footer = DialogFooter::new().child(
            Button::new("find-close")
                .label(tr!("닫기", "Close"))
                .on_click(|_, window, cx| window.close_dialog(cx)),
        );
        let main = view.clone();
        let open_main = move |_: &_, window: &mut Window, cx: &mut App| {
            open_picked(&main, Self::main_request, window, cx);
        };
        match search.tab {
            SearchTab::Names => {
                let picked = search.names.read(cx).picked();
                let readable = picked.is_some_and(|found| relation_of(found).is_some());
                let data = view.clone();
                footer
                    .child(
                        Button::new("find-data")
                            .label(tr!("데이터 보기", "View data"))
                            .disabled(!readable)
                            .on_click(move |_, window, cx| {
                                open_picked(&data, Self::name_data_request, window, cx);
                            }),
                    )
                    .child(
                        Button::new("find-inspect")
                            .primary()
                            .label(tr!("정의 보기", "Show definition"))
                            .disabled(picked.is_none())
                            .on_click(open_main),
                    )
            }
            SearchTab::Data => footer.child(
                Button::new("find-rows")
                    .primary()
                    .label(tr!("행 보기", "View rows"))
                    .disabled(search.data.read(cx).rows_request().is_none())
                    .on_click(open_main),
            ),
        }
    }

    #[cfg(test)]
    pub fn names(&self) -> &Entity<NameSearch> {
        &self.names
    }

    /// 데이터 탭을 누른 것처럼 한다(화면 테스트).
    #[cfg(test)]
    pub fn pick_data_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(SearchTab::Data, window, cx);
    }

    #[cfg(test)]
    pub fn data(&self) -> &Entity<DataSearch> {
        &self.data
    }
}

impl Render for ServerSearch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = TABS.iter().position(|tab| *tab == self.tab).unwrap_or(0);
        let bar = TABS
            .iter()
            .fold(
                TabBar::new("find-tabs").selected_index(selected),
                |bar, tab| bar.child(tab_item().label(tab.label())),
            )
            .on_click(cx.listener(|view, ix: &usize, window, cx| {
                if let Some(tab) = TABS.get(*ix) {
                    view.show(*tab, window, cx);
                }
            }));
        let production = self.place.is_production();
        dialog_body()
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .when(production, |row| row.child(production_tag("find-tag", cx)))
                    .child(
                        Label::new(self.place.name.clone())
                            .id("find-connection")
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
            .child(div().id("find-tab-bar").test_support().child(bar))
            .map(|body| match self.tab {
                SearchTab::Names => body.child(self.names.clone()),
                SearchTab::Data => body.child(self.data.clone()),
            })
    }
}

fn failed_text(message: &str) -> String {
    tr_format!("찾지 못했습니다: {message}", "Could not search: {message}")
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
        let (enter, closed) = (content.clone(), content.clone());
        dialog
            .title(TITLE.get())
            .w(px(760.))
            .child(content.clone())
            .footer(ServerSearch::footer(&content, cx))
            .on_ok(move |_, window, cx| {
                ServerSearch::enter(&enter, window, cx);
                false
            })
            .on_close(move |_, _, cx| closed.update(cx, ServerSearch::stop))
    });
    view.update(cx, |view, cx| view.focus(window, cx));
}
