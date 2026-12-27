//! `mysqldump`·`mariadb-dump`와 `mysql`·`mariadb`로 백업하고 복원하는 방법(#171).
//!
//! `MySQL`과 `MariaDB`의 도구는 이름과 인자가 거의 같지만 TLS와 몇 가지가 다르다. 도구에 `--version`을 물어 가른다. 이 PC의
//! 설정 파일(`my.cnf`, `.mylogin.cnf`)과 `MYSQL…` 변수는 쓰지 않는다. 도구를 다른 서버로 보낼 수 있다.

use std::ffi::OsString;
use std::path::Path;

use dadb_core::{
    BACKUP_FILE, BackupCaution, BackupContent, BackupFormat, BackupOption, BackupScope,
    BackupTools, BackupUnit, NetworkTarget, ProductVersion, TlsMode, ToolCommand, ToolEndpoint,
    ToolInput, ToolJob, ToolOutcome, ToolRefusal, ToolTask, ToolText, Transport, leading_version,
    looks_like_text,
};

use crate::handshake::Flavor;

const MYSQL: &str = "MySQL";
const MARIADB: &str = "MariaDB";

/// 옛 클라이언트를 위해 MariaDB 서버가 버전 앞에 붙이는 글.
const OLD_CLIENT_HEAD: &str = "5.5.5-";

/// 한 문장의 최대 크기. 서버의 `max_allowed_packet`이 이보다 작으면 서버가 정한다.
const MAX_PACKET: &str = "--max-allowed-packet=1G";

/// 서버가 인사하며 알린 버전을 읽는다.
pub(crate) fn server_version(greeting: &[u8]) -> Option<ProductVersion> {
    let product = match Flavor::of(greeting) {
        Flavor::MySql => MYSQL,
        Flavor::MariaDb => MARIADB,
    };
    let text = std::str::from_utf8(greeting).ok()?;
    let (major, minor) = leading_version(text.strip_prefix(OLD_CLIENT_HEAD).unwrap_or(text))?;
    Some(ProductVersion {
        product,
        major,
        minor,
    })
}

pub(crate) struct MySqlTools;

impl BackupTools for MySqlTools {
    fn unit(&self) -> BackupUnit {
        BackupUnit::Schema
    }

    fn formats(&self) -> &'static [BackupFormat] {
        &[BackupFormat::Sql]
    }

    fn programs(&self, task: ToolTask) -> &'static [&'static str] {
        match task {
            ToolTask::Backup { .. } => &["mysqldump", "mariadb-dump"],
            ToolTask::Restore { .. } => &["mysql", "mariadb"],
        }
    }

    fn folders(&self) -> &'static [&'static str] {
        &[
            "%ProgramFiles%/MySQL/MySQL Server */bin",
            "%ProgramFiles%/MySQL/MySQL Workbench *",
            "%ProgramFiles%/MariaDB */bin",
            "/usr/local/mysql/bin",
            "/opt/homebrew/opt/mysql/bin",
            "/opt/homebrew/opt/mysql@*/bin",
            "/opt/homebrew/opt/mysql-client/bin",
            "/opt/homebrew/opt/mariadb/bin",
            "/usr/local/opt/mysql/bin",
            "/usr/local/opt/mysql@*/bin",
            "/usr/local/opt/mysql-client/bin",
            "/usr/local/opt/mariadb/bin",
        ]
    }

    /// 제품의 버전은 꼴마다 자리가 다르다.
    /// - `mysqldump  Ver 8.4.13 for Linux on x86_64 (MySQL Community Server - GPL)`
    /// - `mysqldump  Ver 10.13 Distrib 5.7.44, for Linux (x86_64)`
    /// - `mariadb-dump  Ver 10.19 Distrib 10.6.28-MariaDB, for debian-linux-gnu (x86_64)`
    /// - `mariadb-dump from 11.8.10-MariaDB, client 10.20 for debian-linux-gnu (x86_64)`
    fn version(&self, output: &str) -> Option<ProductVersion> {
        let (_, version) = ["Distrib ", " from ", "Ver "]
            .iter()
            .find_map(|head| output.split_once(head))?;
        let (major, minor) = leading_version(version)?;
        let product = if output.contains(MARIADB) {
            MARIADB
        } else {
            MYSQL
        };
        Some(ProductVersion {
            product,
            major,
            minor,
        })
    }

    fn format_of(&self, head: &[u8]) -> Option<BackupFormat> {
        looks_like_text(head).then_some(BackupFormat::Sql)
    }

    fn options(&self, task: ToolTask, scope: &BackupScope) -> &'static [(BackupOption, bool)] {
        match (task, scope) {
            (ToolTask::Restore { .. }, _) => &[(BackupOption::SkipErrors, false)],
            // 데이터만 담으면 만들고 지울 것이 없다.
            (
                ToolTask::Backup {
                    content: BackupContent::Data,
                    ..
                },
                _,
            ) => &[],
            // 도구는 테이블 하나를 골라도 그 DB의 저장 프로그램을 모두 넣는다.
            (ToolTask::Backup { .. }, BackupScope::Relation { .. }) => {
                &[(BackupOption::DropFirst, true)]
            }
            (ToolTask::Backup { .. }, BackupScope::Database | BackupScope::Schema(_)) => &[
                (BackupOption::DropFirst, true),
                (BackupOption::Programs, true),
            ],
        }
    }

    /// 서버가 테이블을 만들고 지우는 문장마다 커밋해 되돌릴 수 없다.
    fn cautions(&self, job: &ToolJob) -> Vec<BackupCaution> {
        match (job.task, &job.scope) {
            (ToolTask::Restore { .. }, _) => {
                vec![BackupCaution::MayDropTables, BackupCaution::KeepsPart]
            }
            (ToolTask::Backup { .. }, BackupScope::Relation { .. }) => {
                vec![BackupCaution::LeavesOutOthers]
            }
            (ToolTask::Backup { .. }, BackupScope::Database | BackupScope::Schema(_)) => Vec::new(),
        }
    }

    fn command(
        &self,
        endpoint: ToolEndpoint<'_>,
        job: &ToolJob,
        tool: ProductVersion,
    ) -> Result<ToolCommand, ToolRefusal> {
        let target = endpoint.target;
        if endpoint.text == ToolText::CodePage {
            check_characters(target, job, tool)?;
        }
        let host = match endpoint.local_port {
            Some(_) => "127.0.0.1",
            None => &target.host,
        };
        // 설정 파일을 읽지 않는 인자는 맨 앞에 있어야 한다.
        let mut args: Vec<OsString> = vec![
            "--no-defaults".into(),
            "--protocol=TCP".into(),
            format!("--host={host}").into(),
            format!("--port={}", endpoint.port()).into(),
            format!("--user={}", target.user).into(),
            "--default-character-set=utf8mb4".into(),
            MAX_PACKET.into(),
        ];
        if tool.product == MARIADB {
            mariadb_tls(&mut args, endpoint)?;
        } else {
            mysql_tls(&mut args, endpoint)?;
        }
        client_cert_args(&mut args, target)?;
        match job.task {
            ToolTask::Backup { content, .. } => backup_args(&mut args, job, content, tool),
            ToolTask::Restore { .. } => {
                // 파일에 든 `system`이나 `\!`를 실행하지 않고, 이진 값의 줄바꿈을 바꾸지 않는다. `MySQL`의 Windows 도구는
                // 이렇게 해도 줄 끝의 CR 하나를 뺀다. 데이터의 줄바꿈은 백업할 때 `\r\n`으로 적혀 바뀌지 않는다.
                args.push("--binary-mode".into());
                if job.has(BackupOption::SkipErrors) {
                    args.push("--force".into());
                }
                args.push("--".into());
                args.push(schema_of(job, &target.database).into());
            }
        }
        Ok(ToolCommand {
            args,
            input: ToolInput::Stdin,
            // `--no-defaults`를 주어도 읽는 로그인 파일을 없는 파일로 돌린다.
            env: vec![("MYSQL_TEST_LOGIN_FILE", "dadb-none".into())],
            password: ("MYSQL_PWD", target.password.clone()),
            cleared: &["MYSQL", "MARIADB"],
        })
    }

    fn is_failure(&self, line: &str) -> bool {
        line.starts_with("ERROR ")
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

/// Windows에서 `tool`이 읽지 못하는 글자가 있는지. `MariaDB`는 10.8부터 모두 읽는다. `MySQL`의 `mysql`은 인자만 읽고,
/// `mysqldump`는 아무것도 읽지 못한다.
fn check_characters(
    target: &NetworkTarget,
    job: &ToolJob,
    tool: ProductVersion,
) -> Result<(), ToolRefusal> {
    if tool.product == MARIADB && (tool.major, tool.minor) >= (10, 8) {
        return Ok(());
    }
    if !target.password.expose().is_ascii() {
        return Err(ToolRefusal::PasswordCharacters);
    }
    let table = match &job.scope {
        BackupScope::Relation { name, .. } => name,
        BackupScope::Database | BackupScope::Schema(_) => "",
    };
    let names = [&target.user, schema_of(job, &target.database), table];
    let reads_names = tool.product == MYSQL && matches!(job.task, ToolTask::Restore { .. });
    if reads_names || names.iter().all(|name| name.is_ascii()) {
        Ok(())
    } else {
        Err(ToolRefusal::NameCharacters)
    }
}

/// 백업하거나 복원할 스키마. DB 전체를 고르면 연결 설정의 DB다.
fn schema_of<'j>(job: &'j ToolJob, connected: &'j str) -> &'j str {
    match &job.scope {
        BackupScope::Database => connected,
        BackupScope::Schema(schema) | BackupScope::Relation { schema, .. } => schema,
    }
}

fn backup_args(
    args: &mut Vec<OsString>,
    job: &ToolJob,
    content: BackupContent,
    tool: ProductVersion,
) {
    args.extend(
        [
            // 잠그지 않고 한 시점의 데이터를 읽는다.
            "--single-transaction",
            // 없으면 PROCESS 권한이 있어야 한다.
            "--no-tablespaces",
            "--hex-blob",
            "--verbose",
        ]
        .map(OsString::from),
    );
    args.push(format!("--result-file={BACKUP_FILE}").into());
    if tool.product == MYSQL {
        // 넣으면 관리자만 복원할 수 있고, 같은 서버에는 복원되지 않는다.
        args.push("--set-gtid-purged=OFF".into());
        if tool.major >= 8 {
            // 옛 서버와 MariaDB에는 통계 표가 없다.
            args.push("--column-statistics=0".into());
        }
    }
    match content {
        BackupContent::All => {}
        BackupContent::Structure => args.push("--no-data".into()),
        BackupContent::Data => {
            args.extend(["--no-create-info", "--skip-triggers"].map(OsString::from));
        }
    }
    if content != BackupContent::Data && !job.has(BackupOption::DropFirst) {
        args.push("--skip-add-drop-table".into());
    }
    if job.has(BackupOption::Programs) {
        args.extend(["--routines", "--events"].map(OsString::from));
    }
    args.push("--".into());
    args.push(schema_of(job, "").into());
    if let BackupScope::Relation { name, .. } = &job.scope {
        args.push(name.into());
    }
}

/// 클라이언트 인증서의 인자(#182). 두 제품의 도구가 같다.
fn client_cert_args(args: &mut Vec<OsString>, target: &NetworkTarget) -> Result<(), ToolRefusal> {
    if let Some(client) = target.tool_client_cert()? {
        args.push(path_argument("--ssl-cert=", &client.cert_file));
        args.push(path_argument("--ssl-key=", &client.key_file));
    }
    Ok(())
}

/// MySQL 도구의 TLS 인자.
fn mysql_tls(args: &mut Vec<OsString>, endpoint: ToolEndpoint<'_>) -> Result<(), ToolRefusal> {
    let (mode, ca) = match &endpoint.target.tls {
        TlsMode::Disable => ("DISABLED", None),
        TlsMode::Prefer => ("PREFERRED", None),
        TlsMode::Require => ("REQUIRED", None),
        TlsMode::VerifyCa { ca_file } => ("VERIFY_CA", Some(ca_file)),
        TlsMode::VerifyFull { .. } if endpoint.local_port.is_some() => {
            return Err(ToolRefusal::CertificateThroughTunnel);
        }
        TlsMode::VerifyFull { ca_file } => (
            "VERIFY_IDENTITY",
            Some(ca_file.as_ref().ok_or(ToolRefusal::CaFileNeeded)?),
        ),
    };
    args.push(format!("--ssl-mode={mode}").into());
    args.extend(ca.map(|ca| ca_argument(ca)));
    if ca.is_none() {
        // 암호화하지 않은 연결에서도 `caching_sha2_password`로 로그인한다. 앱의 드라이버와 같다.
        args.push("--get-server-public-key".into());
    }
    Ok(())
}

/// MariaDB 도구의 TLS 인자. "서버가 받으면"과 "CA만 확인"이 없다. 앞은 앱이 맺은 연결을 따르고, 뒤는 이름까지 확인한다.
fn mariadb_tls(args: &mut Vec<OsString>, endpoint: ToolEndpoint<'_>) -> Result<(), ToolRefusal> {
    let unverified = ["--ssl", "--skip-ssl-verify-server-cert"].map(OsString::from);
    let ca = match &endpoint.target.tls {
        TlsMode::Disable => {
            args.push("--skip-ssl".into());
            return Ok(());
        }
        TlsMode::Prefer if endpoint.transport != Transport::Tls => {
            args.push("--skip-ssl".into());
            return Ok(());
        }
        TlsMode::Prefer | TlsMode::Require => {
            args.extend(unverified);
            return Ok(());
        }
        TlsMode::VerifyCa { ca_file } => Some(ca_file),
        TlsMode::VerifyFull { ca_file } => ca_file.as_ref(),
    };
    if endpoint.local_port.is_some() {
        return Err(ToolRefusal::CertificateThroughTunnel);
    }
    args.extend(["--ssl", "--ssl-verify-server-cert"].map(OsString::from));
    args.extend(ca.map(|ca| ca_argument(ca)));
    Ok(())
}

fn ca_argument(ca: &Path) -> OsString {
    path_argument("--ssl-ca=", ca)
}

fn path_argument(name: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(name);
    argument.push(path);
    argument
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use dadb_core::{
        BackupContent, BackupFormat, BackupOption, BackupScope, BackupTools as _, ClientCert,
        LoginMethod, NetworkTarget, Password, ProductVersion, Route, TlsMode, ToolEndpoint,
        ToolJob, ToolOutcome, ToolRefusal, ToolTask, ToolText, Transport,
    };

    use super::{MARIADB, MYSQL, MySqlTools, server_version};

    fn version(product: &'static str, major: u16, minor: u16) -> ProductVersion {
        ProductVersion {
            product,
            major,
            minor,
        }
    }

    fn target(tls: TlsMode) -> NetworkTarget {
        NetworkTarget {
            host: "db.example.com".into(),
            port: 3307,
            user: "app".into(),
            login: LoginMethod::Password,
            password: Password::new("s3cr3t-pw"),
            database: String::new(),
            tls,
            route: Route::Direct,
            client_cert: None,
        }
    }

    fn try_args(
        tls: TlsMode,
        local_port: Option<u16>,
        job: &ToolJob,
        tool: ProductVersion,
    ) -> Result<Vec<String>, ToolRefusal> {
        let endpoint = ToolEndpoint {
            target: &target(tls),
            local_port,
            transport: Transport::Plain,
            text: ToolText::Utf8,
        };
        let command = MySqlTools.command(endpoint, job, tool)?;
        let args = command
            .args
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect();
        Ok(args)
    }

    fn backup(content: BackupContent, scope: BackupScope, options: &[BackupOption]) -> ToolJob {
        ToolJob {
            task: ToolTask::Backup {
                format: BackupFormat::Sql,
                content,
            },
            scope,
            options: options.to_vec(),
        }
    }

    fn restore(options: &[BackupOption]) -> ToolJob {
        ToolJob {
            task: ToolTask::Restore {
                format: BackupFormat::Sql,
            },
            scope: BackupScope::Schema("shop".into()),
            options: options.to_vec(),
        }
    }

    fn table() -> BackupScope {
        BackupScope::Relation {
            schema: "shop".into(),
            name: "-orders".into(),
        }
    }

    /// 클라이언트 인증서는 경로로 넘긴다. 키 암호는 넘길 방법이 없어 도구를 돌리지 않는다(#182).
    #[test]
    fn client_certificate_is_passed_by_path() {
        let job = backup(BackupContent::All, table(), &[]);
        let passed = |tls, passphrase: &str, tool| {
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
            MySqlTools.command(endpoint, &job, tool).map(|command| {
                ["--ssl-cert=client.crt", "--ssl-key=client.key"]
                    .iter()
                    .filter(|arg| command.args.contains(&OsString::from(**arg)))
                    .count()
            })
        };

        for tool in [version(MYSQL, 8, 4), version(MARIADB, 11, 8)] {
            assert_eq!(passed(TlsMode::Require, "", tool).unwrap(), 2);
            assert_eq!(passed(TlsMode::Disable, "key-pass", tool).unwrap(), 0);
            assert_eq!(
                passed(TlsMode::Require, "key-pass", tool).unwrap_err(),
                ToolRefusal::EncryptedClientKey
            );
        }
    }

    #[test]
    fn config_files_are_off_first_and_names_come_last() {
        let job = backup(BackupContent::All, table(), &[BackupOption::DropFirst]);
        let args = try_args(TlsMode::Prefer, None, &job, version(MYSQL, 8, 4)).unwrap();
        assert_eq!(args[0], "--no-defaults");
        assert_eq!(args[args.len() - 3..], ["--", "shop", "-orders"]);
        assert!(!args.contains(&"--routines".to_owned()), "{args:?}");
        assert!(!args.iter().any(|arg| arg.contains("s3cr3t-pw")));
    }

    #[test]
    fn flags_follow_the_tool() {
        let schema = BackupScope::Schema("shop".into());
        let job = backup(BackupContent::All, schema, &[BackupOption::Programs]);
        let args = |tool| try_args(TlsMode::Require, None, &job, tool).unwrap();
        let mysql = args(version(MYSQL, 9, 7));
        for flag in [
            "--set-gtid-purged=OFF",
            "--column-statistics=0",
            "--ssl-mode=REQUIRED",
            "--routines",
            "--skip-add-drop-table",
        ] {
            assert!(mysql.contains(&flag.to_owned()), "{mysql:?}");
        }
        let old = args(version(MYSQL, 5, 7));
        assert!(
            !old.contains(&"--column-statistics=0".to_owned()),
            "{old:?}"
        );
        let maria = args(version(MARIADB, 11, 8));
        for flag in ["--set-gtid-purged=OFF", "--ssl-mode=REQUIRED"] {
            assert!(!maria.contains(&flag.to_owned()), "{maria:?}");
        }
        assert!(maria.contains(&"--ssl".to_owned()), "{maria:?}");
    }

    #[test]
    fn data_only_has_nothing_to_create() {
        let job = backup(BackupContent::Data, table(), &[]);
        let args = try_args(TlsMode::Disable, None, &job, version(MARIADB, 12, 3)).unwrap();
        assert!(args.contains(&"--no-create-info".to_owned()), "{args:?}");
        assert!(!args.contains(&"--skip-add-drop-table".to_owned()));
        assert!(args.contains(&"--skip-ssl".to_owned()), "{args:?}");
    }

    /// 파일에 든 클라이언트 명령을 실행하지 않는다.
    #[test]
    fn restore_turns_client_commands_off() {
        for tool in [version(MYSQL, 8, 4), version(MARIADB, 11, 8)] {
            let args = try_args(TlsMode::Prefer, None, &restore(&[]), tool).unwrap();
            assert!(args.contains(&"--binary-mode".to_owned()), "{args:?}");
            assert!(!args.contains(&"--force".to_owned()), "{args:?}");
            assert_eq!(args[args.len() - 2..], ["--", "shop"]);
        }
    }

    /// 확인할 수 없는 인증서를 확인하지 않고 넘어가지 않는다.
    #[test]
    fn certificate_checks_are_never_weakened() {
        let full = |ca: Option<&str>| TlsMode::VerifyFull {
            ca_file: ca.map(Into::into),
        };
        let ca = || TlsMode::VerifyCa {
            ca_file: "ca.pem".into(),
        };
        let job = restore(&[]);
        let mysql = |tls, port| try_args(tls, port, &job, version(MYSQL, 8, 4));
        let maria = |tls, port| try_args(tls, port, &job, version(MARIADB, 11, 8));
        let tunnel = Some(40_000);

        assert_eq!(mysql(full(None), None), Err(ToolRefusal::CaFileNeeded));
        assert_eq!(
            mysql(full(Some("ca.pem")), tunnel),
            Err(ToolRefusal::CertificateThroughTunnel)
        );
        let args = mysql(ca(), tunnel).unwrap();
        assert!(
            args.contains(&"--ssl-mode=VERIFY_CA".to_owned()),
            "{args:?}"
        );
        assert!(args.contains(&"--ssl-ca=ca.pem".to_owned()), "{args:?}");
        assert!(args.contains(&"--host=127.0.0.1".to_owned()), "{args:?}");
        assert!(args.contains(&"--port=40000".to_owned()), "{args:?}");

        assert_eq!(
            maria(ca(), tunnel),
            Err(ToolRefusal::CertificateThroughTunnel)
        );
        let args = maria(ca(), None).unwrap();
        assert!(
            args.contains(&"--ssl-verify-server-cert".to_owned()),
            "{args:?}"
        );
    }

    /// Windows의 도구가 읽지 못하는 글자는 깨진 채로 넘기지 않고 미리 알린다.
    #[test]
    fn characters_the_tool_cannot_read_are_refused() {
        let ask = |user: &str, password, job: &ToolJob, tool, text| {
            let target = NetworkTarget {
                user: user.into(),
                login: LoginMethod::Password,
                password: Password::new(password),
                ..target(TlsMode::Prefer)
            };
            let endpoint = ToolEndpoint {
                target: &target,
                local_port: None,
                transport: Transport::Plain,
                text,
            };
            MySqlTools.command(endpoint, job, tool).err()
        };
        let [mysql, maria, old_maria] = [
            version(MYSQL, 8, 4),
            version(MARIADB, 10, 8),
            version(MARIADB, 10, 6),
        ];
        let save = |scope| backup(BackupContent::All, scope, &[]);
        let shop = save(BackupScope::Schema("shop".into()));
        let korean = save(BackupScope::Schema("가게".into()));
        let korean_table = save(BackupScope::Relation {
            schema: "shop".into(),
            name: "주문".into(),
        });
        let load = ToolJob {
            scope: BackupScope::Schema("가게".into()),
            ..restore(&[])
        };
        let names = Some(ToolRefusal::NameCharacters);
        let secret = Some(ToolRefusal::PasswordCharacters);
        for (user, password, job, tool, expected) in [
            ("app", "pw", &shop, mysql, None),
            ("app", "pw", &korean, mysql, names),
            ("app", "pw", &korean_table, mysql, names),
            ("앱", "pw", &shop, mysql, names),
            ("앱", "pw", &load, mysql, None),
            ("app", "비밀", &load, mysql, secret),
            ("앱", "비밀", &korean, maria, None),
            ("app", "pw", &load, old_maria, names),
        ] {
            let on_windows = ask(user, password, job, tool, ToolText::CodePage);
            assert_eq!(on_windows, expected, "{user} {tool} {job:?}");
            let elsewhere = ask(user, password, job, tool, ToolText::Utf8);
            assert_eq!(elsewhere, None, "{user} {tool} {job:?}");
        }
    }

    #[test]
    fn versions_are_read_from_every_shape() {
        for (output, expected) in [
            (
                "mysqldump  Ver 9.7.4 for Linux on x86_64 (MySQL Community Server - GPL)",
                version(MYSQL, 9, 7),
            ),
            (
                "mysqldump  Ver 10.13 Distrib 5.7.44, for Linux (x86_64)",
                version(MYSQL, 5, 7),
            ),
            (
                "mysqldump  Ver 10.19 Distrib 10.6.28-MariaDB, for debian-linux-gnu (x86_64)",
                version(MARIADB, 10, 6),
            ),
            (
                "mariadb-dump from 11.8.10-MariaDB, client 10.20 for debian-linux-gnu (x86_64)",
                version(MARIADB, 11, 8),
            ),
        ] {
            assert_eq!(MySqlTools.version(output), Some(expected), "{output}");
        }
        assert_eq!(MySqlTools.version("pg_dump (PostgreSQL) 18.4"), None);
    }

    #[test]
    fn servers_tell_their_product_and_version() {
        for (greeting, expected) in [
            ("8.4.13", version(MYSQL, 8, 4)),
            ("5.5.5-10.11.6-MariaDB-1:10.11.6", version(MARIADB, 10, 11)),
            ("12.3.4-MariaDB-ubu2404", version(MARIADB, 12, 3)),
        ] {
            assert_eq!(server_version(greeting.as_bytes()), Some(expected));
        }
    }

    #[test]
    fn forced_errors_are_told_apart_from_failure() {
        assert!(MySqlTools.is_failure("ERROR 1050 (42S01) at line 22: Table 't' already exists"));
        assert!(!MySqlTools.is_failure("-- Connecting to 127.0.0.1..."));
        let skipping = restore(&[BackupOption::SkipErrors]);
        assert_eq!(
            MySqlTools.outcome(&skipping, true, 1, ""),
            ToolOutcome::SkippedErrors
        );
        assert_eq!(
            MySqlTools.outcome(&skipping, true, 0, ""),
            ToolOutcome::Done
        );
        assert_eq!(
            MySqlTools.outcome(&skipping, false, 1, ""),
            ToolOutcome::Failed,
            "중간에 연결이 끊겼다"
        );
        assert_eq!(
            MySqlTools.outcome(&restore(&[]), false, 1, ""),
            ToolOutcome::Failed
        );
    }
}
