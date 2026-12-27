//! 백업 도구(#171)를 컨테이너 안에서 실행해 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.
//!
//! 도구를 이 PC에서 찾지 않는다. 서버 이미지에는 그 서버와 같은 버전의 도구가 들어 있다.

use dadb_core::{
    BACKUP_FILE, BackupContent, BackupFormat, BackupOption, BackupScope, BackupTools, LoginMethod,
    NetworkTarget, Password, ProductVersion, Route, TlsMode, ToolEndpoint, ToolInput, ToolJob,
    ToolOutcome, ToolTask, ToolText, Transport,
};
use testcontainers_modules::testcontainers::core::{CmdWaitFor, ExecCommand};
use testcontainers_modules::testcontainers::{ContainerAsync, Image};

/// 컨테이너 하나의 도구.
pub struct Tools<'c, I: Image> {
    pub container: &'c ContainerAsync<I>,
    pub commands: &'c dyn BackupTools,
    /// 컨테이너 안에서 본 서버.
    pub target: NetworkTarget,
}

/// 도구가 끝난 모습.
#[derive(Debug)]
pub struct Ended {
    pub outcome: ToolOutcome,
    pub messages: Vec<String>,
}

/// 컨테이너 안에서 서버에 붙는 설정. 시험용 서버의 TLS는 스스로 만든 인증서라 확인하지 않는다.
pub fn inside(host: &str, port: u16, (user, password): (&str, &str)) -> NetworkTarget {
    NetworkTarget {
        host: host.into(),
        port,
        user: user.into(),
        login: LoginMethod::Password,
        password: Password::new(password),
        database: String::new(),
        tls: TlsMode::Prefer,
        route: Route::Direct,
        client_cert: None,
    }
}

pub fn backup(
    scope: BackupScope,
    (format, content): (BackupFormat, BackupContent),
    options: &[BackupOption],
) -> ToolJob {
    ToolJob {
        task: ToolTask::Backup { format, content },
        scope,
        options: options.to_vec(),
    }
}

pub fn restore(scope: BackupScope, format: BackupFormat, options: &[BackupOption]) -> ToolJob {
    ToolJob {
        task: ToolTask::Restore { format },
        scope,
        options: options.to_vec(),
    }
}

impl<I: Image> Tools<'_, I> {
    /// `database`에 연결해 `job`을 한다. 백업이면 `dir`에 파일을 만들고, 복원이면 `dir`의 파일을 읽는다.
    pub async fn run(&self, database: &str, job: &ToolJob, dir: &str) -> Ended {
        let target = NetworkTarget {
            database: database.into(),
            ..self.target.clone()
        };
        let (program, version) = self.program(job.task).await;
        let command = self
            .commands
            .command(
                ToolEndpoint {
                    target: &target,
                    local_port: None,
                    transport: Transport::Plain,
                    text: ToolText::Utf8,
                },
                job,
                version,
            )
            .expect("인증서를 확인하지 않는 연결이다");
        let script = match job.task {
            ToolTask::Backup { .. } => {
                format!("mkdir -p '{dir}' && cd '{dir}' && exec \"$0\" \"$@\"")
            }
            ToolTask::Restore { .. } => format!("exec \"$0\" \"$@\" < '{dir}/{BACKUP_FILE}'"),
        };
        let input = match command.input {
            ToolInput::Named { flag } => Some(format!("{flag}-").into()),
            ToolInput::Stdin => None,
        };
        let args = command
            .args
            .into_iter()
            .chain(input)
            .map(|arg| arg.into_string().expect("시험의 인자는 유니코드다"));
        let env = command
            .env
            .into_iter()
            .map(|(name, value)| (name, value.into_string().expect("시험의 값은 유니코드다")))
            .chain([(command.password.0, command.password.1.expose().to_owned())]);
        let words = ["sh".to_owned(), "-c".to_owned(), script, program.to_owned()]
            .into_iter()
            .chain(args);
        let (code, _, errors) = self.exec(ExecCommand::new(words).with_env_vars(env)).await;
        let messages: Vec<String> = errors.lines().map(str::to_owned).collect();
        let failures = messages
            .iter()
            .filter(|line| self.commands.is_failure(line));
        let last = messages.last().map_or("", String::as_str);
        Ended {
            outcome: (self.commands).outcome(job, code == 0, failures.count() as u64, last),
            messages,
        }
    }

    /// 이 이미지에 든 프로그램과 그 버전.
    pub async fn program(&self, task: ToolTask) -> (&'static str, ProductVersion) {
        for program in self.commands.programs(task) {
            let asked = format!("{program} --version || true");
            let (_, output, _) = self
                .exec(ExecCommand::new(["sh", "-c", asked.as_str()]))
                .await;
            if let Some(version) = self.commands.version(&output) {
                return (program, version);
            }
        }
        panic!("서버 이미지에 도구가 있어야 한다: {task:?}");
    }

    /// `dir`에 만든 파일의 앞부분으로 본 형식.
    pub async fn format_in(&self, dir: &str) -> Option<BackupFormat> {
        let path = format!("{dir}/{BACKUP_FILE}");
        let command = ExecCommand::new(["head", "-c", "512", path.as_str()]);
        let (_, head, _) = self.exec(command).await;
        self.commands.format_of(head.as_bytes())
    }

    /// `dir`의 SQL 파일에서 뽑은 문장. 실행할 때마다 달라지는 줄(주석, `psql`의 열쇠)은 뺀다.
    pub async fn statements(&self, dir: &str) -> Vec<String> {
        let path = format!("{dir}/{BACKUP_FILE}");
        let (_, text, _) = self.exec(ExecCommand::new(["cat", path.as_str()])).await;
        text.lines()
            .filter(|line| !(line.is_empty() || line.starts_with("--")))
            .filter(|line| !(line.starts_with("\\restrict") || line.starts_with("\\unrestrict")))
            .map(str::to_owned)
            .collect()
    }

    /// 종료 코드, 표준 출력, 표준 오류.
    async fn exec(&self, command: ExecCommand) -> (i64, String, String) {
        let mut ended = self
            .container
            .exec(command.with_cmd_ready_condition(CmdWaitFor::exit()))
            .await
            .expect("컨테이너에서 명령을 실행해야 한다");
        let output = ended
            .stdout_to_vec()
            .await
            .expect("표준 출력을 읽어야 한다");
        let errors = ended
            .stderr_to_vec()
            .await
            .expect("표준 오류를 읽어야 한다");
        let code = ended
            .exit_code()
            .await
            .expect("종료 코드를 물어야 한다")
            .expect("끝난 명령이다");
        let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
        (code, text(output), text(errors))
    }
}
