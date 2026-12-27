//! CSV 가져오기 창의 그리기(#169).

use dadb_core::{tr, tr_format};
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};

use super::{CsvImportForm, SAMPLES, Sample};
use crate::choice::{form_label, select_row};
use crate::dialog_style::dialog_body;
use crate::object_panel::bytes_text;
use crate::single_line::single_line_input;
use crate::transfer::{
    Stage, Tone, place_line, render_columns, render_notes, render_problem, render_stage,
    setup_notes,
};
use dadb_core::FirstLine;

impl CsvImportForm {
    /// 넣을 곳: 연결과 테이블.
    fn render_place(&self, cx: &App) -> impl IntoElement + use<> {
        let place = &self.place;
        let (connection, schema, relation) = (&place.connection, &place.schema, &place.relation);
        let text = format!("{connection} · {schema}.{relation}");
        place_line(("csv-place", "csv-production"), place.tag, text, cx)
    }

    fn render_file(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let path = self.head.path.to_string_lossy().into_owned();
        let name = self
            .head
            .path
            .file_name()
            .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
        let size = bytes_text(self.head.size());
        h_flex()
            .gap_2()
            .items_center()
            .child(form_label(tr!("파일", "File")))
            .child(
                div()
                    .id("csv-file-line")
                    .flex_1()
                    .min_w_0()
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                    .child(
                        Label::new(format!("{name} ({size})"))
                            .id("csv-file")
                            .truncate(),
                    ),
            )
            .when(matches!(self.stage, Stage::Setup), |line| {
                line.child(
                    Button::new("csv-pick")
                        .small()
                        .label(tr!("다른 파일…", "Another file…"))
                        .on_click(cx.listener(|_, _, window, cx| Self::pick_file(window, cx))),
                )
            })
    }

    /// 파일을 읽는 방법.
    fn render_reading(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        v_flex()
            .gap_2()
            .child(select_row(
                tr!("인코딩", "Encoding"),
                "csv-encoding",
                &self.encoding_select,
            ))
            .child(select_row(
                tr!("구분자", "Delimiter"),
                "csv-separator",
                &self.separator_select,
            ))
            .child(select_row(
                tr!("빈 칸", "Empty fields"),
                "csv-empty",
                &self.empty_select,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(form_label(tr!("NULL 표기", "NULL text")))
                    .child(
                        div().id("csv-null").test_support().flex_1().child(
                            single_line_input(&self.null_text)
                                .aria_label(tr!("NULL로 읽을 내용", "Text to read as NULL")),
                        ),
                    ),
            )
            .child(
                h_flex().gap_2().child(form_label("")).child(
                    Checkbox::new("csv-header")
                        .label(tr!(
                            "첫 줄은 열 이름",
                            "The first line has the column names"
                        ))
                        .checked(self.first_line == FirstLine::Header)
                        .on_click(cx.listener(|form, checked: &bool, _, cx| {
                            let first_line = if *checked {
                                FirstLine::Header
                            } else {
                                FirstLine::Data
                            };
                            form.set_first_line(first_line, cx);
                            cx.notify();
                        })),
                ),
            )
    }

    /// `column`번째 열에 넣을 앞줄의 값들.
    pub(super) fn render_samples(&self, column: usize, cx: &App) -> Vec<AnyElement> {
        let samples = self.samples.get(column).map_or(&[][..], Vec::as_slice);
        samples
            .iter()
            .enumerate()
            .map(|(at, sample)| render_sample((column, at), sample, cx))
            .collect()
    }

    /// 시작하기 전에 알릴 것.
    fn notes(&self) -> Vec<(Tone, String)> {
        let mut notes = Vec::new();
        if self.records.is_empty() {
            notes.push((
                Tone::Warning,
                tr!("파일이 비어 있습니다", "The file is empty").to_owned(),
            ));
        } else if self.data().is_empty() {
            notes.push((
                Tone::Warning,
                tr!("넣을 행이 없습니다", "There are no rows to import").to_owned(),
            ));
        } else if !self.fields.is_empty() && self.fields.iter().all(Option::is_none) {
            notes.push((
                Tone::Warning,
                tr!(
                    "파일에 테이블의 열과 이름이 같은 칸이 없습니다. 열마다 넣을 칸을 고르세요",
                    "No field in the file has the name of a table column. Choose a field for each \
                     column"
                )
                .to_owned(),
            ));
        }
        if !self.lost.is_empty() {
            let lost = self.lost.join(", ");
            notes.push((
                Tone::Warning,
                tr_format!(
                    "저장한 작업과 파일이나 테이블이 달라 칸을 고르지 못한 열: {lost}",
                    "Columns left without a field because the file or table differs from the saved \
                     task: {lost}"
                ),
            ));
        }
        notes.extend(setup_notes(
            self,
            self.place.stays_open,
            self.place.closes_open,
        ));
        notes
    }

    fn render_setup(&self, cx: &mut Context<Self>) -> AnyElement {
        dialog_body()
            .child(self.render_reading(cx))
            .children(render_columns(self, cx))
            .child(render_notes(self.notes(), cx))
            .children(render_problem(self.problem.as_ref(), cx))
            .into_any_element()
    }
}

/// 앞줄의 값 하나.
fn render_sample((column, at): (usize, usize), sample: &Sample, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, danger) = (theme.muted_foreground, theme.danger);
    let id = column * SAMPLES + at;
    let label = |text: SharedString| Label::new(text).id(("csv-sample", id)).truncate();
    let cell = div()
        .id(("csv-sample-cell", id))
        .flex_1()
        .min_w_0()
        .text_xs();
    match sample {
        Sample::Absent => cell.child(label("–".into()).text_color(muted)),
        Sample::Null => cell.child(label("NULL".into()).text_color(muted)),
        Sample::Value(text) => cell.child(label(text.clone())),
        Sample::Wrong(text, reason) => {
            let reason = reason.clone();
            cell.tooltip(move |window, cx| Tooltip::new(reason.clone()).build(window, cx))
                .child(label(text.clone()).text_color(danger))
        }
    }
    .into_any_element()
}

impl Render for CsvImportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dialog_body()
            .child(self.render_place(cx))
            .child(self.render_file(cx))
            .child(render_stage(self, cx, Self::render_setup))
    }
}
