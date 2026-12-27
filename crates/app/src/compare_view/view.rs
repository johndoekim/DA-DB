//! 구조 비교 화면 그리기: 기준과 대상 고르기, 비교 단추, 결과의 요약과 표, 고른 줄의 값 전체.

use dadb_core::{Change, PartNames, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::label::Label;
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::table::DataTable;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, TestSupportExt as _, Window,
    div, px,
};

use super::table::{ddl_label, relation_text};
use super::{CompareEvent, CompareView, Outcome, SIDES, Stage, scope_note, version_note};
use crate::choice::LABEL_WIDTH;
use crate::server_names::{Names, labeled_row, name_box};
use crate::transfer::Asked;

/// 연결, 스키마, 테이블을 고르는 상자의 너비.
const SELECT_WIDTH: Pixels = px(240.);
/// 고른 줄의 값을 보이는 칸의 높이.
const DETAIL_HEIGHT: Pixels = px(200.);
const DETAIL_MIN_HEIGHT: Pixels = px(96.);
const DETAIL_MAX_HEIGHT: Pixels = px(700.);
/// 고른 줄에 보일 값의 최대 글자 수. 긴 뷰의 본문은 DDL로 연다.
const VALUE_CHARS: usize = 20_000;

impl CompareView {
    /// 기준과 대상, 비교 단추.
    fn render_setup(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let [base, target] = SIDES;
        let base_name = match self.base() {
            Some(place) => format!("{} · {}", place.connection, self.request_name()),
            None => self.request_name(),
        };
        let boxes = [
            name_box(
                "compare-place",
                tr!("대상 연결", "Target connection"),
                &self.target_select,
                false,
            )
            .disabled(self.choices.is_empty()),
            names_box(
                "compare-schema",
                tr!("대상 스키마", "Target schema"),
                &self.schemas,
            ),
        ];
        let relation = self.request.relation.is_some().then(|| {
            names_box(
                "compare-relation",
                tr!("대상 테이블이나 뷰", "Target table or view"),
                &self.relations,
            )
        });
        let boxes = boxes
            .into_iter()
            .chain(relation)
            .map(|select| div().w(SELECT_WIDTH).flex_none().child(select));
        let plan = self.plan();
        let failed = [&self.schemas, &self.relations]
            .into_iter()
            .find_map(|names| match &names.list {
                Asked::Failed(reason) => Some(reason.clone()),
                _ => None,
            });
        // 이름을 읽는 동안에는 고르라고 하지 않는다. 결과가 있으면 다시 비교할 때만 필요한 말이라 두지 않는다.
        let hint = match (&failed, &plan) {
            (Some(reason), _) => Some((reason.clone(), danger)),
            (None, Err(reason)) if !self.is_listing() => Some((reason.get().into(), muted)),
            _ => None,
        };
        let working = matches!(self.stage, Stage::Reading { .. } | Stage::Comparing { .. });
        let action = if working {
            Button::new("compare-cancel")
                .label(tr!("취소", "Cancel"))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.stop(cx);
                    cx.notify();
                }))
        } else {
            Button::new("compare-start")
                .primary()
                .label(tr!("비교", "Compare"))
                .disabled(plan.is_err())
                .on_click(cx.listener(|view, _, window, cx| view.start(window, cx)))
        };
        v_flex()
            .flex_none()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .child(
                labeled_row(base.get()).child(Label::new(base_name).id("compare-base").truncate()),
            )
            .child(
                // 상자가 여러 줄이 되어도 이름표는 첫 줄의 가운데에 맞춘다.
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        h_flex()
                            .w(LABEL_WIDTH)
                            .h_8()
                            .flex_none()
                            .items_center()
                            .child(target.get()),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_2()
                            .children(boxes)
                            .child(action),
                    ),
            )
            .children(
                hint.map(|(text, color)| Label::new(text).id("compare-hint").text_color(color)),
            )
    }

    fn request_name(&self) -> String {
        super::place_name(&self.request.schema, self.request.relation.as_deref())
    }

    /// 대상의 이름을 읽는 중인지.
    fn is_listing(&self) -> bool {
        [&self.schemas, &self.relations]
            .iter()
            .any(|names| matches!(names.list, Asked::Loading(_)))
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        match &self.stage {
            Stage::Choosing => message("compare-scope", scope_note(), muted),
            Stage::Reading { .. } => message(
                "compare-reading",
                tr!("구조를 읽는 중…", "Reading the structure…"),
                muted,
            ),
            Stage::Comparing { .. } => {
                message("compare-reading", tr!("비교하는 중…", "Comparing…"), muted)
            }
            Stage::Failed(reason) => message("compare-failed", reason.clone(), danger),
            Stage::Ready(outcome) => self.render_outcome(outcome, cx),
        }
    }

    fn render_outcome(&self, outcome: &Outcome, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let empty = outcome.table.read(cx).delegate().is_empty();
        let same = tr!("다른 곳이 없습니다", "No differences");
        let body = if empty {
            message("compare-same", same, muted)
        } else {
            let table = DataTable::new(&outcome.table)
                .bordered(false)
                .accessibility_label(tr!("다른 곳", "Differences"));
            v_resizable("compare-split")
                .child(resizable_panel().child(table))
                .child(
                    resizable_panel()
                        .size(DETAIL_HEIGHT)
                        .size_range(DETAIL_MIN_HEIGHT..DETAIL_MAX_HEIGHT)
                        .child(self.render_details(outcome, cx)),
                )
                .into_any_element()
        };
        v_flex()
            .size_full()
            .child(self.render_summary(outcome, cx))
            .child(div().flex_1().min_h_0().w_full().child(body))
            .into_any_element()
    }

    /// 관계의 수, 이름만 다른 것 보기, 복사와 알릴 것.
    fn render_summary(
        &self,
        outcome: &Outcome,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let diff = &outcome.diff;
        let changes = diff.relations.iter().flat_map(|found| &found.changes);
        let hidden = changes.filter(|change| change.is_part_name()).count();
        let collations = diff.collations.as_ref().map(|[base, other]| {
            tr_format!(
                "기본 정렬 규칙이 다릅니다({base}, {other}). 정렬 규칙을 따로 정하지 않은 열은 이 규칙을 따릅니다",
                "The default collations differ ({base}, {other}). Columns without their own \
                 collation follow them"
            )
        });
        let notes = [
            ("compare-versions", version_note(&outcome.sides)),
            ("compare-collations", collations),
            ("compare-scope", Some(scope_note().to_owned())),
        ];
        let notes = notes
            .into_iter()
            .filter_map(|(id, text)| Some(Label::new(text?).id(id).text_xs().text_color(muted)));
        v_flex()
            .flex_none()
            .w_full()
            .px_3()
            .pb_2()
            .gap_1()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .items_center()
                    .child(
                        Label::new(diff.summary(self.part_names))
                            .id("compare-summary")
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        Checkbox::new("compare-names")
                            .label(tr_format!(
                                "이름만 다른 제약과 인덱스도 보기({hidden})",
                                "Show constraints and indexes that differ only in name ({hidden})"
                            ))
                            .checked(self.part_names == PartNames::Shown)
                            .disabled(hidden == 0)
                            .on_click(cx.listener(|view, checked: &bool, _, cx| {
                                let names = if *checked {
                                    PartNames::Shown
                                } else {
                                    PartNames::Hidden
                                };
                                view.show_part_names(names, cx);
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("compare-copy")
                            .label(tr!("결과 복사", "Copy result"))
                            .on_click(cx.listener(|view, _, _, cx| view.copy(cx))),
                    ),
            )
            .children(notes)
    }

    /// 고른 줄: 무엇이 다른지, 두 쪽의 값 전체, 저마다의 DDL을 여는 단추.
    fn render_details(&self, outcome: &Outcome, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let table = outcome.table.read(cx);
        let delegate = table.delegate();
        let row = table.selected_row();
        let Some((row, relation)) = row.and_then(|row| Some((row, delegate.relation(row)?))) else {
            let hint = tr!(
                "줄을 선택하면 두 쪽의 값이 여기에 나옵니다",
                "Select a line to see both values here"
            );
            return message("compare-detail-hint", hint, muted);
        };
        let change = delegate.change(row);
        let title = match change {
            Some(change) => format!("{} · {}", relation_text(relation), change.label()),
            None => relation_text(relation),
        };
        let requests = [0, 1].map(|side| self.ddl_request(relation, side, cx));
        let values = change
            .map(Change::shown_values)
            .map(|values| values.map(shorten));
        let [base, other] = values.map_or([None, None], |values| values.map(Some));
        let sides = [base, other].into_iter().zip(requests).enumerate();
        let sides = sides.map(|(side, (value, request))| {
            let id = ["compare-value-base", "compare-value-target"][side];
            let button = ["compare-ddl-base", "compare-ddl-target"][side];
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .gap_1()
                .when(side > 0, |column| {
                    column.border_l_1().border_color(border).pl_3()
                })
                .child(
                    h_flex()
                        .flex_none()
                        .gap_2()
                        .items_center()
                        .child(
                            div().flex_1().min_w_0().child(
                                Label::new(outcome.sides[side].title.clone())
                                    .id(("compare-side", side))
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate(),
                            ),
                        )
                        .child(
                            Button::new(button)
                                .label(ddl_label(side))
                                .disabled(request.is_none())
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    if let Some(request) = request.clone() {
                                        cx.emit(CompareEvent::Inspect(request));
                                    }
                                })),
                        ),
                )
                .children(value.map(|value| {
                    div()
                        .id(("compare-value", side))
                        .flex_1()
                        .min_h_0()
                        .child(Label::new(value).id(id).selectable(true))
                        .overflow_y_scrollbar()
                }))
        });
        let sides: Vec<_> = sides.collect();
        v_flex()
            .size_full()
            .p_3()
            .gap_2()
            .child(
                Label::new(title)
                    .id("compare-detail")
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate(),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap_3()
                    .items_start()
                    .children(sides),
            )
            .into_any_element()
    }
}

/// 서버에서 읽은 이름을 고르는 상자.
fn names_box(
    id: &'static str,
    label: &'static str,
    names: &Names,
) -> gpui_kit::component::select::Select<
    gpui_kit::component::select::SearchableVec<crate::choice::Named>,
> {
    let loading = matches!(names.list, Asked::Loading(_));
    name_box(id, label, &names.select, loading).disabled(names.list.ready().is_none())
}

/// 가운데에 두는 한 문장.
fn message(id: &'static str, text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    v_flex()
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
        .into_any_element()
}

/// 아주 긴 값은 앞부분만 보인다.
fn shorten(value: String) -> String {
    match value.char_indices().nth(VALUE_CHARS) {
        Some((end, _)) => format!("{}…", &value[..end]),
        None => value,
    }
}

impl Render for CompareView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("compare")
            .size_full()
            .track_focus(&self.focus)
            .test_support()
            .child(self.render_setup(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_2()
                    .child(self.render_body(cx)),
            )
    }
}
