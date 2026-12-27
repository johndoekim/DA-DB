//! 백업과 복원 창(#171). 고르는 화면, 도는 동안의 진행, 결과를 차례로 보인다.
//!
//! 오래 걸릴 수 있어 도는 동안 창을 숨길 수 있다. 폼은 화면([`crate::main_view`])이 들고 있어 숨겨도 일은 계속되고, 다시 열면
//! 그대로 보인다. 도구를 찾고 돌리는 일은 [`crate::backup`]이 한다.

mod text;
mod view;

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dadb_config::{BackupTask, ConnectionTag, FileNaming, OutputFile, SavedOption};
use dadb_core::{
    BackupCaution, BackupContent, BackupFormat, BackupOption, BackupScope, BackupTools, Driver,
    NetworkTarget, ProductVersion, Text, ToolEndpoint, ToolJob, ToolRefusal, ToolTask, Transport,
    tr_format,
};
use gpui_kit::{
    Context, Entity, EventEmitter, PathPromptOptions, ScrollHandle, SharedString, Subscription,
    Task, Window,
};
use tokio::sync::mpsc::UnboundedReceiver;

use self::text::{Undone, content_label, end_text, format_label, lost_text, progress_text};
pub use self::text::{title, unreadable_text};
pub use self::view::open_backup;
use crate::backup::find::{ChosenFolder, Search, Tool, find_tool};
use crate::backup::run::{
    KEPT_LINES, RunEnd, RunEvent, RunFailure, RunningTool, ToolRun, start as start_tool,
};
use crate::backup::tool_text;
use crate::choice::{LabelSelect, choice_select};
use crate::diagnostics::{self, Event};
use crate::export::check_target;
use crate::live::LiveKey;
use crate::output_file::{safe_file_name, target_path};
use crate::runtime;
use crate::tunnel::TunnelRequest;

/// 파일의 형식을 알아보려고 읽는 크기.
const HEAD_BYTES: u64 = 512;

const FILE_PROMPT: Text = Text::new("복원할 백업 파일", "Backup file to restore");
const FOLDER_PROMPT: Text = Text::new("도구가 있는 폴더", "Folder with the tools");

const CONTENTS: [BackupContent; 3] = [
    BackupContent::All,
    BackupContent::Structure,
    BackupContent::Data,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Backup,
    Restore,
}

/// 백업할 것이나 복원할 곳과, 도구가 거기에 연결하는 방법.
pub struct BackupPlace {
    pub live: LiveKey,
    /// 연결과 대상의 이름.
    pub name: SharedString,
    pub tag: ConnectionTag,
    pub scope: BackupScope,
    pub driver: Arc<dyn Driver>,
    pub target: NetworkTarget,
    pub tunnel: Option<TunnelRequest>,
    /// 앱이 맺은 연결이 실제로 암호화되었는지.
    pub transport: Transport,
    pub server: Option<ProductVersion>,
}

/// 복원할 파일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreFile {
    pub path: PathBuf,
    pub size: u64,
    pub format: BackupFormat,
}

/// 창을 열 때 정해진 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupStart {
    /// 새로 백업한다.
    Backup,
    /// 저장한 작업(#179)대로 백업한다. 고른 것의 처음 값이고, 시작하면 저장 창 없이 정해 둔 파일에 쓴다.
    Saved(BackupTask),
    /// 이 파일을 복원한다.
    Restore(RestoreFile),
}

/// 창이 하는 일과 거기서 고른 것.
enum Work {
    Backup {
        format: BackupFormat,
        content: BackupContent,
        format_select: Entity<LabelSelect>,
        content_select: Entity<LabelSelect>,
        /// 저장한 작업이 정해 둔 파일. 없으면 시작할 때 고르게 한다.
        output: Option<OutputFile>,
    },
    Restore {
        file: RestoreFile,
        consent: Consent,
    },
}

/// 데이터가 바뀌는 것을 확인했는지. 확인해야 복원할 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Consent {
    Missing,
    Given,
}

/// 쓸 도구.
enum ToolState {
    /// 찾는 중. 버리면 그만둔다.
    Searching(#[expect(dead_code, reason = "들고 있어야 찾기를 계속한다")] Task<()>),
    /// `asked`는 먼저 본 폴더다.
    Found {
        search: Search,
        asked: Option<PathBuf>,
    },
}

/// 창의 단계.
enum Stage {
    Setup,
    Running(Running),
    Ended(Ending),
}

struct Running {
    tool: RunningTool,
    _events: Task<()>,
    started: Instant,
    elapsed: Duration,
    /// 백업이면 만든 크기, 복원이면 읽은 크기.
    bytes: u64,
    cancel: Cancel,
    file: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cancel {
    None,
    Sent,
}

struct Ending {
    text: SharedString,
    result: EndResult,
    /// 만든 파일.
    made: Option<PathBuf>,
}

/// 끝난 모양.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndResult {
    Done,
    /// 끝까지 갔지만 실패한 문장이 있다.
    Partial,
    Failed,
    Cancelled,
}

/// 창이 떠 있는지. 숨긴 동안에도 일은 계속된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Open,
    Hidden,
}

/// 화면에 알리는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupEvent {
    /// 이 폴더의 도구를 골랐다. 기억한다.
    ToolFolder(PathBuf),
    /// 이 폴더에 백업한다. 다음 저장 창을 여기서 연다.
    SaveFolder(PathBuf),
    /// 도구가 서버에서 일을 시작했다가 끝났다.
    Ended(EndResult),
    /// 고른 것을 작업으로 저장한다.
    SaveTask(BackupTask),
    /// 창을 닫거나 숨겼다.
    Hidden,
}

/// 백업이나 복원 창의 내용.
pub struct BackupForm {
    place: BackupPlace,
    work: Work,
    /// 지금 고를 수 있는 선택 항목과 켰는지.
    options: Vec<(BackupOption, bool)>,
    tool: ToolState,
    /// 기억한 도구 폴더. 도구를 여기서 먼저 찾는다.
    tool_folder: Option<PathBuf>,
    /// 저장 창을 열 폴더.
    save_folder: Option<PathBuf>,
    stage: Stage,
    /// 시작하지 못한 까닭이나 고른 파일을 쓸 수 없는 까닭.
    problem: Option<SharedString>,
    /// 도구가 쓴 줄. 오래된 줄부터 버린다.
    messages: VecDeque<SharedString>,
    scroll: ScrollHandle,
    shown: Shown,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<BackupEvent> for BackupForm {}

impl BackupForm {
    /// `start`대로 백업하거나 복원하는 창이다. 만들자마자 도구를 찾는다.
    pub fn new(
        place: BackupPlace,
        start: BackupStart,
        (tool_folder, save_folder): (Option<PathBuf>, Option<PathBuf>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = Vec::new();
        let (saved, file) = match start {
            BackupStart::Backup => (None, None),
            BackupStart::Saved(task) => (Some(task), None),
            BackupStart::Restore(file) => (None, Some(file)),
        };
        let saved_options = saved.as_ref().map(|task| task.options.clone());
        let work = if let Some(file) = file {
            Work::Restore {
                file,
                consent: Consent::Missing,
            }
        } else {
            let tools = place.driver.backup_tools();
            let (work, watchers) = Self::backup_work(tools, saved, window, cx);
            subscriptions.extend(watchers);
            work
        };
        let mut form = Self {
            place,
            work,
            options: Vec::new(),
            tool: ToolState::Found {
                search: NOTHING_FOUND,
                asked: None,
            },
            tool_folder,
            save_folder,
            stage: Stage::Setup,
            problem: None,
            messages: VecDeque::new(),
            scroll: ScrollHandle::new(),
            shown: Shown::Hidden,
            _subscriptions: subscriptions,
        };
        form.refresh_options();
        if let Some(saved) = saved_options {
            for (option, on) in &mut form.options {
                *on = saved.contains(&SavedOption(*option));
            }
        }
        form.search(form.tool_folder.clone(), cx);
        form
    }

    /// 백업에서 고를 것의 처음 값과 선택 상자. `saved`는 저장한 작업이다.
    fn backup_work(
        tools: Option<&dyn BackupTools>,
        saved: Option<BackupTask>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Work, [Subscription; 2]) {
        let formats = tools.map_or(&[][..], BackupTools::formats);
        let first = formats.first().copied().unwrap_or(BackupFormat::Sql);
        let (format, content, output) = match saved {
            Some(task) => (task.format, task.content, Some(task.output)),
            None => (first, BackupContent::All, None),
        };
        // 작업 파일을 손으로 고쳤으면 이 DB에 없는 형식일 수 있다.
        let format = if formats.contains(&format) {
            format
        } else {
            first
        };
        let (format_select, on_format) = choice_select(
            formats,
            Some(format),
            format_label,
            |form: &mut Self, chosen, _, _| {
                if let Work::Backup { format, .. } = &mut form.work {
                    *format = chosen;
                    form.refresh_options();
                }
            },
            window,
            cx,
        );
        let (content_select, on_content) = choice_select(
            &CONTENTS,
            Some(content),
            content_label,
            |form: &mut Self, chosen, _, _| {
                if let Work::Backup { content, .. } = &mut form.work {
                    *content = chosen;
                    form.refresh_options();
                }
            },
            window,
            cx,
        );
        let work = Work::Backup {
            format,
            content,
            format_select,
            content_select,
            output,
        };
        (work, [on_format, on_content])
    }

    /// 형식 상자에서 고르는 일. 창을 빌리지 않은 채로 불러야 고른 것이 창에 온다.
    #[cfg(test)]
    pub fn format_picker(
        &self,
    ) -> impl FnOnce(BackupFormat, &mut Window, &mut gpui_kit::App) + use<> {
        let (Work::Backup { format_select, .. }, Some(tools)) = (&self.work, self.tools()) else {
            panic!("백업 창이 아니다");
        };
        let (select, formats) = (format_select.clone(), tools.formats());
        move |format, window, cx| {
            crate::choice::confirm(&select, formats, format, format_label, window, cx);
        }
    }

    pub fn purpose(&self) -> Purpose {
        match self.work {
            Work::Backup { .. } => Purpose::Backup,
            Work::Restore { .. } => Purpose::Restore,
        }
    }

    pub fn live(&self) -> LiveKey {
        self.place.live
    }

    fn tools(&self) -> Option<&dyn BackupTools> {
        self.place.driver.backup_tools()
    }

    fn task(&self) -> ToolTask {
        match &self.work {
            Work::Backup {
                format, content, ..
            } => ToolTask::Backup {
                format: *format,
                content: *content,
            },
            Work::Restore { file, .. } => ToolTask::Restore {
                format: file.format,
            },
        }
    }

    fn job(&self) -> ToolJob {
        ToolJob {
            task: self.task(),
            scope: self.place.scope.clone(),
            options: self
                .options
                .iter()
                .filter(|(_, on)| *on)
                .map(|(option, _)| *option)
                .collect(),
        }
    }

    /// 고를 수 있는 선택 항목을 다시 정한다. 앞에서도 있던 항목은 고른 대로 둔다.
    fn refresh_options(&mut self) {
        let offered = self.tools().map_or(&[][..], |tools| {
            tools.options(self.task(), &self.place.scope)
        });
        let kept = |option: BackupOption| {
            let known = self.options.iter().find(|(known, _)| *known == option);
            known.map(|(_, on)| *on)
        };
        self.options = offered
            .iter()
            .map(|(option, initial)| (*option, kept(*option).unwrap_or(*initial)))
            .collect();
    }

    fn set_option(&mut self, option: BackupOption, on: bool) {
        for (known, state) in &mut self.options {
            if *known == option {
                *state = on;
            }
        }
    }

    /// 도구를 찾는다. `folder`를 먼저 본다. 거기 있으면 그 폴더를 기억하게 한다.
    fn search(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        let driver = Arc::clone(&self.place.driver);
        let search = find_tool(driver, self.task(), folder.clone(), self.place.server);
        let searching = cx.spawn(async move |form, cx| {
            let found = match runtime::spawn(search) {
                Ok(search) => search.await,
                Err(_) => None,
            };
            form.update(cx, |form, cx| {
                form.found(found.unwrap_or(NOTHING_FOUND), folder, cx);
            })
            .ok();
        });
        self.tool = ToolState::Searching(searching);
    }

    fn found(&mut self, search: Search, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        if search.folder == ChosenFolder::Used
            && folder != self.tool_folder
            && let Some(folder) = &folder
        {
            self.tool_folder = Some(folder.clone());
            cx.emit(BackupEvent::ToolFolder(folder.clone()));
        }
        self.tool = ToolState::Found {
            search,
            asked: folder,
        };
        cx.notify();
    }

    /// 찾은 도구.
    fn found_tool(&self) -> Option<&Tool> {
        match &self.tool {
            ToolState::Found { search, .. } => search.tool.as_ref(),
            ToolState::Searching(_) => None,
        }
    }

    /// 이 연결 설정으로는 도구를 쓸 수 없는 까닭. 시작하기 전에 보인다.
    fn refusal(&self) -> Option<ToolRefusal> {
        /// 터널로 잇는 포트는 시작할 때 연다. 묻는 데는 어느 포트여도 된다.
        const ANY_PORT: u16 = 1;
        let version = self.found_tool()?.version;
        let endpoint = ToolEndpoint {
            target: &self.place.target,
            local_port: self.place.tunnel.as_ref().map(|_| ANY_PORT),
            transport: self.place.transport,
            text: tool_text(),
        };
        self.tools()?.command(endpoint, &self.job(), version).err()
    }

    fn cautions(&self) -> Vec<BackupCaution> {
        self.tools()
            .map_or_else(Vec::new, |tools| tools.cautions(&self.job()))
    }

    /// 지금 시작할 수 있는지.
    fn can_start(&self) -> bool {
        let agreed = match &self.work {
            Work::Backup { .. } => true,
            Work::Restore { consent, .. } => *consent == Consent::Given,
        };
        agreed && self.found_tool().is_some() && self.refusal().is_none()
    }

    /// 도구가 있는 폴더를 고르게 한다.
    fn pick_tool_folder(window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(FOLDER_PROMPT.get().into()),
        });
        cx.spawn_in(window, async move |form, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            form.update(cx, |form, cx| {
                form.search(Some(folder), cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 복원할 파일을 다시 고르게 한다.
    fn pick_file(&mut self, cx: &mut Context<Self>) {
        let file = ask_restore_file(Arc::clone(&self.place.driver), cx);
        cx.spawn(async move |form, cx| {
            let Some(picked) = file.await else {
                return;
            };
            form.update(cx, |form, cx| form.set_file(picked, cx)).ok();
        })
        .detach();
    }

    fn set_file(&mut self, picked: Result<RestoreFile, SharedString>, cx: &mut Context<Self>) {
        match picked {
            Ok(picked) => {
                let Work::Restore { file, consent } = &mut self.work else {
                    return;
                };
                // 파일이 다르면 바뀌는 것도 다르다.
                (*file, *consent) = (picked, Consent::Missing);
                self.problem = None;
                self.refresh_options();
                // 형식마다 도구가 다르다.
                self.search(self.tool_folder.clone(), cx);
            }
            Err(problem) => self.problem = Some(problem),
        }
        cx.notify();
    }

    /// 저장한 작업이 정해 둔 파일과 그 확장자.
    fn output(&self) -> Option<(&OutputFile, &'static str)> {
        match &self.work {
            Work::Backup { format, output, .. } => Some((output.as_ref()?, format.extension())),
            Work::Restore { .. } => None,
        }
    }

    /// 파일을 만들 폴더의 처음 값.
    fn first_folder(&self) -> PathBuf {
        self.save_folder
            .clone()
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// 지금 고른 것을 작업으로 저장하게 한다.
    fn save_task(&mut self, cx: &mut Context<Self>) {
        let ToolTask::Backup { format, content } = self.task() else {
            return;
        };
        let output = self.output().map(|(output, _)| output.clone());
        let ToolJob { scope, options, .. } = self.job();
        cx.emit(BackupEvent::SaveTask(BackupTask {
            format,
            content,
            options: options.into_iter().map(SavedOption).collect(),
            output: output.unwrap_or_else(|| OutputFile {
                folder: self.first_folder(),
                name: scope_name(&scope, &self.place.target.database),
                naming: FileNaming::default(),
            }),
            scope,
        }));
    }

    /// 저장한 작업이 정해 둔 파일에 백업하기 시작한다.
    fn start_saved(&mut self, cx: &mut Context<Self>) {
        let Some((output, extension)) = self.output() else {
            return;
        };
        let (output, now) = (output.clone(), chrono::Local::now().naive_local());
        let target = cx
            .background_executor()
            .spawn(async move { target_path(&output, now, extension) });
        cx.spawn(async move |form, cx| {
            let target = target.await;
            form.update(cx, |form, cx| match target {
                Ok(path) => form.start(path, cx),
                Err(problem) => {
                    form.problem = Some(problem.into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// 저장할 파일을 고르게 하고, 고르면 백업을 시작한다.
    fn choose_place(&mut self, cx: &mut Context<Self>) {
        let ToolTask::Backup { format, .. } = self.task() else {
            return;
        };
        let folder = self.first_folder();
        let now = chrono::Local::now().naive_local();
        let name = file_name(&self.place.scope, &self.place.target.database, now, format);
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |form, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            // 끝에 바꿀 수 없는 파일이면 오래 걸리는 일을 하기 전에 알린다.
            let checked = cx
                .background_executor()
                .spawn(async move { check_target(&path).map(|()| path) })
                .await;
            form.update(cx, |form, cx| match checked {
                Ok(path) => form.start(path, cx),
                Err(error) => {
                    form.problem = Some(text::unwritable_text(&error).into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// 고른 파일을 복원한다.
    fn restore(&mut self, cx: &mut Context<Self>) {
        if let Work::Restore { file, .. } = &self.work {
            self.start(file.path.clone(), cx);
        }
    }

    /// `file`에 백업하거나 `file`을 복원하기 시작한다.
    fn start(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        if !matches!(self.stage, Stage::Setup) || !self.can_start() {
            return;
        }
        let Some(tool) = self.found_tool().cloned() else {
            return;
        };
        if self.purpose() == Purpose::Backup
            && let Some(folder) = file.parent()
        {
            self.save_folder = Some(folder.to_owned());
            cx.emit(BackupEvent::SaveFolder(folder.to_owned()));
        }
        let started = start_tool(ToolRun {
            driver: Arc::clone(&self.place.driver),
            tool,
            target: self.place.target.clone(),
            tunnel: self.place.tunnel.clone(),
            transport: self.place.transport,
            job: self.job(),
            file: file.clone(),
        });
        self.messages.clear();
        match started {
            Ok((tool, events)) => {
                self.problem = None;
                self.stage = Stage::Running(Running {
                    tool,
                    _events: Self::listen(events, cx),
                    started: Instant::now(),
                    elapsed: Duration::ZERO,
                    bytes: 0,
                    cancel: Cancel::None,
                    file,
                });
            }
            Err(error) => {
                let failure = RunFailure::Start(error);
                self.problem = Some(self.end_text(&Err(failure), &file, Duration::ZERO).into());
            }
        }
        cx.notify();
    }

    /// 일의 알림을 끝날 때까지 받는다.
    fn listen(mut events: UnboundedReceiver<RunEvent>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |form, cx| {
            while let Some(event) = events.recv().await {
                let received = form.update(cx, |form, cx| match event {
                    RunEvent::Progress { bytes, messages } => form.progress(bytes, messages, cx),
                    RunEvent::Ended(result) => form.finish(Some(&result), cx),
                });
                if received.is_err() {
                    return;
                }
            }
            // 알림 없이 끊겼으면 끝난 것으로 한다. 이미 끝났으면 아무것도 하지 않는다.
            form.update(cx, |form, cx| form.finish(None, cx)).ok();
        })
    }

    fn progress(&mut self, bytes: u64, messages: Vec<String>, cx: &mut Context<Self>) {
        let Stage::Running(running) = &mut self.stage else {
            return;
        };
        (running.bytes, running.elapsed) = (bytes, running.started.elapsed());
        self.messages
            .extend(messages.into_iter().map(SharedString::from));
        let extra = self.messages.len().saturating_sub(KEPT_LINES);
        self.messages.drain(..extra);
        cx.notify();
    }

    /// 끝났다. `result`가 없으면 일이 알림 없이 끊겼다.
    fn finish(&mut self, result: Option<&Result<RunEnd, RunFailure>>, cx: &mut Context<Self>) {
        let Stage::Running(running) = &self.stage else {
            return;
        };
        let (file, elapsed) = (running.file.clone(), running.started.elapsed());
        let end = match result {
            Some(Ok(RunEnd::Done { .. })) => EndResult::Done,
            Some(Ok(RunEnd::SkippedErrors { .. })) => EndResult::Partial,
            Some(Ok(RunEnd::Cancelled)) => EndResult::Cancelled,
            Some(Err(_)) | None => EndResult::Failed,
        };
        let text = result.map_or_else(
            || lost_text().to_owned(),
            |result| self.end_text(result, &file, elapsed),
        );
        let made = self.purpose() == Purpose::Backup && end == EndResult::Done;
        self.stage = Stage::Ended(Ending {
            text: text.into(),
            result: end,
            made: made.then_some(file),
        });
        self.scroll.scroll_to_bottom();
        diagnostics::record(Event::ToolEnded {
            task: match self.purpose() {
                Purpose::Backup => "backup",
                Purpose::Restore => "restore",
            },
            result: end.name(),
            elapsed,
        });
        cx.emit(BackupEvent::Ended(end));
        cx.notify();
    }

    fn end_text(
        &self,
        result: &Result<RunEnd, RunFailure>,
        file: &Path,
        elapsed: Duration,
    ) -> String {
        let undone = if self.cautions().contains(&BackupCaution::UndoesAll) {
            Undone::All
        } else {
            Undone::Nothing
        };
        end_text(result, self.task(), &shown_name(file), undone, elapsed)
    }

    /// 도는 중이면 취소한다. 도구가 멈추면 끝난 화면이 된다.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Stage::Running(running) = &mut self.stage
            && running.cancel == Cancel::None
        {
            running.cancel = Cancel::Sent;
            running.tool.cancel();
            cx.notify();
        }
    }

    /// 앱을 닫으려고 멈춘다. 도구가 멈추고 만들던 파일을 지울 때까지 기다린다.
    pub fn stop(&mut self) -> Option<impl Future<Output = ()> + use<>> {
        match &mut self.stage {
            Stage::Running(running) => Some(running.tool.cancel_and_wait()),
            Stage::Setup | Stage::Ended(_) => None,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.stage, Stage::Running(_))
    }

    /// 끝난 결과의 글. 끝나지 않았으면 없다.
    pub fn result(&self) -> Option<(EndResult, &SharedString)> {
        match &self.stage {
            Stage::Ended(ending) => Some((ending.result, &ending.text)),
            Stage::Setup | Stage::Running(_) => None,
        }
    }

    /// 실패하거나 취소한 뒤 고르던 화면으로 돌아간다.
    fn set_up_again(&mut self, cx: &mut Context<Self>) {
        if let Work::Restore { consent, .. } = &mut self.work {
            *consent = Consent::Missing;
        }
        self.stage = Stage::Setup;
        self.problem = None;
        cx.notify();
    }

    /// 창을 닫거나 숨겼다.
    fn hide(&mut self, cx: &mut Context<Self>) {
        if self.shown == Shown::Open {
            self.shown = Shown::Hidden;
            cx.emit(BackupEvent::Hidden);
            cx.notify();
        }
    }

    /// 창을 숨긴 동안 창 아래의 줄에 보일 글. 창이 떠 있거나 고르는 중이면 없다.
    pub fn bar_text(&self) -> Option<String> {
        if self.shown == Shown::Open {
            return None;
        }
        let name = &self.place.name;
        match &self.stage {
            Stage::Setup => None,
            Stage::Running(running) => {
                let progress = self.progress_text(running);
                Some(match self.purpose() {
                    Purpose::Backup => tr_format!(
                        "백업 중 · {name} · {progress}",
                        "Backing up · {name} · {progress}"
                    ),
                    Purpose::Restore => tr_format!(
                        "복원 중 · {name} · {progress}",
                        "Restoring · {name} · {progress}"
                    ),
                })
            }
            Stage::Ended(ending) => Some(format!("{name} · {}", ending.text)),
        }
    }

    fn progress_text(&self, running: &Running) -> String {
        let size = match &self.work {
            Work::Backup { .. } => None,
            Work::Restore { file, .. } => Some(file.size),
        };
        progress_text(self.purpose(), running.bytes, size, running.elapsed)
    }
}

impl EndResult {
    fn name(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

const NOTHING_FOUND: Search = Search {
    tool: None,
    folder: ChosenFolder::NotSet,
};

/// 복원할 파일을 고르게 하고 형식을 알아본다. 고르지 않으면 `None`이고, 복원할 수 없는 파일이면 그 까닭이다.
pub fn ask_restore_file<T: 'static>(
    driver: Arc<dyn Driver>,
    cx: &mut Context<T>,
) -> impl Future<Output = Option<Result<RestoreFile, SharedString>>> + use<T> {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(FILE_PROMPT.get().into()),
    });
    let executor = cx.background_executor().clone();
    async move {
        let path = paths.await.ok()?.ok()??.into_iter().next()?;
        let read = executor.spawn(async move { read_file(path, &*driver) });
        Some(read.await)
    }
}

fn read_file(path: PathBuf, driver: &dyn Driver) -> Result<RestoreFile, SharedString> {
    let read = || -> io::Result<(u64, Vec<u8>)> {
        let file = File::open(&path)?;
        let size = file.metadata()?.len();
        let mut head = Vec::new();
        file.take(HEAD_BYTES).read_to_end(&mut head)?;
        Ok((size, head))
    };
    let (size, head) = read().map_err(|error| unreadable_text(&error))?;
    let format = driver
        .backup_tools()
        .and_then(|tools| tools.format_of(&head))
        .ok_or_else(|| text::unsupported_text(driver.name()))?;
    Ok(RestoreFile { path, size, format })
}

fn shown_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// 백업할 것의 이름. 파일 이름에 쓸 수 없는 글자는 `_`로 바꾼다.
fn scope_name(scope: &BackupScope, database: &str) -> String {
    let name = match scope {
        BackupScope::Database => database.to_owned(),
        BackupScope::Schema(schema) => schema.clone(),
        BackupScope::Relation { schema, name } => format!("{schema}.{name}"),
    };
    safe_file_name(&name)
}

/// 저장 창의 기본 파일 이름: `{대상}_{YYYYMMDD}_{HHMMSS}.{확장자}`.
fn file_name(
    scope: &BackupScope,
    database: &str,
    at: chrono::NaiveDateTime,
    format: BackupFormat,
) -> String {
    let name = scope_name(scope, database);
    let (at, extension) = (at.format("%Y%m%d_%H%M%S"), format.extension());
    format!("{name}_{at}.{extension}")
}

#[cfg(test)]
mod tests;
