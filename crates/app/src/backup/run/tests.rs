use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dadb_core::{
    BackupFormat, BackupOption, BackupScope, LoginMethod, NetworkTarget, Password, Route, SshAuth,
    SshConfig, SshFailure, SshServer, TlsMode, ToolJob, ToolTask, Transport, Tunnel, TunnelConfig,
    TunnelStream,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::mpsc::UnboundedReceiver;

use super::{Lines, RunEnd, RunEvent, RunFailure, ToolRun, start};
use crate::backup::fake_tool::{BACKUP, FAKE_VERSION, FakeWork, fake_folder, read_text};
use crate::backup::find::Tool;
use crate::fake_driver::FakeDriver;
use crate::fake_tunnel::FakeOpener;
use crate::tunnel::{OpenedTunnel, TunnelOpener, TunnelRequest};

const PASSWORD: &str = "s3cr3t-pw";

fn job(task: ToolTask, options: &[BackupOption]) -> ToolJob {
    ToolJob {
        task,
        scope: BackupScope::Database,
        options: options.to_vec(),
    }
}

fn run(work: FakeWork, job: ToolJob, file: &Path) -> ToolRun {
    let driver = FakeDriver::with_tools();
    *driver.state.tools.work.lock().unwrap() = work;
    let name = std::env::current_exe().unwrap();
    ToolRun {
        driver: Arc::new(driver),
        tool: Tool {
            path: fake_folder().join(name.file_name().unwrap()),
            version: FAKE_VERSION,
        },
        target: NetworkTarget {
            host: "db.example.com".into(),
            port: 5433,
            user: "app".into(),
            login: LoginMethod::Password,
            password: Password::new(PASSWORD),
            database: "shop".into(),
            tls: TlsMode::Prefer,
            route: Route::Direct,
            client_cert: None,
        },
        tunnel: None,
        transport: Transport::Plain,
        job,
        file: file.to_owned(),
    }
}

fn restoring(options: &[BackupOption]) -> ToolJob {
    let format = BackupFormat::Sql;
    job(ToolTask::Restore { format }, options)
}

/// 끝날 때까지의 결과, 마지막 크기, 도구의 줄. 시험 실행기의 줄은 뺀다.
async fn ended(
    mut events: UnboundedReceiver<RunEvent>,
) -> (Result<RunEnd, RunFailure>, u64, Vec<String>) {
    let (mut size, mut lines) = (0, Vec::new());
    while let Some(event) = events.recv().await {
        match event {
            RunEvent::Progress { bytes, messages } => {
                size = bytes;
                lines.extend(
                    messages
                        .into_iter()
                        .filter(|line| line.contains("fake-tool")),
                );
            }
            RunEvent::Ended(end) => return (end, size, lines),
        }
    }
    panic!("끝난 것을 알려야 한다");
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// 이름과 폴더에 한글과 그림 글자가 들어도 된다.
fn korean_folder() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("백업 폴더 🙂");
    fs::create_dir(&folder).unwrap();
    (root, folder)
}

#[tokio::test]
async fn backup_ends_with_the_chosen_file_only() {
    let (_root, folder) = korean_folder();
    let file = folder.join("가게 🙂.sql");
    fs::write(&file, "앞의 백업").unwrap();
    let options = [BackupOption::DropFirst];
    let (_tool, events) = start(run(FakeWork::Finish, job(BACKUP, &options), &file)).unwrap();
    let (end, size, lines) = ended(events).await;

    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(
        end.unwrap(),
        RunEnd::Done {
            bytes: text.len() as u64
        }
    );
    assert_eq!(size, text.len() as u64);
    assert_eq!(lines, ["fake-tool: saving people"]);
    assert_eq!(names_in(&folder), ["가게 🙂.sql"]);
    assert!(text.contains("DropFirst"), "{text}");
    // 비밀번호는 정한 환경 변수로만 가고, 이 PC의 다른 설정은 가지 않는다.
    assert!(text.contains("password 9\ncleared true"), "{text}");
    assert!(!text.contains(PASSWORD), "{text}");
}

#[tokio::test]
async fn failed_backup_keeps_the_file_that_was_there() {
    let (_root, folder) = korean_folder();
    let file = folder.join("shop.sql");
    fs::write(&file, "앞의 백업").unwrap();
    let (_tool, events) = start(run(FakeWork::Fail, job(BACKUP, &[]), &file)).unwrap();
    let (end, _, lines) = ended(events).await;
    assert!(matches!(end, Err(RunFailure::Tool)), "{end:?}");
    assert_eq!(lines.last().unwrap(), "fake-tool: no such table");
    assert_eq!(names_in(&folder), ["shop.sql"]);
    assert_eq!(fs::read_to_string(&file).unwrap(), "앞의 백업");
}

/// 도구가 파일을 쓰기 시작할 때까지 기다린다.
async fn wait_line(events: &mut UnboundedReceiver<RunEvent>, expected: &str) {
    loop {
        match events.recv().await {
            Some(RunEvent::Progress { messages, .. })
                if messages.iter().any(|line| line.contains(expected)) =>
            {
                return;
            }
            Some(RunEvent::Progress { .. }) => {}
            other => panic!("{expected}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn cancelled_backup_stops_the_tool_and_leaves_nothing() {
    let (_root, folder) = korean_folder();
    let file = folder.join("shop.sql");
    let (mut tool, mut events) = start(run(FakeWork::Hang, job(BACKUP, &[]), &file)).unwrap();
    wait_line(&mut events, "waiting").await;
    assert_eq!(names_in(&folder).len(), 1, "만드는 중인 폴더가 있다");
    let waited = tokio::time::timeout(Duration::from_secs(10), tool.cancel_and_wait()).await;
    assert!(waited.is_ok(), "도구가 멈춰야 한다");
    let (end, ..) = ended(events).await;
    assert_eq!(end.unwrap(), RunEnd::Cancelled);
    assert_eq!(names_in(&folder).len(), 0);
}

/// 화면이 알림을 받는 쪽을 버려도(앱이 갑자기 닫힘) 도구가 멈추고 만들던 것이 없어진다.
#[tokio::test]
async fn dropping_the_run_stops_the_tool() {
    let (_root, folder) = korean_folder();
    let file = folder.join("shop.sql");
    let (tool, mut events) = start(run(FakeWork::Hang, job(BACKUP, &[]), &file)).unwrap();
    wait_line(&mut events, "waiting").await;
    drop((tool, events));
    for _ in 0..100 {
        if names_in(&folder).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("만들던 폴더가 남았다: {:?}", names_in(&folder));
}

/// 파일의 모든 바이트가 도구에 간다. Ctrl-Z(0x1A)와 줄바꿈도 그대로다.
#[tokio::test]
async fn restore_gives_every_byte() {
    let (_root, folder) = korean_folder();
    let file = folder.join("가게.sql");
    let bytes: Vec<u8> = (0..300_000_u32)
        .flat_map(|number| format!("{number}\x1a\r\n").into_bytes())
        .collect();
    fs::write(&file, &bytes).unwrap();
    let (_tool, events) = start(run(FakeWork::Finish, restoring(&[]), &file)).unwrap();
    let (end, size, lines) = ended(events).await;
    let all = bytes.len() as u64;
    assert_eq!(end.unwrap(), RunEnd::Done { bytes: all });
    assert_eq!(size, all);
    assert_eq!(lines, [read_text(&bytes)]);
}

#[tokio::test]
async fn failed_statements_are_counted_when_skipped() {
    let (_root, folder) = korean_folder();
    let file = folder.join("shop.sql");
    fs::write(&file, "create table people").unwrap();
    let skipping = restoring(&[BackupOption::SkipErrors]);
    let (_tool, events) = start(run(FakeWork::TwoFailures, skipping, &file)).unwrap();
    let (end, ..) = ended(events).await;
    assert_eq!(end.unwrap(), RunEnd::SkippedErrors { failures: 2 });
}

#[tokio::test]
async fn cancelled_restore_stops_the_tool() {
    let (_root, folder) = korean_folder();
    let file = folder.join("shop.sql");
    fs::write(&file, "x".repeat(1_000_000)).unwrap();
    let (mut tool, mut events) = start(run(FakeWork::Hang, restoring(&[]), &file)).unwrap();
    wait_line(&mut events, "waiting").await;
    tool.cancel();
    assert_eq!(ended(events).await.0.unwrap(), RunEnd::Cancelled);
    assert_eq!(names_in(&folder), ["shop.sql"]);
}

#[tokio::test]
async fn missing_files_and_tools_are_told_apart() {
    let (_root, folder) = korean_folder();
    let missing = folder.join("없음.sql");
    let (_tool, events) = start(run(FakeWork::Finish, restoring(&[]), &missing)).unwrap();
    match ended(events).await.0 {
        Err(RunFailure::File { path, error }) => {
            assert_eq!(path, missing);
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
        }
        other => panic!("{other:?}"),
    }
    let mut gone = run(FakeWork::Finish, job(BACKUP, &[]), &folder.join("a.sql"));
    gone.tool.path = folder.join("gone");
    let (_tool, events) = start(gone).unwrap();
    let end = ended(events).await.0;
    assert!(matches!(end, Err(RunFailure::Start(_))), "{end:?}");
    assert_eq!(names_in(&folder).len(), 0);
}

fn ssh() -> TunnelConfig {
    TunnelConfig::Ssh(SshConfig {
        proxy: None,
        jumps: Vec::new(),
        server: SshServer {
            host: "bastion.example.com".into(),
            port: 22,
            user: "jump".into(),
            auth: SshAuth::Password(Password::new("ssh-pw")),
        },
    })
}

/// 받은 글에 `!`를 붙여 돌려주는 서버로 잇는 터널.
struct Answering(Arc<Mutex<Vec<String>>>);

#[async_trait::async_trait]
impl Tunnel for Answering {
    async fn connect(&self, host: &str, port: u16) -> Result<Box<dyn TunnelStream>, SshFailure> {
        self.0.lock().unwrap().push(format!("{host}:{port}"));
        let (near, mut far) = tokio::io::duplex(64);
        tokio::spawn(async move {
            let mut text = [0; 5];
            far.read_exact(&mut text).await.unwrap();
            far.write_all(&text).await.unwrap();
            far.write_all(b"!").await.unwrap();
        });
        Ok(Box::new(near))
    }

    async fn connect_cancel(
        &self,
        host: &str,
        port: u16,
    ) -> Result<Box<dyn TunnelStream>, SshFailure> {
        self.connect(host, port).await
    }

    fn lost(&self) -> Option<String> {
        None
    }
}

#[async_trait::async_trait]
impl TunnelOpener for Answering {
    async fn open(&self, _config: TunnelConfig) -> Result<OpenedTunnel, SshFailure> {
        let path = || Arc::new(Self(Arc::clone(&self.0)));
        Ok(OpenedTunnel {
            editor: path(),
            tree: path(),
            ready: Box::pin(async { Ok(()) }),
        })
    }
}

#[tokio::test]
async fn tool_reaches_the_server_through_the_tunnel() {
    let (_root, folder) = korean_folder();
    let reached = Arc::default();
    let mut through = run(FakeWork::Talk, job(BACKUP, &[]), &folder.join("shop.sql"));
    through.tunnel = Some(TunnelRequest {
        opener: Arc::new(Answering(Arc::clone(&reached))),
        config: ssh(),
    });
    let (_tool, events) = start(through).unwrap();
    let (end, _, lines) = ended(events).await;
    assert!(matches!(end, Ok(RunEnd::Done { .. })), "{end:?} {lines:?}");
    assert_eq!(lines.last().unwrap(), "fake-tool: heard hello!");
    assert_eq!(*reached.lock().unwrap(), ["db.example.com:5433"]);
}

#[tokio::test]
async fn refused_tunnel_is_the_reason() {
    let (_root, folder) = korean_folder();
    let opener = Arc::new(FakeOpener::default());
    opener.fail_with(SshFailure::AuthRejected {
        accepted: Vec::new(),
    });
    let mut through = run(FakeWork::Talk, job(BACKUP, &[]), &folder.join("shop.sql"));
    through.tunnel = Some(TunnelRequest {
        opener,
        config: ssh(),
    });
    let (_tool, events) = start(through).unwrap();
    let end = ended(events).await.0;
    assert!(
        matches!(
            end,
            Err(RunFailure::Tunnel(SshFailure::AuthRejected { .. }))
        ),
        "{end:?}"
    );
}

#[test]
fn lines_are_split_across_reads_and_cut() {
    let mut lines = Lines::default();
    assert_eq!(lines.push(b"one\r\n\ntw").as_slice(), ["one"]);
    assert_eq!(lines.push("o 가".as_bytes()).len(), 0);
    assert_eq!(lines.push(b"\nthree").as_slice(), ["two 가"]);
    assert_eq!(lines.rest().as_deref(), Some("three"));
    assert_eq!(lines.rest(), None);
    let long = "x".repeat(5_000) + "\nnext\n";
    let cut = lines.push(long.as_bytes());
    assert_eq!((cut[0].len(), cut[1].as_str()), (2_000, "next"));
}
