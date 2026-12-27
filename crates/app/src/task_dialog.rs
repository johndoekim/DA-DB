//! 작업을 저장하고 고치는 창(#179). 이름과 실행할 SQL, 만들 파일을 고친다.
//!
//! 파일에 쓰는 일은 화면([`crate::main_view`])이 한다. 작업 파일은 평문이라 비밀번호일 수 있는 값이 든 SQL은 저장하지 않는다.

use std::rc::Rc;

use dadb_config::{ConnectionTag, ExportTask, OutputFile, SavedTask, TaskJob};
use dadb_core::{
    ExportFormat, SqlDialect, Text, is_read_only_sql, mask_secrets, split_statements, tr,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, TestSupportExt as _,
    Window, div, px,
};

use crate::choice::{form_label, value_line};
use crate::confirm_dialog::{close_finished, confirm_footer};
use crate::dialog_style::{dialog_body, open_dialog};
use crate::export::separator_label;
use crate::output_file::OutputFields;
use crate::single_line::single_line_input;
use crate::transfer::{Tone, place_line, render_notes, render_problem};

const NAME_LABEL: Text = Text::new("작업 이름", "Task name");
const NO_NAME_TEXT: Text = Text::new("작업 이름을 입력하세요", "Enter a name for the task");
const NO_SQL_TEXT: Text = Text::new("실행할 SQL을 입력하세요", "Enter the SQL to run");
const ONE_QUERY_TEXT: Text = Text::new(
    "내보내기 작업에는 결과를 읽는 문장 하나만 저장할 수 있습니다",
    "An export task holds one statement that only reads data",
);
const EXPORT_NOTE_TEXT: Text = Text::new(
    "실행할 때마다 결과의 모든 열과 행을 파일에 씁니다. 표에서 숨긴 열, 바꾼 열 순서, 필터는 반영하지 않습니다",
    "Each run writes every column and row of the result to the file. Hidden columns, column \
     order, and filters of the grid do not apply",
);
const SECRET_TEXT: Text = Text::new(
    "비밀번호일 수 있는 값이 SQL에 있어 저장하지 않습니다. 값 대신 :password처럼 매개변수를 쓰면 실행할 때 입력할 수 있습니다",
    "The SQL has a value that may be a password, so it is not saved. Use a parameter such as \
     :password instead and enter the value when you run the task",
);

/// 작업을 실행할 연결을 창에 보이는 데 필요한 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownPlace {
    pub name: String,
    pub tag: ConnectionTag,
    pub dialect: SqlDialect,
}

/// 새로 저장하는지, 저장한 것을 고치는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskFormKind {
    New,
    Edit,
}

/// `job`의 SQL로 저장하고 실행할 수 없는 까닭. SQL로 하는 작업이 아니면 `None`이다.
pub fn sql_problem(job: &TaskJob, dialect: SqlDialect) -> Option<Text> {
    let sql = task_sql(job)?;
    if sql.trim().is_empty() {
        return Some(NO_SQL_TEXT);
    }
    if *mask_secrets(sql, dialect) != *sql {
        return Some(SECRET_TEXT);
    }
    let one_query = || {
        let statements = split_statements(sql, dialect);
        statements.len() == 1 && is_read_only_sql(&sql[statements[0].clone()], dialect)
    };
    (matches!(job, TaskJob::Export(_)) && !one_query()).then_some(ONE_QUERY_TEXT)
}

/// 작업이 만들 파일과 그 확장자. 파일을 만들지 않는 작업이면 `None`이다.
fn task_output(job: &TaskJob) -> Option<(&OutputFile, &'static str)> {
    match job {
        TaskJob::Export(export) => Some((&export.output, export.format.extension())),
        TaskJob::Backup(backup) => Some((&backup.output, backup.format.extension())),
        TaskJob::Script(_) | TaskJob::ImportCsv(_) => None,
    }
}

/// 내보낼 파일의 형식을 한 줄로.
fn format_line(export: &ExportTask) -> String {
    let format = export.format.label();
    match export.format {
        ExportFormat::Csv => {
            let separator = separator_label(export.separator);
            format!("{format} · {separator} · {}", export.encoding.label())
        }
        ExportFormat::Sql => format!("{format} · {}", export.table),
        ExportFormat::Json | ExportFormat::Xlsx => format.to_owned(),
    }
}

/// 창의 내용.
pub struct TaskForm {
    task: SavedTask,
    place: ShownPlace,
    name: Entity<InputState>,
    /// 실행할 SQL. SQL로 하는 작업에만 있다.
    sql: Option<Entity<TextareaState>>,
    /// 만들 파일. 파일을 만드는 작업에만 있다.
    output: Option<Entity<OutputFields>>,
    problem: Option<SharedString>,
    /// 파일에 쓰는 중이다.
    saving: bool,
    _subscriptions: Vec<Subscription>,
}

impl TaskForm {
    pub fn new(
        task: SavedTask,
        place: ShownPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = task.name.clone();
        let name = cx.new(|cx| InputState::new(window, cx).default_value(name));
        name.update(cx, |input, cx| input.focus(window, cx));
        let sql = task_sql(&task.job).map(str::to_owned).map(|sql| {
            cx.new(|cx| {
                let mut input = TextareaState::new(window, cx);
                input.set_value(sql, window, cx);
                input
            })
        });
        let output = task_output(&task.job)
            .map(|(output, extension)| (output.clone(), extension))
            .map(|(output, extension)| {
                cx.new(|cx| OutputFields::new(output, extension, window, cx))
            });
        // 고친 뒤에도 남아 있는 오류는 지금 값이 틀렸다는 말로 읽힌다.
        let mut subscriptions = vec![cx.subscribe(&name, Self::typed)];
        subscriptions.extend(sql.iter().map(|sql| cx.subscribe(sql, Self::typed)));
        subscriptions.extend(
            output
                .iter()
                .map(|fields| cx.observe(fields, |form, _, cx| form.clear_problem(cx))),
        );
        Self {
            task,
            place,
            name,
            sql,
            output,
            problem: None,
            saving: false,
            _subscriptions: subscriptions,
        }
    }

    fn typed<T: 'static>(&mut self, _: Entity<T>, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) {
            self.clear_problem(cx);
        }
    }

    fn clear_problem(&mut self, cx: &mut Context<Self>) {
        if self.problem.take().is_some() {
            cx.notify();
        }
    }

    /// 칸에 있는 대로의 작업. 저장할 수 없으면 이유다.
    pub fn task(&self, cx: &App) -> Result<SavedTask, Text> {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return Err(NO_NAME_TEXT);
        }
        let mut task = SavedTask {
            name,
            ..self.task.clone()
        };
        if let Some(input) = &self.sql {
            set_task_sql(&mut task.job, input.read(cx).value().to_string());
            if let Some(problem) = sql_problem(&task.job, self.place.dialect) {
                return Err(problem);
            }
        }
        if let Some(fields) = &self.output {
            let output = fields.read(cx).output(cx)?;
            match &mut task.job {
                TaskJob::Export(export) => export.output = output,
                TaskJob::Backup(backup) => backup.output = output,
                TaskJob::Script(_) | TaskJob::ImportCsv(_) => {}
            }
        }
        Ok(task)
    }

    pub fn set_problem(&mut self, problem: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.problem = Some(problem.into());
        self.saving = false;
        cx.notify();
    }

    pub fn set_saving(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        self.saving = true;
        cx.notify();
    }

    fn render_sql(&self, cx: &App) -> Option<Div> {
        let mono = cx.theme().mono_font_family.clone();
        let input = self.sql.as_ref()?;
        Some(
            v_flex().gap_1().child(Label::new("SQL").text_xs()).child(
                div()
                    .id("task-form-sql")
                    .test_support()
                    .font_family(mono)
                    .child(
                        Textarea::new(input)
                            .h(px(200.))
                            .aria_label(tr!("실행할 SQL", "SQL to run")),
                    ),
            ),
        )
    }
}

/// SQL로 하는 작업의 SQL.
pub fn task_sql(job: &TaskJob) -> Option<&str> {
    match job {
        TaskJob::Script(script) => Some(&script.sql),
        TaskJob::Export(export) => Some(&export.sql),
        TaskJob::ImportCsv(_) | TaskJob::Backup(_) => None,
    }
}

fn set_task_sql(job: &mut TaskJob, sql: String) {
    match job {
        TaskJob::Script(script) => script.sql = sql,
        TaskJob::Export(export) => export.sql = sql,
        TaskJob::ImportCsv(_) | TaskJob::Backup(_) => {}
    }
}

impl Render for TaskForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let place = self.place.name.clone();
        let export = match &self.task.job {
            TaskJob::Export(export) => Some(export),
            TaskJob::Script(_) | TaskJob::ImportCsv(_) | TaskJob::Backup(_) => None,
        };
        let format = export.map(|export| {
            let line = SharedString::from(format_line(export));
            h_flex()
                .gap_2()
                .items_center()
                .child(form_label(tr!("형식", "Format")))
                .child(value_line("task-form-format", line.clone(), line))
        });
        let notes = export
            .map(|_| (Tone::Plain, EXPORT_NOTE_TEXT.get().to_owned()))
            .into_iter()
            .collect();
        dialog_body()
            .child(place_line(
                ("task-form-place", "task-form-tag"),
                self.place.tag,
                place,
                cx,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(form_label(NAME_LABEL.get()))
                    .child(
                        div()
                            .id("task-form-name")
                            .test_support()
                            .flex_1()
                            .child(single_line_input(&self.name).aria_label(NAME_LABEL.get())),
                    ),
            )
            .children(format)
            .children(self.output.clone())
            .children(self.render_sql(cx))
            .child(render_notes(notes, cx))
            .children(render_problem(self.problem.as_ref(), cx))
    }
}

/// 창을 연다. `저장`을 누르면 `on_save`를 부른다. 창을 닫는 일은 부른 쪽이 한다.
pub fn open_task_form(
    form: &Entity<TaskForm>,
    kind: TaskFormKind,
    on_save: impl Fn(&Entity<TaskForm>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let form = form.clone();
    let on_save = Rc::new(on_save);
    open_dialog(window, cx, move |dialog, _, cx| {
        let saving = form.read(cx).saving;
        let save = {
            let (form, on_save) = (form.clone(), Rc::clone(&on_save));
            Button::new("task-form-save")
                .primary()
                .label(tr!("저장", "Save"))
                .disabled(saving)
                .on_click(move |_, window, cx| on_save(&form, window, cx))
        };
        dialog
            .title(match kind {
                TaskFormKind::New => tr!("작업으로 저장", "Save as task"),
                TaskFormKind::Edit => tr!("작업 편집", "Edit task"),
            })
            .overlay_closable(false)
            .w(px(560.))
            .child(form.clone())
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("task-form-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| {
                                close_finished(window, cx);
                            }),
                    )
                    .child(save),
            ))
            .on_ok(|_, _, _| false)
    });
}

#[cfg(test)]
mod tests {
    use dadb_config::{ExportTask, FileNaming, OutputFile, ScriptTask, TaskJob};
    use dadb_core::{CsvEncoding, CsvSeparator, ExportFormat, SqlDialect};

    use super::{NO_SQL_TEXT, ONE_QUERY_TEXT, SECRET_TEXT, sql_problem};

    /// 비밀번호 값은 막고, 매개변수로 바꾸면 저장할 수 있다.
    #[test]
    fn passwords_are_not_saved() {
        let problem = |sql: &str| {
            let job = TaskJob::Script(ScriptTask { sql: sql.into() });
            sql_problem(&job, SqlDialect::Postgres)
        };
        assert_eq!(problem(" \n"), Some(NO_SQL_TEXT));
        assert_eq!(problem("SELECT 'x' FROM t"), None);
        assert_eq!(
            problem("SELECT 1; ALTER ROLE app PASSWORD 'pw'"),
            Some(SECRET_TEXT)
        );
        assert_eq!(problem("ALTER ROLE app PASSWORD :password"), None);
        assert_eq!(problem("SELECT 1; DELETE FROM t"), None);
    }

    /// 내보내기는 읽는 문장 하나만 된다. 뒤의 `;`와 주석은 상관없다.
    #[test]
    fn an_export_holds_one_query() {
        let problem = |sql: &str| {
            let job = TaskJob::Export(ExportTask {
                sql: sql.into(),
                format: ExportFormat::Csv,
                separator: CsvSeparator::Comma,
                encoding: CsvEncoding::Utf8,
                table: String::new(),
                output: OutputFile {
                    folder: "/tmp".into(),
                    name: "t".into(),
                    naming: FileNaming::Dated,
                },
            });
            sql_problem(&job, SqlDialect::Postgres)
        };
        assert_eq!(problem("SELECT * FROM t WHERE a = :a; -- 끝"), None);
        assert_eq!(problem("SELECT 1; SELECT 2"), Some(ONE_QUERY_TEXT));
        assert_eq!(problem("DELETE FROM t"), Some(ONE_QUERY_TEXT));
        assert_eq!(problem("-- 주석뿐"), Some(ONE_QUERY_TEXT));
        assert_eq!(problem(""), Some(NO_SQL_TEXT));
    }
}
