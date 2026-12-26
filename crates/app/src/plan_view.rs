//! 실행 계획(#163)을 보이는 표와, 고른 단계의 자세한 값. 읽고 비중을 세는 일은 core `plan`이 한다.

use dadb_core::{PlanDetail, PlanNode, QueryPlan, tr};
use gpui_kit::component::label::Label;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    Stateful, Styled as _, Subscription, Window, div, px, relative,
};

use crate::query_state::group_number;
use crate::result_panel::TABLE_FONT;

/// 한 단계 깊어질 때 들여쓰는 너비.
const INDENT: Pixels = px(16.);
/// 이보다 깊으면 더 들여쓰지 않는다. 글이 칸 밖으로 밀려나지 않게 한다.
const MOST_INDENTS: usize = 24;
const STEP_WIDTH: Pixels = px(400.);
const NUMBER_WIDTH: Pixels = px(96.);
/// 고른 단계의 자세한 값 칸.
const DETAIL_WIDTH: Pixels = px(300.);
const DETAIL_MIN_WIDTH: Pixels = px(180.);
const DETAIL_MAX_WIDTH: Pixels = px(700.);
/// 비중이 이만큼이면 눈에 띄게, 그보다 더 크면 가장 먼저 보이게 칠한다.
const LARGE_SHARE: f64 = 0.2;
const LARGEST_SHARE: f64 = 0.5;
/// 이보다 큰 수는 자릿수가 칸을 넘어 지수로 적는다.
const LONGEST_NUMBER: f64 = 1e12;

/// 표의 열. 서버가 주지 않은 값의 열은 두지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlanColumn {
    Step,
    Share,
    Cost,
    Rows,
    ActualRows,
    Loops,
    Time,
}

impl PlanColumn {
    const ALL: [Self; 7] = [
        Self::Step,
        Self::Share,
        Self::Cost,
        Self::Rows,
        Self::ActualRows,
        Self::Loops,
        Self::Time,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Step => tr!("단계", "Step"),
            Self::Share => tr!("비중", "Share"),
            Self::Cost => tr!("비용", "Cost"),
            Self::Rows => tr!("예상 행", "Est. rows"),
            Self::ActualRows => tr!("실제 행", "Actual rows"),
            Self::Loops => tr!("반복", "Loops"),
            Self::Time => tr!("시간(ms)", "Time (ms)"),
        }
    }

    /// 이 열에 보일 글. 서버가 주지 않은 값이면 `None`이다.
    fn text(self, node: &PlanNode) -> Option<String> {
        match self {
            Self::Step => Some(step_text(node)),
            Self::Share => node.share.map(share_text),
            Self::Cost => node.cost.map(|cost| number_text(cost, 2)),
            Self::Rows => node.rows.map(count_text),
            Self::ActualRows => node.actual_rows.map(count_text),
            Self::Loops => node.loops.map(count_text),
            Self::Time => node.time_ms.map(|time| number_text(time, 3)),
        }
    }
}

/// 하는 일과 그 대상.
fn step_text(node: &PlanNode) -> String {
    match &node.target {
        Some(target) => format!("{} · {target}", node.operation),
        None => node.operation.to_string(),
    }
}

/// 비중의 글. 0이 아닌데 0%로 보이지 않게 한다.
fn share_text(share: f64) -> String {
    let percent = share * 100.;
    if percent > 0. && percent < 1. {
        "<1%".to_owned()
    } else {
        format!("{percent:.0}%")
    }
}

/// 행 수와 횟수. 반복마다 다른 행 수의 평균처럼 딱 떨어지지 않으면 소수 둘째 자리까지 보인다.
fn count_text(count: f64) -> String {
    number_text(count, if count.fract() == 0. { 0 } else { 2 })
}

fn number_text(number: f64, decimals: usize) -> String {
    if number.abs() < LONGEST_NUMBER {
        group_number(&format!("{number:.decimals$}"))
    } else {
        format!("{number:.2e}")
    }
}

/// 돌지 않은 단계인지. 실행하지 않은 계획이면 모른다.
fn never_ran(node: &PlanNode) -> bool {
    node.loops == Some(0.)
}

struct PlanDelegate {
    plan: QueryPlan,
    columns: Vec<PlanColumn>,
}

impl PlanDelegate {
    fn new(plan: QueryPlan) -> Self {
        let columns = PlanColumn::ALL
            .into_iter()
            .filter(|column| plan.nodes.iter().any(|node| column.text(node).is_some()))
            .collect();
        Self { plan, columns }
    }

    fn text(&self, row: usize, col: usize) -> Option<String> {
        self.columns.get(col)?.text(self.plan.nodes.get(row)?)
    }

    /// 비중이 가장 큰 단계. 비중을 모르면 맨 위다.
    fn heaviest(&self) -> usize {
        let share = |node: &PlanNode| node.share.unwrap_or(0.);
        self.plan
            .nodes
            .iter()
            .enumerate()
            .fold((0, 0.), |heaviest, (row, node)| {
                if share(node) > heaviest.1 {
                    (row, share(node))
                } else {
                    heaviest
                }
            })
            .0
    }
}

impl TableDelegate for PlanDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.plan.nodes.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let Some(column) = self.columns.get(col_ix) else {
            return Column::new(format!("plan-{col_ix}"), "");
        };
        let shown = Column::new(format!("plan-{col_ix}"), column.name());
        if *column == PlanColumn::Step {
            // 옆으로 넘겨도 어느 단계의 값인지 보인다.
            shown.width(STEP_WIDTH).fixed_left()
        } else {
            shown.width(NUMBER_WIDTH).text_right()
        }
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let idle = self.plan.nodes.get(row_ix).is_some_and(never_ran);
        div()
            .id(("plan-row", row_ix))
            .text_ellipsis()
            .when(idle, |row| row.text_color(cx.theme().muted_foreground))
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let text = SharedString::from(self.text(row_ix, col_ix).unwrap_or_default());
        let Some((node, column)) = self.plan.nodes.get(row_ix).zip(self.columns.get(col_ix)) else {
            return div().into_any_element();
        };
        match (column, node.share) {
            (PlanColumn::Step, _) => div()
                .pl(indent(node.depth))
                .overflow_hidden()
                .text_ellipsis()
                .child(text)
                .into_any_element(),
            (PlanColumn::Share, Some(share)) => share_cell(share, text, cx),
            _ => div().child(text).into_any_element(),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        self.text(row_ix, col_ix).map(Into::into)
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.text(row_ix, col_ix).unwrap_or_default()
    }
}

fn indent(depth: usize) -> Pixels {
    INDENT * depth.min(MOST_INDENTS)
}

/// 비중 칸: 비중만큼 칠한 막대 위에 퍼센트를 적는다. 색을 가리지 못해도 글자와 막대의 길이로 안다.
fn share_cell(share: f64, text: SharedString, cx: &App) -> AnyElement {
    #[expect(clippy::cast_possible_truncation, reason = "0과 1 사이의 비중이다")]
    let filled = share as f32;
    div()
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(relative(filled))
                .bg(share_color(share, cx).opacity(0.25)),
        )
        .child(
            div()
                .when(share >= LARGE_SHARE, |this| {
                    this.font_weight(FontWeight::SEMIBOLD)
                })
                .child(text),
        )
        .into_any_element()
}

fn share_color(share: f64, cx: &App) -> Hsla {
    let theme = cx.theme();
    if share >= LARGEST_SHARE {
        theme.danger
    } else if share >= LARGE_SHARE {
        theme.warning
    } else {
        theme.muted_foreground
    }
}

/// 실행 계획의 표와 고른 단계의 자세한 값. 처음에는 비중이 가장 큰 단계를 고른다.
pub struct PlanView {
    table: Entity<TableState<PlanDelegate>>,
    _redraw: Subscription,
}

impl PlanView {
    pub fn new(plan: QueryPlan, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = cx.new(|cx| {
            let delegate = PlanDelegate::new(plan);
            let heaviest = delegate.heaviest();
            let mut table = TableState::new(delegate, window, cx)
                .col_selectable(false)
                .col_movable(false)
                .sortable(false);
            table.set_selected_row(heaviest, cx);
            table.scroll_to_row(heaviest, cx);
            table
        });
        Self {
            _redraw: cx.observe(&table, |_, _, cx| cx.notify()),
            table,
        }
    }

    /// 고른 단계의 이름과 자세한 값, 그 아래에 계획 전체의 값.
    fn render_details(&self, cx: &App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let table = self.table.read(cx);
        let plan = &table.delegate().plan;
        let step = table.selected_row().and_then(|row| plan.nodes.get(row));
        let title = |text: &str| {
            Label::new(text.to_owned())
                .font_weight(FontWeight::SEMIBOLD)
                .min_w_0()
        };
        let step = match step {
            Some(node) => v_flex()
                .gap_2()
                .child(title(&step_text(node)).id("plan-step").selectable(true))
                .when(never_ran(node), |this| {
                    this.child(
                        Label::new(tr!(
                            "실행되지 않은 단계입니다",
                            "This step was never executed"
                        ))
                        .id("plan-never-ran")
                        .text_color(muted),
                    )
                })
                .children(detail_lines("plan-detail", &node.details, muted)),
            None => v_flex().child(
                Label::new(tr!(
                    "단계를 고르면 자세한 값이 여기에 나옵니다",
                    "Select a step to see its details here"
                ))
                .id("plan-hint")
                .text_color(muted),
            ),
        };
        v_flex()
            .id("plan-details")
            .size_full()
            .p_3()
            .gap_4()
            .child(step)
            .when(!plan.facts.is_empty(), |this| {
                this.child(
                    v_flex()
                        .gap_2()
                        .child(title(tr!("계획 전체", "Whole plan")))
                        .children(detail_lines("plan-fact", &plan.facts, muted)),
                )
            })
            .overflow_y_scrollbar()
    }

    /// 표의 머리글과 행.
    #[cfg(test)]
    pub fn dump(&self, cx: &App) -> (Vec<String>, Vec<Vec<String>>) {
        self.table.read(cx).dump(cx)
    }
}

/// 이름과 값의 줄들. 이름은 서버가 쓰는 그대로다.
fn detail_lines(
    id: &'static str,
    details: &[PlanDetail],
    muted: Hsla,
) -> impl Iterator<Item = Div> {
    details.iter().enumerate().map(move |(ix, detail)| {
        v_flex()
            .min_w_0()
            .child(
                Label::new(detail.name.to_string())
                    .text_xs()
                    .text_color(muted),
            )
            .child(
                Label::new(detail.value.to_string())
                    .id((id, ix))
                    .selectable(true),
            )
    })
}

impl Render for PlanView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let table = DataTable::new(&self.table)
            .bordered(false)
            .accessibility_label(tr!("실행 계획", "Query plan"));
        h_flex()
            .size_full()
            .when_some(TABLE_FONT, gpui_kit::Styled::font_family)
            .child(
                h_resizable("plan-split")
                    .child(resizable_panel().child(table))
                    .child(
                        resizable_panel()
                            .size(DETAIL_WIDTH)
                            .size_range(DETAIL_MIN_WIDTH..DETAIL_MAX_WIDTH)
                            .child(self.render_details(cx)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{count_text, number_text, share_text};

    #[test]
    fn small_shares_are_not_shown_as_zero() {
        assert_eq!(share_text(0.), "0%");
        assert_eq!(share_text(0.004), "<1%");
        assert_eq!(share_text(0.6), "60%");
        assert_eq!(share_text(1.), "100%");
    }

    #[test]
    fn numbers_are_grouped_and_never_overflow_the_cell() {
        assert_eq!(count_text(50_000.), "50,000");
        assert_eq!(count_text(1.5), "1.50");
        assert_eq!(number_text(1234.5, 2), "1,234.50");
        assert_eq!(number_text(1e300, 2), "1.00e300");
    }
}
