//! 유지보수 작업(#177)을 실행하기 전의 확인 창. 무슨 일이 일어나는지와 실행할 SQL을 보이고, 고를 것이 있으면 고른다.
//!
//! 실행은 화면([`crate::main_view`])이 새 SQL 탭에서 한다. Enter로는 실행되지 않는다.

use std::rc::Rc;

use dadb_config::ConnectionTag;
use dadb_core::{
    CommitMode, DesignFeature, MaintenanceEffect, MaintenanceTarget, MaintenanceTool, SqlDialect,
    begins_implicitly, supports, tr,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Entity, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, px,
};

use crate::confirm_dialog::{FocusOnDialog, close_finished, confirm_footer};
use crate::dialog_style::{dialog_body, open_dialog};
use crate::live::LiveKey;
use crate::transfer::{Tone, place_line, render_notes, render_problem};

/// 유지보수 작업을 해 달라는 요청. 트리 메뉴가 낸다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaintenanceRequest {
    pub live: LiveKey,
    pub tool: MaintenanceTool,
    pub target: MaintenanceTarget,
    /// 종류와 이름, 있는 자리(`테이블 public.orders`).
    pub title: String,
}

/// 작업할 연결.
#[derive(Debug, Clone)]
pub struct MaintenancePlace {
    /// 창을 열 때의 연결 번호. 그사이 다시 연결했으면 실행하지 않는다.
    pub generation: u64,
    pub connection: String,
    pub tag: ConnectionTag,
    pub dialect: SqlDialect,
    pub commit: CommitMode,
}

/// 창의 내용.
pub struct MaintenanceForm {
    place: MaintenancePlace,
    request: MaintenanceRequest,
    /// 켠 선택의 낱말. 도구에 적힌 순서다.
    chosen: Vec<&'static str>,
    problem: Option<SharedString>,
}

impl MaintenanceForm {
    pub fn new(place: MaintenancePlace, request: MaintenanceRequest) -> Self {
        Self {
            place,
            request,
            chosen: Vec::new(),
            problem: None,
        }
    }

    pub fn place(&self) -> &MaintenancePlace {
        &self.place
    }

    pub fn live(&self) -> LiveKey {
        self.request.live
    }

    /// 지금 고른 대로의 문장. 다른 문장을 이어 쓸 수 있게 `;`로 끝낸다.
    pub fn sql(&self) -> Option<String> {
        let sql = (self.request.tool.sql)(&self.request.target, &self.chosen)?;
        Some(format!("{sql};"))
    }

    pub fn set_problem(&mut self, problem: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.problem = Some(problem.into());
        cx.notify();
    }

    fn choose(&mut self, word: &'static str, on: bool, cx: &mut Context<Self>) {
        let options = self.request.tool.options.iter().map(|option| option.word);
        self.chosen = options
            .filter(|&other| {
                if other == word {
                    on
                } else {
                    self.chosen.contains(&other)
                }
            })
            .collect();
        self.problem = None;
        cx.notify();
    }

    fn notes(&self, sql: &str) -> Vec<(Tone, String)> {
        let tool = &self.request.tool;
        let tone = match tool.effect {
            MaintenanceEffect::KeepsRows => Tone::Plain,
            MaintenanceEffect::DeletesRows => Tone::Warning,
        };
        let chosen = tool
            .options
            .iter()
            .filter(|option| self.chosen.contains(&option.word))
            .filter_map(|option| Some((Tone::Warning, option.note?.get().to_owned())));
        let dialect = self.place.dialect;
        let waits_for_commit = self.place.commit == CommitMode::Manual
            && supports(dialect, DesignFeature::Transaction)
            && begins_implicitly(sql, dialect);
        let saved = if waits_for_commit {
            let text = tr!(
                "커밋하거나 롤백할 때까지 트랜잭션에 남습니다",
                "Stays in the transaction until you commit or roll back"
            );
            Some((Tone::Plain, text.to_owned()))
        } else {
            (tool.effect == MaintenanceEffect::DeletesRows).then(|| {
                let text = tr!(
                    "실행하면 바로 저장되고 되돌릴 수 없습니다",
                    "Saved at once and cannot be undone"
                );
                (Tone::Warning, text.to_owned())
            })
        };
        std::iter::once((tone, tool.about.get().to_owned()))
            .chain(chosen)
            .chain(saved)
            .collect()
    }
}

impl Render for MaintenanceForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (mono, muted) = (theme.mono_font_family.clone(), theme.muted_foreground);
        let place = format!("{} · {}", self.place.connection, self.request.title);
        let sql = self.sql().unwrap_or_default();
        let options = self.request.tool.options;
        dialog_body()
            .child(place_line(
                ("maintenance-place", "maintenance-tag"),
                self.place.tag,
                place,
                cx,
            ))
            .when(!options.is_empty(), |body| {
                body.child(v_flex().gap_2().children(options.iter().enumerate().map(
                    |(ix, option)| {
                        let word = option.word;
                        Checkbox::new(("maintenance-option", ix))
                            .label(format!("{}({word})", option.label.get()))
                            .checked(self.chosen.contains(&word))
                            .on_click(cx.listener(move |form, on: &bool, _, cx| {
                                form.choose(word, *on, cx);
                            }))
                    },
                )))
            })
            .child(
                Label::new(sql.clone())
                    .id("maintenance-sql")
                    .font_family(mono)
                    .text_color(muted),
            )
            .child(render_notes(self.notes(&sql), cx))
            .children(render_problem(self.problem.as_ref(), cx))
    }
}

/// 창을 연다. 실행 단추를 누르면 `on_run`을 부른다. 창을 닫는 일은 부른 쪽이 한다.
pub fn open_maintenance(
    form: &Entity<MaintenanceForm>,
    on_run: impl Fn(&Entity<MaintenanceForm>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let form = form.clone();
    let on_run = Rc::new(on_run);
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let tool = form.read(cx).request.tool;
        let run = {
            let (form, on_run) = (form.clone(), Rc::clone(&on_run));
            Button::new("maintenance-run").on_click(move |_, window, cx| on_run(&form, window, cx))
        };
        let run = match tool.effect {
            MaintenanceEffect::KeepsRows => run.primary().label(tr!("실행", "Run")),
            MaintenanceEffect::DeletesRows => {
                run.danger().label(tr!("모든 행 삭제", "Delete all rows"))
            }
        };
        dialog
            .title(tool.label.get())
            .w(px(560.))
            .child(form.clone())
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("maintenance-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| {
                                close_finished(window, cx);
                            }),
                    )
                    .child(run),
            ))
            .on_ok(|_, _, _| false)
    });
}
