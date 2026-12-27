//! CSV 가져오기 창(#169). 파일을 읽는 방법과 테이블의 열에 이을 칸을 고르고, 넣는 동안에는 진행을, 끝나면 결과를 보인다.
//!
//! 인코딩, 구분자, 머리글은 파일의 앞부분을 보고 짐작해 채운다. 고른 것이 바뀌면 앞의 몇 줄을 다시 읽어 보인다. 넣는 일은
//! 화면([`crate::main_view`])이 세션에 시키고, 이 폼은 알림만 받는다. 넣는 동안에는 창을 닫을 수 없고 취소만 한다.

mod text;
mod view;

use std::path::PathBuf;
use std::sync::Arc;

use dadb_config::{ConnectionTag, ImportTask, SavedField};
use dadb_core::{
    CsvRecord, CsvSeparator, EmptyFields, FileEncoding, FirstLine, IdentityValues, ImportColumn,
    ImportPlan, ImportTarget, SqlDialect, TargetValue, Text, Value, csv_sample, guess_header,
    guess_separator, match_fields, tr_format,
};
use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, PathPromptOptions, SharedString,
    Subscription, Window,
};

use self::text::empty_label;
pub use self::text::file_unreadable;
use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::choice::{LabelSelect, choice_select};
use crate::csv_file::{CsvSource, FileHead, read_head};
use crate::export::separator_label;
use crate::inquiry::Answer;
use crate::live::LiveKey;
use crate::local_zone::pc_time_zone;
use crate::transfer::{Asked, OnStart, RowUnit, Stage, TransferForm, open_transfer, percent};

/// 짐작하고 미리 볼 줄 수.
const SAMPLE_RECORDS: usize = 50;
/// 창에 보이는 앞줄 수.
pub const SAMPLES: usize = 3;
/// 미리 보는 값 하나의 글자 수.
const SHOWN_CHARS: usize = 60;

const FILE_PROMPT: Text = Text::new("가져올 CSV 파일", "CSV file to import");
const NO_TREE_TEXT: Text = Text::new(
    "트리 연결이 없어 열을 읽을 수 없습니다",
    "The columns cannot be read because there is no tree connection",
);
const TABLE_GONE_TEXT: Text = Text::new(
    "테이블을 찾지 못했습니다. 트리를 새로고침하세요",
    "The table was not found. Refresh the tree",
);

/// 넣을 곳.
#[derive(Debug, Clone)]
pub struct ImportPlace {
    pub live: LiveKey,
    /// 창을 열 때의 연결. 다시 연결했으면 넣지 않는다.
    pub generation: u64,
    /// 연결의 이름.
    pub connection: String,
    pub tag: ConnectionTag,
    pub schema: Arc<str>,
    pub relation: Arc<str>,
    pub dialect: SqlDialect,
    /// 넣은 뒤 트랜잭션에 남는다(수동 커밋이거나 이미 열린 트랜잭션).
    pub stays_open: bool,
    /// 시작하면 더 받을 행이 남은 결과를 닫는다.
    pub closes_open: bool,
}

/// 칸 하나를 열의 값으로 읽어 본 것.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sample {
    /// 그 줄에 칸이 없다.
    Absent,
    Null,
    Value(SharedString),
    /// 이 열의 값으로 읽을 수 없다. 칸의 글과 까닭이다.
    Wrong(SharedString, SharedString),
}

/// CSV 가져오기 창의 내용.
pub struct CsvImportForm {
    place: ImportPlace,
    head: FileHead,
    encoding: FileEncoding,
    separator: CsvSeparator,
    first_line: FirstLine,
    empty: EmptyFields,
    null_text: Entity<InputState>,
    encoding_select: Entity<LabelSelect>,
    separator_select: Entity<LabelSelect>,
    empty_select: Entity<LabelSelect>,
    /// 파일의 앞줄. 머리글도 들어 있다.
    records: Vec<CsvRecord>,
    target: Asked<ImportTarget>,
    /// 테이블의 열마다 이은 파일의 칸. 열을 읽기 전에는 비어 있다.
    fields: Vec<Option<usize>>,
    /// 테이블의 열마다 앞줄의 값.
    samples: Vec<Vec<Sample>>,
    stage: Stage,
    /// 시작하지 못한 까닭이나 파일을 읽지 못한 까닭.
    problem: Option<SharedString>,
    /// 저장한 작업(#179)이 이었던 칸. 테이블의 열을 읽으면 짐작하는 대신 이것으로 잇는다.
    saved: Option<Vec<SavedField>>,
    /// 저장한 작업이 이었지만 지금 파일이나 테이블에 없어 잇지 못한 열.
    lost: Vec<String>,
    _subscriptions: Vec<Subscription>,
}

impl CsvImportForm {
    /// `head`를 미리 보는 창을 만들고 테이블의 열을 묻는다. `saved`가 있으면 그 작업에서 고른 것이 처음 값이다.
    pub fn new(
        place: ImportPlace,
        head: FileHead,
        saved: Option<ImportTask>,
        catalog: Option<&Entity<CatalogModel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let start = saved.unwrap_or_else(|| guessed(&head, &place));
        let (encoding, separator, empty) = (start.encoding, start.separator, start.empty);
        let (encoding_select, on_encoding) = choice_select(
            &FileEncoding::ALL,
            Some(encoding),
            FileEncoding::label,
            Self::choose_encoding,
            window,
            cx,
        );
        let (separator_select, on_separator) = choice_select(
            &CsvSeparator::ALL,
            Some(separator),
            separator_label,
            |form: &mut Self, separator, _, _| form.choose_separator(separator),
            window,
            cx,
        );
        let (empty_select, on_empty) = choice_select(
            &EmptyFields::ALL,
            Some(empty),
            empty_label,
            |form: &mut Self, empty, _, cx| {
                form.empty = empty;
                form.read_samples(cx);
            },
            window,
            cx,
        );
        let null_text = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("NULL, \\N")
                .default_value(start.null_text)
        });
        let on_null = cx.subscribe(&null_text, |form, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                form.read_samples(cx);
                cx.notify();
            }
        });
        let load = LoadTarget::ImportTarget {
            schema: Arc::clone(&place.schema),
            relation: Arc::clone(&place.relation),
            dialect: place.dialect,
        };
        let arrived = Self::columns_arrived;
        let target = Asked::ask(catalog, load, NO_TREE_TEXT, arrived, window, cx);
        cx.on_release(|form, cx| form.target.withdraw(cx)).detach();
        let mut form = Self {
            place,
            head,
            encoding,
            separator,
            first_line: start.first_line,
            empty,
            null_text,
            encoding_select,
            separator_select,
            empty_select,
            records: Vec::new(),
            target,
            fields: Vec::new(),
            samples: Vec::new(),
            stage: Stage::Setup,
            problem: None,
            saved: (!start.fields.is_empty()).then_some(start.fields),
            lost: Vec::new(),
            _subscriptions: vec![on_encoding, on_separator, on_empty, on_null],
        };
        form.read_records();
        form
    }

    pub fn place(&self) -> &ImportPlace {
        &self.place
    }

    /// 테이블의 열이 왔다.
    fn columns_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.target.waits_for(id) {
            return;
        }
        self.target = match answer {
            Ok(Loaded::ImportTarget(Some(target))) => Asked::Ready(*target),
            Ok(_) => Asked::Failed(TABLE_GONE_TEXT.get().into()),
            Err(error) => Asked::Failed(error.text(str::to_owned, NO_TREE_TEXT).into()),
        };
        match self.saved.take() {
            Some(saved) if matches!(self.target, Asked::Ready(_)) => {
                self.restore_columns(&saved, cx);
            }
            Some(_) | None => {
                self.guess_first_line();
                self.match_columns(cx);
            }
        }
        cx.notify();
    }

    /// 저장한 작업이 이은 대로 잇는다.
    fn restore_columns(&mut self, saved: &[SavedField], cx: &App) {
        let names: Vec<&str> = self.columns().iter().map(|column| &*column.name).collect();
        (self.fields, self.lost) = restore_fields(saved, &names, self.header(), self.width());
        self.read_samples(cx);
    }

    fn choose_encoding(
        &mut self,
        encoding: FileEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.encoding = encoding;
        // 다른 인코딩으로 읽으면 구분자도 달리 보인다.
        self.separator = guess_separator(&self.head.text(encoding));
        self.show_choices(window, cx);
        self.read_file(cx);
    }

    fn choose_separator(&mut self, separator: CsvSeparator) {
        self.separator = separator;
    }

    /// 짐작한 것을 고르는 상자에 보인다.
    fn show_choices(&self, window: &mut Window, cx: &mut Context<Self>) {
        let encoding = FileEncoding::ALL
            .iter()
            .position(|item| *item == self.encoding);
        let separator = CsvSeparator::ALL
            .iter()
            .position(|item| *item == self.separator);
        for (select, index) in [
            (&self.encoding_select, encoding),
            (&self.separator_select, separator),
        ] {
            select.update(cx, |select, cx| {
                select.set_selected_index(index.map(IndexPath::new), window, cx);
            });
        }
    }

    /// 앞줄을 다시 끊고 머리글과 열 잇기를 새로 짐작한다.
    fn read_file(&mut self, cx: &App) {
        self.read_records();
        self.guess_first_line();
        self.match_columns(cx);
    }

    fn read_records(&mut self) {
        self.records = csv_sample(
            &self.head.text(self.encoding),
            self.separator,
            SAMPLE_RECORDS,
            self.head.is_whole(),
        );
    }

    fn guess_first_line(&mut self) {
        let Some(first) = self.records.first() else {
            return;
        };
        let names = self.columns().iter().map(|column| &*column.name);
        self.first_line = if guess_header(first, names) {
            FirstLine::Header
        } else {
            FirstLine::Data
        };
    }

    fn set_first_line(&mut self, first_line: FirstLine, cx: &App) {
        self.first_line = first_line;
        self.match_columns(cx);
    }

    /// 테이블의 열에 파일의 칸을 새로 잇는다.
    fn match_columns(&mut self, cx: &App) {
        self.lost = Vec::new();
        let names: Vec<&str> = self.columns().iter().map(|column| &*column.name).collect();
        self.fields = match_fields(self.header(), self.width(), &names);
        self.read_samples(cx);
    }

    /// 앞줄의 칸을 이은 열의 값으로 읽어 본다.
    fn read_samples(&mut self, cx: &App) {
        let (plan, zone) = (self.plan(cx), pc_time_zone());
        let samples = self
            .columns()
            .iter()
            .zip(&self.fields)
            .map(|(column, field)| {
                let Some(field) = *field else {
                    return Vec::new();
                };
                self.data()
                    .iter()
                    .take(SAMPLES)
                    .map(|record| match record.field(field) {
                        None => Sample::Absent,
                        Some(field) => match plan.value(field, column.kind, &zone) {
                            Ok(Value::Null) => Sample::Null,
                            Ok(value) => {
                                let mut text = String::new();
                                value.write_plain(&mut text, &zone);
                                Sample::Value(shortened(&text))
                            }
                            Err(error) => {
                                Sample::Wrong(shortened(field.text), error.to_string().into())
                            }
                        },
                    })
                    .collect()
            })
            .collect();
        self.samples = samples;
    }

    /// 파일의 칸 수. 첫 줄을 따른다.
    fn width(&self) -> usize {
        self.records.first().map_or(0, CsvRecord::width)
    }

    fn header(&self) -> Option<&CsvRecord> {
        self.records
            .first()
            .filter(|_| self.first_line == FirstLine::Header)
    }

    /// 넣을 앞줄.
    fn data(&self) -> &[CsvRecord] {
        match self.first_line {
            FirstLine::Header => self.records.get(1..).unwrap_or_default(),
            FirstLine::Data => &self.records,
        }
    }

    /// 넣을 것. 고른 대로다.
    fn plan(&self, cx: &App) -> ImportPlan {
        let mapped = self
            .columns()
            .iter()
            .zip(&self.fields)
            .filter_map(|(column, field)| Some((column, (*field)?)));
        let identity = if mapped
            .clone()
            .any(|(column, _)| column.otherwise == TargetValue::Generated)
        {
            IdentityValues::FromFile
        } else {
            IdentityValues::Generated
        };
        let null_text = self.null_text.read(cx).value();
        ImportPlan {
            schema: (&*self.place.schema).into(),
            relation: (&*self.place.relation).into(),
            columns: mapped
                .map(|(column, field)| ImportColumn {
                    name: column.name.clone(),
                    kind: column.kind,
                    field,
                })
                .collect(),
            width: self.width(),
            empty: self.empty,
            null_text: (!null_text.is_empty()).then(|| (&*null_text).into()),
            identity,
            dialect: self.place.dialect,
        }
    }

    /// 시작할 것: 읽을 파일과 넣을 것. 아직 시작할 수 없으면 `None`이다.
    pub fn request(&self, cx: &App) -> Option<(CsvSource, ImportPlan)> {
        let ready = matches!(self.stage, Stage::Setup)
            && self.target.ready().is_some()
            && !self.data().is_empty()
            && self.fields.iter().any(Option::is_some);
        ready.then(|| {
            let source = CsvSource::of(&self.head, self.encoding, self.separator, self.first_line);
            (source, self.plan(cx))
        })
    }

    /// 지금 고른 것을 작업으로. 아직 시작할 수 없으면 `None`이다.
    pub fn saved_task(&self, cx: &App) -> Option<ImportTask> {
        self.request(cx)?;
        let header = self.header();
        let fields = self
            .columns()
            .iter()
            .zip(&self.fields)
            .filter_map(|(column, field)| {
                let field = (*field)?;
                let name = header.and_then(|header| header.field(field));
                Some(SavedField {
                    column: column.name.to_string(),
                    field,
                    header: name.map(|name| name.text.trim().to_owned()),
                })
            })
            .collect();
        Some(ImportTask {
            file: self.head.path.clone(),
            schema: self.place.schema.to_string(),
            relation: self.place.relation.to_string(),
            encoding: self.encoding,
            separator: self.separator,
            first_line: self.first_line,
            empty: self.empty,
            null_text: self.null_text.read(cx).value().to_string(),
            fields,
        })
    }

    /// 다른 파일을 고른다.
    fn pick_file(window: &mut Window, cx: &mut Context<Self>) {
        let path = ask_file(cx);
        cx.spawn_in(window, async move |form, cx| {
            let Some(head) = path.await else {
                return;
            };
            form.update_in(cx, |form, window, cx| match head {
                Ok(head) => {
                    form.head = head;
                    form.problem = None;
                    form.encoding = form.head.guess_encoding();
                    form.separator = guess_separator(&form.head.text(form.encoding));
                    form.show_choices(window, cx);
                    form.read_file(cx);
                    cx.notify();
                }
                Err(error) => form.set_problem(error, cx),
            })
            .ok();
        })
        .detach();
    }
}

/// 창을 연다. `가져오기`를 누르면 `on_start`를, `작업으로 저장…`(#179)을 누르면 `on_save_task`를 부른다.
pub fn open_csv_import(
    form: &Entity<CsvImportForm>,
    on_start: OnStart<CsvImportForm>,
    on_save_task: OnStart<CsvImportForm>,
    window: &mut Window,
    cx: &mut App,
) {
    open_transfer(form, on_start, Some(on_save_task), window, cx);
}

impl TransferForm for CsvImportForm {
    const TITLE: Text = Text::new("CSV 가져오기", "Import CSV");
    const START: Text = Text::new("가져오기", "Import");
    const UNIT: RowUnit = RowUnit::Line;
    const FIELD_HEADING: Text = Text::new("파일의 칸", "File field");
    const DETAIL_HEADINGS: &'static [Text] = &[Text::new("미리 보기", "Preview")];

    fn stage(&self) -> &Stage {
        &self.stage
    }

    fn stage_mut(&mut self) -> &mut Stage {
        &mut self.stage
    }

    fn problem_mut(&mut self) -> &mut Option<SharedString> {
        &mut self.problem
    }

    fn target(&self) -> &Asked<ImportTarget> {
        &self.target
    }

    fn fields(&self) -> &[Option<usize>] {
        &self.fields
    }

    fn field_count(&self) -> usize {
        self.width()
    }

    /// 머리글이 없거나 비었으면 차례로 부른다.
    fn field_name(&self, field: usize) -> SharedString {
        let name = self
            .header()
            .and_then(|header| header.field(field))
            .map(|name| name.text.trim())
            .filter(|name| !name.is_empty());
        match name {
            Some(name) => shortened(name),
            None => tr_format!("{}번째 칸", "Field {}", field + 1).into(),
        }
    }

    fn choose_field(&mut self, column: usize, field: Option<usize>, cx: &mut Context<Self>) {
        if let Some(slot) = self.fields.get_mut(column) {
            *slot = field;
            self.read_samples(cx);
        }
    }

    fn render_details(&self, column: usize, cx: &App) -> Vec<AnyElement> {
        self.render_samples(column, cx)
    }

    fn percent(&self, read: u64) -> Option<f32> {
        Some(percent(read, self.head.size()))
    }

    fn can_start(&self, cx: &App) -> bool {
        self.request(cx).is_some()
    }

    /// 그사이 파일을 고쳤을 수 있어 앞부분을 다시 읽는다. 칸 수가 그대로면 고른 것을
    /// 남긴다.
    fn set_up_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.head.path.clone();
        let head = cx.background_executor().spawn(async move { read(&path) });
        cx.spawn_in(window, async move |form, cx| {
            let head = head.await;
            form.update(cx, |form, cx| {
                form.stage = Stage::Setup;
                match head {
                    Ok(head) => {
                        let width = form.width();
                        form.head = head;
                        form.read_records();
                        if form.width() == width {
                            form.read_samples(cx);
                        } else {
                            form.match_columns(cx);
                        }
                    }
                    Err(error) => form.problem = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// 파일의 앞부분을 보고 짐작한 처음 값. 이을 칸은 테이블의 열을 읽어야 안다.
fn guessed(head: &FileHead, place: &ImportPlace) -> ImportTask {
    let encoding = head.guess_encoding();
    ImportTask {
        file: head.path.clone(),
        schema: place.schema.to_string(),
        relation: place.relation.to_string(),
        encoding,
        separator: guess_separator(&head.text(encoding)),
        first_line: FirstLine::Header,
        empty: EmptyFields::default(),
        null_text: String::new(),
        fields: Vec::new(),
    }
}

/// 저장한 작업이 이은 칸을 지금 파일에서 찾아 테이블의 열마다 잇는다. 뒤의 것은 잇지 못한 열의 이름이다.
///
/// 머리글이 있던 칸은 머리글로 찾는다. 파일의 칸 차례가 바뀌어도 같은 값을 넣는다. 머리글이 없던 칸은 차례로 찾는다. 머리글이
/// 있던 칸을 차례로 대신 잇지 않는다. 다른 값이 들어갈 수 있다.
fn restore_fields(
    saved: &[SavedField],
    columns: &[&str],
    header: Option<&CsvRecord>,
    width: usize,
) -> (Vec<Option<usize>>, Vec<String>) {
    let named = |field: usize, name: &str| {
        header
            .and_then(|header| header.field(field))
            .is_some_and(|now| now.text.trim() == name)
    };
    let find = |saved: &SavedField| match &saved.header {
        // 이름이 같은 칸이 여럿이면 저장할 때의 차례를 먼저 본다.
        Some(name) => std::iter::once(saved.field)
            .chain(0..width)
            .find(|field| named(*field, name)),
        None => (saved.field < width).then_some(saved.field),
    };
    let mut fields = vec![None; columns.len()];
    let mut lost = Vec::new();
    for item in saved {
        let column = columns.iter().position(|column| *column == item.column);
        match (column, find(item)) {
            (Some(column), Some(field)) => fields[column] = Some(field),
            _ => lost.push(item.column.clone()),
        }
    }
    (fields, lost)
}

/// `path`의 앞부분을 백그라운드에서 읽는다. 실패하면 화면에 보일 글이다.
pub fn load_file(
    path: PathBuf,
    cx: &App,
) -> impl Future<Output = Result<FileHead, SharedString>> + use<> {
    cx.background_executor().spawn(async move { read(&path) })
}

/// 파일을 고르게 하고 앞부분을 읽는다. 고르지 않으면 `None`이다.
pub fn ask_file<T: 'static>(
    cx: &mut Context<T>,
) -> impl Future<Output = Option<Result<FileHead, SharedString>>> + use<T> {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(FILE_PROMPT.get().into()),
    });
    let executor = cx.background_executor().clone();
    async move {
        let path = paths.await.ok()?.ok()??.into_iter().next()?;
        Some(executor.spawn(async move { read(&path) }).await)
    }
}

/// 파일의 앞부분. 실패하면 화면에 보일 글이다.
fn read(path: &std::path::Path) -> Result<FileHead, SharedString> {
    read_head(path).map_err(|error| text::file_unreadable(&error).into())
}

/// 한 줄로 줄여 보일 글. 줄바꿈은 `↵`로 보인다.
fn shortened(text: &str) -> SharedString {
    let end = text
        .char_indices()
        .nth(SHOWN_CHARS)
        .map_or(text.len(), |(end, _)| end);
    let mut shown = text[..end].replace("\r\n", "↵").replace(['\n', '\r'], "↵");
    if end < text.len() {
        shown.push('…');
    }
    shown.into()
}

#[cfg(test)]
mod tests {
    use dadb_config::SavedField;
    use dadb_core::{CsvSeparator, csv_sample};

    use super::restore_fields;

    fn field(column: &str, field: usize, header: Option<&str>) -> SavedField {
        SavedField {
            column: column.into(),
            field,
            header: header.map(str::to_owned),
        }
    }

    /// `line`을 머리글로 두고 잇는다.
    fn restore(line: &str, saved: &[SavedField]) -> (Vec<Option<usize>>, Vec<String>) {
        let records = csv_sample(line, CsvSeparator::Comma, 1, true);
        restore_fields(
            saved,
            &["id", "name", "born"],
            records.first(),
            records.first().map_or(0, dadb_core::CsvRecord::width),
        )
    }

    /// 칸의 차례가 바뀌면 머리글로 찾고, 없어진 칸은 다른 칸으로 대신하지 않는다.
    #[test]
    fn fields_are_found_by_their_headers() {
        let saved = [field("id", 0, Some("번호")), field("name", 1, Some("이름"))];
        let none: [String; 0] = [];
        let (fields, lost) = restore("번호,이름", &saved);
        assert_eq!(
            (fields, &lost[..]),
            (vec![Some(0), Some(1), None], &none[..])
        );
        let (fields, lost) = restore("메모,이름,번호", &saved);
        assert_eq!(
            (fields, &lost[..]),
            (vec![Some(2), Some(1), None], &none[..])
        );
        let (fields, lost) = restore("번호,별명", &saved);
        assert_eq!(fields, [Some(0), None, None]);
        assert_eq!(lost, ["name"]);
    }

    /// 머리글이 같은 칸이 여럿이면 저장할 때의 차례를 따른다. 없어진 열은 잇지 않고 알린다.
    #[test]
    fn repeated_headers_and_dropped_columns() {
        let saved = [field("name", 2, Some("값")), field("nick", 0, Some("값"))];
        let (fields, lost) = restore("값,x,값", &saved);
        assert_eq!(fields, [None, Some(2), None]);
        assert_eq!(lost, ["nick"]);
    }

    /// 머리글 없이 저장했으면 차례로 잇는다.
    #[test]
    fn fields_without_headers_use_their_position() {
        let saved = [field("id", 0, None), field("born", 5, None)];
        let (fields, lost) = restore("1,가", &saved);
        assert_eq!(fields, [Some(0), None, None]);
        assert_eq!(lost, ["born"]);
    }
}
