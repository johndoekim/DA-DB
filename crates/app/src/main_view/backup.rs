//! 백업과 복원(#171): 트리에서 고른 것의 창을 열고, 창을 숨긴 동안 진행을 화면 아래에 보이고, 끝나면 알린다.
//!
//! 도구가 연결을 따로 맺어 에디터와 트리는 그대로 쓴다. 한 번에 하나만 한다. 앱은 연결한 뒤 비밀번호를 들고 있지 않아, 창을 열기
//! 전에 키체인에서 다시 읽거나 묻는다.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use dadb_config::{BackupTask, ConnectionTag, Settings, TaskJob};
use dadb_core::{BackupScope, BackupTools, BackupUnit, Target, Text, tr};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    SharedString, Styled as _, Subscription, Task, Window, div, px,
};

use super::{ConnectRequest, MainView, OnPrepared, Prepared, TabKey, Waiting, first_of};
use crate::backup_dialog::{
    BackupEvent, BackupForm, BackupPlace, BackupStart, EndResult, Purpose, ask_restore_file,
    open_backup,
};
use crate::confirm_dialog::{FocusOnDialog, close_finished, confirm_footer};
use crate::connection_panel::BackupRequest;
use crate::dialog_style::open_dialog;
use crate::live::{ConnectLabel, LiveConnection, LiveKey};
use crate::note::push_note;
use crate::settings::{AppSettings, save_settings};
use crate::tunnel::TunnelRequest;

/// 앱을 닫을 때 도구가 멈추고 만들던 파일을 지우기까지 기다리는 한도.
const STOP_WAIT: Duration = Duration::from_secs(2);

const BUSY_TEXT: Text = Text::new(
    "백업이나 복원은 한 번에 하나만 합니다. 끝난 뒤 다시 하세요",
    "Only one backup or restore runs at a time. Try again after it finishes",
);
const DISCONNECTED_TEXT: Text = Text::new(
    "연결이 끊겼거나 바뀌었습니다. 연결한 뒤 다시 하세요",
    "The connection was closed or changed. Connect and try again",
);
/// 연결한 뒤 연결 설정을 고쳤다. 도구는 고친 설정으로 연결하므로 트리에 보이는 서버와 다를 수 있다.
const EDITED_TEXT: Text = Text::new(
    "연결한 뒤 연결 설정이 바뀌었습니다. 다시 연결한 뒤 하세요",
    "The connection settings changed after connecting. Reconnect and try again",
);
const DIALOG_OPEN_TEXT: Text = Text::new(
    "다른 창이 떠 있어 열지 못했습니다. 그 창을 닫고 다시 하세요",
    "Could not open because another dialog is open. Close it and try again",
);

/// 백업과 복원의 상태.
#[derive(Default)]
pub(super) struct Backups {
    /// 떠 있거나 숨긴 창. 고르는 화면이나 끝난 화면을 닫으면 버린다.
    form: Option<(Entity<BackupForm>, [Subscription; 2])>,
    /// 창을 열기 전에 비밀값을 얻는 작업.
    pub(super) preparing: Option<Task<()>>,
    /// 마지막으로 백업한 폴더. 앱을 끄면 잊는다.
    folder: Option<PathBuf>,
}

impl MainView {
    /// 백업이나 복원 창을 연다. 복원은 파일을 먼저 고르게 한다. 도는 것이 있으면 그 창을 다시 연다.
    pub(super) fn ask_backup(
        &mut self,
        request: &BackupRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_running(window, cx) {
            return;
        }
        match request.purpose {
            Purpose::Backup => {
                self.prepare_backup(request.clone(), BackupStart::Backup, window, cx);
            }
            Purpose::Restore => self.ask_restore(request.clone(), window, cx),
        }
    }

    /// 저장한 백업(#179)을 채운 창을 연다.
    pub(super) fn open_saved_backup(
        &mut self,
        live: LiveKey,
        task: BackupTask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_running(window, cx) {
            return;
        }
        let request = BackupRequest {
            live,
            purpose: Purpose::Backup,
            scope: task.scope.clone(),
        };
        self.prepare_backup(request, BackupStart::Saved(task), window, cx);
    }

    /// 도는 백업이나 복원이 있으면 알리고 그 창을 보인다.
    fn show_running(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(form) = self.running_backup(cx) else {
            return false;
        };
        let text = BUSY_TEXT.get().to_owned();
        push_note(NotificationType::Info, "backup-busy", text, window, cx);
        show(&form, window, cx);
        true
    }

    fn ask_restore(&mut self, request: BackupRequest, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self.profile_of(request.live, cx);
        let Some(driver) = profile.and_then(|profile| self.driver_of(&profile).cloned()) else {
            return;
        };
        let file = ask_restore_file(driver, cx);
        cx.spawn_in(window, async move |view, cx| {
            let Some(picked) = file.await else {
                return;
            };
            view.update_in(cx, |view, window, cx| match picked {
                Ok(file) => {
                    view.prepare_backup(request, BackupStart::Restore(file), window, cx);
                }
                Err(reason) => refuse(reason.to_string(), window, cx),
            })
            .ok();
        })
        .detach();
    }

    /// 도구가 연결하는 데 쓸 비밀값을 얻고 창을 연다.
    fn prepare_backup(
        &mut self,
        request: BackupRequest,
        start: BackupStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(generation) = self.connected(request.live).map(|live| live.generation) else {
            refuse(DISCONNECTED_TEXT.get().to_owned(), window, cx);
            return;
        };
        let waiting = Waiting::Backup(request.live);
        let then: OnPrepared = Rc::new(move |view, prepared, window, cx| {
            let connect = match prepared {
                Prepared::Ready(connect) => connect,
                Prepared::BadPath(_, reason) => return refuse(reason, window, cx),
                Prepared::DialogOpen(_) => {
                    return refuse(DIALOG_OPEN_TEXT.get().to_owned(), window, cx);
                }
            };
            match view.backup_place(&request, generation, connect) {
                Ok(place) => view.open_backup_form(place, start.clone(), window, cx),
                Err(reason) => refuse(reason.get().to_owned(), window, cx),
            }
        });
        self.prepare_request(waiting, then, window, cx);
    }

    fn connected(&self, key: LiveKey) -> Option<&LiveConnection> {
        self.live(key).filter(|live| live.session.is_some())
    }

    /// 백업할 것과 도구가 연결하는 방법. `generation`은 메뉴를 누른 때의 연결이다.
    fn backup_place(
        &self,
        request: &BackupRequest,
        generation: u64,
        connect: ConnectRequest,
    ) -> Result<BackupPlace, Text> {
        let live = self
            .connected(request.live)
            .filter(|live| live.generation == generation)
            .ok_or(DISCONNECTED_TEXT)?;
        let session = live.session.as_ref().ok_or(DISCONNECTED_TEXT)?;
        let Target::Network(target) = connect.config.target else {
            return Err(DISCONNECTED_TEXT);
        };
        if connect.label.target != live.label.target {
            return Err(EDITED_TEXT);
        }
        let unit = connect.driver.backup_tools().map(BackupTools::unit);
        Ok(BackupPlace {
            live: request.live,
            name: place_name(&live.label, &target.database, unit, &request.scope).into(),
            tag: tag_of(&live.label, &connect.label),
            scope: request.scope.clone(),
            tunnel: connect.tunnel.map(|config| TunnelRequest {
                opener: self.tunnels.clone(),
                config,
            }),
            transport: session.transport(),
            server: session.server_version(),
            driver: connect.driver,
            target,
        })
    }

    fn open_backup_form(
        &mut self,
        place: BackupPlace,
        start: BackupStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 비밀값을 얻는 사이 다른 창이 떴으면 그 위에 띄우지 않는다.
        if window.has_active_dialog(cx) {
            refuse(DIALOG_OPEN_TEXT.get().to_owned(), window, cx);
            return;
        }
        let driver = place.driver.id();
        let settings = AppSettings::get(cx).settings;
        let folders = (
            settings.tool_folders.get(driver).cloned(),
            self.backups.folder.clone(),
        );
        let form = cx.new(|cx| BackupForm::new(place, start, folders, window, cx));
        let events = cx.subscribe_in(&form, window, move |view, form, event, window, cx| {
            view.on_backup_event(driver, form, event, window, cx);
        });
        // 화면 아래의 줄에 진행을 보인다.
        let changes = cx.observe(&form, |_, _, cx| cx.notify());
        self.backups.form = Some((form.clone(), [events, changes]));
        open_backup(&form, window, cx);
    }

    fn on_backup_event(
        &mut self,
        driver: &'static str,
        form: &Entity<BackupForm>,
        event: &BackupEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BackupEvent::ToolFolder(folder) => {
                self.remember_tool_folder(driver, folder.clone(), cx);
            }
            BackupEvent::SaveFolder(folder) => self.backups.folder = Some(folder.clone()),
            BackupEvent::SaveTask(task) => {
                let (live, name) = (form.read(cx).live(), task.output.name.clone());
                let job = TaskJob::Backup(task.clone());
                self.ask_task_name(Some(live), &name, job, window, cx);
            }
            BackupEvent::Hidden if form.read(cx).is_running() => {}
            BackupEvent::Hidden => self.forget_backup(cx),
            BackupEvent::Ended(result) => {
                let view = form.read(cx);
                let (live, purpose) = (view.live(), view.purpose());
                // 창이 떠 있으면 창에 결과가 보인다.
                if let Some(text) = view.bar_text() {
                    let kind = match result {
                        EndResult::Done => NotificationType::Success,
                        EndResult::Partial => NotificationType::Warning,
                        EndResult::Cancelled => NotificationType::Info,
                        EndResult::Failed => NotificationType::Error,
                    };
                    push_note(kind, "backup-ended", text, window, cx);
                }
                if purpose == Purpose::Restore {
                    // 실패했어도 앞부분이 남았을 수 있다.
                    self.panel
                        .update(cx, |panel, cx| panel.refresh_all(live, cx));
                }
            }
        }
    }

    fn forget_backup(&mut self, cx: &mut Context<Self>) {
        self.backups.form = None;
        cx.notify();
    }

    /// 고른 도구 폴더를 설정에 남긴다. 쓰지 못해도 이 실행에는 쓰인다.
    fn remember_tool_folder(
        &mut self,
        driver: &'static str,
        folder: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let mut settings: Settings = AppSettings::get(cx).settings;
        settings.tool_folders.insert(driver.to_owned(), folder);
        save_settings(self.settings_store.as_ref(), settings, cx).detach();
    }

    /// 열려 있거나 숨긴 창.
    #[cfg(test)]
    pub(super) fn backup_form(&self) -> Option<Entity<BackupForm>> {
        self.backups.form.as_ref().map(|(form, _)| form.clone())
    }

    /// 도는 백업이나 복원의 창.
    pub(super) fn running_backup(&self, cx: &App) -> Option<Entity<BackupForm>> {
        let (form, _) = self.backups.form.as_ref()?;
        form.read(cx).is_running().then(|| form.clone())
    }

    /// 도는 백업을 멈춘다. 만들던 파일을 지울 때까지, 길어도 [`STOP_WAIT`]까지 기다린다.
    pub(super) fn stop_backup(
        &mut self,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = ()> + use<> {
        let stopping = self
            .running_backup(cx)
            .and_then(|form| form.update(cx, |form, _| form.stop()));
        let limit = cx.background_executor().timer(STOP_WAIT);
        async move {
            if let Some(stopping) = stopping {
                first_of(stopping, limit).await;
            }
        }
    }

    /// 앱을 닫기 전에, 도는 백업이 있으면 멈춰도 되는지 묻는다.
    pub(super) fn close_past_backup(
        &mut self,
        discards: Vec<TabKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.running_backup(cx) else {
            self.begin_close(&discards, window, cx);
            return;
        };
        let text = match form.read(cx).purpose() {
            Purpose::Backup => tr!(
                "백업이 끝나지 않았습니다. 닫으면 백업을 중단하고 만들던 파일을 지웁니다",
                "A backup is still running. Closing stops it and deletes the unfinished file"
            ),
            Purpose::Restore => tr!(
                "복원이 끝나지 않았습니다. 닫으면 복원을 중단합니다",
                "A restore is still running. Closing stops it"
            ),
        };
        let view = cx.entity().downgrade();
        let focus = FocusOnDialog::new();
        open_dialog(window, cx, move |dialog, window, cx| {
            focus.keep(window, cx);
            let (view, discards) = (view.clone(), discards.clone());
            let footer = DialogFooter::new()
                .child(
                    Button::new("backup-stop-cancel")
                        .label(tr!("취소", "Cancel"))
                        .on_click(|_, window, cx| {
                            close_finished(window, cx);
                        }),
                )
                .child(
                    Button::new("backup-stop-close")
                        .danger()
                        .label(tr!("중단하고 닫기", "Stop and close"))
                        .on_click(move |_, window, cx| {
                            close_finished(window, cx);
                            view.update(cx, |view, cx| view.begin_close(&discards, window, cx))
                                .ok();
                        }),
                );
            dialog
                .title(tr!("끝나지 않은 작업", "Unfinished work"))
                .w(px(440.))
                .child(Label::new(text).id("backup-stop-text"))
                .footer(confirm_footer(footer))
                .on_ok(|_, _, _| false)
        });
    }

    /// 숨긴 백업이 있으면 `work` 아래에 진행이나 결과를 보이는 줄을 둔다.
    pub(super) fn with_backup_bar(&self, work: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let form = self.backups.form.as_ref().map(|(form, _)| form.read(cx));
        let Some((text, ended)) = form.and_then(|form| {
            let result = form.result().map(|(result, _)| result);
            Some((form.bar_text()?, result))
        }) else {
            return work;
        };
        let theme = cx.theme();
        let (border, color) = (
            theme.border,
            match ended {
                Some(EndResult::Failed) => theme.danger,
                Some(EndResult::Partial) => theme.warning,
                Some(EndResult::Done | EndResult::Cancelled) | None => theme.foreground,
            },
        );
        let bar = h_flex()
            .flex_none()
            .px_2()
            .py_1()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(border)
            .child(
                div().flex_1().min_w_0().child(
                    Label::new(SharedString::from(text))
                        .id("backup-bar")
                        .text_color(color)
                        .truncate(),
                ),
            )
            .child(
                Button::new("backup-bar-open")
                    .small()
                    .label(tr!("열기", "Open"))
                    .on_click(cx.listener(|view, _, window, cx| {
                        if let Some((form, _)) = &view.backups.form {
                            show(&form.clone(), window, cx);
                        }
                    })),
            )
            .when(ended.is_some(), |bar| {
                bar.child(
                    Button::new("backup-bar-close")
                        .small()
                        .ghost()
                        .label(tr!("닫기", "Close"))
                        .on_click(cx.listener(|view, _, _, cx| view.forget_backup(cx))),
                )
            });
        v_flex()
            .size_full()
            .child(div().flex_1().min_h_0().child(work))
            .child(bar)
            .into_any_element()
    }
}

/// 숨긴 창을 다시 연다. 다른 창이 떠 있으면 그대로 둔다.
fn show(form: &Entity<BackupForm>, window: &mut Window, cx: &mut App) {
    if !window.has_active_dialog(cx) {
        open_backup(form, window, cx);
    }
}

fn refuse(reason: String, window: &mut Window, cx: &mut App) {
    push_note(
        NotificationType::Error,
        "backup-refused",
        reason,
        window,
        cx,
    );
}

/// 창에 보일 연결과 대상의 이름. 스키마가 곧 DB인 DB에서는 에디터가 고른 DB를 붙이지 않는다. 대상과 헷갈린다.
fn place_name(
    label: &ConnectLabel,
    database: &str,
    unit: Option<BackupUnit>,
    scope: &BackupScope,
) -> String {
    let connection = match unit {
        Some(BackupUnit::Database) => label.shown(Some(database)),
        Some(BackupUnit::Schema) | None => label.name.clone(),
    };
    match scope {
        BackupScope::Database => connection,
        BackupScope::Schema(schema) => format!("{connection} · {schema}"),
        BackupScope::Relation { schema, name } => format!("{connection} · {schema}.{name}"),
    }
}

/// 연결한 뒤 운영 표시를 켰거나 껐을 수 있다. 어느 쪽이든 운영이면 운영으로 보인다.
fn tag_of(connected: &ConnectLabel, saved: &ConnectLabel) -> ConnectionTag {
    if connected.tag == ConnectionTag::Production {
        connected.tag
    } else {
        saved.tag
    }
}
