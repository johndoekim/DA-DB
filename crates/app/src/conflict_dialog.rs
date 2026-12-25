//! 받은 뒤 다른 곳에서 바뀐 값을 저장할 때 묻는 창(#121). 바뀐 칸마다 받은 값, 지금 값, 내 값을 나란히 보이고 고르게
//! 한다. 확인 창과 같이 Enter로는 아무 일도 하지 않는다([`crate::confirm_dialog`]).

use std::rc::Rc;

use dadb_config::ConnectionTag;
use dadb_core::{UtcOffsetSource, Value, plural, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};

use crate::confirm_dialog::{FocusOnDialog, confirm_footer, production_tag};
use crate::connection_dialog::OnConfirm;
use crate::dialog_style::{dialog_body, open_dialog};
use crate::query_state::with_commas;

/// 창에 보일 행의 최대 수. 넘는 행은 수만 알린다.
pub const SHOWN_ROWS: usize = 100;
/// 다른 곳을 찾으려고 보는 값 앞부분의 글자 수.
const COMPARED_CHARS: usize = 10_000;
/// 칸 하나에 넣는 글자 수. 창보다 길면 말줄임표로 자른다.
const SHOWN_CHARS: usize = 200;
/// 처음 다른 글자 앞에 남기는 글자 수.
const LEAD_CHARS: usize = 8;

/// 묻는 창에 보일 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictView {
    /// 바뀐 행. 받은 차례로 [`SHOWN_ROWS`]개까지다.
    pub rows: Vec<ConflictRow>,
    /// 보이지 않은 바뀐 행 수.
    pub more: usize,
    /// 찾지 못한 행 수(보이지 않은 행도 센다).
    pub missing: usize,
    /// 지금 값이 남은 바뀐 행이 있다. 없으면 덮어쓸 곳이 없다.
    pub overwritable: bool,
    /// 앞서 이 앱에서 저장한 칸이 들었다. DB가 보낸 값을 다르게 적었을 수 있다.
    pub saved_before: bool,
}

/// 바뀐 행 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictRow {
    /// 행의 키(`id = 1`).
    pub key: SharedString,
    /// 바뀐 칸. 비었으면 행을 찾지 못했다.
    pub cells: Vec<ConflictCell>,
}

/// 바뀐 칸 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictCell {
    pub column: SharedString,
    pub received: SharedString,
    pub current: SharedString,
    pub mine: SharedString,
}

/// 내가 하려던 것.
#[derive(Debug, Clone, Copy)]
pub enum Intended<'a> {
    /// 이 값으로 바꾼다.
    Set(&'a Value),
    /// 행을 지운다.
    Delete,
}

impl ConflictCell {
    /// 값들을 칸에 보일 글로 바꾼다. 긴 글은 받은 값과 지금 값이 처음 달라지는 곳 조금 앞부터 보인다. 앞부분만 보이면 두
    /// 값이 같아 보인다.
    pub fn new(
        column: &str,
        received: &Value,
        current: &Value,
        mine: Intended<'_>,
        zone: &dyn UtcOffsetSource,
    ) -> Self {
        let text = |value: &Value| value.display_text(COMPARED_CHARS, zone);
        let (received, current) = (text(received), text(current));
        let same = received
            .chars()
            .zip(current.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let skip = same.saturating_sub(LEAD_CHARS);
        let mine = match mine {
            Intended::Set(value) => {
                let mine = text(value);
                // 앞부분이 다른 값이면 자를 까닭이 없다.
                let shares = mine.chars().take(skip).eq(received.chars().take(skip));
                cut(&mine, if shares { skip } else { 0 })
            }
            Intended::Delete => tr!("행 지우기", "Delete row").into(),
        };
        Self {
            column: column.to_owned().into(),
            received: cut(&received, skip),
            current: cut(&current, skip),
            mine,
        }
    }
}

/// 앞 `skip`글자를 뺀 [`SHOWN_CHARS`]글자. 뺀 것이 있으면 앞에 `…`를 붙인다.
fn cut(text: &str, skip: usize) -> SharedString {
    let rest = text.chars().skip(skip).take(SHOWN_CHARS);
    if skip == 0 {
        rest.collect::<String>().into()
    } else {
        std::iter::once('…').chain(rest).collect::<String>().into()
    }
}

/// 묻는 창에서 고를 수 있는 일.
pub struct ConflictChoices {
    /// 바뀐 칸의 내 변경을 버리고 지금 값을 보인다.
    pub take: OnConfirm,
    /// 지금 값을 덮고 저장한다.
    pub overwrite: OnConfirm,
}

/// 찾지 못한 행의 변경이 어떻게 되는지.
fn missing_text(missing: usize) -> String {
    let rows_en = plural(missing, "row that was", "rows that were");
    tr_format!(
        "찾지 못한 행 {}개의 변경은 버립니다. 다시 실행하면 지금 있는 행이 보입니다",
        "Changes to {} {rows_en} not found will be discarded. Run the query again to see the rows \
         that exist now",
        with_commas(missing)
    )
}

/// 묻는 창을 연다. [취소]와 Esc는 아무것도 하지 않는다(변경은 그대로 남는다).
pub fn open_conflict_dialog(
    window: &mut Window,
    cx: &mut App,
    (connection, tag): (&str, ConnectionTag),
    view: ConflictView,
    choices: ConflictChoices,
) {
    let heading = SharedString::from(tr_format!(
        "{connection}에 저장하지 않았습니다",
        "Not saved to {connection}"
    ));
    let production = tag == ConnectionTag::Production;
    let view = Rc::new(view);
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let muted = cx.theme().muted_foreground;
        let choice = |run: &OnConfirm| {
            let run = Rc::clone(run);
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                run(window, cx);
            }
        };
        let note = |id: &'static str, text: SharedString| Label::new(text).id(id).text_color(muted);
        let take = if view.overwritable {
            tr!("지금 값으로", "Use current values")
        } else {
            tr!("변경 버리기", "Discard changes")
        };
        dialog
            .title(tr!(
                "다른 곳에서 바뀐 값이 있습니다",
                "Some values were changed elsewhere"
            ))
            .w(px(720.))
            .child(
                dialog_body()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .when(production, |row| {
                                row.child(production_tag("conflict-tag", cx))
                            })
                            .child(Label::new(heading.clone()).id("conflict-heading")),
                    )
                    .child(conflict_list(&view, cx))
                    .when(view.overwritable, |body| {
                        body.child(note(
                            "conflict-text",
                            tr!(
                                "덮어쓰면 지금 값이 사라집니다. 지금 값으로 두면 그 셀에서 편집한 \
                                 내용을 버립니다",
                                "Overwriting discards the current values. Using the current \
                                 values discards your edits in those cells"
                            )
                            .into(),
                        ))
                    })
                    .when(view.missing > 0, |body| {
                        body.child(note("conflict-missing", missing_text(view.missing).into()))
                    })
                    .when(view.saved_before, |body| {
                        body.child(note(
                            "conflict-saved-before",
                            tr!(
                                "앞서 여기서 저장한 셀이 있습니다. 보낸 값을 DB가 다르게 기록했을 \
                                 수 있습니다",
                                "Some of these cells were saved here earlier. The database may \
                                 have stored the value differently from what was sent"
                            )
                            .into(),
                        ))
                    }),
            )
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("conflict-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("conflict-take")
                            .label(take)
                            .on_click(choice(&choices.take)),
                    )
                    .when(view.overwritable, |footer| {
                        footer.child(
                            Button::new("conflict-overwrite")
                                .danger()
                                .label(tr!("덮어쓰기", "Overwrite"))
                                .on_click(choice(&choices.overwrite)),
                        )
                    }),
            ))
            .on_ok(|_, _, _| false)
    });
}

/// 바뀐 행의 목록. 길면 안에서 굴린다.
fn conflict_list(view: &ConflictView, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, border) = (theme.muted_foreground, theme.border);
    let header = columns_row(
        [
            tr!("열", "Column"),
            tr!("받은 값", "Fetched"),
            tr!("지금 값", "Current"),
            tr!("내 값", "Mine"),
        ]
        .map(|name| {
            Label::new(name)
                .id(name)
                .text_sm()
                .text_color(muted)
                .into_any_element()
        }),
    );
    // 칸의 이름에 붙일 차례는 행을 넘어 이어진다.
    let numbered = view.rows.iter().scan(0, |next, conflict| {
        let first = *next;
        *next += conflict.cells.len();
        Some((first, conflict))
    });
    let rows = numbered.enumerate().map(|(row, (first, conflict))| {
        v_flex()
            .gap_1()
            .py_2()
            .border_t_1()
            .border_color(border)
            .child(
                Label::new(conflict.key.clone())
                    .id(("conflict-key", row))
                    .text_color(muted)
                    .truncate(),
            )
            .when(conflict.cells.is_empty(), |lines| {
                lines.child(
                    Label::new(tr!(
                        "행을 찾지 못했습니다. 삭제됐거나 키가 바뀌었습니다",
                        "The row was not found. It was deleted or its key changed"
                    ))
                    .id(("conflict-gone", row)),
                )
            })
            .children(conflict.cells.iter().enumerate().map(|(at, cell)| {
                columns_row(
                    [
                        ("conflict-column", &cell.column),
                        ("conflict-received", &cell.received),
                        ("conflict-current", &cell.current),
                        ("conflict-mine", &cell.mine),
                    ]
                    .map(|(id, text)| {
                        Label::new(text.clone())
                            .id((id, first + at))
                            .truncate()
                            .into_any_element()
                    }),
                )
            }))
    });
    v_flex()
        .py_2()
        .child(header.pb_1())
        .child(
            v_flex()
                .id("conflict-rows")
                .max_h(px(280.))
                .children(rows)
                .overflow_y_scrollbar(),
        )
        .when(view.more > 0, |list| {
            let rows_en = plural(view.more, "row", "rows");
            list.child(
                Label::new(tr_format!(
                    "바뀐 행이 {}개 더 있습니다",
                    "{} more changed {rows_en}",
                    with_commas(view.more)
                ))
                .id("conflict-more")
                .text_color(muted),
            )
        })
        .into_any_element()
}

/// 목록의 한 줄: 열 이름, 받은 값, 지금 값, 내 값.
fn columns_row(labels: [AnyElement; 4]) -> Div {
    let [column, values @ ..] = labels;
    h_flex()
        .gap_2()
        .child(
            div()
                .w(px(140.))
                .flex_none()
                .overflow_hidden()
                .child(column),
        )
        .children(values.map(|value| div().flex_1().min_w_0().overflow_hidden().child(value)))
}

#[cfg(test)]
mod tests {
    use dadb_core::{FixedOffset, Value};

    use super::{ConflictCell, Intended};

    fn text(value: &str) -> Value {
        Value::Text(value.into())
    }

    fn cell(received: &Value, current: &Value, mine: Intended<'_>) -> [String; 3] {
        let cell = ConflictCell::new("memo", received, current, mine, &FixedOffset::UTC);
        [cell.received, cell.current, cell.mine].map(|text| text.to_string())
    }

    #[test]
    fn short_values_show_whole() {
        assert_eq!(
            cell(&text("가"), &Value::Null, Intended::Set(&text("나"))),
            ["가", "NULL", "나"]
        );
        assert_eq!(
            cell(&Value::Int(1), &Value::Int(2), Intended::Delete),
            ["1", "2", "행 지우기"]
        );
    }

    /// 앞부분이 같은 긴 글은 처음 다른 곳 조금 앞부터 보인다. 앞부분을 함께 하지 않는 내 값은 처음부터 보인다.
    #[test]
    fn long_values_start_near_the_difference() {
        let same = "가".repeat(300);
        let (received, current) = (text(&format!("{same}하나")), text(&format!("{same}둘")));

        let shown = cell(&received, &current, Intended::Set(&text("새로 씀")));
        assert_eq!(
            shown,
            ["…가가가가가가가가하나", "…가가가가가가가가둘", "새로 씀"]
        );

        let mine = text(&format!("{same}셋"));
        assert_eq!(
            cell(&received, &current, Intended::Set(&mine))[2],
            "…가가가가가가가가셋"
        );
    }
}
