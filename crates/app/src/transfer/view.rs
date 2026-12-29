//! 행을 넣는 창이 함께 쓰는 그리기: 열 잇기, 알림, 진행, 결과, 단추 줄.

use std::ops::Range;
use std::rc::Rc;

use dadb_config::ConnectionTag;
use dadb_core::{TargetColumn, TargetNull, TargetValue, Text, UndoSupport, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, Styled as _, Window, div, px, transparent_black, uniform_list,
};

use super::text::rows_text;
use super::{Asked, Cancel, EndResult, Ending, Running, Stage, TransferForm};
use crate::confirm_dialog::{FocusOnDialog, close_finished, production_tag};
use crate::dialog_style::{dialog_body, footer_gap, open_dialog};

/// 열 한 줄의 높이.
const ROW_HEIGHT: f32 = 30.;
/// 창에 한 번에 보이는 열. 넘으면 스크롤한다.
const SHOWN_COLUMNS: usize = 8;
/// 테이블 열 이름 칸의 폭.
const NAME_WIDTH: Pixels = px(210.);
/// 이을 칸을 고르는 단추의 폭.
const FIELD_WIDTH: Pixels = px(180.);
/// 칸을 고르는 메뉴의 높이. 넘으면 스크롤한다.
const MENU_HEIGHT: Pixels = px(320.);

/// 칸을 잇지 않은 열의 글.
const SKIPPED: Text = Text::new("넣지 않음", "Skip");

/// 시작하는 단추를 눌렀다. 화면이 세션에 시킨다.
pub type OnStart<F> = Rc<dyn Fn(&Entity<F>, &mut Window, &mut App)>;

/// 알림의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Warning,
}

/// 연결과 테이블 한 줄. 운영 연결이면 표시를 붙인다.
pub fn place_line(
    (id, tag_id): (&'static str, &'static str),
    tag: ConnectionTag,
    text: String,
    cx: &App,
) -> impl IntoElement + use<> {
    h_flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .items_center()
        .when(tag == ConnectionTag::Production, |line| {
            line.child(production_tag(tag_id, cx))
        })
        .child(Label::new(text).id(id).truncate())
}

/// 테이블의 열마다 이은 칸과 그 오른쪽 자리들. 열을 물은 적이 없으면 아무것도 그리지 않는다.
pub fn render_columns<F: TransferForm>(form: &F, cx: &mut Context<F>) -> Option<AnyElement> {
    let theme = cx.theme();
    let (muted, danger, border) = (theme.muted_foreground, theme.danger, theme.border);
    let state = |text: SharedString, color| {
        Some(
            Label::new(text)
                .id("transfer-columns-state")
                .text_color(color)
                .into_any_element(),
        )
    };
    let count = match form.target() {
        Asked::Idle => return None,
        Asked::Loading(_) => {
            let text = tr!(
                "테이블의 열을 읽는 중입니다…",
                "Reading the columns of the table…"
            );
            return state(text.into(), muted);
        }
        Asked::Failed(reason) => return state(reason.clone(), danger),
        Asked::Ready(target) => target.columns.len(),
    };
    let shown = f32::from(u8::try_from(count.min(SHOWN_COLUMNS)).unwrap_or(u8::MAX));
    let details = F::DETAIL_HEADINGS.iter().enumerate().map(|(ix, heading)| {
        Label::new(heading.get())
            .id(("transfer-heading", ix))
            .text_color(muted)
            .flex_1()
            .min_w_0()
    });
    let headings = h_flex()
        // 아래 목록의 테두리(1px)만큼 더 들어가야 칸과 자리가 맞는다.
        .border_x_1()
        .border_color(transparent_black())
        .px_2()
        .gap_2()
        .text_xs()
        .child(
            Label::new(tr!("테이블의 열", "Table column"))
                .id("transfer-heading-name")
                .text_color(muted)
                .w(NAME_WIDTH)
                .flex_none(),
        )
        .child(
            Label::new(F::FIELD_HEADING.get())
                .id("transfer-heading-field")
                .text_color(muted)
                .w(FIELD_WIDTH)
                .flex_none(),
        )
        .children(details);
    let list = uniform_list(
        "transfer-columns",
        count,
        cx.processor(|form: &mut F, range: Range<usize>, _, cx| {
            range
                .filter_map(|ix| render_column(form, ix, cx))
                .collect::<Vec<_>>()
        }),
    )
    .h(px(ROW_HEIGHT * shown));
    Some(
        v_flex()
            .gap_1()
            .child(headings)
            .child(
                div()
                    .border_1()
                    .border_color(border)
                    .rounded_sm()
                    .child(list),
            )
            .into_any_element(),
    )
}

fn render_column<F: TransferForm>(form: &F, ix: usize, cx: &mut Context<F>) -> Option<AnyElement> {
    let muted = cx.theme().muted_foreground;
    let TargetColumn {
        name, type_name, ..
    } = form.columns().get(ix)?;
    Some(
        h_flex()
            .id(("transfer-column", ix))
            .w_full()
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
                            .id(("transfer-column-name", ix))
                            .truncate(),
                    )
                    .child(
                        Label::new(SharedString::from(type_name.to_string()))
                            .id(("transfer-column-type", ix))
                            .text_xs()
                            .text_color(muted)
                            .truncate(),
                    ),
            )
            .child(
                div()
                    .w(FIELD_WIDTH)
                    .flex_none()
                    .child(render_field_button(form, ix, name, cx)),
            )
            .children(form.render_details(ix, cx))
            .into_any_element(),
    )
}

/// 열에 이을 칸을 고르는 단추.
fn render_field_button<F: TransferForm>(
    form: &F,
    column: usize,
    name: &str,
    cx: &mut Context<F>,
) -> impl IntoElement + use<F> {
    let chosen = form.fields().get(column).copied().flatten();
    let label = chosen.map_or_else(|| SKIPPED.get().into(), |field| form.field_name(field));
    let form = cx.entity().downgrade();
    Button::new(("transfer-field", column))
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
            let names = (0..view.field_count()).map(|field| view.field_name(field));
            let choose = |field: Option<usize>| {
                let form = form.clone();
                move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                    form.update(cx, |form, cx| {
                        form.choose_field(column, field, cx);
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

/// 넣기 전에 알릴 것 가운데 어느 창에나 있는 것: 값이 필요한 열, 되돌릴 수 있는지, 트랜잭션과 열린 결과.
pub fn setup_notes<F: TransferForm>(
    form: &F,
    stays_open: bool,
    closes_open: bool,
) -> Vec<(Tone, String)> {
    let mut notes = Vec::new();
    let missing: Vec<&str> = form
        .columns()
        .iter()
        .zip(form.fields())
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
    if let UndoSupport::None(engine) = form.undo_support() {
        notes.push((
            Tone::Warning,
            tr_format!(
                "{engine} 테이블은 트랜잭션을 지원하지 않아 실패하거나 취소해도 넣은 행이 남습니다",
                "{engine} tables do not support transactions, so rows already added stay even if \
                 it fails or is canceled"
            ),
        ));
    } else {
        let undone = tr!(
            "한 행이라도 넣지 못하면 모두 되돌립니다",
            "If any row cannot be added, all rows are undone"
        );
        notes.push((Tone::Plain, undone.to_owned()));
    }
    let becomes_default = |column: &TargetColumn| column.null == TargetNull::BecomesDefault;
    let mut chosen = form.columns().iter().zip(form.fields());
    if chosen.any(|(column, field)| field.is_some() && becomes_default(column)) {
        let defaults = tr!(
            "NULL을 받지 않는 열에는 NULL 대신 타입의 기본값(0, 빈 텍스트 등)이 들어갑니다",
            "Columns that do not accept NULL get the default of their type, such as 0 or empty \
             text, instead"
        );
        notes.push((Tone::Plain, defaults.to_owned()));
    }
    if stays_open {
        let stays = tr!(
            "넣은 행은 커밋할 때까지 트랜잭션에 남습니다",
            "Added rows stay in the transaction until you commit"
        );
        notes.push((Tone::Plain, stays.to_owned()));
    }
    if closes_open {
        let closes = tr!(
            "시작하면 열려 있는 결과를 닫습니다. 받은 행은 남습니다",
            "Starting closes the open result. Rows already fetched are kept"
        );
        notes.push((Tone::Plain, closes.to_owned()));
    }
    notes
}

/// 알림들.
pub fn render_notes(notes: Vec<(Tone, String)>, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (muted, warning) = (theme.muted_foreground, theme.warning);
    v_flex()
        .gap_1()
        .children(notes.into_iter().enumerate().map(|(ix, (tone, text))| {
            Label::new(text)
                .id(("transfer-note", ix))
                .text_xs()
                .text_color(match tone {
                    Tone::Plain => muted,
                    Tone::Warning => warning,
                })
        }))
}

/// 시작하지 못한 까닭.
pub fn render_problem(
    problem: Option<&SharedString>,
    cx: &App,
) -> Option<impl IntoElement + use<>> {
    problem.map(|problem| {
        Label::new(problem.clone())
            .id("transfer-problem")
            .text_color(cx.theme().danger)
    })
}

/// 지금 단계의 내용. 고르는 화면은 창마다 달라 `setup`이 그린다.
pub fn render_stage<F: TransferForm>(
    form: &F,
    cx: &mut Context<F>,
    setup: impl FnOnce(&F, &mut Context<F>) -> AnyElement,
) -> AnyElement {
    match form.stage() {
        Stage::Setup => setup(form, cx),
        Stage::Running(running) => render_running(running, form.percent(running.read), cx),
        Stage::Ended(ending) => render_ending(ending, cx),
    }
}

fn render_running(running: &Running, percent: Option<f32>, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let rows = rows_text(running.rows);
    let text = match running.cancel {
        Cancel::None => tr_format!("{rows}을 넣었습니다", "{rows} added"),
        Cancel::Sent => tr!(
            "취소하고 넣은 행을 되돌리는 중입니다…",
            "Canceling and undoing the added rows…"
        )
        .to_owned(),
    };
    dialog_body()
        .child(
            Progress::new("transfer-progress")
                .value(percent.unwrap_or_default())
                .loading(running.cancel == Cancel::Sent || percent.is_none())
                .accessibility_label(tr!("진행", "Progress")),
        )
        .child(Label::new(text).id("transfer-running").text_color(muted))
        .into_any_element()
}

fn render_ending(ending: &Ending, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let color = match ending.result {
        EndResult::Done => theme.foreground,
        EndResult::Failed => theme.danger,
    };
    Label::new(ending.text.clone())
        .id("transfer-end")
        .text_color(color)
        .into_any_element()
}

/// 창을 연다. 시작하는 단추를 누르면 `on_start`를 부르고, 넣기 시작하면 창은 진행과 결과를 보인다. 넣는 동안 Esc와 닫기는
/// 취소만 한다. Enter는 아무것도 하지 않는다. 입력란에서 한글 조합을 확정하는 Enter로 시작하지 않게 한다.
pub fn open_transfer<F: TransferForm>(
    form: &Entity<F>,
    on_start: OnStart<F>,
    on_save_task: Option<OnStart<F>>,
    window: &mut Window,
    cx: &mut App,
) {
    let content = form.clone();
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let cancel = content.clone();
        dialog
            .title(F::TITLE.get())
            .overlay_closable(false)
            .w(px(760.))
            .child(content.clone())
            .footer(footer(&content, &on_start, on_save_task.as_ref(), cx))
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| {
                cancel.update(cx, |form, cx| {
                    form.cancel(cx);
                    !form.is_running()
                })
            })
    });
}

/// 읽은 만큼의 백분율.
#[expect(
    clippy::cast_precision_loss,
    reason = "막대의 길이라 2^23을 넘는 바이트 수의 오차는 보이지 않는다"
)]
pub fn percent(read: u64, size: u64) -> f32 {
    if size == 0 {
        return 100.;
    }
    (read as f32 / size as f32) * 100.
}

/// 단계에 맞는 단추 줄.
fn footer<F: TransferForm>(
    form: &Entity<F>,
    on_start: &OnStart<F>,
    on_save_task: Option<&OnStart<F>>,
    cx: &App,
) -> DialogFooter {
    let state = form.read(cx);
    let footer = DialogFooter::new();
    match state.stage() {
        Stage::Setup => {
            let save_task = on_save_task.map(|on_save_task| {
                let (form, on_save_task) = (form.clone(), Rc::clone(on_save_task));
                Button::new("transfer-save-task")
                    .label(tr!("작업으로 저장…", "Save as task…"))
                    .disabled(!state.can_start(cx))
                    .on_click(move |_, window, cx| on_save_task(&form, window, cx))
            });
            let (form, on_start) = (form.clone(), Rc::clone(on_start));
            footer
                .children(save_task)
                .child(footer_gap())
                .child(
                    Button::new("transfer-cancel")
                        .label(tr!("취소", "Cancel"))
                        .on_click(|_, window, cx| {
                            close_finished(window, cx);
                        }),
                )
                .child(
                    Button::new("transfer-start")
                        .primary()
                        .label(F::START.get())
                        .disabled(!state.can_start(cx))
                        .on_click(move |_, window, cx| on_start(&form, window, cx)),
                )
        }
        Stage::Running(running) => {
            let form = form.clone();
            footer.child(
                Button::new("transfer-stop")
                    .label(tr!("취소", "Cancel"))
                    .disabled(running.cancel == Cancel::Sent)
                    .on_click(move |_, _, cx| form.update(cx, F::cancel)),
            )
        }
        Stage::Ended(ending) => {
            let close = Button::new("transfer-close")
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
                            Button::new("transfer-again")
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
