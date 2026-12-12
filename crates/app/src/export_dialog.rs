//! 내보내기 창(#83): 형식과 형식별 선택지를 고른 뒤 `저장 위치 고르기…`로 OS 저장 창을 띄운다.
//!
//! 고른 것([`ExportChoice`])은 결과 패널이 앱을 끌 때까지 기억해 다음에 창을 열 때 처음 값으로 쓴다. SQL `INSERT`의
//! 테이블 이름은 결과를 낸 문장이 관계 하나를 읽으면 그 이름을, 아니면 지난번에 넣은 이름을 처음 값으로 둔다.
//!
//! Enter는 아무것도 하지 않는다. 테이블 이름 칸에서 한글 조합을 확정하는 Enter로 저장 창이 뜨지 않게 한다.

use std::rc::Rc;

use dadb_core::{CsvSeparator, SqlDialect};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Window, div, px,
};

use crate::export::{CsvEncoding, ExportFormat, ExportSpec, separator_label};

/// 이름표 칸의 폭.
const LABEL_WIDTH: Pixels = px(88.);

type LabelSelect = SelectState<SearchableVec<&'static str>>;
type LabelSelectEvent = SelectEvent<SearchableVec<&'static str>>;

/// 내보내기 창에서 고른 것.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExportChoice {
    pub format: ExportFormat,
    pub separator: CsvSeparator,
    pub encoding: CsvEncoding,
    /// SQL `INSERT`의 테이블 이름. 앞뒤 공백은 뗀 글자다.
    pub table: String,
}

impl ExportChoice {
    /// 쓸 것. SQL `INSERT`는 방언을 모르거나 테이블 이름이 비었으면 `None`이다.
    pub fn spec(&self, dialect: Option<SqlDialect>) -> Option<ExportSpec> {
        Some(match self.format {
            ExportFormat::Csv => ExportSpec::Csv {
                separator: self.separator,
                encoding: self.encoding,
            },
            ExportFormat::Json => ExportSpec::Json,
            ExportFormat::Sql => {
                let dialect = dialect?;
                if self.table.is_empty() {
                    return None;
                }
                ExportSpec::Sql {
                    table: self.table.clone(),
                    dialect,
                }
            }
            ExportFormat::Xlsx => ExportSpec::Xlsx,
        })
    }
}

/// 내보내기 창의 내용.
pub struct ExportForm {
    format: Entity<LabelSelect>,
    separator: Entity<LabelSelect>,
    encoding: Entity<LabelSelect>,
    table: Entity<InputState>,
    /// 고른 형식, 구분자, 인코딩. 테이블 이름은 칸의 글자를 읽는다.
    chosen: ExportChoice,
    /// 결과를 낸 연결의 방언. 모르면(결과를 낸 실행이 없다) SQL `INSERT`로 쓸 수 없다.
    dialect: Option<SqlDialect>,
    _subscriptions: Vec<Subscription>,
}

impl ExportForm {
    /// `remembered`를 처음 값으로 창을 만든다. `relation`이 있으면 테이블 이름 칸의 처음 값이다.
    pub fn new(
        remembered: &ExportChoice,
        relation: Option<&str>,
        dialect: Option<SqlDialect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let format = label_select(
            &ExportFormat::ALL.map(ExportFormat::label),
            ExportFormat::ALL
                .iter()
                .position(|format| *format == remembered.format),
            window,
            cx,
        );
        let separator = label_select(
            &CsvSeparator::ALL.map(separator_label),
            CsvSeparator::ALL
                .iter()
                .position(|separator| *separator == remembered.separator),
            window,
            cx,
        );
        let encoding = label_select(
            &CsvEncoding::ALL.map(CsvEncoding::label),
            CsvEncoding::ALL
                .iter()
                .position(|encoding| *encoding == remembered.encoding),
            window,
            cx,
        );
        let table_text = relation.unwrap_or(&remembered.table).to_owned();
        let table = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("테이블 이름")
                .default_value(table_text)
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &format,
                window,
                |form, _, event: &LabelSelectEvent, _, cx| {
                    if let SelectEvent::Confirm(Some(label)) = event
                        && let Some(format) = ExportFormat::ALL
                            .into_iter()
                            .find(|format| format.label() == *label)
                    {
                        form.chosen.format = format;
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &separator,
                window,
                |form, _, event: &LabelSelectEvent, _, cx| {
                    if let SelectEvent::Confirm(Some(label)) = event
                        && let Some(separator) = CsvSeparator::ALL
                            .into_iter()
                            .find(|separator| separator_label(*separator) == *label)
                    {
                        form.chosen.separator = separator;
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &encoding,
                window,
                |form, _, event: &LabelSelectEvent, _, cx| {
                    if let SelectEvent::Confirm(Some(label)) = event
                        && let Some(encoding) = CsvEncoding::ALL
                            .into_iter()
                            .find(|encoding| encoding.label() == *label)
                    {
                        form.chosen.encoding = encoding;
                        cx.notify();
                    }
                },
            ),
            // 테이블 이름이 비면 저장 단추를 막는다.
            cx.subscribe_in(&table, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            format,
            separator,
            encoding,
            table,
            chosen: ExportChoice {
                table: String::new(),
                ..remembered.clone()
            },
            dialect,
            _subscriptions: subscriptions,
        }
    }

    /// 고른 것. 테이블 이름은 칸의 글자에서 앞뒤 공백을 뗀 것이다.
    pub fn choice(&self, cx: &App) -> ExportChoice {
        ExportChoice {
            table: self.table.read(cx).value().trim().to_owned(),
            ..self.chosen.clone()
        }
    }

    /// `저장 위치 고르기…`를 누를 수 있는지.
    pub fn can_save(&self, cx: &App) -> bool {
        self.choice(cx).spec(self.dialect).is_some()
    }

    /// 형식 칸에서 `format`을 고른 것처럼 한다. 고를 때처럼 `Confirm`을 보내므로 창은 실제와 같은 구독으로 받는다.
    #[cfg(test)]
    pub fn choose_format(
        &mut self,
        format: ExportFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = ExportFormat::ALL.iter().position(|item| *item == format);
        confirm(&self.format, index, format.label(), window, cx);
    }

    /// 구분자 칸에서 `separator`를 고른 것처럼 한다.
    #[cfg(test)]
    pub fn choose_separator(
        &mut self,
        separator: CsvSeparator,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = CsvSeparator::ALL.iter().position(|item| *item == separator);
        confirm(
            &self.separator,
            index,
            separator_label(separator),
            window,
            cx,
        );
    }

    /// 인코딩 칸에서 `encoding`을 고른 것처럼 한다.
    #[cfg(test)]
    pub fn choose_encoding(
        &mut self,
        encoding: CsvEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = CsvEncoding::ALL.iter().position(|item| *item == encoding);
        confirm(&self.encoding, index, encoding.label(), window, cx);
    }

    /// 테이블 이름 칸의 글자를 `text`로 바꾼다.
    #[cfg(test)]
    pub fn set_table(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = SharedString::from(text.to_owned());
        self.table
            .update(cx, |state, cx| state.set_value(text, window, cx));
    }

    /// 테이블 이름 칸의 글자.
    #[cfg(test)]
    pub fn table_text(&self, cx: &App) -> String {
        self.table.read(cx).value().to_string()
    }

    /// 형식에 따른 설명 한 줄.
    fn help(&self) -> SharedString {
        match (self.chosen.format, self.dialect) {
            (ExportFormat::Csv, _) => "첫 줄은 열 이름이다".into(),
            (ExportFormat::Json, _) => "행마다 객체 하나인 배열이다(UTF-8)".into(),
            (ExportFormat::Sql, Some(dialect)) => format!(
                "행마다 INSERT 한 문장이다. 값과 열 이름은 {} 문법으로 쓰고, 테이블 이름은 넣은 그대로 쓴다",
                dialect.label()
            )
            .into(),
            (ExportFormat::Sql, None) => "결과를 낸 연결을 알 수 없어 SQL INSERT로 쓸 수 없다".into(),
            (ExportFormat::Xlsx, _) => {
                "첫 행은 열 이름이다. 1,048,576행이 넘으면 다음 시트에 이어 쓴다".into()
            }
        }
    }
}

/// `labels`를 고르는 상자. `selected`가 처음 고른 자리다.
fn label_select(
    labels: &[&'static str],
    selected: Option<usize>,
    window: &mut Window,
    cx: &mut Context<ExportForm>,
) -> Entity<LabelSelect> {
    cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(labels.to_vec()),
            selected.map(IndexPath::new),
            window,
            cx,
        )
    })
}

/// 선택 상자에서 `index` 자리(`label`)를 고른 것처럼 한다.
#[cfg(test)]
fn confirm(
    select: &Entity<LabelSelect>,
    index: Option<usize>,
    label: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    select.update(cx, |select, cx| {
        select.set_selected_index(index.map(IndexPath::new), window, cx);
        cx.emit(SelectEvent::Confirm(Some(label)));
    });
}

/// 이름표와 선택 상자 한 줄.
fn select_row(
    label: &'static str,
    id: &'static str,
    select: &Entity<LabelSelect>,
) -> impl IntoElement {
    h_flex()
        .gap_2()
        .items_center()
        .child(div().w(LABEL_WIDTH).flex_none().child(label))
        .child(
            div()
                .flex_1()
                .child(Select::new(select).id(id).accessibility_label(label)),
        )
}

impl Render for ExportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let form = v_flex()
            .gap_2()
            .child(select_row("형식", "export-format", &self.format));
        let form = match self.chosen.format {
            ExportFormat::Csv => form
                .child(select_row("구분자", "export-separator", &self.separator))
                .child(select_row("인코딩", "export-encoding", &self.encoding)),
            ExportFormat::Sql => form.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(LABEL_WIDTH).flex_none().child("테이블"))
                    .child(
                        div()
                            .id("export-table")
                            .flex_1()
                            .child(Input::new(&self.table).aria_label("테이블")),
                    ),
            ),
            ExportFormat::Json | ExportFormat::Xlsx => form,
        };
        form.child(Label::new(self.help()).id("export-help").text_color(muted))
    }
}

/// `저장 위치 고르기…`를 눌렀다: 고른 것.
pub type OnChoose = Rc<dyn Fn(ExportChoice, &mut Window, &mut App)>;

/// 내보내기 창을 연다. `저장 위치 고르기…`를 누르면 창을 닫고 `on_choose`에 고른 것을 넘긴다. [취소]와 Esc는
/// 아무것도 하지 않는다.
pub fn open_export_dialog(
    window: &mut Window,
    cx: &mut App,
    form: &Entity<ExportForm>,
    on_choose: OnChoose,
) {
    let content = form.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let form = content.clone();
        let can_save = form.read(cx).can_save(cx);
        let on_choose = Rc::clone(&on_choose);
        dialog
            .title("내보내기")
            .w(px(460.))
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("export-cancel")
                            .label("취소")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("export-save")
                            .primary()
                            .label("저장 위치 고르기…")
                            .disabled(!can_save)
                            .on_click(move |_, window, cx| {
                                let choice = form.read(cx).choice(cx);
                                window.close_dialog(cx);
                                on_choose(choice, window, cx);
                            }),
                    ),
            )
            .on_ok(|_, _, _| false)
    });
}
