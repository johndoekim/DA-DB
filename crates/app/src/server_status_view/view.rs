//! 서버 상태 화면 그리기: 주기, 알림, 그래프들.

use std::rc::Rc;

use dadb_core::{StatusGraph, StatusUnit, tr, tr_format};
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::Select;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, TestSupportExt as _, Window,
    div, px,
};

use super::chart::{Series, TimeChart, value_text};
use super::{ServerStatusView, SharedAxis};
use crate::theme::chart_colors;

const INTERVAL_WIDTH: Pixels = px(180.);
/// 이보다 좁아지면 한 줄에 두는 그래프를 줄인다.
const GRAPH_MIN_WIDTH: Pixels = px(340.);
const CHART_HEIGHT: Pixels = px(150.);

/// 그래프의 제목. 바이트는 값에 `/s`가 붙어 제목에 적지 않는다.
fn title_text(graph: &StatusGraph) -> String {
    let title = graph.title.get();
    match graph.unit {
        StatusUnit::PerSecond => tr_format!("초당 {title}", "{title} per second"),
        StatusUnit::Count | StatusUnit::BytesPerSecond => title.to_owned(),
    }
}

impl ServerStatusView {
    fn render_toolbar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let at = self.seen.back().map(|seen| {
            let at = seen.clock.format("%H:%M:%S");
            tr_format!("{at}에 읽음", "Read at {at}")
        });
        h_flex()
            .flex_none()
            .w_full()
            .px_2()
            .py_1()
            .gap_2()
            .items_center()
            .child(div().flex_1())
            .children(at.map(|at| Label::new(at).id("status-at").text_xs().text_color(muted)))
            .child(
                div().w(INTERVAL_WIDTH).flex_none().child(
                    Select::new(&self.interval_select)
                        .id("status-interval")
                        .accessibility_label(tr!("새로고침 주기", "Refresh interval")),
                ),
            )
    }

    /// 실패와 알 수 없는 값.
    fn render_notes(&self, cx: &Context<Self>) -> Vec<Label> {
        let theme = cx.theme();
        let failed = self.failed.clone().filter(|_| !self.seen.is_empty());
        let unknown = self.has_unknown().then(|| {
            tr!(
                "—는 서버가 알려 주지 않는 값입니다. 볼 권한이 없을 수 있습니다",
                "— marks a value the server does not tell. You may not be allowed to see it"
            )
        });
        let line = |id: &'static str, text: SharedString, color: Hsla| {
            Label::new(text).id(id).px_3().pb_1().text_color(color)
        };
        [
            failed.map(|text| line("status-failed", text, theme.danger)),
            unknown.map(|text| line("status-unknown", text.into(), theme.muted_foreground)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn render_body(&self, cx: &Context<Self>) -> AnyElement {
        let Some(axis) = self.axis().map(SharedAxis::new) else {
            let theme = cx.theme();
            let (id, text, color) = if let Some(reason) = &self.failed {
                ("status-failed", reason.clone(), theme.danger)
            } else {
                let text = tr!("상태를 읽는 중…", "Reading the server status…");
                ("status-reading", text.into(), theme.muted_foreground)
            };
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .p_6()
                .child(
                    Label::new(text)
                        .id(id)
                        .max_w(px(640.))
                        .text_center()
                        .text_color(color),
                )
                .into_any_element();
        };
        let mut first = 0;
        let graphs = self.graphs.iter().enumerate().map(|(at, graph)| {
            let line = first;
            first += graph.lines.len();
            self.render_graph(at, graph, line, &axis, cx)
        });
        let graphs: Vec<AnyElement> = graphs.collect();
        div()
            .id("status-graphs")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_start()
                    .p_3()
                    .gap_3()
                    .children(graphs),
            )
            .into_any_element()
    }

    /// 그래프 하나: 제목, 범례와 지금 값, 그림. `first`는 첫 선의 값이 놓인 자리다.
    fn render_graph(
        &self,
        at: usize,
        graph: &StatusGraph,
        first: usize,
        axis: &SharedAxis,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let title = title_text(graph);
        let now = |line: usize| {
            let value = self.seen.back().and_then(|seen| seen.values[first + line]);
            value.map_or_else(|| "—".to_owned(), |value| value_text(value, graph.unit))
        };
        let lines = graph.lines.iter().zip(chart_colors(theme)).enumerate();
        let series = lines.map(|(line, (described, color))| Series {
            label: described.label.get().into(),
            color,
            values: Vec::from_iter(self.seen.iter().map(|seen| seen.values[first + line])),
        });
        let series: Vec<Series> = series.collect();
        let legend = series.iter().enumerate().map(|(line, series)| {
            h_flex()
                .flex_none()
                .gap_1p5()
                .items_center()
                .child(div().w(px(12.)).h(px(3.)).rounded(px(1.5)).bg(series.color))
                .child(
                    Label::new(series.label.clone())
                        .id(("status-line", first + line))
                        .text_color(muted),
                )
                .child(
                    Label::new(now(line))
                        .id(("status-value", first + line))
                        .font_weight(FontWeight::SEMIBOLD),
                )
        });
        let legend: Vec<_> = legend.collect();
        let spoken = series.iter().enumerate();
        let spoken = spoken.map(|(line, series)| format!("{} {}", series.label, now(line)));
        let spoken = format!("{title}: {}", Vec::from_iter(spoken).join(", "));
        v_flex()
            .id(("status-graph", at))
            .test_support()
            .flex_1()
            .min_w(GRAPH_MIN_WIDTH)
            .gap_2()
            .p_3()
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius)
            .child(
                Label::new(title)
                    .id(("status-title", at))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(h_flex().flex_wrap().gap_x_4().gap_y_1().children(legend))
            .child(div().w_full().h(CHART_HEIGHT).child(TimeChart::new(
                ("status-chart", at),
                spoken.into(),
                graph.unit,
                Rc::clone(axis),
                series,
            )))
            .into_any_element()
    }
}

impl Render for ServerStatusView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("server-status")
            .size_full()
            .track_focus(&self.focus)
            .test_support()
            .child(self.render_toolbar(cx))
            .children(self.render_notes(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(self.render_body(cx)),
            )
    }
}
