//! 도구 탭(#173~#176): ER 다이어그램처럼 SQL을 편집하지 않는 화면. 편집 탭들의 오른쪽에 종류마다 하나씩 연 순서로 둔다. 작업
//! 공간의 탭이 아니라서 파일에 남지 않는다.
//!
//! 도구가 보이는 동안 작업 영역은 에디터와 결과 대신 그 도구다. 에디터에 하는 동작(실행, 저장, 커밋 등)은 받지 않는다. 보이지
//! 않는 글을 실행하거나 커밋하게 되기 때문이다. 다른 편집 탭이 앞으로 나오면 저절로 물러난다.

use dadb_core::{SessionTools, tr};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _,
    InteractiveElement as _, Subscription, Window,
};

use super::MainView;
use crate::compare_view::{CompareEvent, ComparePlace, CompareRequest, CompareView};
use crate::diagram_view::{DiagramEvent, DiagramRequest, DiagramView};
use crate::live::LiveKey;
use crate::server_status_view::{ServerStatusView, StatusEvent, StatusPlace};
use crate::sessions_view::{SessionsEvent, SessionsPlace, SessionsView, Visibility};
use crate::sql_tab::TabKey;
use crate::sql_workspace::window_title;
use crate::value_panel::{PanelTab, ValuePanelState};
use crate::view_reuse::reuse_unchanged;

/// 도구의 종류. 종류마다 탭이 하나다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolKind {
    Diagram,
    Compare,
    Sessions,
    Status,
}

impl ToolKind {
    /// 닫기 단추의 id.
    pub fn close_id(self) -> &'static str {
        match self {
            Self::Diagram => "diagram-close",
            Self::Compare => "compare-close",
            Self::Sessions => "sessions-close",
            Self::Status => "status-close",
        }
    }

    /// 닫기 단추의 접근성 이름.
    pub fn close_label(self) -> &'static str {
        match self {
            Self::Diagram => tr!("다이어그램 닫기", "Close the diagram"),
            Self::Compare => tr!("구조 비교 닫기", "Close the comparison"),
            Self::Sessions => tr!("세션과 락 닫기", "Close sessions and locks"),
            Self::Status => tr!("서버 상태 닫기", "Close the server status"),
        }
    }
}

/// 도구 하나의 화면.
#[derive(Clone)]
pub(super) enum ToolView {
    Diagram(Entity<DiagramView>),
    Compare(Entity<CompareView>),
    Sessions(Entity<SessionsView>),
    Status(Entity<ServerStatusView>),
}

impl ToolView {
    fn kind(&self) -> ToolKind {
        match self {
            Self::Diagram(_) => ToolKind::Diagram,
            Self::Compare(_) => ToolKind::Compare,
            Self::Sessions(_) => ToolKind::Sessions,
            Self::Status(_) => ToolKind::Status,
        }
    }

    /// 탭에 보일 이름.
    fn label(&self, cx: &App) -> String {
        match self {
            Self::Diagram(view) => view.read(cx).label(),
            Self::Compare(view) => view.read(cx).label(),
            Self::Sessions(view) => view.read(cx).label(),
            Self::Status(view) => view.read(cx).label(),
        }
    }

    /// 보고 있는 연결들.
    fn lives(&self, cx: &App) -> Vec<LiveKey> {
        match self {
            Self::Diagram(view) => vec![view.read(cx).live()],
            Self::Compare(view) => view.read(cx).lives(),
            Self::Sessions(view) => vec![view.read(cx).live()],
            Self::Status(view) => vec![view.read(cx).live()],
        }
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        let focus = match self {
            Self::Diagram(view) => view.focus_handle(cx),
            Self::Compare(view) => view.focus_handle(cx),
            Self::Sessions(view) => view.focus_handle(cx),
            Self::Status(view) => view.focus_handle(cx),
        };
        focus.focus(window, cx);
    }

    /// 나가 있는 조회를 거둔다.
    fn withdraw(&self, cx: &mut App) {
        match self {
            Self::Diagram(view) => view.update(cx, DiagramView::withdraw),
            Self::Compare(view) => view.update(cx, CompareView::withdraw),
            Self::Sessions(view) => view.update(cx, SessionsView::withdraw),
            Self::Status(view) => view.update(cx, ServerStatusView::withdraw),
        }
    }

    pub fn element(self, window: &Window) -> AnyElement {
        match self {
            Self::Diagram(view) => reuse_unchanged(view, window),
            Self::Compare(view) => reuse_unchanged(view, window),
            Self::Sessions(view) => reuse_unchanged(view, window),
            Self::Status(view) => reuse_unchanged(view, window),
        }
    }
}

struct ToolTab {
    view: ToolView,
    _events: Vec<Subscription>,
}

/// 열린 도구들.
#[derive(Default)]
pub(super) struct ToolTabs {
    /// 연 순서다.
    tabs: Vec<ToolTab>,
    /// 보이는 도구와, 보이기 시작할 때 고른 편집 탭. 고른 탭이 달라지면 물러난다.
    over: Option<(ToolKind, TabKey)>,
}

impl ToolTabs {
    fn get(&self, kind: ToolKind) -> Option<&ToolView> {
        let tab = self.tabs.iter().find(|tab| tab.view.kind() == kind)?;
        Some(&tab.view)
    }

    /// 새 도구의 탭을 맨 뒤에 둔다.
    fn add(&mut self, view: ToolView, events: Vec<Subscription>) {
        self.tabs.push(ToolTab {
            view,
            _events: events,
        });
    }
}

/// 탭 줄에 보일 도구 탭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ToolTabView {
    pub kind: ToolKind,
    pub label: String,
    pub shown: bool,
}

impl MainView {
    /// 다이어그램을 연다. 이미 열려 있으면 그 탭에 보인다.
    pub(super) fn open_diagram(
        &mut self,
        request: &DiagramRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.panel.read(cx).catalog(request.live).cloned() else {
            return;
        };
        if let Some(ToolView::Diagram(view)) = self.tools.get(ToolKind::Diagram) {
            view.clone().update(cx, |view, cx| {
                view.open(request.clone(), &model, window, cx);
            });
        } else {
            let view = cx.new(|cx| DiagramView::new(request.clone(), &model, window, cx));
            let events = cx.subscribe_in(&view, window, Self::on_diagram_event);
            self.tools.add(ToolView::Diagram(view), vec![events]);
        }
        self.show_tool(ToolKind::Diagram, window, cx);
    }

    fn on_diagram_event(
        &mut self,
        _: &Entity<DiagramView>,
        event: &DiagramEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            DiagramEvent::OpenData { live, name, sql } => {
                self.open_data(*live, name, sql, None, window, cx);
            }
            DiagramEvent::Inspect(request) => self.inspect(request.clone(), window, cx),
            DiagramEvent::Renamed => {
                self.retitle(window, cx);
                cx.notify();
            }
        }
    }

    /// 구조 비교를 연다(#174). 이미 열려 있으면 그 탭에 보인다.
    pub(super) fn open_compare(
        &mut self,
        request: &CompareRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ToolView::Compare(view)) = self.tools.get(ToolKind::Compare) {
            view.clone()
                .update(cx, |view, cx| view.open(request.clone(), window, cx));
        } else {
            let places = self.compare_places();
            let view = cx.new(|cx| CompareView::new(request.clone(), places, window, cx));
            let events = vec![
                cx.subscribe_in(&view, window, Self::on_compare_event),
                // 연결을 맺고 끊으면 고를 수 있는 연결이 달라진다.
                cx.observe_in(&self.panel, window, |main, _, window, cx| {
                    let places = main.compare_places();
                    if let Some(ToolView::Compare(view)) = main.tools.get(ToolKind::Compare) {
                        view.clone()
                            .update(cx, |view, cx| view.set_places(places, window, cx));
                    }
                }),
            ];
            self.tools.add(ToolView::Compare(view), events);
        }
        self.show_tool(ToolKind::Compare, window, cx);
    }

    /// 구조를 비교할 수 있는, 연결되어 있는 연결들.
    fn compare_places(&self) -> Vec<ComparePlace> {
        self.lives
            .iter()
            .filter_map(|live| {
                let session = live.session.as_ref()?;
                Some(ComparePlace {
                    live: live.key,
                    connection: live.shown_name(),
                    tag: live.label.tag,
                    dialect: session.dialect(),
                    version: session.server_version(),
                    catalog: live.catalog.clone(),
                })
            })
            .collect()
    }

    fn on_compare_event(
        &mut self,
        _: &Entity<CompareView>,
        event: &CompareEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            CompareEvent::Inspect(request) => self.inspect(request.clone(), window, cx),
            CompareEvent::Changed => {
                self.retitle(window, cx);
                cx.notify();
            }
        }
    }

    /// 서버의 세션과 락을 연다(#175). 이미 열려 있으면 그 탭에 보인다.
    pub(super) fn open_sessions(
        &mut self,
        live: LiveKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.sessions_place(live, cx) else {
            return;
        };
        if let Some(ToolView::Sessions(view)) = self.tools.get(ToolKind::Sessions) {
            view.clone()
                .update(cx, |view, cx| view.open(place, window, cx));
        } else {
            let view = cx.new(|cx| SessionsView::new(place, window, cx));
            let events = vec![
                cx.subscribe_in(&view, window, |main, _, event, window, cx| match event {
                    SessionsEvent::Changed => {
                        main.retitle(window, cx);
                        cx.notify();
                    }
                }),
                // 연결을 끊거나 다시 맺으면 물을 곳이 달라진다.
                cx.observe_in(&self.panel, window, |main, _, window, cx| {
                    if let Some(ToolView::Sessions(view)) = main.tools.get(ToolKind::Sessions) {
                        let view = view.clone();
                        let place = main.sessions_place(view.read(cx).live(), cx);
                        view.update(cx, |view, cx| view.set_place(place, window, cx));
                    }
                }),
            ];
            self.tools.add(ToolView::Sessions(view), events);
        }
        self.show_tool(ToolKind::Sessions, window, cx);
    }

    /// `live`가 연결되어 있고 볼 세션이 있으면 그 연결.
    fn sessions_place(&self, live: LiveKey, cx: &App) -> Option<SessionsPlace> {
        let live = self.lives.iter().find(|found| found.key == live)?;
        let (session, catalog) = (live.session.as_ref()?, live.catalog.clone()?);
        let tools = catalog.read(cx).session_tools();
        (tools != SessionTools::None).then(|| SessionsPlace {
            live: live.key,
            connection: live.shown_name(),
            tag: live.label.tag,
            access: session.access(),
            tools,
            catalog,
        })
    }

    /// 세션 화면에 지금 보이는지 알린다. 보이지 않는 동안에는 서버에 묻지 않는다.
    fn sync_sessions(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ToolView::Sessions(view)) = self.tools.get(ToolKind::Sessions) else {
            return;
        };
        let visibility = match self.shown_tool(cx).map(ToolView::kind) {
            Some(ToolKind::Sessions) => Visibility::Shown,
            _ => Visibility::Hidden,
        };
        view.clone()
            .update(cx, |view, cx| view.set_visibility(visibility, window, cx));
    }

    /// 서버 상태의 그래프를 연다(#176). 이미 열려 있으면 그 탭에 보인다.
    pub(super) fn open_status(
        &mut self,
        live: LiveKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.status_place(live, cx) else {
            return;
        };
        if let Some(ToolView::Status(view)) = self.tools.get(ToolKind::Status) {
            view.clone()
                .update(cx, |view, cx| view.open(place, window, cx));
        } else {
            let view = cx.new(|cx| ServerStatusView::new(place, window, cx));
            let events = vec![
                cx.subscribe_in(&view, window, |main, _, event, window, cx| match event {
                    StatusEvent::Changed => {
                        main.retitle(window, cx);
                        cx.notify();
                    }
                }),
                // 연결을 끊거나 다시 맺으면 물을 곳이 달라진다.
                cx.observe_in(&self.panel, window, |main, _, window, cx| {
                    if let Some(ToolView::Status(view)) = main.tools.get(ToolKind::Status) {
                        let view = view.clone();
                        let place = main.status_place(view.read(cx).live(), cx);
                        view.update(cx, |view, cx| view.set_place(place, window, cx));
                    }
                }),
            ];
            self.tools.add(ToolView::Status(view), events);
        }
        self.show_tool(ToolKind::Status, window, cx);
    }

    /// `live`가 연결되어 있고 그릴 상태가 있으면 그 연결.
    fn status_place(&self, live: LiveKey, cx: &App) -> Option<StatusPlace> {
        let live = self.lives.iter().find(|found| found.key == live)?;
        let catalog = live.catalog.clone().filter(|_| live.session.is_some())?;
        let graphs = catalog.read(cx).status_graphs().cloned()?;
        Some(StatusPlace {
            live: live.key,
            connection: live.shown_name(),
            graphs,
            catalog,
        })
    }

    /// 도구 탭을 앞으로 낸다. 열려 있지 않으면 아무것도 하지 않는다.
    pub(super) fn show_tool(
        &mut self,
        kind: ToolKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tools.get(kind).is_some() {
            self.tools.over = Some((kind, self.workspace.read(cx).active_key()));
            self.focus_work(window, cx);
            self.retitle(window, cx);
            cx.notify();
        }
    }

    /// 에디터를 다시 보인다. 도구 탭은 탭 줄에 남는다.
    pub(super) fn hide_tool(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tools.over.take().is_some() {
            self.focus_work(window, cx);
            self.retitle(window, cx);
            cx.notify();
        }
    }

    /// 도구 탭을 닫는다. 기다리던 조회를 거둔다.
    pub(super) fn close_tool(
        &mut self,
        kind: ToolKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tools.over.is_some_and(|(shown, _)| shown == kind) {
            self.hide_tool(window, cx);
        }
        let tabs = &mut self.tools.tabs;
        if let Some(at) = tabs.iter().position(|tab| tab.view.kind() == kind) {
            tabs.remove(at).view.withdraw(cx);
            cx.notify();
        }
    }

    /// 보이는 도구를 닫는다. 에디터가 보이면 `false`를 돌려주고 아무것도 하지 않는다.
    pub(super) fn close_shown_tool(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let kind = self.shown_tool(cx).map(ToolView::kind);
        if let Some(kind) = kind {
            self.close_tool(kind, window, cx);
        }
        kind.is_some()
    }

    /// 보이는 도구. 에디터가 보이면 `None`이다.
    pub(super) fn shown_tool(&self, cx: &App) -> Option<&ToolView> {
        let (kind, over) = self.tools.over?;
        (over == self.workspace.read(cx).active_key())
            .then(|| self.tools.get(kind))
            .flatten()
    }

    /// 보이는 다이어그램.
    #[cfg(test)]
    pub(super) fn shown_diagram(&self, cx: &App) -> Option<&Entity<DiagramView>> {
        match self.shown_tool(cx)? {
            ToolView::Diagram(view) => Some(view),
            ToolView::Compare(_) | ToolView::Sessions(_) | ToolView::Status(_) => None,
        }
    }

    /// 보이는 구조 비교.
    #[cfg(test)]
    pub(super) fn shown_compare(&self, cx: &App) -> Option<&Entity<CompareView>> {
        match self.shown_tool(cx)? {
            ToolView::Compare(view) => Some(view),
            ToolView::Diagram(_) | ToolView::Sessions(_) | ToolView::Status(_) => None,
        }
    }

    /// 보이는 세션과 락.
    #[cfg(test)]
    pub(super) fn shown_sessions(&self, cx: &App) -> Option<&Entity<SessionsView>> {
        match self.shown_tool(cx)? {
            ToolView::Sessions(view) => Some(view),
            ToolView::Diagram(_) | ToolView::Compare(_) | ToolView::Status(_) => None,
        }
    }

    /// 작업 영역에 보이는 것이 쓰는 연결들.
    pub(super) fn shown_lives(&self, cx: &App) -> Vec<LiveKey> {
        match self.shown_tool(cx) {
            Some(tool) => tool.lives(cx),
            None => Vec::from_iter(self.workspace.read(cx).active_connection()),
        }
    }

    pub(super) fn tool_tabs(&self, cx: &App) -> Vec<ToolTabView> {
        let shown = self.shown_tool(cx).map(ToolView::kind);
        self.tools
            .tabs
            .iter()
            .map(|tab| ToolTabView {
                kind: tab.view.kind(),
                label: tab.view.label(cx),
                shown: shown == Some(tab.view.kind()),
            })
            .collect()
    }

    /// 작업 영역에 포커스를 준다. 도구가 보이면 도구, 아니면 고른 탭의 에디터다.
    pub(super) fn focus_work(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tool) = self.shown_tool(cx).cloned() {
            tool.focus(window, cx);
        } else {
            self.editor(cx)
                .update(cx, |editor, cx| editor.focus(window, cx));
        }
    }

    /// 창 제목을 보이는 탭에 맞춘다. 고른 편집 탭이 달라졌으면 도구는 물러난 것으로 둔다. 그러지 않으면 그 탭으로 돌아올 때
    /// 도구가 다시 나온다.
    pub(super) fn retitle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.workspace.read(cx).active_key();
        self.tools.over.take_if(|(_, over)| *over != active);
        let title = match self.shown_tool(cx) {
            Some(tool) => format!("{} - {}", tool.label(cx), crate::WINDOW_TITLE),
            None => window_title(self.workspace.read(cx).active_file(), crate::WINDOW_TITLE),
        };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        self.sync_sessions(window, cx);
    }

    /// 다음이나 앞 탭으로 간다. 도구 탭들은 마지막 편집 탭의 다음이다. 도구가 없으면 `false`를 돌려주고 아무것도 하지 않는다.
    pub(super) fn step_past_tools(
        &mut self,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tools = self.tool_tabs(cx);
        if tools.is_empty() {
            return false;
        }
        let tabs = self.workspace.read(cx).tab_views();
        let at = match tools.iter().position(|tool| tool.shown) {
            Some(tool) => tabs.len() + tool,
            None => tabs.iter().position(|tab| tab.active).unwrap_or(0),
        };
        let last = tabs.len() + tools.len() - 1;
        let next = match at.checked_add_signed(step) {
            Some(next) if next <= last => next,
            Some(_) => 0,
            None => last,
        };
        self.go_to_tab(next, window, cx);
        true
    }

    /// 탭 줄의 `index`번째 탭을 고른다. 편집 탭들 다음이 도구들이다.
    pub(super) fn go_to_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.workspace.read(cx).tab_views();
        if let Some(tab) = tabs.get(index) {
            let key = tab.key;
            self.hide_tool(window, cx);
            self.workspace
                .update(cx, |workspace, cx| workspace.activate(key, window, cx));
        } else if let Some(tool) = self.tools.tabs.get(index - tabs.len()) {
            self.show_tool(tool.view.kind(), window, cx);
        }
    }

    /// 고른 편집 탭의 에디터와 결과에 하는 동작들. 에디터가 보일 때만 받는다.
    pub(super) fn with_editor_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::save_sql))
            .on_action(cx.listener(Self::save_sql_as))
            .on_action(cx.listener(Self::move_tab_right))
            .on_action(cx.listener(Self::move_tab_left))
            .on_action(cx.listener(Self::commit_transaction))
            .on_action(cx.listener(Self::rollback_transaction))
            .on_action(cx.listener(Self::run_script))
            .on_action(cx.listener(Self::show_plan))
            .on_action(cx.listener(Self::measure_plan))
            .on_action(|_: &super::ToggleValuePanel, _, cx| {
                ValuePanelState::toggle(PanelTab::Value, cx);
            })
            .on_action(|_: &super::ToggleRecordView, _, cx| {
                ValuePanelState::toggle(PanelTab::Record, cx);
            })
    }
}
