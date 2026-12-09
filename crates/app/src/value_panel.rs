//! 값 패널(#66): 결과 표에서 고른 셀의 값을 표 오른쪽에 자르지 않고 보인다.
//!
//! 표의 셀은 열 너비만큼만 글자를 만든다(CLAUDE.md 5절). 패널은 고른 셀 하나만 [`ValueView`]로 바꾸고, 그 일은
//! 백그라운드에서 한다. 큰 값은 [`VIEW_LIMITS`]까지만 보인다. 열림 상태는 창 전체에 하나이고 저장하지 않는다
//! ([`ValuePanelState`]).

use dadb_core::{ResultRows, ShownValue, VIEW_LIMITS, ValueSize, ValueView, ViewFormat};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, Styled as _, Task,
    TestSupportExt as _, Window, div, px,
};

use crate::local_zone::pc_time_zone;
use crate::query_state::with_commas;

/// 값 패널의 처음 너비. 표와의 경계를 끌어 바꾸고, 바꾼 너비는 저장하지 않는다.
pub const VALUE_PANEL_WIDTH: Pixels = px(360.);
pub const VALUE_PANEL_MIN_WIDTH: Pixels = px(240.);
pub const VALUE_PANEL_MAX_WIDTH: Pixels = px(900.);

/// 줄 바꿈을 켜는 값 글자의 최대 크기(바이트). 에디터는 줄을 바꾸면 글을 넣을 때 글 전체의 줄 나눔을 셈해, 큰
/// 값은 열 때 한 프레임을 훨씬 넘게 멈춘다(release·헤드리스에서 1 MiB 한 줄 약 200 ms, 줄을 바꾸지 않으면 약
/// 40 ms). 넘으면 줄을 바꾸지 않고 옆으로 스크롤한다.
const WRAP_MAX_BYTES: usize = 64 << 10;

/// 보이는 셀이 없을 때의 안내.
pub const VALUE_HINT_TEXT: &str = "셀을 고르면 값이 보인다";

/// 값 패널의 탭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelTab {
    /// 고른 셀의 값.
    Value,
}

/// 값 패널을 열었는지와 보이는 탭. 창 전체(모든 SQL 탭)에 하나이고 저장하지 않는다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ValuePanelState {
    open: Option<PanelTab>,
}

impl Global for ValuePanelState {}

impl ValuePanelState {
    /// 열린 탭. 닫혀 있으면 `None`.
    pub fn open(cx: &App) -> Option<PanelTab> {
        cx.try_global::<Self>().and_then(|state| state.open)
    }

    /// `tab`이 열려 있으면 닫고, 아니면 `tab`으로 연다.
    pub fn toggle(tab: PanelTab, cx: &mut App) {
        let open = (Self::open(cx) != Some(tab)).then_some(tab);
        cx.set_global(Self { open });
    }
}

/// 패널에 보일 셀: 받은 행과 그 안의 번호(받은 순서의 행, 결과 열). 행은 묶음을 `Arc`로 나눠 가진 것이라 값을
/// 복사하지 않는다.
pub struct CellSource {
    pub rows: ResultRows,
    pub row: usize,
    pub col: usize,
}

/// JSON·XML 값을 어떻게 보일지. 고른 것은 다음 셀에도 이어진다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// 들여 쓴 글(정리할 수 없는 값은 원문).
    Pretty,
    /// 받은 그대로.
    Raw,
}

/// 보이는 셀.
struct ShownCell {
    /// 열 이름 · DB 타입 · 크기.
    header: SharedString,
    view: ValueView,
}

/// 값 패널. 결과 패널(SQL 탭)마다 하나이고, 처음 열 때 만든다.
pub struct ValuePanel {
    /// 패널이 있는 창. 에디터 글은 창이 있어야 바꿀 수 있는데, 실행을 시작할 때처럼 창 없이 비우는 일이 있다.
    window: AnyWindowHandle,
    /// 값 글자를 보이는 에디터. 읽기 전용으로 그려 고르기·복사·찾기만 된다.
    editor: Entity<EditorState>,
    /// 보이는 셀. 없으면 안내를 보인다.
    shown: Option<ShownCell>,
    layout: Layout,
    /// 값을 만드는 작업. 새 셀을 고르면 바꿔 버리므로 앞 셀의 늦은 결과가 남지 않는다.
    job: Option<Task<()>>,
    /// 에디터 글을 바꾸는 작업.
    fill: Option<Task<()>>,
    /// 에디터가 줄을 바꾸고 있다.
    wrapped: bool,
    /// 시험 도구: 값을 만든 뒤 테스트가 놓을 때까지 붙잡는다(작업마다 하나).
    #[cfg(test)]
    held: Option<Vec<tokio::sync::oneshot::Sender<()>>>,
}

impl ValuePanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .soft_wrap(true)
                .searchable(true)
        });
        Self {
            window: window.window_handle(),
            editor,
            shown: None,
            layout: Layout::Pretty,
            job: None,
            fill: None,
            wrapped: true,
            #[cfg(test)]
            held: None,
        }
    }

    /// 셀 하나를 보인다. 값 글자는 백그라운드에서 만들고, 그동안은 앞 값을 그대로 둔다.
    pub fn show(&mut self, source: CellSource, cx: &mut Context<Self>) {
        let Some(info) = source.rows.columns().get(source.col) else {
            self.clear(cx);
            return;
        };
        let (name, db_type) = (info.name.clone(), info.db_type.clone());
        let work = cx.background_spawn(async move {
            let CellSource { rows, row, col } = source;
            let db_type = rows.columns().get(col).map_or("", |info| &*info.db_type);
            rows.cell(row, col)
                .map(|value| ValueView::of(value, db_type, &pc_time_zone(), VIEW_LIMITS))
        });
        #[cfg(test)]
        let gate = self.held.as_mut().map(|held| {
            let (release, gate) = tokio::sync::oneshot::channel();
            held.push(release);
            gate
        });
        self.job = Some(cx.spawn(async move |panel, cx| {
            let view = work.await;
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            let shown = view.map(|view| ShownCell {
                header: header_text(&name, &db_type, &view).into(),
                view,
            });
            let _ = panel.update(cx, |panel, cx| panel.set_shown(shown, cx));
        }));
    }

    /// 안내만 보이고 에디터 글을 비운다(값 글자의 메모리를 놓는다). 만드는 중인 값도 버린다.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.job = None;
        if self.shown.is_some() {
            self.set_shown(None, cx);
        }
    }

    fn set_shown(&mut self, shown: Option<ShownCell>, cx: &mut Context<Self>) {
        self.shown = shown;
        self.refill(cx);
        cx.notify();
    }

    fn set_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        if self.layout != layout {
            self.layout = layout;
            self.refill(cx);
            cx.notify();
        }
    }

    /// 에디터 글을 보이는 값의 글자(고른 형식)로 바꾼다. 보일 글자가 없으면 비운다. 에디터는 창이 있어야 글을
    /// 바꾸므로 지금 일이 끝난 뒤 창에서 한다.
    fn refill(&mut self, cx: &mut Context<Self>) {
        let window = self.window;
        self.fill = Some(cx.spawn(async move |panel, cx| {
            let _ = cx.update_window(window, |_, window, cx| {
                panel.update(cx, |panel, cx| {
                    let (text, wrap) = match panel.shown_value() {
                        Some(value) => {
                            let text = panel.layout_text(value);
                            (text, wraps(value.format, text))
                        }
                        None => ("", true),
                    };
                    let was = panel.wrapped;
                    // 큰 글을 줄 바꿈한 채로 넣지 않도록, 끌 때는 글을 넣기 전에 끄고 켤 때는 글을 넣은 뒤에 켠다.
                    panel.editor.update(cx, |editor, cx| {
                        if !wrap && was {
                            editor.set_soft_wrap(false, window, cx);
                        }
                        editor.set_value(text, window, cx);
                        if wrap && !was {
                            editor.set_soft_wrap(true, window, cx);
                        }
                    });
                    panel.wrapped = wrap;
                })
            });
        }));
    }

    fn shown_value(&self) -> Option<&ShownValue> {
        match self.shown.as_ref().map(|shown| &shown.view) {
            Some(ValueView::Shown(value)) => Some(value),
            Some(ValueView::Null | ValueView::Empty(_)) | None => None,
        }
    }

    fn layout_text<'a>(&self, value: &'a ShownValue) -> &'a str {
        match (self.layout, &value.pretty) {
            (Layout::Pretty, Some(pretty)) => pretty,
            (Layout::Pretty | Layout::Raw, _) => &value.raw,
        }
    }

    /// 에디터의 글. 보이는 값이 없으면 `None`.
    #[cfg(test)]
    pub fn text(&self, cx: &App) -> Option<String> {
        self.shown_value()
            .map(|_| self.editor.read(cx).value().to_string())
    }

    #[cfg(test)]
    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    /// 이제부터 만드는 값을 [`Self::release_job`]까지 붙잡는다.
    #[cfg(test)]
    pub fn hold_jobs(&mut self) {
        self.held = Some(Vec::new());
    }

    /// 붙잡은 `ix`번째(0부터) 작업을 놓는다.
    #[cfg(test)]
    pub fn release_job(&mut self, ix: usize) {
        if let Some(release) = self.held.as_mut().and_then(|held| held.get_mut(ix)) {
            let (dummy, _) = tokio::sync::oneshot::channel();
            let _ = std::mem::replace(release, dummy).send(());
        }
    }
}

/// 값 글자를 줄 바꿈해 보일지. 16진 덤프는 줄 길이가 정해져 있어 바꾸지 않고, 큰 글은 열 때 멈추지 않도록
/// 바꾸지 않는다([`WRAP_MAX_BYTES`]).
fn wraps(format: ViewFormat, text: &str) -> bool {
    format != ViewFormat::Hex && text.len() <= WRAP_MAX_BYTES
}

/// 머리글: 열 이름 · DB 타입 · 크기. NULL은 크기가 없다.
fn header_text(name: &str, db_type: &str, view: &ValueView) -> String {
    let size = match view {
        ValueView::Null => None,
        ValueView::Empty(size) => Some(*size),
        ValueView::Shown(value) => Some(value.size),
    };
    match size {
        Some(size) => format!("{name} · {db_type} · {}", size_text(size)),
        None => format!("{name} · {db_type}"),
    }
}

fn size_text(size: ValueSize) -> String {
    match size {
        ValueSize::Chars(chars) => format!("{}자", with_commas(chars)),
        ValueSize::Bytes(bytes) => format!("{}바이트", with_commas(bytes)),
    }
}

/// 빈 값의 문구. NULL과 가른다.
fn empty_text(size: ValueSize) -> &'static str {
    match size {
        ValueSize::Chars(_) => "빈 문자열(길이 0)",
        ValueSize::Bytes(_) => "빈 바이트열(길이 0)",
    }
}

/// 한도를 넘어 앞부분만 보일 때의 알림.
fn truncated_text(value: &ShownValue) -> String {
    match value.size {
        ValueSize::Chars(_) => format!(
            "값이 커서 앞 {} MiB만 보인다(전체 {})",
            VIEW_LIMITS.text_bytes >> 20,
            size_text(value.size)
        ),
        ValueSize::Bytes(_) => format!(
            "값이 커서 앞 {} KiB만 16진으로 보인다(전체 {})",
            VIEW_LIMITS.bytes >> 10,
            size_text(value.size)
        ),
    }
}

/// 형식 단추의 이름.
fn format_name(format: ViewFormat) -> &'static str {
    match format {
        ViewFormat::Json => "JSON 정리",
        ViewFormat::Xml => "XML 정리",
        ViewFormat::Text | ViewFormat::Hex => "정리",
    }
}

impl Render for ValuePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let header = self.shown.as_ref().map(|shown| shown.header.clone());
        let pretty_format = self
            .shown_value()
            .filter(|value| value.pretty.is_some())
            .map(|value| value.format);
        let layout = self.layout;
        let body = match self.shown.as_ref().map(|shown| &shown.view) {
            None => Label::new(VALUE_HINT_TEXT)
                .id("value-hint")
                .text_color(muted)
                .into_any_element(),
            Some(ValueView::Null) => Label::new("NULL")
                .id("value-null")
                .text_color(muted)
                .into_any_element(),
            Some(ValueView::Empty(size)) => Label::new(empty_text(*size))
                .id("value-empty")
                .text_color(muted)
                .into_any_element(),
            Some(ValueView::Shown(value)) => v_flex()
                .size_full()
                .gap_1()
                .when(value.truncated, |this| {
                    this.child(
                        Label::new(truncated_text(value))
                            .id("value-truncated")
                            .text_color(cx.theme().warning),
                    )
                })
                .child(
                    div().flex_1().min_h_0().child(
                        Editor::new(&self.editor)
                            .readonly(true)
                            .bordered(false)
                            .h_full()
                            .aria_label("셀 값"),
                    ),
                )
                .into_any_element(),
        };
        v_flex()
            .id("value-panel")
            .size_full()
            .p_2()
            .gap_2()
            .border_l_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .when_some(header, |this, header| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .child(
                            Label::new(header)
                                .id("value-header")
                                .text_color(muted)
                                .truncate(),
                        )
                        .when_some(pretty_format, |this, format| {
                            this.child(
                                h_flex()
                                    .ml_auto()
                                    .gap_1()
                                    .child(
                                        Button::new("value-pretty")
                                            .label(format_name(format))
                                            .ghost()
                                            .xsmall()
                                            .selected(layout == Layout::Pretty)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_layout(Layout::Pretty, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("value-raw")
                                            .label("원문")
                                            .ghost()
                                            .xsmall()
                                            .selected(layout == Layout::Raw)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_layout(Layout::Raw, cx);
                                            })),
                                    ),
                            )
                        }),
                )
            })
            .child(div().flex_1().min_h_0().child(body))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{ShownValue, ValueSize, ValueView, ViewFormat};

    use super::{WRAP_MAX_BYTES, header_text, truncated_text, wraps};

    fn shown(size: ValueSize) -> ValueView {
        ValueView::Shown(ShownValue {
            raw: String::new(),
            pretty: None,
            format: ViewFormat::Text,
            size,
            truncated: true,
        })
    }

    #[test]
    fn header_has_name_type_and_size() {
        assert_eq!(
            header_text("memo", "text", &shown(ValueSize::Chars(12_345))),
            "memo · text · 12,345자"
        );
        assert_eq!(
            header_text("avatar", "bytea", &ValueView::Empty(ValueSize::Bytes(0))),
            "avatar · bytea · 0바이트"
        );
        assert_eq!(header_text("id", "int8", &ValueView::Null), "id · int8");
    }

    #[test]
    fn only_small_text_wraps() {
        let small = "a".repeat(WRAP_MAX_BYTES);
        let big = "a".repeat(WRAP_MAX_BYTES + 1);
        assert!(wraps(ViewFormat::Text, &small));
        assert!(wraps(ViewFormat::Json, &small));
        assert!(!wraps(ViewFormat::Text, &big));
        assert!(!wraps(ViewFormat::Xml, &big));
        assert!(!wraps(ViewFormat::Hex, "00000000  00 |.|"));
    }

    #[test]
    fn truncated_notice_tells_limit_and_size() {
        let ValueView::Shown(text) = shown(ValueSize::Chars(2_000_000)) else {
            unreachable!()
        };
        assert_eq!(
            truncated_text(&text),
            "값이 커서 앞 1 MiB만 보인다(전체 2,000,000자)"
        );
        let ValueView::Shown(bytes) = shown(ValueSize::Bytes(100_000)) else {
            unreachable!()
        };
        assert_eq!(
            truncated_text(&bytes),
            "값이 커서 앞 64 KiB만 16진으로 보인다(전체 100,000바이트)"
        );
    }
}
