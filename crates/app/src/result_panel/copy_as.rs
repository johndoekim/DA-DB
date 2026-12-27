//! 고른 셀과 행을 다른 형식으로 복사한다(#164): JSON, Markdown 표, `IN` 목록, SQL 문장. 글은 백그라운드에서 만들어 클립보드에
//! 넣는다. 실행하지 않는다.
//!
//! `UPDATE`·`DELETE`·`SELECT`는 행을 가리킬 키가 있어야 한다. 셀 편집(#71)이 이미 알아 둔 것이 있으면 쓰고, 없으면 트리 연결에
//! 묻는다. 답은 이 복사에만 쓰고 셀 편집을 열지 않는다. 읽기 전용 연결에서도 만들 수 있기 때문이다.

use std::sync::Arc;

use dadb_core::{
    ColumnInfo, EditSqlError, EditTarget, NotEditable, SqlDialect, Text, UtcOffsetSource, Value,
    in_list, plural, tr, tr_format, write_markdown_cell, write_markdown_text,
};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::TableSelection;
use gpui_kit::{App, ClipboardItem, Context, WeakEntity, Window};

use super::cell_block::CellBlock;
use super::{EditAccess, ResultPanel, ResultTableDelegate, ShownTab, is_numeric};
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::cell_edit::EditColumns;
use crate::export::{ExportSpec, text_of};
use crate::inquiry::{Answer, Inquiry};
use crate::local_zone::pc_time_zone;
use crate::query_state::{COPYING_TEXT, NOTHING_TO_COPY_TEXT, with_commas};

/// 우클릭 메뉴의 하위 메뉴 이름.
pub const COPY_AS_LABEL: Text = Text::new("다른 형식으로 복사", "Copy as");

/// 고른 것에 받은 행이 없다.
pub const NO_ROWS_TO_COPY_TEXT: Text = Text::new(
    "복사할 행이 없습니다. 저장하지 않은 새 행은 넣지 않습니다",
    "There are no rows to copy. Unsaved new rows are not included",
);

const NO_STATEMENT_TEXT: Text = Text::new(
    "결과를 낸 문장을 알 수 없습니다",
    "The statement for this result is unknown",
);
pub const KEY_NOT_CONNECTED_TEXT: Text = Text::new("연결되어 있지 않습니다", "Not connected");
/// 트리 연결이 없거나 답을 기다리던 중 사라졌다.
pub const KEY_NO_CATALOG_TEXT: Text =
    Text::new("트리 연결이 없습니다", "There is no tree connection");

/// 결과를 낸 문장이 테이블 하나만 읽지 않으면 `INSERT`에 쓰는 테이블 이름. 붙인 뒤 고친다.
const TABLE_PLACEHOLDER: &str = "table_name";

/// 복사할 행의 키를 물어 달라고 했다. 화면이 물을 곳을 정해 준다([`ResultPanel::copy_key_access`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyKeyNeeded;

/// 복사할 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CopyForm {
    Json,
    Markdown,
    InList,
    Insert,
    Update,
    Delete,
    Select,
}

impl CopyForm {
    /// 메뉴 항목의 이름.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Markdown => tr!("Markdown 표", "Markdown table"),
            Self::InList => tr!("IN 목록", "IN list"),
            Self::Insert => tr!("INSERT 문", "INSERT statements"),
            Self::Update => tr!("UPDATE 문", "UPDATE statements"),
            Self::Delete => tr!("DELETE 문", "DELETE statements"),
            Self::Select => tr!("SELECT 문", "SELECT statement"),
        }
    }

    /// 알림에서 `복사했습니다` 앞에 오는 말.
    fn phrase(self) -> &'static str {
        match self {
            Self::Json => tr!("JSON으로", "JSON"),
            Self::Markdown => tr!("Markdown 표로", "a Markdown table"),
            Self::InList => tr!("IN 목록으로", "an IN list"),
            Self::Insert => tr!("INSERT 문으로", "INSERT statements"),
            Self::Update => tr!("UPDATE 문으로", "UPDATE statements"),
            Self::Delete => tr!("DELETE 문으로", "DELETE statements"),
            Self::Select => tr!("SELECT 문으로", "a SELECT statement"),
        }
    }

    /// 행을 가리킬 키가 있어야 만들 수 있다.
    fn needs_key(self) -> bool {
        match self {
            Self::Update | Self::Delete | Self::Select => true,
            Self::Json | Self::Markdown | Self::InList | Self::Insert => false,
        }
    }

    fn copied_text(self, rows: usize) -> String {
        let (phrase, rows_en) = (self.phrase(), plural(rows, "row", "rows"));
        let rows = with_commas(rows);
        tr_format!(
            "{phrase} 복사했습니다({rows}행)",
            "Copied {rows} {rows_en} as {phrase}"
        )
    }

    fn failed_text(self, reason: &str) -> String {
        let phrase = self.phrase();
        tr_format!(
            "{phrase} 복사하지 못했습니다: {reason}",
            "Could not copy as {phrase}: {reason}"
        )
    }
}

/// 키를 묻는 중인 복사.
#[derive(Default)]
pub(super) enum KeyCopy {
    #[default]
    None,
    /// 물을 곳을 기다린다.
    Asking(Box<CopyAs>),
    /// 트리 연결에 물었다.
    Waiting { job: Box<CopyAs>, inquiry: Inquiry },
}

/// 버려질 때 묻던 것을 거둔다.
pub(super) fn withdraw_on_release(cx: &mut Context<ResultPanel>) {
    cx.on_release(|panel, cx| {
        if let KeyCopy::Waiting { inquiry, .. } = std::mem::take(&mut panel.key_copy) {
            inquiry.withdraw(cx);
        }
    })
    .detach();
}

/// 다른 형식으로 복사 하나. 받은 행은 `Arc`로 나눠 가진다. 결과가 바뀌어도 누른 때의 것을 복사한다.
pub(super) struct CopyAs {
    form: CopyForm,
    cells: CellBlock,
    /// 결과의 열.
    columns: Arc<[ColumnInfo]>,
    /// 결과 열 번호 전부(보이는 순서).
    all: Vec<usize>,
    /// SQL의 방언. 결과를 낸 문장을 모르면 없다.
    dialect: Option<SqlDialect>,
    /// `INSERT`에 쓸 테이블 이름.
    table: String,
    /// 결과를 낸 문장. 키를 물을 때 쓴다.
    statement: Option<Arc<str>>,
    /// 행을 가리킬 키.
    key: Option<EditTarget>,
}

/// 만든 글과 알림.
struct Made {
    text: String,
    notice: String,
}

impl CopyAs {
    /// 글을 만든다. 실패하면 화면에 보일 글이다. 행이 많으면 오래 걸려 백그라운드에서 부른다.
    fn make(&self) -> Result<Made, String> {
        let zone = pc_time_zone();
        let zone: &dyn UtcOffsetSource = &zone;
        let rows = self.cells.shown_rows().len();
        if rows == 0 {
            return Err(NO_ROWS_TO_COPY_TEXT.get().to_owned());
        }
        let mut text = match self.form {
            CopyForm::Json => self.written(&ExportSpec::Json, zone)?,
            CopyForm::Markdown => self.markdown(zone),
            CopyForm::InList => return self.list(zone),
            CopyForm::Insert => {
                let spec = ExportSpec::Sql {
                    table: self.table.clone(),
                    dialect: self.dialect()?,
                };
                self.written(&spec, zone)?
            }
            CopyForm::Update | CopyForm::Delete | CopyForm::Select => self
                .by_key(self.dialect()?, zone)
                .map_err(|error| self.form.failed_text(&error.to_string()))?,
        };
        // 붙인 자리의 글과 이어지게 끝의 줄 끝은 뺀다. 다른 복사와 같다.
        if text.ends_with('\n') {
            text.pop();
        }
        Ok(Made {
            text,
            notice: self.form.copied_text(rows),
        })
    }

    fn dialect(&self) -> Result<SqlDialect, String> {
        self.dialect
            .ok_or_else(|| self.form.failed_text(NO_STATEMENT_TEXT.get()))
    }

    /// 내보내기와 같은 글(JSON, `INSERT`).
    fn written(&self, spec: &ExportSpec, zone: &dyn UtcOffsetSource) -> Result<String, String> {
        let rows = self
            .cells
            .shown_rows()
            .map(|row| move |col| self.cells.value(row, col));
        text_of(spec, &self.columns, self.cells.cols(), rows, zone)
            .map_err(|error| self.form.failed_text(&error.to_string()))
    }

    /// 머리글이 있는 Markdown 표. 숫자 열은 오른쪽에 맞춘다.
    fn markdown(&self, zone: &dyn UtcOffsetSource) -> String {
        let columns = || {
            self.cells
                .cols()
                .iter()
                .filter_map(|&col| self.columns.get(col))
        };
        let mut out = String::from("|");
        for column in columns() {
            out.push(' ');
            write_markdown_text(&mut out, &column.name);
            out.push_str(" |");
        }
        out.push_str("\n|");
        for column in columns() {
            out.push_str(if is_numeric(column.kind) {
                " ---: |"
            } else {
                " --- |"
            });
        }
        for row in self.cells.shown_rows() {
            out.push_str("\n|");
            for value in self.cells.row(row) {
                out.push(' ');
                write_markdown_cell(&mut out, value.unwrap_or(&Value::Null), zone);
                out.push_str(" |");
            }
        }
        out
    }

    /// 고른 열의 `IN` 목록.
    fn list(&self, zone: &dyn UtcOffsetSource) -> Result<Made, String> {
        let values = self
            .cells
            .shown_rows()
            .flat_map(|row| self.cells.row(row))
            .flatten();
        let list = in_list(values, self.dialect()?, zone);
        if list.values == 0 {
            return Err(self
                .form
                .failed_text(tr!("NULL만 있습니다", "There are only NULLs")));
        }
        let values_en = plural(list.values, "value", "values");
        let values = with_commas(list.values);
        let notice = if list.nulls == 0 {
            tr_format!(
                "IN 목록으로 복사했습니다(값 {values}개)",
                "Copied {values} {values_en} as an IN list"
            )
        } else {
            let nulls_en = plural(list.nulls, "NULL", "NULLs");
            let nulls = with_commas(list.nulls);
            tr_format!(
                "IN 목록으로 복사했습니다(값 {values}개, NULL {nulls}개는 제외)",
                "Copied {values} {values_en} as an IN list ({nulls} {nulls_en} left out)"
            )
        };
        Ok(Made {
            text: list.text,
            notice,
        })
    }

    /// 행을 키로 가리키는 문장들. `UPDATE`와 `DELETE`는 행마다 한 문장, `SELECT`는 모두 한 문장이다.
    fn by_key(
        &self,
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> Result<String, EditSqlError> {
        let Some(key) = &self.key else {
            return Err(EditSqlError::NoRows);
        };
        let rows = || {
            self.cells
                .shown_rows()
                .filter_map(|row| Some((row, self.cells.received_row(row)?)))
        };
        let mut out = String::new();
        match self.form {
            CopyForm::Update => {
                let set = self.set_columns(key, dialect);
                for (row, received) in rows() {
                    // 고친 셀은 키여도 넣는다. 저장할 때 보내는 문장과 같다.
                    let changes: Vec<(usize, &Value)> = set
                        .iter()
                        .filter(|&&col| key.settable(col) || self.cells.is_edited(row, col))
                        .filter_map(|&col| Some((col, self.cells.value(row, col)?)))
                        .collect();
                    out.push_str(&key.update_sql(received, &changes, dialect, zone)?);
                    out.push_str(";\n");
                }
            }
            CopyForm::Delete => {
                for (_, received) in rows() {
                    out.push_str(&key.delete_sql(received, dialect, zone)?);
                    out.push_str(";\n");
                }
            }
            CopyForm::Json
            | CopyForm::Markdown
            | CopyForm::InList
            | CopyForm::Insert
            | CopyForm::Select => {
                out = key.select_rows_sql(rows().map(|(_, row)| row), dialect, zone)?;
                out.push(';');
            }
        }
        Ok(out)
    }

    /// `SET`에 넣을 수 있는 열(보이는 순서). 고른 열에 바꿀 수 있는 열이 없으면(키만 골랐다) 결과의 모든 열에서 고른다.
    fn set_columns(&self, key: &EditTarget, dialect: SqlDialect) -> Vec<usize> {
        let columns = EditColumns::new(key, dialect);
        let of = |cols: &[usize]| {
            let mut found = Vec::new();
            for col in cols.iter().filter_map(|&col| columns.canonical(col)) {
                if !found.contains(&col) {
                    found.push(col);
                }
            }
            found
        };
        let chosen = of(self.cells.cols());
        if chosen.iter().any(|&col| key.settable(col)) {
            chosen
        } else {
            of(&self.all)
        }
    }
}

impl ResultTableDelegate {
    /// 고른 칸(보이는 행과 열). 고른 것이 없으면 `None`이다. 보이지 않는 열을 골랐을 수 있다.
    fn chosen(
        &self,
        selection: TableSelection,
    ) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
        Some(match selection {
            TableSelection::Cell(..) if let Some(range) = self.range.range() => {
                (range.rows(), range.cols())
            }
            TableSelection::Cell(row, col) => (row..row + 1, col..col + 1),
            TableSelection::Row(row) => (row..row + 1, 0..self.layout.shown().len()),
            TableSelection::Column(col) => (0..self.visible_rows(), col..col + 1),
            TableSelection::None => return None,
        })
    }
}

impl ResultPanel {
    /// 고른 것을 복사할 수 있는 형식. 고른 것이 없으면 비어 있다.
    ///
    /// SQL은 결과를 낸 문장의 방언을 알 때, 키가 필요한 문장은 그 연결에 키를 물을 수 있을 때만 있다. 고정한 결과는 다른
    /// 연결에서 받은 것일 수 있다.
    pub(super) fn copy_forms(&self, cx: &App) -> Vec<CopyForm> {
        let table = self.shown_table().read(cx);
        let delegate = table.delegate();
        let Some((_, cols)) = delegate.chosen(table.selection()) else {
            return Vec::new();
        };
        let mut forms = vec![CopyForm::Json, CopyForm::Markdown];
        if self.shown_source().is_none() {
            return forms;
        }
        if cols.len() == 1 {
            forms.push(CopyForm::InList);
        }
        forms.push(CopyForm::Insert);
        let from_table = delegate
            .rows
            .columns()
            .iter()
            .any(|column| column.origin.is_some());
        if from_table && !matches!(self.shown, ShownTab::Pinned(_)) {
            forms.extend([CopyForm::Update, CopyForm::Delete, CopyForm::Select]);
        }
        forms
    }

    /// 고른 것을 `form`으로 복사한다. 앞서 시작한 복사는 버린다.
    pub(super) fn copy_as(&mut self, form: CopyForm, cx: &mut Context<Self>) {
        self.drop_copy(cx);
        let Some(job) = self.copy_job(form, cx) else {
            self.set_notice(NOTHING_TO_COPY_TEXT.get(), cx);
            return;
        };
        self.set_notice(COPYING_TEXT.get(), cx);
        if form.needs_key() && job.key.is_none() {
            self.key_copy = KeyCopy::Asking(Box::new(job));
            cx.emit(CopyKeyNeeded);
        } else {
            self.start_copy_as(job, cx);
        }
    }

    fn copy_job(&self, form: CopyForm, cx: &App) -> Option<CopyAs> {
        let table = self.shown_table().read(cx);
        let delegate = table.delegate();
        let (rows, cols) = delegate.chosen(table.selection())?;
        let cols = if form == CopyForm::Insert {
            0..delegate.layout.shown().len()
        } else {
            cols
        };
        let source = self.shown_source();
        let relation = source
            .as_ref()
            .and_then(|source| source.relation.as_deref())
            .or(Some(self.export_table.as_str()).filter(|table| !table.is_empty()));
        let (statement, key) = match self.shown_closed() {
            Some(tab) => (
                self.run_statements.get(tab.statement).map(String::as_str),
                None,
            ),
            None => (
                self.result_base
                    .as_ref()
                    .map(|base| base.run.statement.as_str()),
                delegate.edit.target(),
            ),
        };
        Some(CopyAs {
            form,
            cells: delegate.cell_block(rows, cols)?,
            columns: Arc::clone(delegate.rows.shared_columns()),
            all: delegate.layout.shown().to_vec(),
            dialect: source.as_ref().map(|source| source.dialect),
            table: relation.unwrap_or(TABLE_PLACEHOLDER).to_owned(),
            statement: statement.map(Into::into),
            key: key.cloned(),
        })
    }

    /// 글을 백그라운드에서 만들고 끝나면 클립보드에 넣는다. 만들지 못하면 클립보드를 건드리지 않는다.
    fn start_copy_as(&mut self, job: CopyAs, cx: &mut Context<Self>) {
        let made = cx.background_executor().spawn(async move { job.make() });
        self.copying = Some(cx.spawn(async move |panel, cx| {
            let made = made.await;
            // 패널이 없어졌으면 할 일이 없다.
            let _ = panel.update(cx, |panel, cx| {
                panel.copying = None;
                match made {
                    Ok(Made { text, notice }) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        panel.set_notice(notice, cx);
                    }
                    Err(text) => panel.set_problem(text, cx),
                }
            });
        }));
    }

    /// 화면이 키를 물을 곳을 정했다([`CopyKeyNeeded`]의 답).
    pub fn copy_key_access(
        &mut self,
        access: EditAccess,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let KeyCopy::Asking(job) = std::mem::take(&mut self.key_copy) else {
            return;
        };
        let model = match access {
            EditAccess::Refused(reason) => {
                return self.set_problem(job.form.failed_text(reason), cx);
            }
            EditAccess::Catalog(model) => model,
        };
        let (Some(statement), Some(dialect)) = (job.statement.clone(), job.dialect) else {
            return self.set_problem(job.form.failed_text(NO_STATEMENT_TEXT.get()), cx);
        };
        let load = LoadTarget::EditTarget {
            statement,
            columns: Arc::clone(&job.columns),
            dialect,
        };
        match Inquiry::send(&model, load, window, cx, Self::copy_key_arrived) {
            Ok(inquiry) => self.key_copy = KeyCopy::Waiting { job, inquiry },
            Err(error) => {
                let reason = error.text(str::to_owned, KEY_NO_CATALOG_TEXT);
                self.set_problem(job.form.failed_text(&reason), cx);
            }
        }
    }

    fn copy_key_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut job = match std::mem::take(&mut self.key_copy) {
            KeyCopy::Waiting { job, inquiry } if inquiry.id() == id => job,
            other => {
                self.key_copy = other;
                return;
            }
        };
        let reason = match answer {
            Ok(Loaded::EditTarget(Ok(target))) => {
                job.key = Some(target);
                self.start_copy_as(*job, cx);
                return;
            }
            Ok(Loaded::EditTarget(Err(gap))) => key_gap_text(&gap),
            Ok(_) => tr!("다른 답이 왔습니다", "An unexpected response arrived").to_owned(),
            Err(error) => error.text(str::to_owned, KEY_NO_CATALOG_TEXT),
        };
        self.set_problem(job.form.failed_text(&reason), cx);
    }

    /// 하던 복사를 버린다(새 복사, 새 실행, 연결 바꿈).
    pub(super) fn drop_copy(&mut self, cx: &mut Context<Self>) {
        self.copying = None;
        if let KeyCopy::Waiting { inquiry, .. } = std::mem::take(&mut self.key_copy) {
            inquiry.withdraw(cx);
        }
    }
}

/// 키를 알 수 없는 까닭. 셀 편집의 글에서 편집이라는 말만 다르다.
fn key_gap_text(gap: &NotEditable) -> String {
    match gap {
        NotEditable::NotOneRelation => tr!(
            "테이블 하나만 읽는 조회 결과여야 합니다(조인, 서브쿼리, UNION, WITH, 여러 문장은 안 됩니다)",
            "The result must come from a query that reads a single table (no joins, subqueries, \
             UNION, WITH or multiple statements)"
        )
        .to_owned(),
        NotEditable::Unsupported => tr!(
            "이 데이터베이스에는 행 하나를 가리키는 키가 없습니다",
            "This database has no key that identifies a single row"
        )
        .to_owned(),
        NotEditable::NoTableColumns
        | NotEditable::OtherRelation
        | NotEditable::NoKey
        | NotEditable::KeyNotInResult { .. } => gap.to_string(),
    }
}

/// `다른 형식으로 복사` 하위 메뉴를 더한다. 복사할 것이 없으면 넣지 않는다.
pub(super) fn copy_as_menu(
    menu: PopupMenu,
    panel: WeakEntity<ResultPanel>,
    forms: Vec<CopyForm>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    if forms.is_empty() {
        return menu;
    }
    menu.submenu(COPY_AS_LABEL.get(), window, cx, move |menu, _, _| {
        forms.iter().fold(menu, |menu, &form| {
            let panel = panel.clone();
            menu.item(PopupMenuItem::new(form.label()).on_click(move |_, _, cx| {
                panel.update(cx, |panel, cx| panel.copy_as(form, cx)).ok();
            }))
        })
    })
}
