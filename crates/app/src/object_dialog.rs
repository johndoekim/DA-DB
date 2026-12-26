//! 객체 하나의 이름을 바꾸거나 지우는 창(#172). 실행할 문장을 보이고 확인받는다. 실행은 [`crate::alter_dialog`]의 길을 쓴다.

use std::sync::Arc;

use dadb_core::{
    DesignFeature, DropTarget, ObjectInfo, ObjectScope, RelationKind, SqlDialect, Text, drop_sql,
    rename_relation_sql, supports, tr, tr_format,
};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};

use crate::alter_dialog::{
    AlterActions, AlterForm, AlterPlace, Execution, RunButton, RunTone, open_alter, rename_warning,
    render_running, run_notes, script,
};
use crate::choice::LABEL_WIDTH;
use crate::dialog_style::dialog_body;
use crate::live::LiveKey;
use crate::session::AlterJob;
use crate::single_line::single_line_input;
use crate::transfer::{Tone, place_line, render_notes, render_problem};

const NEW_NAME: Text = Text::new("새 이름", "New name");

/// 트리에서 고른 객체.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlterTarget {
    Relation {
        schema: Arc<str>,
        name: Arc<str>,
        kind: RelationKind,
    },
    /// 스키마(`relation`이 `None`)나 관계 아래의 객체.
    Object {
        schema: Arc<str>,
        relation: Option<Arc<str>>,
        object: Box<ObjectInfo>,
    },
}

impl AlterTarget {
    pub fn drop_target(&self) -> DropTarget<'_> {
        match self {
            Self::Relation { schema, name, kind } => DropTarget::Relation {
                schema,
                name,
                kind: *kind,
            },
            Self::Object {
                schema,
                relation,
                object,
            } => DropTarget::Object {
                scope: match relation {
                    Some(relation) => ObjectScope::Relation { schema, relation },
                    None => ObjectScope::Schema(schema),
                },
                object,
            },
        }
    }

    /// 이름을 `new`로 바꾸는 문장. 바꿀 수 없는 객체면 `None`이다.
    pub fn rename_sql(&self, new: &str, dialect: SqlDialect) -> Option<String> {
        match self {
            Self::Relation { schema, name, kind } => {
                rename_relation_sql((schema, name), *kind, new, dialect)
            }
            Self::Object { .. } => None,
        }
    }
}

/// 객체에 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectWork {
    Rename,
    Drop,
}

/// 객체의 이름을 바꾸거나 지우라는 요청. 트리 메뉴가 낸다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectRequest {
    pub live: LiveKey,
    pub work: ObjectWork,
    pub target: AlterTarget,
    /// 종류와 이름, 있는 자리(`테이블 public.orders`, `인덱스 orders_pkey · public.orders`).
    pub title: String,
}

/// 창의 내용.
pub struct ObjectForm {
    place: AlterPlace,
    target: AlterTarget,
    title: String,
    choice: Choice,
    execution: Execution,
}

/// 할 일과 고른 것.
enum Choice {
    Rename {
        name: Entity<InputState>,
        /// 칸의 글. 문장을 만들 때 쓴다.
        new: String,
        _typed: Subscription,
    },
    Drop {
        /// 이 객체를 쓰는 객체도 지운다(`CASCADE`).
        cascade: bool,
    },
}

impl ObjectForm {
    pub fn new(
        place: AlterPlace,
        request: ObjectRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let choice = match (&request.work, &request.target) {
            (ObjectWork::Rename, AlterTarget::Relation { name, .. }) => {
                let old = name.to_string();
                let name = cx.new(|cx| InputState::new(window, cx).default_value(old.clone()));
                Choice::Rename {
                    _typed: cx.subscribe(&name, |form, input, event: &InputEvent, cx| {
                        if let (InputEvent::Change, Choice::Rename { new, .. }) =
                            (event, &mut form.choice)
                        {
                            *new = input.read(cx).value().to_string();
                            form.execution.clear_problem();
                            cx.notify();
                        }
                    }),
                    name,
                    new: old,
                }
            }
            _ => Choice::Drop { cascade: false },
        };
        Self {
            place,
            target: request.target,
            title: request.title,
            choice,
            execution: Execution::default(),
        }
    }

    /// 지금 고른 대로의 문장.
    fn statement(&self) -> Option<String> {
        let dialect = self.place.dialect;
        match &self.choice {
            Choice::Drop { cascade } => drop_sql(self.target.drop_target(), dialect, *cascade),
            Choice::Rename { new, .. } => {
                let AlterTarget::Relation { name, .. } = &self.target else {
                    return None;
                };
                let new = new.trim();
                (!new.is_empty() && *new != **name)
                    .then(|| self.target.rename_sql(new, dialect))
                    .flatten()
            }
        }
    }

    fn notes(&self) -> Vec<(Tone, String)> {
        let warning = match (&self.choice, &self.target) {
            (
                Choice::Drop { .. },
                AlterTarget::Relation {
                    kind: RelationKind::Table | RelationKind::PartitionedTable,
                    ..
                },
            ) => Some(tr!(
                "테이블에 든 행도 모두 삭제됩니다",
                "All rows in the table are deleted too"
            )),
            (Choice::Rename { .. }, _) => rename_warning(self.place.dialect),
            (Choice::Drop { .. }, _) => None,
        };
        warning
            .map(|text| (Tone::Warning, text.to_owned()))
            .into_iter()
            .chain(run_notes(&self.place, 1))
            .collect()
    }

    fn render_choice(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let cascades = supports(self.place.dialect, DesignFeature::Cascade);
        match &self.choice {
            Choice::Rename { name, .. } => h_flex()
                .gap_2()
                .items_center()
                .child(div().w(LABEL_WIDTH).flex_none().child(NEW_NAME.get()))
                .child(
                    div()
                        .flex_1()
                        .child(single_line_input(name).aria_label(NEW_NAME.get())),
                ),
            Choice::Drop { cascade } => h_flex().when(cascades, |row| {
                row.child(
                    Checkbox::new("alter-cascade")
                        .label(tr!(
                            "이 객체를 쓰는 다른 객체도 함께 삭제(CASCADE)",
                            "Also delete the objects that depend on it (CASCADE)"
                        ))
                        .checked(*cascade)
                        .on_click(cx.listener(|form, checked: &bool, _, cx| {
                            form.choice = Choice::Drop { cascade: *checked };
                            form.execution.clear_problem();
                            cx.notify();
                        })),
                )
            }),
        }
    }
}

impl AlterForm for ObjectForm {
    fn place(&self) -> &AlterPlace {
        &self.place
    }

    fn title(&self) -> SharedString {
        match self.choice {
            Choice::Rename { .. } => tr!("이름 바꾸기", "Rename").into(),
            Choice::Drop { .. } => tr!("객체 삭제", "Delete object").into(),
        }
    }

    fn execution(&self) -> &Execution {
        &self.execution
    }

    fn execution_mut(&mut self) -> &mut Execution {
        &mut self.execution
    }

    fn job(&self) -> Option<AlterJob> {
        Some(AlterJob {
            statements: vec![self.statement()?],
            seen: None,
        })
    }

    fn run_button(&self) -> RunButton {
        match self.choice {
            Choice::Rename { .. } => RunButton {
                label: tr!("이름 바꾸기", "Rename"),
                tone: RunTone::Plain,
            },
            Choice::Drop { .. } => RunButton {
                label: tr!("삭제", "Delete"),
                tone: RunTone::Danger,
            },
        }
    }

    fn done_text(&self) -> String {
        let title = &self.title;
        match &self.choice {
            Choice::Rename { new, .. } => {
                let new = new.trim();
                tr_format!(
                    "이름을 바꿨습니다: {title} → {new}",
                    "Renamed: {title} → {new}"
                )
            }
            Choice::Drop { .. } => tr_format!("삭제했습니다: {title}", "Deleted: {title}"),
        }
    }

    fn first_focus(&self, cx: &App) -> Option<FocusHandle> {
        match &self.choice {
            Choice::Rename { name, .. } => Some(name.focus_handle(cx)),
            Choice::Drop { .. } => None,
        }
    }
}

impl Render for ObjectForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.execution.is_running() {
            return render_running(&self.execution, cx);
        }
        let theme = cx.theme();
        let (mono, muted) = (theme.mono_font_family.clone(), theme.muted_foreground);
        let place = format!("{} · {}", self.place.connection, self.title);
        let sql = self.statement().map(|statement| script(&[statement]));
        dialog_body()
            .child(place_line(
                ("alter-place", "alter-tag"),
                self.place.tag,
                place,
                cx,
            ))
            .child(self.render_choice(cx))
            .children(sql.map(|sql| {
                Label::new(sql)
                    .id("alter-sql")
                    .font_family(mono)
                    .text_color(muted)
            }))
            .child(render_notes(self.notes(), cx))
            .children(render_problem(self.execution.problem(), cx))
            .into_any_element()
    }
}

/// 창을 연다.
pub fn open_object(
    form: &Entity<ObjectForm>,
    actions: AlterActions<ObjectForm>,
    window: &mut Window,
    cx: &mut App,
) {
    open_alter(form, actions, px(560.), window, cx);
}
