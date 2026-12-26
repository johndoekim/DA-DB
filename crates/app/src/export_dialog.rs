//! 내보내기 창(#83): 형식과 형식별 선택지, 범위를 고른 뒤 `저장 위치 고르기…`로 OS 저장 창을 띄운다.
//!
//! 고른 형식, 구분자, 인코딩은 앱 설정에 남아 모든 SQL 탭과 다음 실행의 처음 값이 된다(#123). 범위는 기억하지
//! 않는다(무거운 문장을 모르고 다시 실행하지 않게 늘 `지금 결과`로 연다). SQL `INSERT`의 테이블 이름은 결과를 낸
//! 문장이 관계 하나를 읽으면 그 이름을, 아니면 그 결과 패널에서 지난번에 넣은 이름을 처음 값으로 둔다.
//!
//! Enter는 아무것도 하지 않는다. 테이블 이름 칸에서 한글 조합을 확정하는 Enter로 저장 창이 뜨지 않게 한다.

use std::rc::Rc;

use dadb_config::ExportSettings;
use dadb_core::{CsvSeparator, SqlDialect, plural, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Window, div, px,
};

use crate::dialog_style::open_dialog;
use crate::export::{CsvEncoding, ExportFormat, ExportSpec, separator_label};
use crate::single_line::single_line_input;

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
    pub scope: ExportScope,
}

/// 무엇을 내보낼지(#83 23-15).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportScope {
    /// 지금 결과. 보이는 열 순서와 거르기대로 쓰고, 더 받을 행이 남은 결과는 받은 행에 이어 남은 행을 받아 쓴다.
    #[default]
    Result,
    /// 마지막 문장을 다시 실행해 모든 행을 표에 받지 않고 파일로 쓴다.
    Rerun,
}

impl ExportScope {
    /// 고르는 상자의 순서.
    pub const ALL: [Self; 2] = [Self::Result, Self::Rerun];

    /// 고르는 상자의 이름.
    pub fn label(self) -> &'static str {
        match self {
            Self::Result => tr!("지금 결과", "Current result"),
            Self::Rerun => tr!("다시 실행해 모든 행", "Run again for all rows"),
        }
    }

    /// 고른 범위의 설명.
    fn help(self) -> &'static str {
        match self {
            Self::Result => tr!(
                "보이는 열 순서와 필터대로 씁니다. 받을 행이 남았으면 이어 받아 씁니다",
                "Uses the column order and filters shown. Rows not fetched yet are fetched and \
                 written too"
            ),
            Self::Rerun => {
                tr!(
                    "문장을 다시 실행해 표에 받지 않고 모든 행을 파일에 씁니다. 필터는 적용하지만 \
                     표의 정렬은 반영하지 않습니다",
                    "Runs the statement again and writes every row to the file without loading it \
                     into the grid. Filters apply, but the sort order of the grid does not"
                )
            }
        }
    }
}

/// 다시 실행해 내보낼 수 있는지. 마지막 문장의 결과이고 그 문장이 읽기일 때만 할 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RerunChoice {
    Unavailable,
    Available,
}

impl ExportChoice {
    /// 앱 설정에 남은 것과 지난번 테이블 이름으로 만든 창의 처음 값.
    pub fn remembered(settings: ExportSettings, table: String) -> Self {
        let ExportSettings {
            format,
            separator,
            encoding,
        } = settings;
        Self {
            format,
            separator,
            encoding,
            table,
            scope: ExportScope::Result,
        }
    }

    /// 앱 설정에 남길 것.
    pub fn settings(&self) -> ExportSettings {
        ExportSettings {
            format: self.format,
            separator: self.separator,
            encoding: self.encoding,
        }
    }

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
    /// 범위 선택 상자. 다시 실행할 수 없으면 없다.
    scope: Option<Entity<LabelSelect>>,
    /// 고른 형식, 구분자, 인코딩, 범위. 테이블 이름은 칸의 글자를 읽는다.
    chosen: ExportChoice,
    /// 결과를 낸 연결의 방언. 모르면(결과를 낸 실행이 없다) SQL `INSERT`로 쓸 수 없다.
    dialect: Option<SqlDialect>,
    /// 표에서 숨긴 열 수(#166). 파일에 쓰지 않으므로 알린다.
    hidden_columns: usize,
    _subscriptions: Vec<Subscription>,
}

impl ExportForm {
    /// `remembered`를 처음 값으로 창을 만든다. `relation`이 있으면 테이블 이름 칸의 처음 값이다. 범위는 늘
    /// `지금 결과`로 연다.
    pub fn new(
        remembered: &ExportChoice,
        relation: Option<&str>,
        dialect: Option<SqlDialect>,
        rerun: RerunChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (format, on_format) = choice_select(
            &ExportFormat::ALL,
            Some(remembered.format),
            ExportFormat::label,
            |chosen, format| chosen.format = format,
            window,
            cx,
        );
        let (separator, on_separator) = choice_select(
            &CsvSeparator::ALL,
            Some(remembered.separator),
            separator_label,
            |chosen, separator| chosen.separator = separator,
            window,
            cx,
        );
        let (encoding, on_encoding) = choice_select(
            &CsvEncoding::ALL,
            Some(remembered.encoding),
            CsvEncoding::label,
            |chosen, encoding| chosen.encoding = encoding,
            window,
            cx,
        );
        let mut subscriptions = vec![on_format, on_separator, on_encoding];
        let scope = (rerun == RerunChoice::Available).then(|| {
            let (scope, on_scope) = choice_select(
                &ExportScope::ALL,
                Some(ExportScope::Result),
                ExportScope::label,
                |chosen, scope| chosen.scope = scope,
                window,
                cx,
            );
            subscriptions.push(on_scope);
            scope
        });
        let table_text = relation.unwrap_or(&remembered.table).to_owned();
        let table = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("테이블 이름", "Table name"))
                .default_value(table_text)
        });
        // 테이블 이름이 비면 저장 단추를 막는다.
        subscriptions.push(
            cx.subscribe_in(&table, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        Self {
            format,
            separator,
            encoding,
            table,
            scope,
            chosen: ExportChoice {
                table: String::new(),
                scope: ExportScope::Result,
                ..remembered.clone()
            },
            dialect,
            hidden_columns: 0,
            _subscriptions: subscriptions,
        }
    }

    /// 표에서 숨긴 열 수(#166). 있으면 파일에서 빠진다고 알린다.
    pub fn hidden_columns(mut self, count: usize) -> Self {
        self.hidden_columns = count;
        self
    }

    fn hidden_text(&self) -> Option<String> {
        let count = self.hidden_columns;
        let columns_en = plural(count, "column is", "columns are");
        (count > 0).then(|| {
            tr_format!(
                "숨긴 열 {count}개는 내보내지 않습니다",
                "{count} hidden {columns_en} not exported"
            )
        })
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

    /// 범위 칸에서 `scope`를 고른 것처럼 한다. 범위 칸이 없으면 아무것도 하지 않는다.
    #[cfg(test)]
    pub fn choose_scope(
        &mut self,
        scope: ExportScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(select) = &self.scope else {
            return;
        };
        let index = ExportScope::ALL.iter().position(|item| *item == scope);
        confirm(select, index, scope.label(), window, cx);
    }

    /// 범위 칸이 있는지.
    #[cfg(test)]
    pub fn has_scope(&self) -> bool {
        self.scope.is_some()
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
            (ExportFormat::Csv, _) => tr!(
                "첫 줄은 열 이름입니다",
                "The first line has the column names"
            )
            .into(),
            (ExportFormat::Json, _) => tr!(
                "행 하나가 객체 하나인 배열입니다(UTF-8)",
                "An array with one object per row (UTF-8)"
            )
            .into(),
            (ExportFormat::Sql, Some(dialect)) => tr_format!(
                "행마다 INSERT 한 문장씩 씁니다. 값과 열 이름은 {} 문법으로 쓰고 테이블 이름은 \
                 입력한 그대로 씁니다",
                "Writes one INSERT statement per row. Values and column names use {} syntax, and \
                 the table name is written as you enter it",
                dialect.label()
            )
            .into(),
            (ExportFormat::Sql, None) => tr!(
                "어느 연결의 결과인지 알 수 없어 SQL INSERT로 쓸 수 없습니다",
                "SQL INSERT is not available because the connection of this result is unknown"
            )
            .into(),
            (ExportFormat::Xlsx, _) => tr!(
                "첫 행은 열 이름입니다. 1,048,576행이 넘으면 다음 시트에 이어 씁니다",
                "The first row has the column names. Beyond 1,048,576 rows, the data \
                     continues on the next sheet"
            )
            .into(),
        }
    }
}

/// `items`를 이름표(`label`)로 고르는 상자와, 고르면 `set`으로 고른 것에 넣는 구독. `selected`가 처음 고른 것이다.
fn choice_select<T: Copy + PartialEq + 'static>(
    items: &'static [T],
    selected: Option<T>,
    label: fn(T) -> &'static str,
    set: fn(&mut ExportChoice, T),
    window: &mut Window,
    cx: &mut Context<ExportForm>,
) -> (Entity<LabelSelect>, Subscription) {
    let labels: Vec<&'static str> = items.iter().map(|item| label(*item)).collect();
    let index = selected.and_then(|selected| items.iter().position(|item| *item == selected));
    let select = cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(labels),
            index.map(IndexPath::new),
            window,
            cx,
        )
    });
    let subscription = cx.subscribe_in(
        &select,
        window,
        move |form, _, event: &LabelSelectEvent, _, cx| {
            if let SelectEvent::Confirm(Some(chosen)) = event
                && let Some(item) = items.iter().copied().find(|item| label(*item) == *chosen)
            {
                set(&mut form.chosen, item);
                cx.notify();
            }
        },
    );
    (select, subscription)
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
        let form = v_flex().gap_2().child(select_row(
            tr!("형식", "Format"),
            "export-format",
            &self.format,
        ));
        let form = match self.chosen.format {
            ExportFormat::Csv => form
                .child(select_row(
                    tr!("구분자", "Delimiter"),
                    "export-separator",
                    &self.separator,
                ))
                .child(select_row(
                    tr!("인코딩", "Encoding"),
                    "export-encoding",
                    &self.encoding,
                )),
            ExportFormat::Sql => form.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(LABEL_WIDTH)
                            .flex_none()
                            .child(tr!("테이블", "Table")),
                    )
                    .child(div().id("export-table").flex_1().child(
                        single_line_input(&self.table).aria_label(tr!("테이블 이름", "Table name")),
                    )),
            ),
            ExportFormat::Json | ExportFormat::Xlsx => form,
        };
        let form = form
            .child(
                Label::new(self.help())
                    .id("export-help")
                    .text_xs()
                    .text_color(muted),
            )
            .children(self.hidden_text().map(|text| {
                Label::new(text)
                    .id("export-hidden-columns")
                    .text_xs()
                    .text_color(muted)
            }));
        match &self.scope {
            Some(scope) => form
                .child(select_row(tr!("범위", "Rows"), "export-scope", scope))
                .child(
                    Label::new(self.chosen.scope.help())
                        .id("export-scope-help")
                        .text_xs()
                        .text_color(muted),
                ),
            None => form,
        }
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
    open_dialog(window, cx, move |dialog, _, cx| {
        let form = content.clone();
        let can_save = form.read(cx).can_save(cx);
        let on_choose = Rc::clone(&on_choose);
        dialog
            .title(tr!("내보내기", "Export"))
            .w(px(460.))
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("export-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("export-save")
                            .primary()
                            .label(tr!("저장 위치 고르기…", "Choose location…"))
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
