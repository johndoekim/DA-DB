//! 연결된 행 목록 창(#158). 고른 행과 외래 키로 이어진 테이블을 한 줄씩 보이고, 고르면 그 행들을 여는 SQL을 넘긴다.
//!
//! 열 수 없는 줄(값이 NULL, 결과에 없는 열)도 까닭과 함께 흐리게 보인다. 외래 키가 있는데 목록에 없으면 앱이 놓친 것으로
//! 보이기 때문이다. ↑·↓로 고르고 Enter나 두 번 누르기로 연다.

use std::ops::Range;
use std::rc::Rc;

use dadb_core::{
    EditRelation, Link, LinkDirection, LinkedRelation, SqlDialect, Text, UtcOffsetSource, Value,
    tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, UniformListScrollHandle,
    Window, div, px, uniform_list,
};

use crate::confirm_dialog::close_finished;
use crate::dialog_style::{dialog_body, main_action, open_dialog};
use crate::language::width_by_language;

/// 창의 제목.
pub const TITLE: Text = Text::new("연결된 행 열기", "Open related rows");
/// 목록의 키 문맥.
const KEY_CONTEXT: &str = "LinkedRows";
/// 목록 한 줄의 높이.
const ROW_HEIGHT: f32 = 28.;
/// 한 번에 보이는 줄 수. 넘으면 스크롤한다.
const SHOWN_ROWS: usize = 10;

gpui_kit::actions!(
    linked_rows,
    [
        /// 윗줄을 고른다.
        SelectPrevious,
        /// 아랫줄을 고른다.
        SelectNext,
    ]
);

/// 목록 창의 키를 묶는다. 앱 화면을 만들 때 부른다.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(KEY_CONTEXT)),
    ]);
}

/// 목록의 한 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedRow {
    /// 방향.
    direction: LinkDirection,
    /// 저쪽 테이블. 스키마가 같으면 이름만이다.
    table: SharedString,
    /// 열 것이거나 열 수 없는 까닭.
    open: Result<OpenLinked, SharedString>,
}

/// 연결된 행을 여는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenLinked {
    /// 새 탭의 이름(테이블 이름).
    pub name: SharedString,
    /// 실행할 SQL.
    pub sql: SharedString,
    /// 목록에 보일 조건(`id = 7`).
    condition: SharedString,
}

/// `links`를 목록의 줄로 만든다. `values`는 고른 행의 값, `cell`은 고른 결과 열이다.
pub fn linked_rows(
    table: &LinkedRelation,
    links: &[Link],
    values: &[Option<Value>],
    cell: usize,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Vec<LinkedRow> {
    links
        .iter()
        .map(|link| {
            let read = |col: usize| values.get(col)?.as_ref();
            LinkedRow {
                direction: link.direction,
                table: shown_name(&link.relation, &table.relation).into(),
                open: match link.values(&table.columns, cell, dialect, read) {
                    Ok(values) => Ok(OpenLinked {
                        name: SharedString::from(link.relation.relation.to_string()),
                        sql: link.select_sql(&values, dialect, zone).into(),
                        condition: link.condition(&values, dialect, zone).into(),
                    }),
                    Err(gap) => Err(gap.to_string().into()),
                },
            }
        })
        .collect()
}

/// 목록에 보일 테이블 이름. 고른 행의 테이블과 스키마가 다를 때만 스키마를 붙인다.
fn shown_name(relation: &EditRelation, from: &EditRelation) -> String {
    if relation.schema == from.schema {
        relation.relation.to_string()
    } else {
        format!("{}.{}", relation.schema, relation.relation)
    }
}

fn direction_text(direction: LinkDirection) -> &'static str {
    match direction {
        LinkDirection::Target => tr!("가리키는 행", "References"),
        LinkDirection::Referencing => tr!("참조하는 행", "Referenced by"),
    }
}

/// 고른 줄을 열 때 부른다.
pub type OnOpenLinked = Rc<dyn Fn(&OpenLinked, &mut Window, &mut App)>;

/// 목록과 고른 줄.
pub struct LinkedRowsView {
    rows: Vec<LinkedRow>,
    selected: usize,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    on_open: OnOpenLinked,
}

impl LinkedRowsView {
    pub fn new(rows: Vec<LinkedRow>, on_open: OnOpenLinked, cx: &mut Context<Self>) -> Self {
        // 열 수 있는 첫 줄을 골라 둔다. 고른 셀의 외래 키가 맨 앞이라 바로 Enter를 누르면 된다.
        let selected = rows.iter().position(|row| row.open.is_ok()).unwrap_or(0);
        Self {
            rows,
            selected,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            on_open,
        }
    }

    fn selected(&self) -> Option<&OpenLinked> {
        self.rows.get(self.selected)?.open.as_ref().ok()
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        self.selected = row.min(self.rows.len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn clicked(
        &mut self,
        row: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(row, cx);
        if event.click_count() >= 2 {
            let view = cx.entity();
            window.defer(cx, move |window, cx| {
                open_selected(&view, window, cx);
            });
        }
    }

    /// 보이는 줄들: 방향, 테이블, 조건이나 열 수 없는 까닭.
    #[cfg(test)]
    pub fn lines(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| {
                let detail = match &row.open {
                    Ok(open) => open.condition.to_string(),
                    Err(gap) => format!("({gap})"),
                };
                format!("{} {} {detail}", direction_text(row.direction), row.table)
            })
            .collect()
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (selected_bg, muted) = (theme.accent, theme.muted_foreground);
        range
            .filter_map(|ix| {
                let row = self.rows.get(ix)?;
                let (detail, openable) = match &row.open {
                    Ok(open) => (open.condition.clone(), true),
                    Err(gap) => (gap.clone(), false),
                };
                Some(
                    h_flex()
                        .id(("linked-row", ix))
                        .test_support()
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .px_2()
                        .gap_3()
                        .items_center()
                        .when(self.selected == ix, |line| line.bg(selected_bg))
                        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                            view.clicked(ix, event, window, cx);
                        }))
                        .child(
                            Label::new(direction_text(row.direction))
                                .text_xs()
                                .text_color(muted)
                                .flex_none()
                                .w(width_by_language(76., 92.)),
                        )
                        .child(
                            Label::new(row.table.clone())
                                .flex_none()
                                .w(px(170.))
                                .truncate()
                                .when(!openable, |label| label.text_color(muted)),
                        )
                        .child(
                            Label::new(detail)
                                .text_xs()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(!openable, |label| label.text_color(muted)),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }
}

impl Render for LinkedRowsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.rows.len().min(SHOWN_ROWS);
        let height = ROW_HEIGHT * f32::from(u8::try_from(shown).unwrap_or(u8::MAX));
        div()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|view, _: &SelectPrevious, _, cx| {
                view.select(view.selected.saturating_sub(1), cx);
            }))
            .on_action(cx.listener(|view, _: &SelectNext, _, cx| {
                view.select(view.selected + 1, cx);
            }))
            .border_1()
            .border_color(cx.theme().border)
            .rounded_sm()
            .child(
                uniform_list(
                    "linked-rows",
                    self.rows.len(),
                    cx.processor(|view, range: Range<usize>, _, cx| view.render_rows(range, cx)),
                )
                .track_scroll(&self.scroll)
                .h(px(height)),
            )
    }
}

/// 고른 줄을 연다. 열 수 없는 줄이면 아무것도 하지 않고 창을 둔다.
fn open_selected(view: &Entity<LinkedRowsView>, window: &mut Window, cx: &mut App) -> bool {
    let (open, on_open) = {
        let view = view.read(cx);
        (view.selected().cloned(), Rc::clone(&view.on_open))
    };
    if let Some(open) = open {
        // 여는 일이 확인 창을 띄울 수 있어 이 창을 먼저 닫는다.
        close_finished(window, cx);
        on_open(&open, window, cx);
    }
    false
}

/// `view`를 창으로 띄우고 목록에 포커스를 준다. `from`은 고른 행의 테이블 이름이다.
pub fn open_linked_rows(
    window: &mut Window,
    cx: &mut App,
    from: &str,
    view: &Entity<LinkedRowsView>,
) {
    let content = view.clone();
    let note = SharedString::from(tr_format!(
        "{from}의 이 행과 외래 키로 연결된 행입니다",
        "Rows connected to this {from} row by a foreign key"
    ));
    open_dialog(window, cx, move |dialog, _, cx| {
        let ok = content.clone();
        let openable = content.read(cx).selected().is_some();
        dialog
            .title(TITLE.get())
            .w(px(620.))
            .child(
                dialog_body()
                    .child(
                        Label::new(note.clone())
                            .id("linked-note")
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(content.clone()),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("linked-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(main_action(
                        Button::new("linked-open")
                            .primary()
                            .label(tr!("열기", "Open"))
                            .disabled(!openable),
                    )),
            )
            .on_ok(move |_, window, cx| open_selected(&ok, window, cx))
    });
    let focus = view.read(cx).focus.clone();
    focus.focus(window, cx);
}
