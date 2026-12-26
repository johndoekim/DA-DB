//! 테스트용 가짜 백업 도구. 시험 실행 파일이 자신을 도구로 돌린다([`tool_main`]). 그래서 DB 도구 없이 실제 프로세스를 띄우고
//! 멈춰 본다.

use std::env;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use dadb_core::{
    BACKUP_FILE, BackupCaution, BackupContent, BackupFormat, BackupOption, BackupScope,
    BackupTools, BackupUnit, ProductVersion, SqlDialect, ToolCommand, ToolEndpoint, ToolInput,
    ToolJob, ToolOutcome, ToolRefusal, ToolTask, looks_like_text,
};

pub const FAKE_VERSION: ProductVersion = ProductVersion {
    product: "FakeSQL",
    major: 18,
    minor: 4,
};
pub const BACKUP: ToolTask = ToolTask::Backup {
    format: BackupFormat::Sql,
    content: BackupContent::All,
};
/// 압축 파일의 머리.
pub const ARCHIVE_HEAD: &[u8] = b"FAKE-ARCHIVE";
/// 가짜 도구가 실패한 문장을 알리는 줄의 머리.
const FAILURE_HEAD: &str = "fake-tool: error: ";

const WORK: &str = "DADB_FAKE_TOOL";
const JOB: &str = "DADB_FAKE_JOB";
const PORT: &str = "DADB_FAKE_PORT";
const PASSWORD: &str = "DADB_FAKE_PASSWORD";
const FILE_FLAG: &str = "--file=";
/// 이 앞부분의 환경 변수는 넘기지 않는다.
const CLEARED: &str = "CARGO_PKG_";

/// 가짜 도구가 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FakeWork {
    /// 할 일을 하고 끝난다.
    #[default]
    Finish,
    /// 문장 둘이 실패했다고 알리고 끝까지 간다.
    TwoFailures,
    /// 실패한다.
    Fail,
    /// 조금 하고 멈춰 있는다.
    Hang,
    /// 포트에 붙어 `hello`를 보내고 받은 글을 알린다.
    Talk,
}

impl FakeWork {
    const ALL: [Self; 5] = [
        Self::Finish,
        Self::TwoFailures,
        Self::Fail,
        Self::Hang,
        Self::Talk,
    ];
}

/// 가짜 도구의 드라이버 쪽.
#[derive(Default)]
pub struct FakeTools {
    pub work: Mutex<FakeWork>,
    /// 방언이 `MySQL`이면 스키마를 백업한다.
    pub dialect: Mutex<Option<SqlDialect>>,
}

/// 가짜 도구가 있는 폴더.
pub fn fake_folder() -> PathBuf {
    let program = env::current_exe().unwrap();
    program.parent().unwrap().to_owned()
}

impl BackupTools for FakeTools {
    fn unit(&self) -> BackupUnit {
        match *self.dialect.lock().unwrap() {
            Some(SqlDialect::MySql) => BackupUnit::Schema,
            _ => BackupUnit::Database,
        }
    }

    fn formats(&self) -> &'static [BackupFormat] {
        &[BackupFormat::Archive, BackupFormat::Sql]
    }

    fn programs(&self, _task: ToolTask) -> &'static [&'static str] {
        static NAME: OnceLock<[&'static str; 1]> = OnceLock::new();
        NAME.get_or_init(|| {
            let program = env::current_exe().unwrap();
            let name = program.file_stem().unwrap().to_str().unwrap().to_owned();
            [name.leak()]
        })
    }

    fn folders(&self) -> &'static [&'static str] {
        &[]
    }

    /// 시험 실행 파일은 `--version`을 모른다고 표준 오류에만 쓴다.
    fn version(&self, output: &str) -> Option<ProductVersion> {
        output.is_empty().then_some(FAKE_VERSION)
    }

    fn format_of(&self, head: &[u8]) -> Option<BackupFormat> {
        if head.starts_with(ARCHIVE_HEAD) {
            Some(BackupFormat::Archive)
        } else {
            looks_like_text(head).then_some(BackupFormat::Sql)
        }
    }

    fn options(&self, task: ToolTask, _scope: &BackupScope) -> &'static [(BackupOption, bool)] {
        match task {
            ToolTask::Backup {
                format: BackupFormat::Sql,
                ..
            } => &[
                (BackupOption::DropFirst, true),
                (BackupOption::NoOwnership, false),
            ],
            ToolTask::Backup { .. } => &[],
            ToolTask::Restore { .. } => &[(BackupOption::SkipErrors, false)],
        }
    }

    fn cautions(&self, job: &ToolJob) -> Vec<BackupCaution> {
        match job.task {
            ToolTask::Backup { .. } if job.scope == BackupScope::Database => Vec::new(),
            ToolTask::Backup { .. } => vec![BackupCaution::LeavesOutOthers],
            ToolTask::Restore { .. } if job.has(BackupOption::SkipErrors) => {
                vec![BackupCaution::KeepsPart]
            }
            ToolTask::Restore { .. } => vec![BackupCaution::UndoesAll],
        }
    }

    fn command(
        &self,
        endpoint: ToolEndpoint<'_>,
        job: &ToolJob,
        _tool: ProductVersion,
    ) -> Result<ToolCommand, ToolRefusal> {
        let work = *self.work.lock().unwrap();
        // `--` 뒤의 글은 시험 이름으로 읽혀 무시된다.
        let args = [
            "backup::fake_tool::tool_main",
            "--exact",
            "--nocapture",
            "--",
        ];
        Ok(ToolCommand {
            args: args.map(Into::into).to_vec(),
            input: ToolInput::Named { flag: FILE_FLAG },
            env: vec![
                (WORK, format!("{work:?}").into()),
                (JOB, format!("{job:?}").into()),
                (PORT, endpoint.port().to_string().into()),
            ],
            password: (PASSWORD, endpoint.target.password.clone()),
            cleared: &[CLEARED],
        })
    }

    fn is_failure(&self, line: &str) -> bool {
        line.starts_with(FAILURE_HEAD)
    }

    fn outcome(&self, job: &ToolJob, succeeded: bool, failures: u64, _last: &str) -> ToolOutcome {
        match (succeeded, failures) {
            (false, _) => ToolOutcome::Failed,
            (true, 0) => ToolOutcome::Done,
            (true, _) if job.has(BackupOption::SkipErrors) => ToolOutcome::SkippedErrors,
            (true, _) => ToolOutcome::Done,
        }
    }
}

/// 복원하는 가짜 도구가 읽은 것을 알리는 줄.
pub fn read_text(bytes: &[u8]) -> String {
    let sum = bytes.iter().fold(0_u32, |sum, byte| {
        sum.wrapping_mul(31).wrapping_add(u32::from(*byte))
    });
    format!("fake-tool: read {} bytes, sum {sum}", bytes.len())
}

/// 도구로 띄운 프로세스가 도는 곳. 시험으로 돌면 아무것도 하지 않는다.
#[test]
fn tool_main() {
    let Ok(work) = env::var(WORK) else {
        return;
    };
    let work = FakeWork::ALL
        .into_iter()
        .find(|known| format!("{known:?}") == work)
        .unwrap();
    std::process::exit(act(work));
}

/// 종료 코드를 돌려준다.
fn act(work: FakeWork) -> i32 {
    let say = |line: &str| writeln!(io::stderr(), "{line}").unwrap();
    let source = env::args().find_map(|arg| Some(arg.strip_prefix(FILE_FLAG)?.to_owned()));
    let waits = work == FakeWork::Hang;
    if let Some(source) = source {
        let mut file: Box<dyn io::Read> = match source.as_str() {
            "-" => Box::new(io::stdin()),
            name => Box::new(fs::File::open(name).unwrap()),
        };
        let mut bytes = vec![0; 4];
        file.read_exact(&mut bytes).unwrap();
        if !waits {
            file.read_to_end(&mut bytes).unwrap();
            say(&read_text(&bytes));
        }
    } else {
        // 넘어온 것을 파일에 남겨 시험이 본다. 비밀번호는 넘어왔는지만 본다.
        let cleared = env::vars().any(|(name, _)| name.starts_with(CLEARED));
        let text = format!(
            "job {}\npassword {}\ncleared {}\nargs {}\n",
            env::var(JOB).unwrap(),
            env::var(PASSWORD).unwrap().len(),
            !cleared,
            env::args().skip(1).collect::<Vec<_>>().join(" "),
        );
        fs::write(BACKUP_FILE, text).unwrap();
        say("fake-tool: saving people");
    }
    match work {
        FakeWork::Finish => 0,
        FakeWork::TwoFailures => {
            say("fake-tool: error: first");
            say("fake-tool: error: second");
            0
        }
        FakeWork::Fail => {
            say("fake-tool: no such table");
            1
        }
        FakeWork::Hang => {
            say("fake-tool: waiting");
            std::thread::sleep(Duration::from_secs(60));
            3
        }
        FakeWork::Talk => {
            let port: u16 = env::var(PORT).unwrap().parse().unwrap();
            let mut answer = String::new();
            let talked = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).and_then(|mut socket| {
                socket.write_all(b"hello")?;
                socket.read_to_string(&mut answer)
            });
            say(&format!("fake-tool: heard {answer}"));
            i32::from(talked.is_err() || answer.is_empty())
        }
    }
}
