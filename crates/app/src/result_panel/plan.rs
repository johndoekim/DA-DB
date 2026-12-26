//! `실행 계획` 탭(#163). 서버가 준 결과를 다 받으면 백그라운드에서 단계로 읽어 표로 보인다. 받은 결과는 옆 탭에 그대로
//! 있다. 읽지 못하면 이 탭 없이 받은 결과만 보인다.

use dadb_core::{PlanMode, QueryPlan, ShareOf, SqlDialect, Text, tr, tr_format};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Task, Window, div,
};

use super::{Notice, ResultPanel, ShownTab};
use crate::plan_view::PlanView;
use crate::query_state::{QueryState, elapsed_text};

/// 서버가 준 결과를 그대로 보이는 탭의 이름.
pub(super) const RAW_PLAN_LABEL: Text = Text::new("원본 계획", "Raw plan");

/// 지금 실행이 계획을 묻는 것이면 그 진행.
#[derive(Default)]
pub(super) enum PlanTab {
    /// 계획을 묻는 실행이 아니거나, 계획을 얻지 못했다.
    #[default]
    None,
    /// 서버의 답을 기다린다.
    Waiting(PlanMode, SqlDialect),
    /// 받은 결과를 읽는 중이다. 버리면 멈춘다.
    Reading {
        _task: Task<()>,
    },
    Ready(ReadyPlan),
}

pub(super) struct ReadyPlan {
    mode: PlanMode,
    share_of: Option<ShareOf>,
    content: Content,
}

enum Content {
    /// 읽었지만 아직 그리지 않았다.
    Read(QueryPlan),
    Shown(Entity<PlanView>),
}

impl PlanTab {
    pub(super) fn is_waiting(&self) -> bool {
        matches!(self, Self::Waiting(..))
    }
}

impl ResultPanel {
    /// 계획 탭의 이름. 읽은 계획이 있을 때만 탭이 있다.
    pub(super) fn plan_label(&self) -> Option<SharedString> {
        matches!(self.plan, PlanTab::Ready(_)).then(|| tr!("실행 계획", "Query plan").into())
    }

    /// 계획 탭을 보이는 중인지. 답을 기다리는 동안에도 그렇다. 표로 읽을 결과를 잠깐 보였다 바꾸지 않는다.
    pub(super) fn showing_plan(&self) -> bool {
        self.shown == ShownTab::Plan
    }

    /// 결과 표가 다른 탭에 가려져 있는지. 가려진 표의 값을 복사하거나 바꾸면 안 된다.
    pub(super) fn table_hidden(&self, cx: &App) -> bool {
        self.showing_plan() || self.showing_messages(cx)
    }

    /// 계획을 묻는 실행이 끝났으면 받은 결과를 읽기 시작하거나, 읽을 것이 없으면 탭을 거둔다. 실행의 상태가 바뀔 때마다
    /// 부른다.
    pub(super) fn follow_plan(&mut self, cx: &mut Context<Self>) {
        let PlanTab::Waiting(mode, dialect) = self.plan else {
            return;
        };
        let delegate = self.live.read(cx).delegate();
        match delegate.state {
            QueryState::Done { .. } => {
                let rows = delegate.rows.clone();
                let read = cx
                    .background_executor()
                    .spawn(async move { QueryPlan::read(&rows, dialect) });
                let task = cx.spawn(async move |panel, cx| {
                    let plan = read.await;
                    // 패널이 없어졌으면 보일 곳이 없다.
                    let _ = panel.update(cx, |panel, cx| panel.plan_read(mode, plan, cx));
                });
                self.plan = PlanTab::Reading { _task: task };
            }
            QueryState::CommandDone { .. } => self.drop_plan(
                Some(tr!(
                    "서버가 실행 계획을 주지 않았습니다",
                    "The server returned no query plan"
                )),
                cx,
            ),
            // 결과 메모리 한도에 닿아 더 받지 않는다. 받은 만큼을 보인다.
            _ if delegate.budget_held() => self.drop_plan(Some(UNREADABLE_TEXT.get()), cx),
            _ if delegate.state.active_run().is_none() => self.drop_plan(None, cx),
            _ => {}
        }
    }

    fn plan_read(&mut self, mode: PlanMode, plan: Option<QueryPlan>, cx: &mut Context<Self>) {
        let Some(plan) = plan else {
            self.drop_plan(Some(UNREADABLE_TEXT.get()), cx);
            return;
        };
        self.plan = PlanTab::Ready(ReadyPlan {
            mode,
            share_of: plan.share_of,
            content: Content::Read(plan),
        });
        self.shown = ShownTab::Plan;
        cx.notify();
    }

    /// 계획 탭을 거두고 받은 결과를 보인다. 실패와 취소는 상태 줄이 알리므로 `why`가 없다.
    fn drop_plan(&mut self, why: Option<&'static str>, cx: &mut Context<Self>) {
        self.plan = PlanTab::None;
        if self.showing_plan() {
            self.shown = ShownTab::Live;
        }
        if let Some(why) = why {
            self.notice = Some(Notice::problem(why));
        }
        cx.notify();
    }

    /// 계획 탭을 보일 때의 상태 줄 글. 받은 행 수 대신 문장을 실행했는지 알린다.
    pub(super) fn plan_status(&self, cx: &App) -> Option<String> {
        let PlanTab::Ready(ready) = &self.plan else {
            return None;
        };
        let delegate = self.live.read(cx).delegate();
        if !self.showing_plan() || !matches!(delegate.state, QueryState::Done { .. }) {
            return None;
        }
        let done = match ready.mode {
            PlanMode::Estimate => tr!(
                "실행하지 않고 예상한 계획입니다",
                "Estimated plan. The statement was not run"
            ),
            PlanMode::Measure => tr!(
                "문장을 실행해 잰 계획입니다",
                "Measured plan. The statement was run"
            ),
        };
        Some(match delegate.took {
            Some(took) => tr_format!("{done} · {}", "{done} · {}", elapsed_text(took)),
            None => done.to_owned(),
        })
    }

    /// 비중을 무엇으로 셌는지.
    pub(super) fn share_text(&self) -> Option<String> {
        let PlanTab::Ready(ready) = &self.plan else {
            return None;
        };
        ready.share_of.map(|share_of| {
            match share_of {
                ShareOf::Time => tr!("비중: 걸린 시간 기준", "Share: by elapsed time"),
                ShareOf::Cost => tr!("비중: 예상 비용 기준", "Share: by estimated cost"),
            }
            .to_owned()
        })
    }

    /// 계획 탭의 내용. 기다리는 동안은 비어 있다. 진행은 상태 줄이 보인다.
    pub(super) fn render_plan_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let area = div().flex_1().min_h_0();
        match std::mem::take(&mut self.plan) {
            PlanTab::Ready(ready) => {
                let view = match ready.content {
                    Content::Shown(view) => view,
                    Content::Read(plan) => cx.new(|cx| PlanView::new(plan, window, cx)),
                };
                self.plan = PlanTab::Ready(ReadyPlan {
                    content: Content::Shown(view.clone()),
                    ..ready
                });
                area.child(view).into_any_element()
            }
            other => {
                self.plan = other;
                area.into_any_element()
            }
        }
    }

    /// 계획 탭의 표와 자세한 값. 아직 그리지 않았으면 `None`.
    #[cfg(test)]
    pub fn plan_view(&self) -> Option<&Entity<PlanView>> {
        match &self.plan {
            PlanTab::Ready(ReadyPlan {
                content: Content::Shown(view),
                ..
            }) => Some(view),
            _ => None,
        }
    }
}

const UNREADABLE_TEXT: Text = Text::new(
    "실행 계획을 표로 읽지 못해 서버가 준 결과를 그대로 보입니다",
    "Could not read the query plan as steps, so the server result is shown as it is",
);
