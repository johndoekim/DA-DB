//! 여럿 가운데 하나를 고르는 목록 창. 연결된 행(#158)과 같은 이름의 함수(#167)를 고를 때 쓴다.
//!
//! 고를 수 없는 줄도 이유와 함께 흐리게 보인다. ↑·↓로 고르고 Enter나 두 번 누르기로 연다.

use std::ops::Range;
use std::rc::Rc;

use dadb_core::tr;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Pixels, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled, TestSupportExt as _, UniformListScrollHandle, Window,
    div, px, uniform_list,
};

use crate::confirm_dialog::close_finished;
use crate::dialog_style::{dialog_body, main_action, open_dialog};

/// 목록의 키 문맥.
const KEY_CONTEXT: &str = "PickList";
/// 목록 한 줄의 높이.
const ROW_HEIGHT: f32 = 28.;
/// 한 번에 보이는 줄 수. 넘으면 스크롤한다.
const SHOWN_ROWS: usize = 10;

gpui_kit::actions!(
    pick_list,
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
#[derive(Debug, Clone, PartialEq)]
pub struct PickRow<T> {
    pub cells: Vec<PickCell>,
    /// 고르면 넘길 것. 없으면 고를 수 없고, 마지막 칸이 그 이유다.
    pub value: Option<T>,
}

/// 줄의 칸 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct PickCell {
    pub text: SharedString,
    pub width: CellWidth,
    pub style: CellStyle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CellWidth {
    Fixed(Pixels),
    /// 남는 자리를 채운다.
    Fill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellStyle {
    /// 이름처럼 먼저 읽을 글
    Main,
    /// 작은 글
    Small,
    /// 작고 흐린 글
    Note,
}

/// 고른 줄을 열 때 부른다.
pub type OnPick<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;

/// 목록과 고른 줄.
pub struct PickList<T> {
    rows: Vec<PickRow<T>>,
    selected: usize,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    on_pick: OnPick<T>,
}

impl<T: Clone + 'static> PickList<T> {
    pub fn new(rows: Vec<PickRow<T>>, on_pick: OnPick<T>, cx: &mut Context<Self>) -> Self {
        // 고를 수 있는 첫 줄을 골라 둔다. 바로 Enter를 누르면 된다.
        let selected = rows.iter().position(|row| row.value.is_some()).unwrap_or(0);
        Self {
            rows,
            selected,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            on_pick,
        }
    }

    fn selected(&self) -> Option<&T> {
        self.rows.get(self.selected)?.value.as_ref()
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
                pick_selected(&view, window, cx);
            });
        }
    }

    /// 보이는 줄들. 고를 수 없는 줄의 이유는 괄호로 싼다.
    #[cfg(test)]
    pub fn lines(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| {
                let mut cells: Vec<String> =
                    row.cells.iter().map(|cell| cell.text.to_string()).collect();
                if row.value.is_none()
                    && let Some(reason) = cells.last_mut()
                {
                    *reason = format!("({reason})");
                }
                cells.join(" ")
            })
            .collect()
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (selected_bg, muted) = (theme.accent, theme.muted_foreground);
        range
            .filter_map(|ix| {
                let row = self.rows.get(ix)?;
                let pickable = row.value.is_some();
                let cells = row.cells.iter().enumerate().map(|(at, cell)| {
                    // 한자리에서 만드는 이름표라 번호를 줘야 화면 낭독기가 칸을 가른다.
                    let label = Label::new(cell.text.clone())
                        .id(("pick-cell", at))
                        .truncate();
                    let label = match cell.width {
                        CellWidth::Fixed(width) => label.flex_none().w(width),
                        CellWidth::Fill => label.flex_1().min_w_0(),
                    };
                    label
                        .when(cell.style != CellStyle::Main, Styled::text_xs)
                        .when(!pickable || cell.style == CellStyle::Note, |label| {
                            label.text_color(muted)
                        })
                });
                Some(
                    h_flex()
                        .id(("pick-row", ix))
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
                        .children(cells)
                        .into_any_element(),
                )
            })
            .collect()
    }
}

impl<T: Clone + 'static> Render for PickList<T> {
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
                    "pick-rows",
                    self.rows.len(),
                    cx.processor(|view, range: Range<usize>, _, cx| view.render_rows(range, cx)),
                )
                .track_scroll(&self.scroll)
                .h(px(height)),
            )
    }
}

/// 고른 줄을 연다. 고를 수 없는 줄이면 아무것도 하지 않고 창을 둔다.
fn pick_selected<T: Clone + 'static>(
    view: &Entity<PickList<T>>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let (picked, on_pick) = {
        let view = view.read(cx);
        (view.selected().cloned(), Rc::clone(&view.on_pick))
    };
    if let Some(picked) = picked {
        // 여는 일이 확인 창을 띄울 수 있어 이 창을 먼저 닫는다.
        close_finished(window, cx);
        on_pick(&picked, window, cx);
    }
    false
}

/// `view`를 창으로 띄우고 목록에 포커스를 준다. `note`는 목록 위의 설명이다.
pub fn open_pick_list<T: Clone + 'static>(
    title: &'static str,
    note: SharedString,
    view: &Entity<PickList<T>>,
    window: &mut Window,
    cx: &mut App,
) {
    let content = view.clone();
    open_dialog(window, cx, move |dialog, _, cx| {
        let ok = content.clone();
        let pickable = content.read(cx).selected().is_some();
        dialog
            .title(title)
            .w(px(620.))
            .child(
                dialog_body()
                    .child(
                        Label::new(note.clone())
                            .id("pick-note")
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(content.clone()),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("pick-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(main_action(
                        Button::new("pick-open")
                            .primary()
                            .label(tr!("열기", "Open"))
                            .disabled(!pickable),
                    )),
            )
            .on_ok(move |_, window, cx| pick_selected(&ok, window, cx))
    });
    let focus = view.read(cx).focus.clone();
    focus.focus(window, cx);
}
