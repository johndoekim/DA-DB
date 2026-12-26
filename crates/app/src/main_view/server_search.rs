//! 서버에서 찾기(#168) 창을 열고, 고른 것을 객체 패널이나 새 탭에 연다.

use std::rc::Rc;

use dadb_core::Text;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{AppContext as _, Context, Window};

use super::{FindOnServer, MainView};
use crate::live::LiveKey;
use crate::note::push_note;
use crate::server_search::data::DataStart;
use crate::server_search::{Found, OnFound, ServerSearch, open_server_search};

/// 연결이 없는 탭에서 눌렀을 때.
pub const NOT_CONNECTED_TEXT: Text = Text::new(
    "먼저 연결하세요. 찾기는 연결한 서버에서 합니다",
    "Connect first. The search runs on the connected server",
);

impl MainView {
    /// Ctrl+P. 고른 탭의 연결에서 찾는다.
    pub(super) fn find_on_server(
        &mut self,
        _: &FindOnServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_server_search(None, None, window, cx);
    }

    /// `live` 연결에서 찾는 창을 연다. 없으면 고른 탭의 연결이다. 다른 창이 떠 있으면 열지 않는다.
    ///
    /// `start`가 있으면 데이터 탭에서 그 테이블을 고른 채로 연다(스키마·테이블 메뉴).
    ///
    /// 창은 닫아도 하나를 남겨 둔다. 같은 연결에서 다시 열면 앞에서 찾은 것이 보여 다음 것을 이어서 고를 수 있다.
    pub(super) fn open_server_search(
        &mut self,
        live: Option<LiveKey>,
        start: Option<DataStart>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let workspace = self.workspace.read(cx);
        let connection = live
            .or_else(|| workspace.connection_of(workspace.active_key()))
            .and_then(|key| self.live(key))
            .filter(|live| live.is_open());
        let Some((place, model)) =
            connection.and_then(|live| Some((live.place(), live.catalog.clone()?)))
        else {
            let text = NOT_CONNECTED_TEXT.get().to_owned();
            push_note(NotificationType::Info, "find-note", text, window, cx);
            return;
        };
        let kept = self
            .server_search
            .take()
            .filter(|search| search.read(cx).searches(&model));
        let view = kept.unwrap_or_else(|| {
            let main = cx.entity().downgrade();
            let on_found: OnFound = Rc::new(move |found, window, cx| {
                main.update(cx, |main, cx| main.open_found_name(found, window, cx))
                    .ok();
            });
            cx.new(|cx| ServerSearch::new(place, &model, on_found, window, cx))
        });
        self.server_search = Some(view.clone());
        open_server_search(&view, window, cx);
        if let Some(start) = start {
            view.update(cx, |view, cx| view.show_data(start, window, cx));
        }
    }

    fn open_found_name(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        match found {
            Found::Inspect(request) => self.inspect(request, window, cx),
            Found::OpenData { live, name, sql } => {
                self.open_data(live, &name, &sql, None, window, cx);
            }
        }
    }
}
