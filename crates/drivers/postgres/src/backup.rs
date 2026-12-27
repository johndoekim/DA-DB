//! `pg_dump`, `pg_restore`, `psql`로 백업하고 복원하는 방법(#171).
//!
//! 연결 정보는 libpq 환경 변수로 넘긴다. 이 PC에 있던 `PG…` 변수는 넘기지 않는다. 사용자와 DB의 이름은 연결 주소
//! (`postgresql://…`)로 넘긴다. Windows의 도구는 인자와 환경 변수를 시스템 코드 페이지로 읽어 한글 이름이 깨지는데, 주소에는
//! 글자를 영문 번호로 적을 수 있다.

use std::ffi::OsString;
use std::fmt::Write as _;

use dadb_core::{
    BACKUP_FILE, BackupCaution, BackupContent, BackupFormat, BackupOption, BackupScope,
    BackupTools, BackupUnit, ProductVersion, TlsMode, ToolCommand, ToolEndpoint, ToolInput,
    ToolJob, ToolOutcome, ToolRefusal, ToolTask, ToolText, leading_version, looks_like_text,
};

const PRODUCT: &str = "PostgreSQL";

/// 사용자 지정 형식 파일의 머리.
const ARCHIVE_HEAD: &[u8] = b"PGDMP";
/// `tar` 형식 파일의 첫 항목 이름. `pg_restore`가 읽는다.
const TAR_HEAD: &[u8] = b"toc.dat\0";

/// `pg_restore`가 오류를 건너뛰고 끝까지 갔을 때의 마지막 줄에 드는 글.
const RESTORED_WITH_ERRORS: &str = "errors ignored on restore";

/// 서버가 답하지 않을 때 기다리는 시간(초). 앱의 연결 시간 제한과 같다.
const CONNECT_TIMEOUT_SECS: &str = "10";

/// 서버가 알린 `server_version`(`16.9`, `18beta1`)을 읽는다.
pub(crate) fn server_version(text: &str) -> Option<ProductVersion> {
    let (major, minor) = leading_version(text)?;
    Some(ProductVersion {
        product: PRODUCT,
        major,
        minor,
    })
}

pub(crate) struct PgTools;

impl BackupTools for PgTools {
    fn unit(&self) -> BackupUnit {
        BackupUnit::Database
    }

    fn formats(&self) -> &'static [BackupFormat] {
        &[BackupFormat::Archive, BackupFormat::Sql]
    }

    fn programs(&self, task: ToolTask) -> &'static [&'static str] {
        match task {
            ToolTask::Backup { .. } => &["pg_dump"],
            ToolTask::Restore {
                format: BackupFormat::Archive,
            } => &["pg_restore"],
            ToolTask::Restore {
                format: BackupFormat::Sql,
            } => &["psql"],
        }
    }

    /// 설치 프로그램과 pgAdmin(세 도구를 함께 넣는다), 배포판과 Homebrew의 자리.
    fn folders(&self) -> &'static [&'static str] {
        &[
            "%ProgramFiles%/PostgreSQL/*/bin",
            "%ProgramFiles%/pgAdmin 4/runtime",
            "%LocalAppData%/Programs/pgAdmin 4/runtime",
            "/usr/lib/postgresql/*/bin",
            "/usr/pgsql-*/bin",
            "/opt/homebrew/opt/postgresql@*/bin",
            "/opt/homebrew/opt/libpq/bin",
            "/usr/local/opt/postgresql@*/bin",
            "/usr/local/opt/libpq/bin",
            "/Applications/Postgres.app/Contents/Versions/*/bin",
            "/Library/PostgreSQL/*/bin",
        ]
    }

    /// `pg_dump (PostgreSQL) 18.4`
    fn version(&self, output: &str) -> Option<ProductVersion> {
        let (_, version) = output.split_once("(PostgreSQL) ")?;
        server_version(version)
    }

    fn format_of(&self, head: &[u8]) -> Option<BackupFormat> {
        if head.starts_with(ARCHIVE_HEAD) || head.starts_with(TAR_HEAD) {
            Some(BackupFormat::Archive)
        } else {
            looks_like_text(head).then_some(BackupFormat::Sql)
        }
    }

    /// 압축 파일은 지우기와 소유자를 복원할 때 고른다. SQL 파일은 문장이 정해져 있어 백업할 때 고른다.
    fn options(&self, task: ToolTask, _scope: &BackupScope) -> &'static [(BackupOption, bool)] {
        match task {
            ToolTask::Backup {
                format: BackupFormat::Archive,
                ..
            } => &[],
            // 데이터만 담으면 만들고 지울 것이 없다.
            ToolTask::Backup {
                format: BackupFormat::Sql,
                content: BackupContent::Data,
            } => &[(BackupOption::NoOwnership, false)],
            ToolTask::Backup {
                format: BackupFormat::Sql,
                ..
            } => &[
                (BackupOption::DropFirst, false),
                (BackupOption::NoOwnership, false),
            ],
            ToolTask::Restore {
                format: BackupFormat::Archive,
            } => &[
                (BackupOption::DropFirst, false),
                (BackupOption::NoOwnership, false),
                (BackupOption::SkipErrors, false),
            ],
            ToolTask::Restore {
                format: BackupFormat::Sql,
            } => &[(BackupOption::SkipErrors, false)],
        }
    }

    fn cautions(&self, job: &ToolJob) -> Vec<BackupCaution> {
        let ToolTask::Restore { format } = job.task else {
            return match job.scope {
                BackupScope::Database => Vec::new(),
                BackupScope::Schema(_) | BackupScope::Relation { .. } => {
                    vec![BackupCaution::LeavesOutOthers]
                }
            };
        };
        let mut cautions = Vec::new();
        match format {
            BackupFormat::Archive if job.has(BackupOption::DropFirst) => {
                cautions.push(BackupCaution::DropsFirst);
            }
            BackupFormat::Archive => {}
            BackupFormat::Sql => {
                cautions.push(BackupCaution::MayDropTables);
                cautions.push(BackupCaution::RunsLocalCommands);
            }
        }
        cautions.push(if job.has(BackupOption::SkipErrors) {
            BackupCaution::KeepsPart
        } else {
            BackupCaution::UndoesAll
        });
        cautions
    }

    fn command(
        &self,
        endpoint: ToolEndpoint<'_>,
        job: &ToolJob,
        _tool: ProductVersion,
    ) -> Result<ToolCommand, ToolRefusal> {
        let target = endpoint.target;
        // 이름은 영문이 아니어도 영문으로 바꿔 적는다. 비밀번호를 그렇게 넘길 길은 명령줄이나 파일뿐이다.
        if endpoint.text == ToolText::CodePage && !target.password.expose().is_ascii() {
            return Err(ToolRefusal::PasswordCharacters);
        }
        let mut args: Vec<OsString> = vec![
            "--no-password".into(),
            format!("--dbname={}", address(&target.user, &target.database)).into(),
        ];
        match job.task {
            ToolTask::Backup { format, content } => backup_args(&mut args, job, format, content),
            ToolTask::Restore { format } => restore_args(&mut args, job, format),
        }
        let mut env: Vec<(&'static str, OsString)> = vec![
            ("PGHOST", target.host.clone().into()),
            ("PGPORT", endpoint.port().to_string().into()),
            ("PGCONNECT_TIMEOUT", CONNECT_TIMEOUT_SECS.into()),
            // 도구의 글을 영어로 받는다. 시스템 코드 페이지로 쓴 글은 읽지 못한다.
            ("LC_ALL", "C".into()),
            ("LANGUAGE", "C".into()),
        ];
        // 이름은 인증서를 확인하는 데 쓰고, 연결은 앱이 연 포트로 한다.
        if endpoint.local_port.is_some() {
            env.push(("PGHOSTADDR", "127.0.0.1".into()));
        }
        let (mode, ca) = match &target.tls {
            TlsMode::Disable => ("disable", None),
            TlsMode::Prefer => ("prefer", None),
            TlsMode::Require => ("require", None),
            TlsMode::VerifyCa { ca_file } => ("verify-ca", Some(ca_file.into())),
            TlsMode::VerifyFull { ca_file } => (
                "verify-full",
                // `system`은 PostgreSQL 16의 도구부터 안다.
                Some(
                    ca_file
                        .as_ref()
                        .map_or_else(|| OsString::from("system"), Into::into),
                ),
            ),
        };
        env.push(("PGSSLMODE", mode.into()));
        env.extend(ca.map(|ca| ("PGSSLROOTCERT", ca)));
        if let Some(client) = target.tool_client_cert()? {
            env.push(("PGSSLCERT", (&client.cert_file).into()));
            env.push(("PGSSLKEY", (&client.key_file).into()));
        }
        Ok(ToolCommand {
            args,
            input: match job.task {
                // 압축 파일을 읽을 때는 표준 입력을 이진으로 바꾼다. `psql`은 바꾸지 않는다.
                ToolTask::Restore {
                    format: BackupFormat::Sql,
                } => ToolInput::Named { flag: "--file=" },
                ToolTask::Restore {
                    format: BackupFormat::Archive,
                }
                | ToolTask::Backup { .. } => ToolInput::Stdin,
            },
            env,
            password: ("PGPASSWORD", target.password.clone()),
            cleared: &["PG"],
        })
    }

    /// `psql`의 줄은 `psql:<stdin>:12: ERROR:  …` 꼴이다. 심각도를 서버의 언어로 쓰는 서버도 있어, 실패가 아닌 것으로 아는
    /// 것만 뺀다. 알림을 실패로 세는 편이 실패를 놓치는 것보다 낫다.
    fn is_failure(&self, line: &str) -> bool {
        const HARMLESS: [&str; 5] = ["NOTICE:", "WARNING:", "INFO:", "LOG:", "DEBUG:"];
        if let Some(rest) = line.strip_prefix("psql:") {
            return !HARMLESS.iter().any(|severity| rest.contains(severity));
        }
        line.starts_with("pg_restore: error: ")
    }

    /// `pg_restore`는 건너뛴 오류가 있으면 끝까지 가고도 실패로 끝난다. `psql`은 성공으로 끝난다.
    fn outcome(&self, job: &ToolJob, succeeded: bool, failures: u64, last: &str) -> ToolOutcome {
        let reached_end = succeeded || last.contains(RESTORED_WITH_ERRORS);
        match (reached_end, failures) {
            (false, _) => ToolOutcome::Failed,
            (true, 0) => ToolOutcome::Done,
            (true, _) if job.has(BackupOption::SkipErrors) => ToolOutcome::SkippedErrors,
            (true, _) => ToolOutcome::Done,
        }
    }
}

fn backup_args(
    args: &mut Vec<OsString>,
    job: &ToolJob,
    format: BackupFormat,
    content: BackupContent,
) {
    args.push("--verbose".into());
    args.push(format!("--file={BACKUP_FILE}").into());
    args.push(
        match format {
            BackupFormat::Archive => "--format=custom",
            BackupFormat::Sql => "--format=plain",
        }
        .into(),
    );
    match content {
        BackupContent::All => {}
        BackupContent::Structure => args.push("--schema-only".into()),
        BackupContent::Data => args.push("--data-only".into()),
    }
    match &job.scope {
        BackupScope::Database => {}
        BackupScope::Schema(schema) => args.push(format!("--schema={}", pattern(schema)).into()),
        BackupScope::Relation { schema, name } => {
            args.push(format!("--table={}.{}", pattern(schema), pattern(name)).into());
        }
    }
    drop_and_ownership_args(args, job);
}

fn restore_args(args: &mut Vec<OsString>, job: &ToolJob, format: BackupFormat) {
    let stops = !job.has(BackupOption::SkipErrors);
    match format {
        BackupFormat::Archive => {
            args.push("--verbose".into());
            if stops {
                args.push("--exit-on-error".into());
            }
            drop_and_ownership_args(args, job);
        }
        BackupFormat::Sql => {
            args.extend(["--no-psqlrc", "--quiet"].map(OsString::from));
            if stops {
                args.push("--set=ON_ERROR_STOP=1".into());
            }
        }
    }
    if stops {
        args.push("--single-transaction".into());
    }
}

fn drop_and_ownership_args(args: &mut Vec<OsString>, job: &ToolJob) {
    if job.has(BackupOption::DropFirst) {
        args.extend(["--clean", "--if-exists"].map(OsString::from));
    }
    if job.has(BackupOption::NoOwnership) {
        args.extend(["--no-owner", "--no-privileges"].map(OsString::from));
    }
}

/// 이름과 글자 그대로 맞는 무늬. 영문은 큰따옴표로 감싼다. 그 안에서는 `*`, `?`, `.`이 뜻을 잃고 대소문자를 가린다. 다른 글자는
/// 따옴표 밖에 유니코드 번호로 적는다. 도구가 무늬를 정규식으로 바꿔 서버에 묻는다. 번호는 DB의 인코딩이 UTF-8일 때만 맞고,
/// 아니면 도구가 맞는 것이 없다고 알린다.
fn pattern(name: &str) -> String {
    let mut pattern = String::new();
    let mut quoted = false;
    for letter in name.chars() {
        if letter.is_ascii() != quoted {
            pattern.push('"');
            quoted = !quoted;
        }
        match letter {
            '"' => pattern.push_str("\"\""),
            letter if quoted => pattern.push(letter),
            // 번호 뒤의 글자가 번호로 읽히지 않게 묶는다.
            letter => {
                // `String`에 쓰는 일은 실패하지 않는다.
                let _ = write!(pattern, "(\\x{:x})", u32::from(letter));
            }
        }
    }
    if quoted {
        pattern.push('"');
    }
    pattern
}

/// 사용자와 DB를 정하는 연결 주소. 영문, 숫자가 아닌 글자는 UTF-8 바이트를 번호로 적는다. 서버의 주소와 비밀번호는 환경 변수에 있다.
fn address(user: &str, database: &str) -> String {
    format!("postgresql://{}@/{}", percent(user), percent(database))
}

fn percent(text: &str) -> String {
    text.bytes().fold(String::new(), |mut encoded, byte| {
        if byte.is_ascii_alphanumeric() {
            encoded.push(char::from(byte));
        } else {
            encoded.extend(['%', digit(byte >> 4), digit(byte & 0xf)]);
        }
        encoded
    })
}

/// 16진수 한 자리.
fn digit(value: u8) -> char {
    char::from_digit(value.into(), 16).map_or('0', |digit| digit.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        BackupCaution, BackupContent, BackupFormat, BackupOption, BackupScope, BackupTools as _,
        ClientCert, LoginMethod, NetworkTarget, Password, ProductVersion, Route, TlsMode,
        ToolCommand, ToolEndpoint, ToolJob, ToolOutcome, ToolRefusal, ToolTask, ToolText,
        Transport,
    };

    use super::{PgTools, server_version};

    const TOOL: ProductVersion = ProductVersion {
        product: "PostgreSQL",
        major: 18,
        minor: 4,
    };

    fn target(tls: TlsMode) -> NetworkTarget {
        NetworkTarget {
            host: "db.example.com".into(),
            port: 5433,
            user: "app".into(),
            login: LoginMethod::Password,
            password: Password::new("s3cr3t-pw"),
            database: "it's\\one".into(),
            tls,
            route: Route::Direct,
            client_cert: None,
        }
    }

    fn command_to(tls: TlsMode, local_port: Option<u16>, job: &ToolJob) -> ToolCommand {
        let endpoint = ToolEndpoint {
            target: &target(tls),
            local_port,
            transport: Transport::Tls,
            text: ToolText::Utf8,
        };
        PgTools.command(endpoint, job, TOOL).unwrap()
    }

    fn args(job: &ToolJob) -> Vec<String> {
        command_to(TlsMode::Prefer, None, job)
            .args
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
    }

    /// 클라이언트 인증서는 경로로 넘긴다. 키 암호는 넘길 방법이 없어 도구를 돌리지 않는다(#182).
    #[test]
    fn client_certificate_is_passed_by_path() {
        let job = backup(BackupScope::Database, BackupFormat::Archive, &[]);
        let paths = |tls, passphrase: &str| {
            let target = NetworkTarget {
                client_cert: Some(Box::new(ClientCert {
                    cert_file: "client.crt".into(),
                    key_file: "client.key".into(),
                    passphrase: Password::new(passphrase),
                })),
                ..target(tls)
            };
            let endpoint = ToolEndpoint {
                target: &target,
                local_port: None,
                transport: Transport::Tls,
                text: ToolText::Utf8,
            };
            PgTools.command(endpoint, &job, TOOL).map(|command| {
                let named = |name| command.env.iter().find(|(key, _)| *key == name);
                ["PGSSLCERT", "PGSSLKEY"]
                    .into_iter()
                    .filter_map(named)
                    .map(|(_, value)| value.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            })
        };

        let passed = paths(TlsMode::Require, "").unwrap();
        assert_eq!(passed, ["client.crt", "client.key"]);
        assert_eq!(paths(TlsMode::Disable, "key-pass").unwrap(), [""; 0]);
        let refused = paths(TlsMode::Require, "key-pass");
        assert_eq!(refused.unwrap_err(), ToolRefusal::EncryptedClientKey);
    }

    fn backup(scope: BackupScope, format: BackupFormat, options: &[BackupOption]) -> ToolJob {
        ToolJob {
            task: ToolTask::Backup {
                format,
                content: BackupContent::All,
            },
            scope,
            options: options.to_vec(),
        }
    }

    fn restore(format: BackupFormat, options: &[BackupOption]) -> ToolJob {
        ToolJob {
            task: ToolTask::Restore { format },
            scope: BackupScope::Database,
            options: options.to_vec(),
        }
    }

    fn env_of<'c>(command: &'c ToolCommand, name: &str) -> Option<&'c str> {
        command
            .env
            .iter()
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value.to_str())
    }

    #[test]
    fn backup_names_what_to_dump_exactly() {
        assert_eq!(
            args(&backup(BackupScope::Database, BackupFormat::Archive, &[])),
            [
                "--no-password",
                "--dbname=postgresql://app@/it%27s%5Cone",
                "--verbose",
                "--file=backup",
                "--format=custom",
            ]
        );
        let schema = BackupScope::Schema("Sales".into());
        assert!(
            args(&backup(schema, BackupFormat::Sql, &[]))
                .contains(&r#"--schema="Sales""#.to_owned())
        );
        let table = BackupScope::Relation {
            schema: "public".into(),
            name: "a\"b.*".into(),
        };
        assert!(
            args(&backup(table, BackupFormat::Sql, &[]))
                .contains(&r#"--table="public"."a""b.*""#.to_owned())
        );
    }

    /// Windows의 도구는 인자를 시스템 코드 페이지로 읽는다. 어떤 이름이든 영문으로만 적는다.
    #[test]
    fn names_are_written_in_ascii() {
        let table = BackupScope::Relation {
            schema: "가게 B".into(),
            name: "주문😀1a\"나".into(),
        };
        let job = backup(table, BackupFormat::Sql, &[]);
        let korean = NetworkTarget {
            user: "사용자@회사".into(),
            database: "가게/1".into(),
            ..target(TlsMode::Prefer)
        };
        let endpoint = |target, text| ToolEndpoint {
            target,
            local_port: None,
            transport: Transport::Tls,
            text,
        };
        let command = PgTools
            .command(endpoint(&korean, ToolText::CodePage), &job, TOOL)
            .unwrap();
        for expected in [
            "--dbname=postgresql://%EC%82%AC%EC%9A%A9%EC%9E%90%40%ED%9A%8C%EC%82%AC@/%EA%B0%80%EA%B2%8C%2F1",
            r#"--table=(\xac00)(\xac8c)" B".(\xc8fc)(\xbb38)(\x1f600)"1a"""(\xb098)"#,
        ] {
            assert!(command.args.contains(&expected.into()), "{command:?}");
        }

        let secret = NetworkTarget {
            login: LoginMethod::Password,
            password: Password::new("비밀"),
            ..target(TlsMode::Prefer)
        };
        let refusal = PgTools.command(endpoint(&secret, ToolText::CodePage), &job, TOOL);
        assert_eq!(refusal.unwrap_err(), ToolRefusal::PasswordCharacters);
        assert!(
            PgTools
                .command(endpoint(&secret, ToolText::Utf8), &job, TOOL)
                .is_ok()
        );
    }

    #[test]
    fn sql_options_go_into_the_file() {
        let job = backup(
            BackupScope::Database,
            BackupFormat::Sql,
            &[BackupOption::DropFirst, BackupOption::NoOwnership],
        );
        let args = args(&job);
        for expected in ["--clean", "--if-exists", "--no-owner", "--no-privileges"] {
            assert!(args.contains(&expected.to_owned()), "{args:?}");
        }
    }

    #[test]
    fn restore_stops_and_undoes_unless_errors_are_skipped() {
        for format in [BackupFormat::Archive, BackupFormat::Sql] {
            let whole = args(&restore(format, &[]));
            assert!(
                whole.contains(&"--single-transaction".to_owned()),
                "{whole:?}"
            );
            let skipping = args(&restore(format, &[BackupOption::SkipErrors]));
            for stop in [
                "--single-transaction",
                "--exit-on-error",
                "--set=ON_ERROR_STOP=1",
            ] {
                assert!(!skipping.contains(&stop.to_owned()), "{skipping:?}");
            }
        }
    }

    #[test]
    fn password_is_only_in_its_variable() {
        let command = command_to(
            TlsMode::Prefer,
            None,
            &backup(BackupScope::Database, BackupFormat::Sql, &[]),
        );
        assert_eq!(command.password.0, "PGPASSWORD");
        assert_eq!(command.password.1.expose(), "s3cr3t-pw");
        let shown = format!("{command:?}");
        assert!(!shown.contains("s3cr3t-pw"), "{shown}");
    }

    /// 터널을 거쳐도 인증서의 이름은 원래 호스트로 확인한다.
    #[test]
    fn tunnel_keeps_the_name_and_changes_the_address() {
        let job = restore(BackupFormat::Archive, &[]);
        let direct = command_to(TlsMode::VerifyFull { ca_file: None }, None, &job);
        assert_eq!(env_of(&direct, "PGPORT"), Some("5433"));
        assert_eq!(env_of(&direct, "PGHOSTADDR"), None);
        assert_eq!(env_of(&direct, "PGSSLROOTCERT"), Some("system"));

        let tls = TlsMode::VerifyFull {
            ca_file: Some("ca.pem".into()),
        };
        let through = command_to(tls, Some(40_000), &job);
        assert_eq!(env_of(&through, "PGHOST"), Some("db.example.com"));
        assert_eq!(env_of(&through, "PGHOSTADDR"), Some("127.0.0.1"));
        assert_eq!(env_of(&through, "PGPORT"), Some("40000"));
        assert_eq!(env_of(&through, "PGSSLMODE"), Some("verify-full"));
        assert_eq!(env_of(&through, "PGSSLROOTCERT"), Some("ca.pem"));
    }

    #[test]
    fn versions_and_formats_are_recognized() {
        assert_eq!(PgTools.version("pg_dump (PostgreSQL) 18.4\n"), Some(TOOL));
        assert_eq!(PgTools.version("mysqldump  Ver 8.4.13 for Linux"), None);
        assert_eq!(
            server_version("17.6 (Debian 17.6-1.pgdg12+1)").map(|version| version.to_string()),
            Some("PostgreSQL 17.6".to_owned())
        );
        assert_eq!(
            PgTools.format_of(b"PGDMP\x01\x10\x00"),
            Some(BackupFormat::Archive)
        );
        assert_eq!(
            PgTools.format_of(b"toc.dat\0\0\0"),
            Some(BackupFormat::Archive)
        );
        assert_eq!(
            PgTools.format_of(b"--\n-- PostgreSQL database dump"),
            Some(BackupFormat::Sql)
        );
        assert_eq!(PgTools.format_of(b"\x1f\x8b\x08\x00"), None);
    }

    #[test]
    fn skipped_errors_are_told_apart_from_failure() {
        let skipping = |format| restore(format, &[BackupOption::SkipErrors]);
        let reached = "pg_restore: warning: errors ignored on restore: 2";
        let archive = skipping(BackupFormat::Archive);
        assert_eq!(
            PgTools.outcome(&archive, false, 2, reached),
            ToolOutcome::SkippedErrors
        );
        let lost = "pg_restore: error: could not execute query: server closed the connection";
        assert_eq!(
            PgTools.outcome(&archive, false, 2, lost),
            ToolOutcome::Failed,
            "끝까지 가지 못했다"
        );
        assert_eq!(PgTools.outcome(&archive, true, 0, ""), ToolOutcome::Done);
        // `psql`은 문장이 실패해도 성공으로 끝난다.
        assert_eq!(
            PgTools.outcome(&skipping(BackupFormat::Sql), true, 1, ""),
            ToolOutcome::SkippedErrors
        );
        let stopping = restore(BackupFormat::Sql, &[]);
        assert_eq!(
            PgTools.outcome(&stopping, false, 1, ""),
            ToolOutcome::Failed
        );
        assert_eq!(PgTools.outcome(&stopping, true, 0, ""), ToolOutcome::Done);
    }

    /// 서버가 심각도를 제 언어로 써도 실패로 센다. 알림은 세지 않는다.
    #[test]
    fn failed_statements_are_counted() {
        for (line, failure) in [
            (
                r#"psql:<stdin>:3: ERROR:  relation "t" already exists"#,
                true,
            ),
            (
                r"psql://./pipe/dadb-1f:12: 오류:  릴레이션이 이미 있습니다",
                true,
            ),
            (
                "psql:<stdin>:4: NOTICE:  table \"t\" does not exist, skipping",
                false,
            ),
            (
                "psql:<stdin>:4: WARNING:  no privileges were granted",
                false,
            ),
            ("LINE 1: CREATE TABLE t (id int);", false),
            (
                "pg_restore: error: could not execute query: ERROR:  x",
                true,
            ),
            ("pg_restore: creating TABLE \"public.error\"", false),
            ("pg_restore: warning: errors ignored on restore: 1", false),
        ] {
            assert_eq!(PgTools.is_failure(line), failure, "{line}");
        }
    }

    #[test]
    fn restoring_tells_what_can_be_lost() {
        assert_eq!(
            PgTools.cautions(&restore(BackupFormat::Archive, &[])),
            [BackupCaution::UndoesAll]
        );
        assert_eq!(
            PgTools.cautions(&restore(
                BackupFormat::Archive,
                &[BackupOption::DropFirst, BackupOption::SkipErrors]
            )),
            [BackupCaution::DropsFirst, BackupCaution::KeepsPart]
        );
        assert!(
            PgTools
                .cautions(&restore(BackupFormat::Sql, &[]))
                .contains(&BackupCaution::RunsLocalCommands)
        );
    }
}
