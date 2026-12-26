//! CSV 가져오기 창의 그리기(#169).

use std::ops::Range;
use std::rc::Rc;

use dadb_config::ConnectionTag;
use dadb_core::{TargetColumn, TargetValue, UndoSupport, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, px, uniform_list,
};

use super::text::rows_text;
use super::{Cancel, CsvImportForm, EndResult, Ending, OnStart, Running, Sample, Stage, Target};
use crate::choice::{LABEL_WIDTH, select_row};
use crate::confirm_dialog::{FocusOnDialog, close_finished, production_tag};
use crate::csv_file::FirstLine;
use crate::dialog_style::{dialog_body, footer_gap, open_dialog};
use crate::object_panel::bytes_text;
use crate::single_line::single_line_input;

/// 열 한 줄의 높이.
const ROW_HEIGHT: f32 = 30.;
/// 창에 한 번에 보이는 열. 넘으면 스크롤한다.
const SHOWN_COLUMNS: usize = 8;
/// 테이블 열 이름 칸의 폭.
const NAME_WIDTH: Pixels = px(210.);
/// 파일 칸을 고르는 단추의 폭.
const FIELD_WIDTH: Pixels = px(180.);
/// 칸을 고르는 메뉴의 높이. 넘으면 스크롤한다.
const MENU_HEIGHT: Pixels = px(320.);

impl CsvImportForm {
    /// 넣을 곳: 연결과 테이블.
    fn render_place(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let place = &self.place;
        let (connection, schema, relation) = (&place.connection, &place.schema, &place.relation);
        h_flex()
            .gap_2()
            .items_center()
            .when(place.tag == ConnectionTag::Production, |line| {
                line.child(production_tag("csv-production", cx))
            })
            .child(
                Label::new(format!("{connection} · {schema}.{relation}"))
                    .id("csv-place")
                    .truncate(),
            )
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
                h_flex().child(form_label("")).child(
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

    /// 테이블의 열마다 이은 파일의 칸과 앞줄의 값.
    fn render_columns(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger, border) = (theme.muted_foreground, theme.danger, theme.border);
        let count = match &self.target {
            Target::Loading(_) => {
                return Label::new(tr!(
                    "테이블의 열을 읽는 중입니다…",
                    "Reading the columns of the table…"
                ))
                .id("csv-columns-state")
                .text_color(muted)
                .into_any_element();
            }
            Target::Failed(reason) => {
                return Label::new(reason.clone())
                    .id("csv-columns-state")
                    .text_color(danger)
                    .into_any_element();
            }
            Target::Ready(target) => target.columns.len(),
        };
        let shown = f32::from(u8::try_from(count.min(SHOWN_COLUMNS)).unwrap_or(u8::MAX));
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .px_2()
                    .gap_2()
                    .text_xs()
                    .text_color(muted)
                    .child(
                        Label::new(tr!("테이블의 열", "Table column"))
                            .w(NAME_WIDTH)
                            .flex_none(),
                    )
                    .child(
                        Label::new(tr!("파일의 칸", "File field"))
                            .w(FIELD_WIDTH)
                            .flex_none(),
                    )
                    .child(Label::new(tr!("미리 보기", "Preview")).flex_1()),
            )
            .child(
                div().border_1().border_color(border).rounded_sm().child(
                    uniform_list(
                        "csv-columns",
                        count,
                        cx.processor(|form, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|ix| form.render_column(ix, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .h(px(ROW_HEIGHT * shown)),
                ),
            )
            .into_any_element()
    }

    fn render_column(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let TargetColumn {
            name, type_name, ..
        } = self.columns().get(ix)?;
        let samples = self.samples.get(ix).map_or(&[][..], Vec::as_slice);
        let values: Vec<AnyElement> = samples
            .iter()
            .enumerate()
            .map(|(at, sample)| render_sample((ix, at), sample, cx))
            .collect();
        Some(
            h_flex()
                .id(("csv-column", ix))
                .h(px(ROW_HEIGHT))
                .px_2()
                .gap_2()
                .items_center()
                .child(
                    h_flex()
                        .w(NAME_WIDTH)
                        .flex_none()
                        .gap_2()
                        .items_center()
                        .child(
                            Label::new(SharedString::from(name.to_string()))
                                .id(("csv-column-name", ix))
                                .truncate(),
                        )
                        .child(
                            Label::new(SharedString::from(type_name.to_string()))
                                .id(("csv-column-type", ix))
                                .text_xs()
                                .text_color(muted)
                                .truncate(),
                        ),
                )
                .child(
                    div()
                        .w(FIELD_WIDTH)
                        .flex_none()
                        .child(self.render_field_button(ix, name, cx)),
                )
                .children(values)
                .into_any_element(),
        )
    }

    /// 열에 이을 파일의 칸을 고르는 단추.
    fn render_field_button(
        &self,
        column: usize,
        name: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let chosen = self.fields.get(column).copied().flatten();
        let label = chosen.map_or_else(|| SKIPPED.get().into(), |field| self.field_name(field));
        let form = cx.entity().downgrade();
        Button::new(("csv-field", column))
            .small()
            .w_full()
            .accessibility_label(tr_format!(
                "{name} 열에 넣을 칸: {label}",
                "Field for column {name}: {label}"
            ))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, cx| {
                let Some(view) = form.upgrade() else {
                    return menu;
                };
                let view = view.read(cx);
                let names = (0..view.width()).map(|field| view.field_name(field));
                let choose = |field: Option<usize>| {
                    let form = form.clone();
                    move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                        form.update(cx, |form, cx| {
                            form.set_field(column, field, cx);
                            cx.notify();
                        })
                        .ok();
                    }
                };
                let skip = PopupMenuItem::new(SKIPPED.get())
                    .checked(chosen.is_none())
                    .on_click(choose(None));
                names.enumerate().fold(
                    menu.scrollable(true).max_h(MENU_HEIGHT).item(skip),
                    |menu, (field, name)| {
                        menu.item(
                            PopupMenuItem::new(name)
                                .checked(chosen == Some(field))
                                .on_click(choose(Some(field))),
                        )
                    },
                )
            })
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
        let missing: Vec<&str> = self
            .columns()
            .iter()
            .zip(&self.fields)
            .filter(|(column, field)| field.is_none() && column.otherwise == TargetValue::Missing)
            .map(|(column, _)| &*column.name)
            .collect();
        if !missing.is_empty() {
            let missing = missing.join(", ");
            notes.push((
                Tone::Warning,
                tr_format!(
                    "값이 필요한데 넣을 칸을 고르지 않은 열: {missing}",
                    "Columns that need a value but have no field chosen: {missing}"
                ),
            ));
        }
        if let UndoSupport::None(engine) = self.undo_support() {
            notes.push((
                Tone::Warning,
                tr_format!(
                    "{engine} 테이블은 트랜잭션을 지원하지 않아 실패하거나 취소해도 넣은 행이 남습니다",
                    "{engine} tables do not support transactions, so imported rows stay even if \
                     the import fails or is canceled"
                ),
            ));
        } else {
            notes.push((
                Tone::Plain,
                tr!(
                    "한 행이라도 넣지 못하면 모두 되돌립니다",
                    "If any row cannot be imported, all rows are undone"
                )
                .to_owned(),
            ));
        }
        if self.place.stays_open {
            notes.push((
                Tone::Plain,
                tr!(
                    "넣은 행은 커밋할 때까지 트랜잭션에 남습니다",
                    "Imported rows stay in the transaction until you commit"
                )
                .to_owned(),
            ));
        }
        if self.place.closes_open {
            notes.push((
                Tone::Plain,
                tr!(
                    "시작하면 열려 있는 결과를 닫습니다. 받은 행은 남습니다",
                    "Starting closes the open result. Rows already fetched are kept"
                )
                .to_owned(),
            ));
        }
        notes
    }

    fn render_setup(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, warning, danger) = (theme.muted_foreground, theme.warning, theme.danger);
        let notes = self
            .notes()
            .into_iter()
            .enumerate()
            .map(|(ix, (tone, text))| {
                Label::new(text)
                    .id(("csv-note", ix))
                    .text_xs()
                    .text_color(match tone {
                        Tone::Plain => muted,
                        Tone::Warning => warning,
                    })
            });
        dialog_body()
            .child(self.render_reading(cx))
            .child(self.render_columns(cx))
            .child(v_flex().gap_1().children(notes))
            .children(
                self.problem
                    .clone()
                    .map(|problem| Label::new(problem).id("csv-problem").text_color(danger)),
            )
            .into_any_element()
    }

    fn render_running(&self, running: &Running, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let rows = rows_text(running.rows);
        let text = match running.cancel {
            Cancel::None => tr_format!("{rows}을 넣었습니다", "{rows} imported"),
            Cancel::Sent => tr!(
                "취소하고 넣은 행을 되돌리는 중입니다…",
                "Canceling and undoing the imported rows…"
            )
            .to_owned(),
        };
        dialog_body()
            .child(
                Progress::new("csv-progress")
                    .value(percent(running.read, self.head.size()))
                    .loading(running.cancel == Cancel::Sent)
                    .accessibility_label(tr!("가져오기 진행", "Import progress")),
            )
            .child(Label::new(text).id("csv-running").text_color(muted))
            .into_any_element()
    }
}

/// 파일의 칸을 잇지 않은 열의 글.
const SKIPPED: dadb_core::Text = dadb_core::Text::new("넣지 않음", "Skip");

/// 알림의 종류.
#[derive(Clone, Copy)]
enum Tone {
    Plain,
    Warning,
}

/// 읽은 만큼의 백분율.
#[expect(
    clippy::cast_precision_loss,
    reason = "막대의 길이라 2^23을 넘는 바이트 수의 오차는 보이지 않는다"
)]
fn percent(read: u64, size: u64) -> f32 {
    if size == 0 {
        return 100.;
    }
    (read as f32 / size as f32) * 100.
}

/// 왼쪽의 이름표 칸.
fn form_label(label: &'static str) -> impl IntoElement {
    div().w(LABEL_WIDTH).flex_none().child(label)
}

/// 앞줄의 값 하나.
fn render_sample((column, at): (usize, usize), sample: &Sample, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, danger) = (theme.muted_foreground, theme.danger);
    let id = column * super::SAMPLES + at;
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

fn render_ending(ending: &Ending, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let color = match ending.result {
        EndResult::Done => theme.foreground,
        EndResult::Failed => theme.danger,
    };
    Label::new(ending.text.clone())
        .id("csv-end")
        .text_color(color)
        .into_any_element()
}

impl Render for CsvImportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stage = match &self.stage {
            Stage::Setup => self.render_setup(cx),
            Stage::Running(running) => self.render_running(running, cx),
            Stage::Ended(ending) => render_ending(ending, cx),
        };
        dialog_body()
            .child(self.render_place(cx))
            .child(self.render_file(cx))
            .child(stage)
    }
}

/// 창을 연다. `가져오기`를 누르면 `on_start`를 부르고, 넣기 시작하면 창은 진행과 결과를 보인다. 넣는 동안 Esc와 닫기는
/// 취소만 한다. Enter는 아무것도 하지 않는다. 입력란에서 한글 조합을 확정하는 Enter로 시작하지 않게 한다.
pub fn open_csv_import(
    form: &Entity<CsvImportForm>,
    on_start: OnStart,
    window: &mut Window,
    cx: &mut App,
) {
    let content = form.clone();
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let cancel = content.clone();
        dialog
            .title(tr!("CSV 가져오기", "Import CSV"))
            .overlay_closable(false)
            .w(px(760.))
            .child(content.clone())
            .footer(footer(&content, &on_start, cx))
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| {
                cancel.update(cx, |form, cx| {
                    form.cancel(cx);
                    !form.is_running()
                })
            })
    });
}

/// 단계에 맞는 단추 줄.
fn footer(form: &Entity<CsvImportForm>, on_start: &OnStart, cx: &App) -> DialogFooter {
    let state = form.read(cx);
    let footer = DialogFooter::new();
    match &state.stage {
        Stage::Setup => {
            let (form, on_start) = (form.clone(), Rc::clone(on_start));
            footer
                .child(
                    Button::new("csv-cancel")
                        .label(tr!("취소", "Cancel"))
                        .on_click(|_, window, cx| {
                            close_finished(window, cx);
                        }),
                )
                .child(
                    Button::new("csv-start")
                        .primary()
                        .label(tr!("가져오기", "Import"))
                        .disabled(state.request(cx).is_none())
                        .on_click(move |_, window, cx| on_start(&form, window, cx)),
                )
        }
        Stage::Running(running) => {
            let form = form.clone();
            footer.child(
                Button::new("csv-stop")
                    .label(tr!("취소", "Cancel"))
                    .disabled(running.cancel == Cancel::Sent)
                    .on_click(move |_, _, cx| form.update(cx, CsvImportForm::cancel)),
            )
        }
        Stage::Ended(ending) => {
            let close = Button::new("csv-close")
                .primary()
                .label(tr!("닫기", "Close"))
                .on_click(|_, window, cx| {
                    close_finished(window, cx);
                });
            let footer = match ending.result {
                EndResult::Done => footer,
                EndResult::Failed => {
                    let form = form.clone();
                    footer
                        .child(
                            Button::new("csv-again")
                                .label(tr!("다시 설정", "Change settings"))
                                .on_click(move |_, window, cx| {
                                    form.update(cx, |form, cx| form.set_up_again(window, cx));
                                }),
                        )
                        .child(footer_gap())
                }
            };
            footer.child(close)
        }
    }
}
