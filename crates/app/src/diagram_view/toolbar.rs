//! 다이어그램의 도구 줄: 찾기, 보일 열, 배율, 새로고침, 저장.

use dadb_core::diagram::ShownColumns;
use dadb_core::{Text, plural, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, IntoElement, ParentElement as _, Pixels, Styled as _, div, px};

use super::camera::Zoom;
use super::{DiagramView, MENU_WHOLE, Stage};
use crate::object_panel::LOADING_TEXT;
use crate::single_line::single_line_input;

pub(super) const FIT_LABEL: Text = Text::new("화면에 맞추기", "Fit to window");
pub(super) const REFRESH_LABEL: Text = Text::new("새로고침", "Refresh");
pub(super) const SAVE_LABEL: Text = Text::new("SVG로 저장…", "Save as SVG…");
const SEARCH_LABEL: Text = Text::new("테이블 찾기", "Find a table");

/// 도구 줄의 높이. 에디터 위의 도구 줄과 같다. 객체 패널이 열려 좁으면 줄을 바꿔 더 높아진다.
const HEIGHT: Pixels = px(40.);
/// 테이블과 외래 키의 수가 들어가는 너비.
const SUMMARY_MIN_WIDTH: Pixels = px(160.);

fn columns_text(columns: ShownColumns) -> &'static str {
    match columns {
        ShownColumns::All => tr!("모든 열", "All columns"),
        ShownColumns::Keys => tr!("키 열만", "Key columns only"),
        ShownColumns::NameOnly => tr!("이름만", "Names only"),
    }
}

impl DiagramView {
    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let no_picture = self.picture.tables.is_empty();
        let search = div().flex_none().w(px(200.)).child(
            single_line_input(&self.search)
                .id("diagram-search")
                .aria_label(SEARCH_LABEL.get())
                .cleanable(true),
        );
        h_flex()
            .flex_none()
            .flex_wrap()
            .min_h(HEIGHT)
            .w_full()
            .px_2()
            .py_1()
            .gap_2()
            .items_center()
            .child(search)
            .children(self.render_found(cx))
            .child(self.render_columns(cx))
            .child(self.render_zoom(cx))
            .when(self.request.table.is_some(), |row| {
                row.child(
                    Button::new("diagram-whole")
                        .label(MENU_WHOLE.get())
                        .on_click(cx.listener(|view, _, _, cx| view.set_table(None, cx))),
                )
            })
            .child(self.render_summary(cx))
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .child(
                        Button::new("diagram-refresh")
                            .label(REFRESH_LABEL.get())
                            .disabled(!self.source.open)
                            .on_click(cx.listener(|view, _, window, cx| view.refresh(window, cx))),
                    )
                    .child(
                        Button::new("diagram-save")
                            .label(SAVE_LABEL.get())
                            .disabled(no_picture)
                            .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                    ),
            )
    }

    /// 찾은 테이블 가운데 몇 번째를 보고 있는지. 찾는 글이 없으면 보이지 않는다.
    fn render_found(&self, cx: &Context<Self>) -> Option<Label> {
        if self.search.read(cx).value().trim().is_empty() {
            return None;
        }
        let (at, count) = (self.found_at + 1, self.found.len());
        let text = if count == 0 {
            tr!("없음", "None").to_owned()
        } else {
            format!("{at}/{count}")
        };
        Some(
            Label::new(text)
                .id("diagram-found")
                .flex_none()
                .text_color(cx.theme().muted_foreground),
        )
    }

    fn render_columns(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (view, shown) = (cx.entity().downgrade(), self.columns);
        Button::new("diagram-columns")
            .label(columns_text(shown))
            .tooltip(tr!(
                "테이블 상자에 보일 열",
                "Columns shown in each table box"
            ))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                [
                    ShownColumns::All,
                    ShownColumns::Keys,
                    ShownColumns::NameOnly,
                ]
                .into_iter()
                .fold(menu, |menu, columns| {
                    let view = view.clone();
                    menu.item(
                        PopupMenuItem::new(columns_text(columns))
                            .checked(columns == shown)
                            .on_click(move |_, _, cx| {
                                view.update(cx, |view, cx| view.set_columns(columns, cx))
                                    .ok();
                            }),
                    )
                })
            })
    }

    fn render_zoom(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let no_picture = self.picture.tables.is_empty();
        let step = |id: &'static str, label: &'static str, name: &'static str, zoom: Zoom| {
            Button::new(id)
                .label(label)
                .accessibility_label(name)
                .tooltip(name)
                .disabled(no_picture || !self.camera.can(zoom))
        };
        h_flex()
            .flex_none()
            .gap_1()
            .child(
                step(
                    "diagram-zoom-out",
                    "−",
                    tr!("축소(-)", "Zoom out (-)"),
                    Zoom::Out,
                )
                .on_click(cx.listener(|view, _, _, cx| view.zoom(Zoom::Out, view.middle(), cx))),
            )
            .child(
                Button::new("diagram-percent")
                    .ghost()
                    .label(self.camera.percent())
                    .tooltip(tr!("100%로 보기(1)", "Show at 100% (1)"))
                    .disabled(no_picture)
                    .on_click(cx.listener(|view, _, _, cx| view.full_size(cx))),
            )
            .child(
                step(
                    "diagram-zoom-in",
                    "+",
                    tr!("확대(+)", "Zoom in (+)"),
                    Zoom::In,
                )
                .on_click(cx.listener(|view, _, _, cx| view.zoom(Zoom::In, view.middle(), cx))),
            )
            .child(
                Button::new("diagram-fit")
                    .label(FIT_LABEL.get())
                    .tooltip(tr!(
                        "그림 전체를 화면에 맞춥니다(0)",
                        "Fits the whole diagram in the window (0)"
                    ))
                    .disabled(no_picture)
                    .on_click(cx.listener(|view, _, _, cx| view.fit(cx))),
            )
    }

    /// 테이블과 외래 키의 수. 다시 읽는 동안과 다시 읽지 못했을 때는 그것을 알린다.
    fn render_summary(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (tables, links) = (self.picture.tables.len(), self.picture.links.len());
        let (text, color) = match &self.stage {
            // 그림이 없을 때는 가운데에 보인다.
            _ if tables == 0 => (String::new(), theme.muted_foreground),
            Stage::Loading(_) | Stage::Arranging { .. } => {
                (LOADING_TEXT.get().to_owned(), theme.muted_foreground)
            }
            Stage::Failed(message) => (message.clone(), theme.danger),
            Stage::Ready => {
                let tables_en = plural(tables, "table", "tables");
                let links_en = plural(links, "foreign key", "foreign keys");
                (
                    tr_format!(
                        "테이블 {tables}개 · 외래 키 {links}개",
                        "{tables} {tables_en} · {links} {links_en}"
                    ),
                    theme.muted_foreground,
                )
            }
        };
        div().flex_1().min_w(SUMMARY_MIN_WIDTH).child(
            Label::new(text)
                .id("diagram-summary")
                .text_color(color)
                .truncate(),
        )
    }
}
