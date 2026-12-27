//! ER 다이어그램 탭(#173). 편집 탭들의 오른쪽에 하나만 둔다. 작업 공간의 탭이 아니라서 파일에 남지 않는다.
//!
//! 보이는 동안 작업 영역은 에디터와 결과 대신 [`DiagramView`]다. 에디터에 하는 동작(실행, 저장, 커밋 등)은 받지 않는다.
//! 보이지 않는 글을 실행하거나 커밋하게 되기 때문이다. 다른 편집 탭이 앞으로 나오면 저절로 물러난다.

use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, Focusable as _, InteractiveElement as _,
    Subscription, Window,
};

use super::MainView;
use crate::diagram_view::{DiagramEvent, DiagramRequest, DiagramView};
use crate::live::LiveKey;
use crate::sql_tab::TabKey;
use crate::sql_workspace::window_title;
use crate::value_panel::{PanelTab, ValuePanelState};

/// 열린 다이어그램.
pub(super) struct DiagramTab {
    view: Entity<DiagramView>,
    /// 보이는 동안, 보이기 시작할 때 고른 편집 탭. 고른 탭이 달라지면 물러난다. 탭 줄에만 있으면 `None`이다.
    over: Option<TabKey>,
    _events: Subscription,
}

/// 탭 줄에 보일 다이어그램 탭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DiagramTabView {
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
        if let Some(tab) = &self.diagram {
            tab.view.update(cx, |view, cx| {
                view.open(request.clone(), &model, window, cx);
            });
        } else {
            let view = cx.new(|cx| DiagramView::new(request.clone(), &model, window, cx));
            let events = cx.subscribe_in(&view, window, Self::on_diagram_event);
            self.diagram = Some(DiagramTab {
                view,
                over: None,
                _events: events,
            });
        }
        self.show_diagram(window, cx);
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

    /// 다이어그램 탭을 앞으로 낸다.
    pub(super) fn show_diagram(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.workspace.read(cx).active_key();
        if let Some(tab) = &mut self.diagram {
            tab.over = Some(active);
            self.focus_work(window, cx);
            self.retitle(window, cx);
            cx.notify();
        }
    }

    /// 에디터를 다시 보인다. 다이어그램 탭은 탭 줄에 남는다.
    pub(super) fn hide_diagram(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = &mut self.diagram
            && tab.over.take().is_some()
        {
            self.focus_work(window, cx);
            self.retitle(window, cx);
            cx.notify();
        }
    }

    /// 다이어그램 탭을 닫는다. 기다리던 조회를 거둔다.
    pub(super) fn close_diagram(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_diagram(window, cx);
        if let Some(tab) = self.diagram.take() {
            tab.view.update(cx, DiagramView::withdraw);
            cx.notify();
        }
    }

    /// 보이는 다이어그램. 에디터가 보이면 `None`이다.
    pub(super) fn shown_diagram(&self, cx: &App) -> Option<&Entity<DiagramView>> {
        let tab = self.diagram.as_ref()?;
        let active = self.workspace.read(cx).active_key();
        (tab.over == Some(active)).then_some(&tab.view)
    }

    /// 보이는 다이어그램의 연결.
    pub(super) fn diagram_live(&self, cx: &App) -> Option<LiveKey> {
        self.shown_diagram(cx).map(|view| view.read(cx).live())
    }

    pub(super) fn diagram_tab(&self, cx: &App) -> Option<DiagramTabView> {
        self.diagram.as_ref().map(|tab| DiagramTabView {
            label: tab.view.read(cx).label(),
            shown: self.shown_diagram(cx).is_some(),
        })
    }

    /// 작업 영역에 포커스를 준다. 다이어그램이 보이면 다이어그램, 아니면 고른 탭의 에디터다.
    pub(super) fn focus_work(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.shown_diagram(cx) {
            view.focus_handle(cx).focus(window, cx);
        } else {
            self.editor(cx)
                .update(cx, |editor, cx| editor.focus(window, cx));
        }
    }

    /// 창 제목을 보이는 탭에 맞춘다. 고른 편집 탭이 달라졌으면 다이어그램은 물러난 것으로 둔다. 그러지 않으면 그 탭으로 돌아올
    /// 때 다이어그램이 다시 나온다.
    pub(super) fn retitle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.workspace.read(cx).active_key();
        if let Some(tab) = &mut self.diagram {
            tab.over.take_if(|over| *over != active);
        }
        let title = match self.shown_diagram(cx) {
            Some(view) => format!("{} - {}", view.read(cx).label(), crate::WINDOW_TITLE),
            None => window_title(self.workspace.read(cx).active_file(), crate::WINDOW_TITLE),
        };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }

    /// 다음이나 앞 탭으로 간다. 다이어그램 탭은 마지막 편집 탭의 다음이다. 다이어그램이 없으면 `false`를 돌려주고 아무것도 하지
    /// 않는다.
    pub(super) fn step_past_diagram(
        &mut self,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.diagram.is_none() {
            return false;
        }
        let tabs = self.workspace.read(cx).tab_views();
        let last = tabs.len();
        let at = match self.shown_diagram(cx) {
            Some(_) => last,
            None => tabs.iter().position(|tab| tab.active).unwrap_or(0),
        };
        let next = match at.checked_add_signed(step) {
            Some(next) if next <= last => next,
            Some(_) => 0,
            None => last,
        };
        self.go_to_tab(next, window, cx);
        true
    }

    /// 탭 줄의 `index`번째 탭을 고른다. 편집 탭들 다음이 다이어그램이다.
    pub(super) fn go_to_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let key = self
            .workspace
            .read(cx)
            .tab_views()
            .get(index)
            .map(|tab| tab.key);
        let Some(key) = key else {
            self.show_diagram(window, cx);
            return;
        };
        self.hide_diagram(window, cx);
        self.workspace
            .update(cx, |workspace, cx| workspace.activate(key, window, cx));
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
