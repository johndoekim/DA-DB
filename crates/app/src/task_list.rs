//! 저장한 작업의 목록 창(#179). 실행하고 고치고 지운다. 파일에서 읽고 쓰는 일과 실행은 화면([`crate::main_view`])이 한다.

use std::path::Path;
use std::rc::Rc;

use dadb_config::{ConnectionTag, SavedTask, TaskId, TaskJob};
use dadb_core::{BackupScope, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};

use crate::confirm_dialog::{close_finished, production_tag};
use crate::dialog_style::{dialog_body, open_dialog};
use crate::transfer::render_problem;

/// 목록의 한 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRow {
    pub task: Rc<SavedTask>,
    /// 연결의 지금 이름. 지웠으면 저장할 때의 이름이다.
    pub connection: String,
    pub tag: ConnectionTag,
    /// 실행할 수 없는 이유.
    pub blocked: Option<SharedString>,
}

/// 화면에 알리는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskListEvent {
    Run(Rc<SavedTask>),
    Edit(Rc<SavedTask>),
    Remove(TaskId),
}

enum Content {
    Loading,
    Rows(Vec<TaskRow>),
    /// 읽지 못했다.
    Failed(SharedString),
}

/// 창의 내용.
pub struct TaskList {
    content: Content,
    /// 지울지 묻는 작업.
    removing: Option<TaskId>,
    problem: Option<SharedString>,
}

impl EventEmitter<TaskListEvent> for TaskList {}

/// 종류의 이름.
pub fn kind_label(job: &TaskJob) -> &'static str {
    match job {
        TaskJob::Script(_) => tr!("스크립트", "Script"),
        TaskJob::Export(_) => tr!("내보내기", "Export"),
        TaskJob::ImportCsv(_) => tr!("CSV 가져오기", "CSV import"),
        TaskJob::Backup(_) => tr!("백업", "Backup"),
    }
}

/// 무엇을 하는 작업인지 한 줄로.
fn detail(job: &TaskJob) -> String {
    match job {
        TaskJob::Script(script) => one_line(&script.sql),
        TaskJob::Export(export) => one_line(&export.sql),
        TaskJob::ImportCsv(import) => format!(
            "{} → {}.{}",
            file_name(&import.file),
            import.schema,
            import.relation
        ),
        TaskJob::Backup(backup) => match &backup.scope {
            BackupScope::Database => tr!("데이터베이스 전체", "The whole database").to_owned(),
            BackupScope::Schema(schema) => schema.clone(),
            BackupScope::Relation { schema, name } => format!("{schema}.{name}"),
        },
    }
}

/// 줄바꿈과 이어진 공백을 한 칸으로 줄인 앞부분.
fn one_line(sql: &str) -> String {
    const SHOWN_CHARS: usize = 200;
    let mut line = String::new();
    for word in sql.split_whitespace() {
        if line.chars().count() > SHOWN_CHARS {
            break;
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    line.chars().take(SHOWN_CHARS).collect()
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

impl TaskList {
    pub fn new() -> Self {
        Self {
            content: Content::Loading,
            removing: None,
            problem: None,
        }
    }

    /// 읽은 목록이나 읽지 못한 이유를 보인다. 이름순이다.
    pub fn set_rows(&mut self, rows: Result<Vec<TaskRow>, String>, cx: &mut Context<Self>) {
        self.content = match rows {
            Ok(mut rows) => {
                rows.sort_by_cached_key(|row| (row.task.name.to_lowercase(), row.task.id.0));
                Content::Rows(rows)
            }
            Err(problem) => Content::Failed(problem.into()),
        };
        self.removing = None;
        self.problem = None;
        cx.notify();
    }

    pub fn set_problem(&mut self, problem: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.problem = Some(problem.into());
        cx.notify();
    }

    fn ask_remove(&mut self, id: Option<TaskId>, cx: &mut Context<Self>) {
        self.removing = id;
        cx.notify();
    }

    fn render_row(ix: usize, row: &TaskRow, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let (task, id) = (Rc::clone(&row.task), row.task.id);
        let kind = kind_label(&task.job);
        let place = format!("{kind} · {} · {}", row.connection, detail(&task.job));
        let about = h_flex()
            .gap_2()
            .items_center()
            .when(row.tag == ConnectionTag::Production, |line| {
                line.child(production_tag(("task-tag", ix), cx))
            })
            .child(
                Label::new(place)
                    .id(("task-about", ix))
                    .text_xs()
                    .text_color(muted)
                    .truncate(),
            );
        h_flex()
            .id(("task-row", ix))
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .gap_3()
            .items_center()
            .when(ix > 0, |line| line.border_t_1().border_color(border))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        Label::new(task.name.clone())
                            .id(("task-name", ix))
                            .font_weight(FontWeight::MEDIUM)
                            .truncate(),
                    )
                    .child(about)
                    .when_some(row.blocked.clone(), |column, reason| {
                        column.child(Label::new(reason).id(("task-blocked", ix)).text_xs())
                    }),
            )
            .child(
                Button::new(("task-run", ix))
                    .small()
                    .label(tr!("실행", "Run"))
                    .disabled(row.blocked.is_some())
                    .on_click({
                        let task = Rc::clone(&task);
                        cx.listener(move |_, _, _, cx| {
                            cx.emit(TaskListEvent::Run(Rc::clone(&task)));
                        })
                    }),
            )
            .child(
                Button::new(("task-edit", ix))
                    .small()
                    .ghost()
                    .label(tr!("편집…", "Edit…"))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(TaskListEvent::Edit(Rc::clone(&task)));
                    })),
            )
            .child(
                Button::new(("task-remove", ix))
                    .small()
                    .ghost()
                    .label(tr!("삭제", "Delete"))
                    .on_click(cx.listener(move |list, _, _, cx| list.ask_remove(Some(id), cx))),
            )
            .into_any_element()
    }

    /// 지울지 묻는 줄. 그 작업의 줄 자리에 보인다.
    fn render_removing(row: &TaskRow, cx: &mut Context<Self>) -> AnyElement {
        let id = row.task.id;
        let name = &row.task.name;
        let question = tr_format!("\"{name}\"을(를) 삭제할까요?", "Delete \"{name}\"?");
        h_flex()
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .gap_3()
            .items_center()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(question).id("task-remove-question").truncate()),
            )
            .child(
                Button::new("task-remove-cancel")
                    .small()
                    .label(tr!("취소", "Cancel"))
                    .on_click(cx.listener(|list, _, _, cx| list.ask_remove(None, cx))),
            )
            .child(
                Button::new("task-remove-confirm")
                    .small()
                    .danger()
                    .label(tr!("삭제", "Delete"))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(TaskListEvent::Remove(id));
                    })),
            )
            .into_any_element()
    }
}

impl Render for TaskList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let state = |text: SharedString| {
            Label::new(text)
                .id("tasks-state")
                .text_color(muted)
                .into_any_element()
        };
        let content = match &self.content {
            Content::Loading => state(tr!("불러오는 중입니다", "Loading").into()),
            Content::Failed(problem) => state(problem.clone()),
            Content::Rows(rows) if rows.is_empty() => state(
                tr!(
                    "저장한 작업이 없습니다. 실행 메뉴의 '작업으로 저장'에서 만드세요",
                    "No saved tasks. Create one with 'Save as task' in the Run menu"
                )
                .into(),
            ),
            Content::Rows(rows) => {
                let rows: Vec<AnyElement> = rows
                    .iter()
                    .enumerate()
                    .map(|(ix, row)| {
                        if self.removing == Some(row.task.id) {
                            Self::render_removing(row, cx)
                        } else {
                            Self::render_row(ix, row, cx)
                        }
                    })
                    .collect();
                v_flex()
                    .id("tasks")
                    .max_h(px(420.))
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .overflow_y_scroll()
                    .children(rows)
                    .into_any_element()
            }
        };
        dialog_body()
            .child(content)
            .children(render_problem(self.problem.as_ref(), cx))
    }
}

/// 목록 창을 연다.
pub fn open_task_list(list: &Entity<TaskList>, window: &mut Window, cx: &mut App) {
    let list = list.clone();
    open_dialog(window, cx, move |dialog, _, _| {
        dialog
            .title(tr!("저장한 작업", "Saved tasks"))
            .w(px(680.))
            .child(list.clone())
            .footer(
                DialogFooter::new().child(
                    Button::new("tasks-close")
                        .label(tr!("닫기", "Close"))
                        .on_click(|_, window, cx| {
                            close_finished(window, cx);
                        }),
                ),
            )
            .on_ok(|_, _, _| false)
    });
}

#[cfg(test)]
mod tests {
    use super::one_line;

    #[test]
    fn sql_fits_in_one_line() {
        assert_eq!(one_line("  SELECT *\r\n\tFROM t\n\n;"), "SELECT * FROM t ;");
        assert_eq!(one_line(" \n"), "");
        assert_eq!(one_line(&"가".repeat(5000)).chars().count(), 200);
    }
}
