//! CSV 가져오기 창(#169). 파일을 읽는 방법과 테이블의 열에 이을 칸을 고르고, 넣는 동안에는 진행을, 끝나면 결과를 보인다.
//!
//! 인코딩, 구분자, 머리글은 파일의 앞부분을 보고 짐작해 채운다. 고른 것이 바뀌면 앞의 몇 줄을 다시 읽어 보인다. 넣는 일은
//! 화면([`crate::main_view`])이 세션에 시키고, 이 폼은 알림만 받는다. 넣는 동안에는 창을 닫을 수 없고 취소만 한다.

mod text;
mod view;

use std::rc::Rc;
use std::sync::Arc;

use dadb_config::ConnectionTag;
use dadb_core::{
    CsvRecord, CsvSeparator, EmptyFields, IdentityValues, ImportColumn, ImportPlan, ImportTarget,
    SqlDialect, TargetValue, Text, UndoSupport, Value, csv_sample, guess_header, guess_separator,
    match_fields, tr_format,
};
use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, PathPromptOptions, SharedString, Subscription, Window,
};

pub use self::text::file_unreadable;
use self::text::{empty_label, end_text};
pub use self::view::open_csv_import;
use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::choice::{LabelSelect, choice_select};
use crate::csv_file::{CsvSource, FileEncoding, FileHead, FirstLine, read_head};
use crate::export::separator_label;
use crate::inquiry::{Answer, Inquiry};
use crate::live::LiveKey;
use crate::local_zone::pc_time_zone;
use crate::session::{ImportError, Imported, RunId, SessionHandle};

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

/// 테이블의 열.
enum Target {
    /// 트리 연결에 묻는 중이다.
    Loading(Inquiry),
    Failed(SharedString),
    Ready(ImportTarget),
}

/// 창의 단계.
enum Stage {
    Setup,
    Running(Running),
    Ended(Ending),
}

/// 넣는 중.
struct Running {
    run: RunId,
    session: SessionHandle,
    /// 넣은 행.
    rows: u64,
    /// 읽은 바이트.
    read: u64,
    cancel: Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cancel {
    None,
    Sent,
}

/// 끝난 결과.
struct Ending {
    text: SharedString,
    result: EndResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndResult {
    Done,
    Failed,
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

/// `가져오기`를 눌렀다. 화면이 세션에 시킨다.
pub type OnStart = Rc<dyn Fn(&Entity<CsvImportForm>, &mut Window, &mut App)>;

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
    target: Target,
    /// 테이블의 열마다 이은 파일의 칸. 열을 읽기 전에는 비어 있다.
    fields: Vec<Option<usize>>,
    /// 테이블의 열마다 앞줄의 값.
    samples: Vec<Vec<Sample>>,
    stage: Stage,
    /// 시작하지 못한 까닭이나 파일을 읽지 못한 까닭.
    problem: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl CsvImportForm {
    /// `head`를 미리 보는 창을 만들고 테이블의 열을 묻는다.
    pub fn new(
        place: ImportPlace,
        head: FileHead,
        catalog: Option<&Entity<CatalogModel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let encoding = head.guess_encoding();
        let separator = guess_separator(&head.text(encoding));
        let empty = EmptyFields::default();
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
        let null_text = cx.new(|cx| InputState::new(window, cx).placeholder("NULL, \\N"));
        let on_null = cx.subscribe(&null_text, |form, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                form.read_samples(cx);
                cx.notify();
            }
        });
        let target = ask_columns(&place, catalog, window, cx);
        cx.on_release(|form, cx| {
            if let Target::Loading(inquiry) =
                std::mem::replace(&mut form.target, Target::Failed(SharedString::default()))
            {
                inquiry.withdraw(cx);
            }
        })
        .detach();
        let mut form = Self {
            place,
            head,
            encoding,
            separator,
            first_line: FirstLine::Header,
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
        if !matches!(&self.target, Target::Loading(inquiry) if inquiry.id() == id) {
            return;
        }
        self.target = match answer {
            Ok(Loaded::ImportTarget(Some(target))) => Target::Ready(*target),
            Ok(_) => Target::Failed(TABLE_GONE_TEXT.get().into()),
            Err(error) => Target::Failed(error.text(str::to_owned, NO_TREE_TEXT).into()),
        };
        self.guess_first_line();
        self.match_columns(cx);
        cx.notify();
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
        let names: Vec<&str> = self.columns().iter().map(|column| &*column.name).collect();
        self.fields = match_fields(self.header(), self.width(), &names);
        self.read_samples(cx);
    }

    /// `column`번째 열에 파일의 `field`번째 칸을 잇는다. `None`이면 넣지 않는다.
    fn set_field(&mut self, column: usize, field: Option<usize>, cx: &App) {
        if let Some(slot) = self.fields.get_mut(column) {
            *slot = field;
            self.read_samples(cx);
        }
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

    fn columns(&self) -> &[dadb_core::TargetColumn] {
        match &self.target {
            Target::Ready(target) => &target.columns,
            Target::Loading(_) | Target::Failed(_) => &[],
        }
    }

    fn undo_support(&self) -> &UndoSupport {
        match &self.target {
            Target::Ready(target) => &target.undo,
            Target::Loading(_) | Target::Failed(_) => &UndoSupport::Full,
        }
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

    /// 파일의 `field`번째 칸을 부르는 이름. 머리글이 없거나 비었으면 차례다.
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
            && matches!(self.target, Target::Ready(_))
            && !self.data().is_empty()
            && self.fields.iter().any(Option::is_some);
        ready.then(|| {
            let source = CsvSource::of(&self.head, self.encoding, self.separator, self.first_line);
            (source, self.plan(cx))
        })
    }

    /// 시작하지 못한 까닭을 보인다.
    pub fn set_problem(&mut self, problem: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.problem = Some(problem.into());
        cx.notify();
    }

    /// 넣기 시작했다.
    pub fn begin(&mut self, run: RunId, session: SessionHandle, cx: &mut Context<Self>) {
        self.problem = None;
        self.stage = Stage::Running(Running {
            run,
            session,
            rows: 0,
            read: 0,
            cancel: Cancel::None,
        });
        cx.notify();
    }

    /// 여기까지 넣었다.
    pub fn progress(&mut self, rows: u64, read: u64, cx: &mut Context<Self>) {
        if let Stage::Running(running) = &mut self.stage {
            (running.rows, running.read) = (rows, read);
            cx.notify();
        }
    }

    /// 끝났다.
    pub fn finish(&mut self, result: &Result<Imported, Box<ImportError>>, cx: &mut Context<Self>) {
        self.stage = Stage::Ended(Ending {
            text: end_text(result, self.undo_support()).into(),
            result: match result {
                Ok(_) => EndResult::Done,
                Err(_) => EndResult::Failed,
            },
        });
        cx.notify();
    }

    /// 넣는 중에 세션이 사라졌다. 답은 오지 않는다.
    pub fn lose(&mut self, cx: &mut Context<Self>) {
        if matches!(self.stage, Stage::Running(_)) {
            self.stage = Stage::Ended(Ending {
                text: text::LOST_TEXT.get().into(),
                result: EndResult::Failed,
            });
            cx.notify();
        }
    }

    /// 넣는 중이면 취소한다. 창은 되돌린 뒤의 답을 기다린다.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Stage::Running(running) = &mut self.stage
            && running.cancel == Cancel::None
        {
            running.cancel = Cancel::Sent;
            running.session.cancel(running.run);
            cx.notify();
        }
    }

    fn is_running(&self) -> bool {
        matches!(self.stage, Stage::Running(_))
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

    /// 실패한 뒤 고르던 화면으로 돌아간다. 그사이 파일을 고쳤을 수 있어 앞부분을 다시 읽는다. 칸 수가 그대로면 고른 것을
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

/// 테이블의 열을 트리 연결에 묻는다.
fn ask_columns(
    place: &ImportPlace,
    catalog: Option<&Entity<CatalogModel>>,
    window: &mut Window,
    cx: &mut Context<CsvImportForm>,
) -> Target {
    let Some(model) = catalog else {
        return Target::Failed(NO_TREE_TEXT.get().into());
    };
    let load = LoadTarget::ImportTarget {
        schema: Arc::clone(&place.schema),
        relation: Arc::clone(&place.relation),
        dialect: place.dialect,
    };
    match Inquiry::send(model, load, window, cx, CsvImportForm::columns_arrived) {
        Ok(inquiry) => Target::Loading(inquiry),
        Err(error) => Target::Failed(error.text(str::to_owned, NO_TREE_TEXT).into()),
    }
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
