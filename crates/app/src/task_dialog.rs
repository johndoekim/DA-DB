//! 작업을 저장하고 고치는 창(#179). 이름과 실행할 SQL을 고친다.
//!
//! 파일에 쓰는 일은 화면([`crate::main_view`])이 한다. 작업 파일은 평문이라 비밀번호일 수 있는 값이 든 SQL은 저장하지 않는다.

use std::rc::Rc;

use dadb_config::{ConnectionTag, SavedTask, TaskJob};
use dadb_core::{SqlDialect, Text, mask_secrets, tr};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, TestSupportExt as _, Window, div, px,
};

use crate::confirm_dialog::{close_finished, confirm_footer};
use crate::dialog_style::{dialog_body, open_dialog};
use crate::single_line::single_line_input;
use crate::transfer::{place_line, render_problem};

const NAME_LABEL: Text = Text::new("작업 이름", "Task name");
const NO_NAME_TEXT: Text = Text::new("작업 이름을 입력하세요", "Enter a name for the task");
const NO_SQL_TEXT: Text = Text::new("실행할 SQL을 입력하세요", "Enter the SQL to run");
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

/// 저장할 수 있는 SQL인지. 아니면 이유다.
fn sql_problem(sql: &str, dialect: SqlDialect) -> Option<Text> {
    if sql.trim().is_empty() {
        Some(NO_SQL_TEXT)
    } else {
        (*mask_secrets(sql, dialect) != *sql).then_some(SECRET_TEXT)
    }
}

/// 창의 내용.
pub struct TaskForm {
    task: SavedTask,
    place: ShownPlace,
    name: Entity<InputState>,
    /// 실행할 SQL. SQL로 하는 작업에만 있다.
    sql: Option<Entity<TextareaState>>,
    problem: Option<SharedString>,
    /// 파일에 쓰는 중이다.
    saving: bool,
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
        Self {
            task,
            place,
            name,
            sql,
            problem: None,
            saving: false,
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
            let sql = input.read(cx).value().to_string();
            if let Some(problem) = sql_problem(&sql, self.place.dialect) {
                return Err(problem);
            }
            set_task_sql(&mut task.job, sql);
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
        dialog_body()
            .child(place_line(
                ("task-form-place", "task-form-tag"),
                self.place.tag,
                place,
                cx,
            ))
            .child(
                v_flex()
                    .gap_1()
                    .child(Label::new(NAME_LABEL.get()).text_xs())
                    .child(
                        div()
                            .id("task-form-name")
                            .test_support()
                            .child(single_line_input(&self.name).aria_label(NAME_LABEL.get())),
                    ),
            )
            .children(self.render_sql(cx))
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
    use dadb_core::SqlDialect;

    use super::{NO_SQL_TEXT, SECRET_TEXT, sql_problem};

    /// 비밀번호 값은 막고, 매개변수로 바꾸면 저장할 수 있다.
    #[test]
    fn passwords_are_not_saved() {
        let problem = |sql| sql_problem(sql, SqlDialect::Postgres);
        assert_eq!(problem(" \n"), Some(NO_SQL_TEXT));
        assert_eq!(problem("SELECT 'x' FROM t"), None);
        assert_eq!(
            problem("SELECT 1; ALTER ROLE app PASSWORD 'pw'"),
            Some(SECRET_TEXT)
        );
        assert_eq!(problem("ALTER ROLE app PASSWORD :password"), None);
    }
}
