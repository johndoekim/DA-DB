//! 백업과 복원 창의 그리기(#171).

use dadb_core::{BackupCaution, tool_fit, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};

use super::text::{caution_text, fit_text, missing_text, option_label};
use super::{
    BackupForm, Cancel, Consent, EndResult, Ending, Purpose, RestoreFile, Running, Shown, Stage,
    ToolState, Work, shown_name, title,
};
use crate::backup::find::ChosenFolder;
use crate::choice::{form_label, select_row, value_line};
use crate::confirm_dialog::{FocusOnDialog, close_finished, confirm_footer};
use crate::dialog_style::{dialog_body, footer_gap, open_dialog};
use crate::object_panel::bytes_text;
use crate::output_file::example_path;
use crate::transfer::{Tone, percent, place_line, render_notes, render_problem};

/// 도구의 줄을 보이는 자리의 높이. 넘으면 스크롤한다.
const MESSAGES_HEIGHT: Pixels = px(180.);

impl BackupForm {
    fn render_setup(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = dialog_body();
        let body = match &self.work {
            Work::Backup {
                format_select,
                content_select,
                format,
                output,
                ..
            } => {
                let formats = self.tools().map_or(0, |tools| tools.formats().len());
                body.child(
                    v_flex()
                        .gap_2()
                        .when(formats > 1, |rows| {
                            rows.child(select_row(
                                tr!("형식", "Format"),
                                "backup-format",
                                format_select,
                            ))
                        })
                        .child(select_row(
                            tr!("담을 것", "Contents"),
                            "backup-content",
                            content_select,
                        ))
                        .children(output.as_ref().map(|output| {
                            let path = example_path(output, format.extension());
                            let path = SharedString::from(path.display().to_string());
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(form_label(tr!("만들 파일", "File to create")))
                                .child(value_line("backup-output", path.clone(), path))
                        })),
                )
            }
            Work::Restore { file, .. } => body.child(Self::render_file(file, cx)),
        };
        body.children(self.render_options(cx))
            .child(self.render_tool(cx))
            .child(render_notes(self.notes(), cx))
            .children(self.render_consent(cx))
            .children(render_problem(self.shown_problem().as_ref(), cx))
            .into_any_element()
    }

    fn render_file(file: &RestoreFile, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (path, name) = (file.path.display().to_string(), shown_name(&file.path));
        let size = bytes_text(file.size);
        h_flex()
            .gap_2()
            .items_center()
            .child(form_label(tr!("파일", "File")))
            .child(value_line(
                "backup-file",
                format!("{name} ({size})").into(),
                path.into(),
            ))
            .child(
                Button::new("backup-pick")
                    .small()
                    .label(tr!("다른 파일…", "Another file…"))
                    .on_click(cx.listener(|form, _, _, cx| form.pick_file(cx))),
            )
    }

    fn render_options(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.options.is_empty() {
            return None;
        }
        let purpose = self.purpose();
        let boxes = self.options.iter().enumerate().map(|(ix, (option, on))| {
            let option = *option;
            Checkbox::new(("backup-option", ix))
                .label(option_label(option, purpose))
                .checked(*on)
                .on_click(cx.listener(move |form, checked: &bool, _, cx| {
                    form.set_option(option, *checked);
                    cx.notify();
                }))
        });
        let boxes: Vec<_> = boxes.collect();
        Some(
            h_flex()
                .items_start()
                .gap_2()
                .child(form_label(tr!("선택 항목", "Options")))
                .child(v_flex().flex_1().gap_1().children(boxes)),
        )
    }

    /// 쓸 도구와, 다른 폴더의 도구를 고르는 단추.
    fn render_tool(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let line = match &self.tool {
            ToolState::Searching(_) => Label::new(tr!("찾는 중…", "Searching…"))
                .id("backup-tool")
                .text_color(muted)
                .into_any_element(),
            ToolState::Found { search, .. } => {
                if let Some(tool) = &search.tool {
                    let path = SharedString::from(tool.path.display().to_string());
                    let text = format!("{} · {path}", tool.version);
                    value_line("backup-tool", text.into(), path).into_any_element()
                } else {
                    let programs = self
                        .tools()
                        .map_or(&[][..], |tools| tools.programs(self.task()));
                    Label::new(missing_text(programs, self.place.driver.name()))
                        .id("backup-tool")
                        .flex_1()
                        .min_w_0()
                        .text_color(danger)
                        .into_any_element()
                }
            }
        };
        h_flex()
            .gap_2()
            .items_center()
            .child(form_label(tr!("도구", "Tool")))
            .child(div().flex_1().min_w_0().child(line))
            .child(
                Button::new("backup-tool-folder")
                    .small()
                    .label(tr!("다른 폴더…", "Another folder…"))
                    .disabled(matches!(self.tool, ToolState::Searching(_)))
                    .on_click(cx.listener(|_, _, window, cx| Self::pick_tool_folder(window, cx))),
            )
    }

    /// 시작하기 전에 알릴 것.
    fn notes(&self) -> Vec<(Tone, String)> {
        let mut notes = Vec::new();
        if let ToolState::Found {
            search,
            asked: Some(folder),
        } = &self.tool
            && search.folder == ChosenFolder::Empty
        {
            let folder = folder.display();
            notes.push((
                Tone::Warning,
                tr_format!(
                    "고른 폴더에 이 도구가 없습니다: {folder}",
                    "The chosen folder does not have this tool: {folder}"
                ),
            ));
        }
        if let (Some(tool), Some(server)) = (self.found_tool(), self.place.server) {
            let fit = tool_fit(tool.version, Some(server));
            let text = fit_text(fit, tool.version, server, self.purpose());
            notes.extend(text.map(|text| (Tone::Warning, text)));
        }
        let task = self.task();
        notes.extend(self.cautions().into_iter().map(|caution| {
            let tone = match caution {
                BackupCaution::LeavesOutOthers | BackupCaution::UndoesAll => Tone::Plain,
                BackupCaution::RunsLocalCommands
                | BackupCaution::MayDropTables
                | BackupCaution::DropsFirst
                | BackupCaution::KeepsPart => Tone::Warning,
            };
            (tone, caution_text(caution, task).to_owned())
        }));
        notes
    }

    /// 복원이면 데이터가 바뀌는 것을 확인하는 칸.
    fn render_consent(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let Work::Restore { consent, .. } = &self.work else {
            return None;
        };
        let name = &self.place.name;
        Some(
            Checkbox::new("backup-consent")
                .label(tr_format!(
                    "{name}의 데이터가 바뀌는 것을 확인했습니다",
                    "I understand that this changes the data in {name}"
                ))
                .checked(*consent == Consent::Given)
                .on_click(cx.listener(|form, checked: &bool, _, cx| {
                    if let Work::Restore { consent, .. } = &mut form.work {
                        *consent = if *checked {
                            Consent::Given
                        } else {
                            Consent::Missing
                        };
                    }
                    cx.notify();
                })),
        )
    }

    fn shown_problem(&self) -> Option<SharedString> {
        self.problem
            .clone()
            .or_else(|| Some(self.refusal()?.to_string().into()))
    }

    fn render_running(&self, running: &Running, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let cancelling = running.cancel == Cancel::Sent;
        let read = match &self.work {
            Work::Backup { .. } => None,
            // 다 읽은 뒤에도 서버가 인덱스를 만들고 커밋하느라 오래 걸릴 수 있다.
            Work::Restore { file, .. } => {
                (running.bytes < file.size).then(|| percent(running.bytes, file.size))
            }
        };
        let text = if cancelling {
            tr!("취소하는 중…", "Canceling…").to_owned()
        } else {
            self.progress_text(running)
        };
        let last = self.messages.back().cloned().unwrap_or_default();
        dialog_body()
            .child(
                Progress::new("backup-progress")
                    .value(read.unwrap_or_default())
                    .loading(cancelling || read.is_none())
                    .accessibility_label(tr!("진행", "Progress")),
            )
            .child(Label::new(text).id("backup-running"))
            .child(
                Label::new(last)
                    .id("backup-last-message")
                    .text_xs()
                    .text_color(muted)
                    .truncate(),
            )
            .into_any_element()
    }

    fn render_ending(&self, ending: &Ending, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let color = match ending.result {
            EndResult::Done | EndResult::Cancelled => theme.foreground,
            EndResult::Partial => theme.warning,
            EndResult::Failed => theme.danger,
        };
        dialog_body()
            .child(
                Label::new(ending.text.clone())
                    .id("backup-end")
                    .text_color(color),
            )
            .children(self.render_messages(cx))
            .into_any_element()
    }

    /// 도구가 쓴 줄. 없으면 아무것도 그리지 않는다.
    fn render_messages(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        if self.messages.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let all: Vec<&str> = self.messages.iter().map(AsRef::as_ref).collect();
        let all = all.join("\n");
        let lines = self.messages.iter().enumerate().map(|(ix, line)| {
            Label::new(line.clone())
                .id(("backup-message", ix))
                .text_xs()
        });
        let heading = h_flex()
            .items_center()
            .child(
                Label::new(tr!("도구의 메시지", "Messages from the tool"))
                    .text_xs()
                    .text_color(muted),
            )
            .child(footer_gap())
            .child(
                Button::new("backup-copy-messages")
                    .small()
                    .ghost()
                    .label(tr!("모두 복사", "Copy all"))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(all.clone()));
                    }),
            );
        Some(
            v_flex().gap_1().child(heading).child(
                div()
                    .id("backup-messages")
                    .max_h(MESSAGES_HEIGHT)
                    .p_2()
                    .border_1()
                    .border_color(border)
                    .rounded_sm()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(lines),
            ),
        )
    }
}

impl Render for BackupForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let place = &self.place;
        let place = place_line(
            ("backup-place", "backup-production"),
            place.tag,
            place.name.to_string(),
            cx,
        );
        let label = match self.purpose() {
            Purpose::Backup => tr!("백업할 것", "Back up"),
            Purpose::Restore => tr!("복원할 곳", "Restore to"),
        };
        let stage = match &self.stage {
            Stage::Setup => self.render_setup(cx),
            Stage::Running(running) => self.render_running(running, cx),
            Stage::Ended(ending) => self.render_ending(ending, cx),
        };
        dialog_body()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(form_label(label))
                    .child(place),
            )
            .child(stage)
    }
}

/// 창을 연다. Esc와 닫기는 창만 닫는다. 도는 일은 뒤에서 계속되고, 취소는 단추로만 한다. Enter는 아무것도 하지 않는다.
pub fn open_backup(form: &Entity<BackupForm>, window: &mut Window, cx: &mut App) {
    form.update(cx, |form, cx| {
        form.shown = Shown::Open;
        cx.notify();
    });
    let title = title(form.read(cx).purpose());
    let content = form.clone();
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let hidden = content.clone();
        dialog
            .title(title)
            .overlay_closable(false)
            .w(px(640.))
            .child(content.clone())
            .footer(confirm_footer(footer(&content, cx)))
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| {
                hidden.update(cx, BackupForm::hide);
                true
            })
    });
}

/// 창을 닫는 단추. 도는 중이면 숨기기다.
fn close_button(id: &'static str, label: &'static str, form: &Entity<BackupForm>) -> Button {
    let form = form.clone();
    Button::new(id).label(label).on_click(move |_, window, cx| {
        close_finished(window, cx);
        form.update(cx, BackupForm::hide);
    })
}

/// 단계에 맞는 단추 줄.
fn footer(form: &Entity<BackupForm>, cx: &App) -> DialogFooter {
    let state = form.read(cx);
    let act = |act: fn(&mut BackupForm, &mut Context<BackupForm>)| {
        let form = form.clone();
        move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| form.update(cx, act)
    };
    let footer = DialogFooter::new();
    match &state.stage {
        Stage::Setup => {
            let save_task = (state.purpose() == Purpose::Backup).then(|| {
                Button::new("backup-save-task")
                    .label(tr!("작업으로 저장…", "Save as task…"))
                    .on_click(act(BackupForm::save_task))
            });
            let start = match state.purpose() {
                Purpose::Backup if state.output().is_some() => Button::new("backup-start")
                    .primary()
                    .label(tr!("백업", "Back up"))
                    .on_click(act(BackupForm::start_saved)),
                Purpose::Backup => Button::new("backup-start")
                    .primary()
                    .label(tr!("저장 위치 고르기…", "Choose where to save…"))
                    .on_click(act(BackupForm::choose_place)),
                Purpose::Restore => Button::new("backup-start")
                    .danger()
                    .label(tr!("복원", "Restore"))
                    .on_click(act(BackupForm::restore)),
            };
            footer
                .children(save_task)
                .child(footer_gap())
                .child(close_button("backup-close", tr!("취소", "Cancel"), form))
                .child(start.disabled(!state.can_start()))
        }
        Stage::Running(running) => footer
            .child(
                Button::new("backup-cancel")
                    .label(tr!("취소", "Cancel"))
                    .disabled(running.cancel == Cancel::Sent)
                    .on_click(act(BackupForm::cancel)),
            )
            .child(footer_gap())
            .child(close_button("backup-hide", tr!("숨기기", "Hide"), form).primary()),
        Stage::Ended(ending) => {
            let close = close_button("backup-close", tr!("닫기", "Close"), form).primary();
            let left = match (ending.result, ending.made.clone()) {
                (EndResult::Failed | EndResult::Cancelled, _) => Some(
                    Button::new("backup-again")
                        .label(tr!("다시 설정", "Change settings"))
                        .on_click(act(BackupForm::set_up_again)),
                ),
                (EndResult::Done | EndResult::Partial, Some(made)) => Some(
                    Button::new("backup-open-folder")
                        .label(tr!("폴더 열기", "Open folder"))
                        .on_click(move |_, _, cx| cx.reveal_path(&made)),
                ),
                (EndResult::Done | EndResult::Partial, None) => None,
            };
            footer.children(left).child(footer_gap()).child(close)
        }
    }
}
