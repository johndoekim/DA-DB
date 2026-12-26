//! 백업 도구를 돌리고 진행과 결과를 알린다.
//!
//! 도구의 연결은 앱의 연결과 따로다. 도는 동안 에디터와 트리를 그대로 쓴다.
//!
//! 백업은 고른 폴더 안에 임시 폴더를 만들어 그 안에서 돌리고, 다 되면 고른 이름으로 바꾼다. 취소하거나 실패하면 임시 폴더를
//! 지운다. 그래서 고른 이름의 파일은 늘 온전한 백업이다.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{self, ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use dadb_core::{
    BACKUP_FILE, BackupTools, Driver, NetworkTarget, SshFailure, ToolCommand, ToolEndpoint,
    ToolJob, ToolOutcome, ToolRefusal, ToolTask, Transport,
};
use tokio::io::AsyncReadExt as _;
use tokio::process::{Child, ChildStderr, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{oneshot, watch};
use tokio::time::MissedTickBehavior;

use super::feed::Feed;
use super::find::Tool;
use super::port::TunnelPort;
use super::{quiet_process, tool_text};
use crate::runtime::{self, DbTask};
use crate::tunnel::TunnelRequest;

/// 진행을 알리는 간격.
const TICK: Duration = Duration::from_millis(400);
/// 화면에 두는 도구의 줄 수. 더 오래된 줄은 버린다.
pub const KEPT_LINES: usize = 500;
/// 한 줄에서 두는 길이(바이트). 실패한 문장을 통째로 쓰는 도구가 있다.
const LINE_LIMIT: usize = 2_000;
/// 막 끝난 도구가 쓰던 파일을 바꾸거나 지울 때 다시 해 보는 횟수와 간격. 백신이 잠깐 잡고 있을 수 있다.
const RETRIES: usize = 10;
const RETRY_WAIT: Duration = Duration::from_millis(50);

/// 돌릴 일.
pub struct ToolRun {
    pub driver: Arc<dyn Driver>,
    pub tool: Tool,
    pub target: NetworkTarget,
    /// SSH 터널을 거치는 연결이면 도구만 쓸 터널을 새로 연다.
    pub tunnel: Option<TunnelRequest>,
    /// 앱이 맺은 연결이 실제로 암호화되었는지.
    pub transport: Transport,
    pub job: ToolJob,
    /// 만들거나 복원할 파일.
    pub file: PathBuf,
}

/// 도는 일의 알림. [`RunEvent::Ended`]가 마지막이다. 그 전에 끊기면 일이 중단된 것이다.
#[derive(Debug)]
pub enum RunEvent {
    Progress {
        /// 백업이면 만든 파일의 크기, 복원이면 읽은 자리.
        bytes: u64,
        /// 앞의 알림 뒤에 도구가 쓴 줄.
        messages: Vec<String>,
    },
    Ended(Result<RunEnd, RunFailure>),
}

/// 도구가 할 일을 마쳤거나 사용자가 멈췄다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    /// 다 했다. 백업이면 만든 파일의 크기, 복원이면 읽은 크기다.
    Done {
        bytes: u64,
    },
    /// 끝까지 갔지만 이만큼의 문장이 실패했다.
    SkippedErrors {
        failures: u64,
    },
    Cancelled,
}

/// 하지 못한 까닭.
#[derive(Debug)]
pub enum RunFailure {
    /// SSH 터널을 열거나 DB에 잇지 못했다.
    Tunnel(SshFailure),
    /// 이 연결 설정으로는 도구를 쓸 수 없다.
    Refused(ToolRefusal),
    /// 파일이나 폴더를 쓰거나 읽지 못했다.
    File { path: PathBuf, error: io::Error },
    /// 도구를 시작하지 못했다.
    Start(io::Error),
    /// 도구가 실패로 끝났다. 까닭은 도구의 줄에 있다.
    Tool,
    /// 백업은 다 만들었지만 고른 이름으로 바꾸지 못했다. 만든 파일은 `made`에 있다.
    Rename { made: PathBuf, error: io::Error },
}

/// 도는 일. 버리면 도구를 멈춘다.
pub struct RunningTool {
    cancel: Option<oneshot::Sender<()>>,
    /// 일이 끝나면 보내는 쪽이 없어진다.
    done: watch::Receiver<()>,
    _task: DbTask<()>,
}

impl RunningTool {
    /// 도구를 멈춘다. 멈추면 [`RunEnd::Cancelled`]가 온다.
    pub fn cancel(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            // 이미 끝났으면 받는 쪽이 없다.
            let _ = cancel.send(());
        }
    }

    /// 도구를 멈추고, 멈추고 치우기까지 기다린다. 앱을 닫을 때 쓴다.
    pub fn cancel_and_wait(&mut self) -> impl Future<Output = ()> + use<> {
        self.cancel();
        let mut done = self.done.clone();
        async move { while done.changed().await.is_ok() {} }
    }
}

/// `run`을 시작한다.
///
/// # Errors
///
/// tokio 런타임을 만들지 못하면 그 에러.
pub fn start(run: ToolRun) -> io::Result<(RunningTool, UnboundedReceiver<RunEvent>)> {
    let (events, received) = unbounded_channel();
    let (cancel, cancelled) = oneshot::channel();
    let (finished, done) = watch::channel(());
    let task = runtime::spawn(async move {
        let end = work(run, &events, cancelled).await;
        // 창이 닫혔으면 받는 쪽이 없다.
        let _ = events.send(RunEvent::Ended(end));
        drop(finished);
    })?;
    let running = RunningTool {
        cancel: Some(cancel),
        done,
        _task: task,
    };
    Ok((running, received))
}

async fn work(
    run: ToolRun,
    events: &UnboundedSender<RunEvent>,
    mut cancelled: oneshot::Receiver<()>,
) -> Result<RunEnd, RunFailure> {
    let tools = run.driver.backup_tools().ok_or(RunFailure::Tool)?;
    let port = match run.tunnel {
        None => None,
        Some(request) => tokio::select! {
            port = open_port(request, &run.target) => Some(port?),
            _ = &mut cancelled => return Ok(RunEnd::Cancelled),
        },
    };
    let endpoint = ToolEndpoint {
        target: &run.target,
        local_port: port.as_ref().map(TunnelPort::number),
        transport: run.transport,
        text: tool_text(),
    };
    let command = tools
        .command(endpoint, &run.job, run.tool.version)
        .map_err(RunFailure::Refused)?;
    let watcher = Watcher {
        tools,
        job: &run.job,
        events,
        cancelled,
    };
    let process = tool_process(&run.tool.path, &command);
    let end = match run.job.task {
        ToolTask::Backup { .. } => back_up(process, &run.file, watcher).await,
        ToolTask::Restore { .. } => restore(process, &command, &run.file, watcher).await,
    };
    // 도구는 서버가 연결을 닫았다고만 안다.
    match (end, port.and_then(|port| port.failure())) {
        (Err(RunFailure::Tool), Some(failure)) => Err(RunFailure::Tunnel(failure)),
        (end, _) => end,
    }
}

/// 도구만 쓸 SSH 터널을 열고 포트로 잇는다. 연결의 터널을 함께 쓰면 연결을 끊을 때 도구도 멈춘다.
async fn open_port(
    TunnelRequest { opener, config }: TunnelRequest,
    target: &NetworkTarget,
) -> Result<TunnelPort, RunFailure> {
    let opened = opener.open(config).await.map_err(RunFailure::Tunnel)?;
    TunnelPort::open(opened.editor, &target.host, target.port)
        .await
        .map_err(|error| RunFailure::Tunnel(SshFailure::Other(Box::new(error))))
}

/// 인자와 환경 변수를 넣은 프로세스. 이 PC의 다른 설정이 도구를 다른 서버로 보내지 않게 [`ToolCommand::cleared`]를 뺀다.
fn tool_process(program: &Path, command: &ToolCommand) -> Command {
    let mut process = quiet_process(program);
    let is_cleared = |name: &str| {
        command.cleared.iter().any(|head| {
            name.get(..head.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(head))
        })
    };
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(is_cleared) {
            process.env_remove(name);
        }
    }
    let (variable, password) = &command.password;
    process
        .args(&command.args)
        .envs(command.env.iter().map(|(name, value)| (name, value)))
        .env(variable, password.expose())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    process
}

async fn back_up(
    mut process: Command,
    file: &Path,
    watcher: Watcher<'_>,
) -> Result<RunEnd, RunFailure> {
    let at = |path: &Path, error| RunFailure::File {
        path: path.to_owned(),
        error,
    };
    let folder = file.parent().unwrap_or(Path::new(""));
    let folder = WorkFolder::create(folder).map_err(|error| at(folder, error))?;
    let made = folder.path.join(BACKUP_FILE);
    let child = process
        .current_dir(&folder.path)
        .spawn()
        .map_err(RunFailure::Start)?;
    let size = || fs::metadata(&made).map_or(0, |file| file.len());
    let Some(exit) = watcher.watch(child, size).await else {
        return Ok(RunEnd::Cancelled);
    };
    if exit.outcome == ToolOutcome::Failed {
        return Err(RunFailure::Tool);
    }
    let bytes = fs::metadata(&made).map_err(|error| at(&made, error))?.len();
    match again(|| fs::rename(&made, file)).await {
        Ok(()) => Ok(exit.end(bytes)),
        // 오래 걸려 만든 것을 이름 때문에 버리지 않는다.
        Err(error) => {
            folder.keep();
            Err(RunFailure::Rename { made, error })
        }
    }
}

async fn restore(
    mut process: Command,
    command: &ToolCommand,
    file: &Path,
    watcher: Watcher<'_>,
) -> Result<RunEnd, RunFailure> {
    let at = |error| RunFailure::File {
        path: file.to_owned(),
        error,
    };
    let opened = File::open(file).map_err(at)?;
    let mut feed = Feed::attach(&mut process, command.input, opened).map_err(at)?;
    let child = process.spawn().map_err(RunFailure::Start)?;
    let ended = watcher.watch(child, || feed.position()).await;
    // 파일을 읽다 실패하면 도구는 거기까지가 끝인 줄 알고 성공으로 끝날 수 있다.
    if let Some(error) = feed.failure() {
        return Err(at(error));
    }
    match ended {
        None => Ok(RunEnd::Cancelled),
        Some(exit) if exit.outcome == ToolOutcome::Failed => Err(RunFailure::Tool),
        Some(exit) => Ok(exit.end(feed.position())),
    }
}

/// 끝난 도구.
struct Exit {
    outcome: ToolOutcome,
    failures: u64,
}

impl Exit {
    fn end(&self, bytes: u64) -> RunEnd {
        match self.outcome {
            ToolOutcome::SkippedErrors => RunEnd::SkippedErrors {
                failures: self.failures,
            },
            ToolOutcome::Done | ToolOutcome::Failed => RunEnd::Done { bytes },
        }
    }
}

/// 도는 도구를 지켜보는 데 필요한 것.
struct Watcher<'r> {
    tools: &'r dyn BackupTools,
    job: &'r ToolJob,
    events: &'r UnboundedSender<RunEvent>,
    cancelled: oneshot::Receiver<()>,
}

impl Watcher<'_> {
    /// 도구가 끝날 때까지 기다리며 진행을 알린다. `measure`는 지금까지의 크기다. 취소하면 도구를 멈추고 `None`이다.
    async fn watch(mut self, mut child: Child, mut measure: impl FnMut() -> u64) -> Option<Exit> {
        let mut errors = child.stderr.take();
        let mut buffer = vec![0; 8 * 1024];
        let mut splitter = Lines::default();
        let mut log = Log::default();
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let status: Option<ExitStatus> = loop {
            tokio::select! {
                read = read_some(&mut errors, &mut buffer), if errors.is_some() => match read {
                    0 => errors = None,
                    count => {
                        for line in splitter.push(&buffer[..count]) {
                            log.add(line, self.tools);
                        }
                    }
                },
                status = child.wait(), if errors.is_none() => break status.ok(),
                _ = tick.tick() => self.report(measure(), log.take()),
                _ = &mut self.cancelled => {
                    // 끝나기를 기다려야 도구가 열어 둔 파일을 지울 수 있다.
                    let _ = child.kill().await;
                    return None;
                }
            }
        };
        if let Some(line) = splitter.rest() {
            log.add(line, self.tools);
        }
        self.report(measure(), log.take());
        let succeeded = status.is_some_and(|status| status.success());
        Some(Exit {
            outcome: self
                .tools
                .outcome(self.job, succeeded, log.failures, &log.last),
            failures: log.failures,
        })
    }

    fn report(&self, bytes: u64, messages: Vec<String>) {
        // 창이 닫혔으면 받는 쪽이 없다.
        let _ = self.events.send(RunEvent::Progress { bytes, messages });
    }
}

/// 표준 오류에서 읽은 크기. 닫혔거나 읽지 못하면 0이다.
async fn read_some(errors: &mut Option<ChildStderr>, buffer: &mut [u8]) -> usize {
    match errors {
        Some(errors) => errors.read(buffer).await.unwrap_or_default(),
        None => 0,
    }
}

/// 도구가 쓴 줄 가운데 아직 알리지 않은 것과 지금까지의 실패.
#[derive(Default)]
struct Log {
    pending: Vec<String>,
    failures: u64,
    last: String,
}

impl Log {
    fn add(&mut self, line: String, tools: &dyn BackupTools) {
        self.failures += u64::from(tools.is_failure(&line));
        self.last.clone_from(&line);
        self.pending.push(line);
        // 한 번에 많이 와도 화면에 둘 만큼만 넘긴다.
        if self.pending.len() > 2 * KEPT_LINES {
            self.pending.drain(..KEPT_LINES);
        }
    }

    fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending)
    }
}

/// 바이트를 줄로 나눈다. 빈 줄은 버리고, 너무 긴 줄은 자른다.
#[derive(Default)]
struct Lines {
    /// 아직 끝나지 않은 줄.
    current: Vec<u8>,
}

impl Lines {
    fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        let mut parts = bytes.split(|byte| *byte == b'\n');
        // 마지막 조각은 줄바꿈이 오지 않은 줄의 앞부분이다.
        let tail = parts.next_back().unwrap_or_default();
        for part in parts {
            self.extend(part);
            lines.extend(self.rest());
        }
        self.extend(tail);
        lines
    }

    fn extend(&mut self, part: &[u8]) {
        let room = LINE_LIMIT.saturating_sub(self.current.len());
        self.current
            .extend_from_slice(&part[..part.len().min(room)]);
    }

    /// 지금까지 모은 줄.
    fn rest(&mut self) -> Option<String> {
        let line = String::from_utf8_lossy(&self.current).trim_end().to_owned();
        self.current.clear();
        (!line.is_empty()).then_some(line)
    }
}

/// 백업을 만드는 임시 폴더. 버리면 든 것과 함께 지운다.
struct WorkFolder {
    path: PathBuf,
    kept: bool,
}

impl WorkFolder {
    /// `parent` 안에 새 폴더를 만든다. 같은 볼륨이라 이름만 바꾸면 옮겨진다.
    fn create(parent: &Path) -> io::Result<Self> {
        let mut number = 0;
        loop {
            let path = parent.join(format!(".dadb-backup-{}-{number}", process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path, kept: false }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
                Err(error) => return Err(error),
            }
        }
    }

    /// 지우지 않고 둔다.
    fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        for _ in 0..RETRIES {
            match fs::remove_dir_all(&self.path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    std::thread::sleep(RETRY_WAIT);
                }
                _ => return,
            }
        }
    }
}

/// 될 때까지 몇 번 다시 한다.
async fn again(mut change: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 1..RETRIES {
        if change().is_ok() {
            return Ok(());
        }
        tokio::time::sleep(RETRY_WAIT).await;
    }
    change()
}

#[cfg(test)]
mod tests;
