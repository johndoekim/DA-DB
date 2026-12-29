//! 읽은 DBeaver 연결을 DA-DB 연결로 바꾸는 판단(순수 함수).
//!
//! 정한 이유는 Task #74 수행계획서 3절에 있다. 운영 표시는 안전 쪽으로 정한다: DBeaver 기본 유형 `prod`, 확인
//! 설정이 켜졌거나 이름에 운영 표시가 있는 사용자 유형, 정의를 찾지 못한 유형은 운영이다(CLAUDE.md 7절). 옮기지 못하는
//! 터널이나 처리기가 있으면 그 연결은 가져오지 않는다(터널 없이 들이면 다른 길로 연결한다).

mod proxy;
mod tls;

use std::collections::HashSet;
use std::time::SystemTime;

use dadb_core::{
    AccessMode, ClientCertSupport, CommitMode, HostForm, LoginMethod, NetworkDefaults, Password,
    TargetForm, Text, plural, tr, tr_format,
};

use super::source::{ConnectionType, Handler, SourceConnection};
use super::{DbeaverWorkspace, WorkspaceConnection};
use crate::client_cert::ClientCertInput;
use crate::folder::{ConnectionList, FolderId};
use crate::keychain::{SecretKind, Secrets};
use crate::profile::{
    ConnectionId, ConnectionProfile, ConnectionTag, PasswordStorage, ProfileInput, SecretChanges,
    TlsKind, build_profile,
};
use crate::proxy::ProxyInput;
use crate::ssh::{
    JumpServers, MAX_JUMPS, SSH_DEFAULT_PORT, SshAuthKind, SshInput, SshServerInput,
    check_ssh_server,
};

/// DBeaver (provider, driver) → DA-DB 드라이버. DB를 더할 때는 여기에 한 줄을 더한다(앱은 고치지 않는다).
struct Database {
    providers: &'static [&'static str],
    drivers: &'static [&'static str],
    id: &'static str,
    name: &'static str,
    /// 사용자를 비운 연결에서 JDBC 드라이버가 쓰는 이름. 없으면 비었다.
    blank_user: &'static str,
    /// 트랜잭션이 있는지. 없으면 유형의 수동 커밋을 옮기지 않는다.
    transactions: bool,
    /// 파일 DB의 JDBC 주소에서 파일 경로 앞에 붙는 글. 네트워크 DB는 비었다.
    file_url: &'static str,
}

/// 확인한 출처: 설치된 DBeaver 25.3.2의 `plugin.xml`(PostgreSQL, MySQL, SQLite, SQL Server, ClickHouse, Generic 확장), 옛 SQLite 연결은
/// DBeaver 문서의 `generic`/`sqlite_jdbc`. 같은 프로토콜의 다른 DB(TimescaleDB, MariaDB, Azure SQL, Babelfish 등)는 이 드라이버로
/// 확인하지 않아 넣지 않는다.
const DATABASES: [Database; 6] = [
    Database {
        providers: &["postgresql"],
        drivers: &["postgres-jdbc", "postgresql"],
        id: "postgres",
        name: "PostgreSQL",
        blank_user: "",
        transactions: true,
        file_url: "",
    },
    Database {
        providers: &["mysql"],
        drivers: &["mysql8", "mysql5"],
        id: "mysql",
        name: "MySQL",
        blank_user: "",
        transactions: true,
        file_url: "",
    },
    Database {
        providers: &["sqlite", "generic"],
        drivers: &["sqlite_jdbc"],
        id: "sqlite",
        name: "SQLite",
        blank_user: "",
        transactions: true,
        file_url: "jdbc:sqlite:",
    },
    Database {
        providers: &["sqlserver", "mssql"],
        // 뒤의 다섯은 DBeaver가 앞의 둘로 바꾼 옛 이름이다. 옛 작업 공간의 파일에 남아 있다.
        drivers: &[
            "microsoft",
            "jtds",
            "mssql_jdbc_ms_new",
            "mssql_jdbc_ms",
            "mssql_jdbc_legacy",
            "mssql_jdbc_jtds",
            "mssql_jtds_legacy",
        ],
        id: "sqlserver",
        name: "SQL Server",
        blank_user: "",
        transactions: true,
        file_url: "",
    },
    Database {
        // 확장이 생기기 전의 연결은 `generic`이다.
        providers: &["clickhouse", "generic"],
        drivers: &["com_clickhouse", "yandex_clickhouse"],
        id: "clickhouse",
        name: "ClickHouse",
        blank_user: "default",
        transactions: false,
        file_url: "",
    },
    Database {
        providers: &["generic"],
        drivers: &["duckdb_jdbc"],
        id: "duckdb",
        name: "DuckDB",
        blank_user: "",
        transactions: true,
        file_url: "jdbc:duckdb:",
    },
];

/// 파일 자리에 적은 파일이 아닌 것: 메모리 DB(`:memory:`)와 원격 `DuckDB`(`md:`, `motherduck:`).
const NOT_FILES: [&str; 3] = [":memory:", "md:", "motherduck:"];

/// 사용자와 비밀번호로 로그인하는 인증 방식.
const PASSWORD_AUTH_MODELS: [&str; 2] = ["native", "sqlserver_database"];
/// 지금 Windows 계정으로 로그인하는 인증 방식(SQL Server).
const WINDOWS_AUTH_MODEL: &str = "sqlserver_windows";

/// 연결에 유형이 없을 때 DBeaver 앱이 보는 유형.
const DEFAULT_TYPE: &str = "dev";

/// DBeaver 기본 연결 유형(`DBPConnectionType`의 DEV, TEST, PROD)의 처음 값.
struct BuiltinType {
    id: &'static str,
    production: bool,
    auto_commit: bool,
}

/// 기본 유형도 사용자가 DBeaver 설정에서 확인과 자동 커밋을 바꿀 수 있고, DBeaver 앱은 연결이 쓰는 유형을 바꾼 값
/// 그대로 `connection-types`에 적는다(`DataSourceSerializerModern`). 그래서 파일의 정의를 먼저 쓰고, 정의가 없을 때만
/// 이 값을 쓴다.
const BUILTIN_TYPES: [BuiltinType; 3] = [
    BuiltinType {
        id: "dev",
        production: false,
        auto_commit: true,
    },
    BuiltinType {
        id: "test",
        production: false,
        auto_commit: true,
    },
    BuiltinType {
        id: "prod",
        production: true,
        auto_commit: false,
    },
];

/// 원격 주소에는 토큰이 들어 있을 수 있어 적힌 것을 보이지 않는다.
const NOT_FILE_REASON: Text = Text::new(
    "파일이 아닌 DB(메모리, MotherDuck)는 지원하지 않습니다",
    "Databases that are not files (in-memory, MotherDuck) are not supported",
);

pub(super) const DUPLICATE_NOTE: Text = Text::new(
    "같은 이름의 연결이 있습니다. 선택하면 이름에 번호를 붙입니다",
    "A connection with this name already exists. If you select this one, a number is added to its \
     name",
);
pub(super) const SAME_NAME_NOTE: Text = Text::new(
    "DBeaver에 같은 이름의 연결이 더 있습니다. 함께 선택하면 뒤의 것에 번호를 붙입니다",
    "DBeaver has another connection with this name. If you select both, a number is added to the \
     later one",
);
const NO_PASSWORD_NOTE: Text = Text::new(
    "DBeaver에 저장된 비밀번호가 없어 연결할 때 묻습니다",
    "DBeaver has no saved password, so you will be asked when you connect",
);
const NO_SSH_PASSWORD_NOTE: Text = Text::new(
    "DBeaver에 저장된 SSH 비밀번호가 없어 연결할 때 묻습니다",
    "DBeaver has no saved SSH password, so you will be asked when you connect",
);
const NO_JUMP_PASSWORD_NOTE: Text = Text::new(
    "DBeaver에 저장된 점프 서버 비밀번호가 없어 연결할 때 묻습니다",
    "DBeaver has no saved jump server password, so you will be asked when you connect",
);
const BOOTSTRAP_NOTE: Text = Text::new(
    "연결 시작 설정(기본 스키마·카탈로그, 시작 쿼리, 격리 수준)은 옮기지 않았습니다",
    "Connection startup settings (default schema or catalog, startup queries, isolation level) \
     were not imported",
);
const EMPTY_FOLDER_NOTE: Text = Text::new(
    "빈 폴더 이름은 건너뛰었습니다",
    "Empty folder names were skipped",
);

/// 이 대응 표가 쓰는 DA-DB 드라이버 id. 앱 테스트가 빌드의 드라이버 id와 맞춰 본다.
pub fn dbeaver_driver_ids() -> impl Iterator<Item = &'static str> {
    DATABASES.iter().map(|database| database.id)
}

/// 가져오기 대화상자에 보일 목록.
pub struct ImportPlan {
    /// 읽은 DBeaver 폴더(`.dbeaver`).
    pub dir: std::path::PathBuf,
    /// 작업 공간 전체의 알림(비밀번호 파일을 풀지 못함, 키체인 없음 등).
    pub notices: Vec<String>,
    /// 폴더 경로, 이름 순.
    pub items: Vec<ImportItem>,
}

impl ImportPlan {
    /// 처음에 고를 행: 가져올 수 있고 이름이 겹치지 않는 것.
    #[must_use]
    pub fn initially_chosen(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.state == ItemState::Ready)
            .map(|(index, _)| index)
            .collect()
    }
}

/// 연결 하나. 비밀번호를 들어 `Debug`를 두지 않는다.
pub struct ImportItem {
    /// 목록에 보일 이름(가져오면 겹칠 때 번호가 붙는다).
    pub name: String,
    /// DBeaver 폴더 경로의 이름들. 맨 위면 비었다.
    pub folder: Vec<String>,
    /// DB 이름(`PostgreSQL`, 지원하지 않으면 DBeaver 쪽 이름).
    pub db: String,
    /// 운영 표시.
    pub tag: ConnectionTag,
    /// 읽기 전용.
    pub access: AccessMode,
    /// 가져올 수 있는지.
    pub state: ItemState,
    /// 옮기지 않았거나 바꿔 옮긴 설정. 가져오지 못하면 비었다.
    pub notes: Vec<String>,
    profile: Option<ConnectionProfile>,
    secrets: Secrets,
}

/// 가져올 수 있는지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemState {
    /// 가져올 수 있다.
    Ready,
    /// 가져올 수 있지만 같은 이름의 연결이 있어 처음에 고르지 않는다.
    Duplicate,
    /// 가져오지 못한다. 까닭.
    Blocked(String),
}

impl ItemState {
    /// 고를 수 있는지.
    #[must_use]
    pub fn importable(&self) -> bool {
        !matches!(self, Self::Blocked(_))
    }
}

/// 가져온 결과.
#[derive(Default)]
pub struct ImportOutcome {
    /// 더한 연결(고른 순서).
    pub imported: Vec<ConnectionId>,
    /// 찾거나 만든 폴더(펼칠 것).
    pub folders: Vec<FolderId>,
    /// 연결마다 키체인에 쓸 것.
    pub secrets: Vec<(ConnectionId, SecretChanges)>,
}

/// 읽은 작업 공간을 가져오기 목록으로 바꾼다. `drivers`는 이 빌드의 드라이버, `keychain`은 키체인을 쓸 수 있는지다.
#[must_use]
pub fn plan_import(
    workspace: DbeaverWorkspace,
    drivers: &[(&str, TargetForm)],
    list: &ConnectionList,
    keychain: bool,
) -> ImportPlan {
    let DbeaverWorkspace {
        dir,
        connections,
        types,
        mut notices,
    } = workspace;
    if !keychain {
        notices.push(
            tr!(
                "이 OS에서는 키체인을 쓰지 못해 비밀번호를 옮기지 않습니다. 연결할 때 묻습니다",
                "The keychain is not available on this OS, so passwords will not be imported. You \
                 will be asked when you connect"
            )
            .to_owned(),
        );
    }
    let existing: HashSet<&str> = list
        .connections()
        .iter()
        .map(|profile| profile.name.as_str())
        .collect();
    let mut items: Vec<ImportItem> = connections
        .into_iter()
        .map(|connection| plan_item(connection, &types, drivers, &existing, keychain))
        .collect();
    note_same_names(&mut items);
    items.sort_by_cached_key(|item| {
        (
            item.folder
                .iter()
                .map(|name| name.to_lowercase())
                .collect::<Vec<_>>(),
            item.name.to_lowercase(),
        )
    });
    ImportPlan {
        dir,
        notices,
        items,
    }
}

fn plan_item(
    connection: WorkspaceConnection,
    types: &[ConnectionType],
    drivers: &[(&str, TargetForm)],
    existing: &HashSet<&str>,
    keychain: bool,
) -> ImportItem {
    let WorkspaceConnection { source, secrets } = connection;
    let mut notes = Vec::new();
    let folder = folder_names(source.folder.as_deref(), &mut notes);
    let (tag, commit) = connection_type(&source, types, &mut notes);
    let access = if source.read_only {
        AccessMode::ReadOnly
    } else {
        AccessMode::ReadWrite
    };
    let mut item = ImportItem {
        name: source.name.trim().to_owned(),
        folder,
        db: db_name(&source),
        tag,
        access,
        state: ItemState::Ready,
        notes,
        profile: None,
        secrets: Secrets::default(),
    };
    let settings = Settings {
        tag,
        commit,
        access,
        keychain,
    };
    match build(&source, secrets, drivers, settings, &mut item.notes) {
        Ok((profile, secrets)) => {
            item.name.clone_from(&profile.name);
            if existing.contains(item.name.as_str()) {
                item.state = ItemState::Duplicate;
                item.notes.push(DUPLICATE_NOTE.get().to_owned());
            }
            item.profile = Some(profile);
            item.secrets = secrets;
        }
        Err(reason) => {
            item.notes.clear();
            item.state = ItemState::Blocked(reason);
        }
    }
    item
}

/// 가져올 수 있는 행끼리 이름이 같으면 알린다. 함께 고르면 [`apply_import`]가 뒤의 것에 번호를 붙인다.
fn note_same_names(items: &mut [ImportItem]) {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for item in items.iter().filter(|item| item.state.importable()) {
        *counts.entry(item.name.clone()).or_default() += 1;
    }
    for item in items.iter_mut().filter(|item| item.state.importable()) {
        if counts.get(&item.name).is_some_and(|count| *count > 1) {
            item.notes.push(SAME_NAME_NOTE.get().to_owned());
        }
    }
}

/// 프로필에 바로 쓰는 값.
#[derive(Clone, Copy)]
struct Settings {
    tag: ConnectionTag,
    commit: CommitMode,
    access: AccessMode,
    keychain: bool,
}

/// 프로필과 옮길 비밀값을 만든다. 가져오지 못하면 까닭.
fn build(
    source: &SourceConnection,
    stored: super::credentials::StoredSecrets,
    drivers: &[(&str, TargetForm)],
    settings: Settings,
    notes: &mut Vec<String>,
) -> Result<(ConnectionProfile, Secrets), String> {
    let (Some(provider), Some(driver)) = (source.provider.as_deref(), source.driver.as_deref())
    else {
        return Err(tr!(
            "DBeaver 연결 정보에 DB 종류(provider, driver)가 없습니다",
            "The DBeaver connection has no database type (provider, driver)"
        )
        .to_owned());
    };
    let Some(database) = DATABASES.iter().find(|database| {
        database.providers.contains(&provider) && database.drivers.contains(&driver)
    }) else {
        return Err(tr_format!(
            "지원하지 않는 DB({})",
            "Unsupported database ({})",
            db_name(source)
        ));
    };
    let Some(form) = drivers
        .iter()
        .find(|(id, _)| *id == database.id)
        .map(|(_, form)| *form)
    else {
        return Err(tr_format!(
            "이 빌드에 {} 드라이버가 없습니다",
            "This build does not include the {} driver",
            database.name
        ));
    };
    let mut input = ProfileInput {
        name: source.name.clone(),
        kind: form.kind(),
        host: String::new(),
        port: String::new(),
        login: LoginMethod::Password,
        user: String::new(),
        database: String::new(),
        password: PasswordStorage::Ask,
        tls: TlsKind::NEW_CONNECTION,
        ca_file: String::new(),
        client_cert: ClientCertInput::off(),
        path: String::new(),
        access: settings.access,
        tag: settings.tag,
        commit: if database.transactions {
            settings.commit
        } else {
            CommitMode::Auto
        },
        ssh: SshInput::off(),
        proxy: ProxyInput::off(),
    };
    let mut secrets = Secrets::default();
    match form {
        TargetForm::File => {
            input.path = source
                .database
                .clone()
                .or_else(|| {
                    source
                        .url
                        .as_deref()
                        .and_then(|url| url.strip_prefix(database.file_url))
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            if NOT_FILES.iter().any(|start| input.path.starts_with(start)) {
                return Err(NOT_FILE_REASON.get().to_owned());
            }
        }
        TargetForm::Network(defaults) => {
            secrets = fill_network(
                &mut input,
                source,
                stored,
                &defaults,
                settings.keychain,
                notes,
            )?;
        }
    }
    if input.login == LoginMethod::Password && input.user.trim().is_empty() {
        database.blank_user.clone_into(&mut input.user);
    }
    notes.extend(properties_note(&source.properties));
    if source.bootstrap.other {
        notes.push(BOOTSTRAP_NOTE.get().to_owned());
    }
    let profile =
        build_profile(ConnectionId(0), database.id, &input).map_err(|err| err.text().to_owned())?;
    Ok((profile, secrets))
}

/// 네트워크 DB의 주소, 로그인, TLS, 프록시, SSH를 `input`에 옮기고 키체인에 넣을 비밀값을 준다.
fn fill_network(
    input: &mut ProfileInput,
    source: &SourceConnection,
    mut stored: super::credentials::StoredSecrets,
    defaults: &NetworkDefaults,
    keychain: bool,
    notes: &mut Vec<String>,
) -> Result<Secrets, String> {
    let mut secrets = Secrets::default();
    let takes_client_cert = defaults.client_cert == ClientCertSupport::Supported;
    let handlers = network_handlers(source, takes_client_cert, input, notes)?;
    let (host, port, name) = address(source)?;
    input.host = server(host, port.as_deref(), defaults.host)?;
    input.port = port.unwrap_or_else(|| defaults.port.to_string());
    input.database = name;
    input.login = login(source, defaults.logins, notes);
    if input.login == LoginMethod::Password {
        input.user = stored
            .user
            .clone()
            .or_else(|| source.user.clone())
            .unwrap_or_default();
        if let Some(password) = db_password(source, &stored, input, keychain, notes) {
            secrets.set(SecretKind::Password, password);
        }
    }
    // DBeaver는 키 암호를 저장하는 칸이 없어 암호 없는 키만 쓴다. SSH 키처럼 빈 암호를 키체인에 둔다.
    if input.client_cert.enabled && keychain {
        input.client_cert.secret = PasswordStorage::Keychain;
        secrets.set(SecretKind::ClientKeyPassphrase, Password::new(""));
    }
    if let Some(handler) = handlers.proxy {
        let login = proxy::StoredLogin {
            user: stored.proxy_user.take(),
            password: stored.proxy_password.take(),
        };
        input.proxy = proxy::proxy_input(handler, login, keychain, &mut secrets, notes);
    }
    if let Some(handler) = handlers.ssh {
        input.ssh = ssh_input(handler, stored, keychain, &mut secrets, notes)?;
    }
    Ok(secrets)
}

/// 계정까지 옮겨야 하는 켜진 처리기.
#[derive(Default)]
struct Handlers<'a> {
    ssh: Option<&'a Handler>,
    proxy: Option<&'a Handler>,
}

/// 켜진 네트워크 처리기를 본다. SSH 터널과 프록시면 돌려주고, TLS 처리기면 TLS 방식과 인증서 파일을 옮긴다(`tls` 모듈). 그 밖은
/// 가져오지 못한다. 네트워크 프로필을 쓰면 처리기 설정이 연결 파일에 없어 가져오지 못한다.
fn network_handlers<'a>(
    source: &'a SourceConnection,
    takes_client_cert: bool,
    input: &mut ProfileInput,
    notes: &mut Vec<String>,
) -> Result<Handlers<'a>, String> {
    let mut enabled = source
        .handlers
        .iter()
        .filter(|handler| handler.enabled)
        .peekable();
    if let Some(profile) = source.config_profile.as_deref()
        && enabled.peek().is_some()
    {
        return Err(tr_format!(
            "DBeaver 네트워크 프로필('{profile}')의 설정은 옮기지 못합니다",
            "The settings of the DBeaver network profile '{profile}' cannot be imported"
        ));
    }
    let mut found = Handlers::default();
    for handler in enabled {
        if handler.id == "ssh_tunnel" {
            found.ssh = Some(handler);
        } else if handler.id == proxy::PROXY_HANDLER {
            found.proxy = Some(handler);
        } else if handler.id.to_lowercase().contains("ssl") {
            let settings = tls::tls_settings(source, handler, takes_client_cert, notes);
            input.tls = settings.kind;
            input.ca_file = settings.ca_file;
            input.client_cert = settings.client_cert;
        } else {
            return Err(tr_format!(
                "네트워크 처리기({})는 옮기지 못합니다",
                "The network handler ({}) cannot be imported",
                handler.id
            ));
        }
    }
    Ok(found)
}

/// 켜진 점프 서버의 수. DBeaver 앱(`SSHUtils.loadHostConfigurations`)은 `jumpServer.count`(없으면 [`MAX_JUMPS`])까지
/// `jumpServer{i}.enabled`가 켜진 동안 점프 서버를 읽는다. 수가 적혀 있는데 그만큼 켜져 있지 않으면 어느 서버를 거치는지
/// 알 수 없어 옮기지 않는다.
fn jump_count(handler: &Handler) -> Result<usize, String> {
    let written = handler
        .text("jumpServer.count")
        .and_then(|count| count.parse::<usize>().ok());
    if written.is_some_and(|count| count > MAX_JUMPS) {
        return Err(tr_format!(
            "SSH 점프 서버가 {MAX_JUMPS}개를 넘어 옮기지 못합니다",
            "It has more than {MAX_JUMPS} SSH jump servers, so it cannot be imported"
        ));
    }
    let enabled = (0..MAX_JUMPS)
        .take_while(|index| handler.flag(&format!("jumpServer{index}.enabled")) == Some(true))
        .count();
    match written {
        Some(count) if count > enabled => Err(tr_format!(
            "SSH 점프 서버 {}의 설정이 없어 옮기지 못합니다",
            "The settings of SSH jump server {} are missing, so it cannot be imported",
            enabled + 1
        )),
        Some(count) => Ok(count),
        None => Ok(enabled),
    }
}

/// 서버 주소: 호스트, 포트(없으면 드라이버 기본값), DB. `URL` 방식이면 JDBC URL에서 읽는다.
fn address(source: &SourceConnection) -> Result<(String, Option<String>, String), String> {
    if source.configuration_type.as_deref() == Some("URL") {
        return source
            .url
            .as_deref()
            .and_then(parse_jdbc_url)
            .ok_or_else(|| {
                tr!("JDBC URL을 읽지 못했습니다", "Could not read the JDBC URL").to_owned()
            });
    }
    Ok((
        source.host.clone().unwrap_or_default(),
        source.port.clone(),
        source.database.clone().unwrap_or_default(),
    ))
}

/// 로그인하는 방법. 옮기지 못하는 인증 방식은 비밀번호로 두고 알린다.
fn login(
    source: &SourceConnection,
    supported: &[LoginMethod],
    notes: &mut Vec<String>,
) -> LoginMethod {
    match source.auth_model.as_deref() {
        Some(WINDOWS_AUTH_MODEL) if supported.contains(&LoginMethod::WindowsAccount) => {
            LoginMethod::WindowsAccount
        }
        Some(model) if !PASSWORD_AUTH_MODELS.contains(&model) => {
            notes.push(tr_format!(
                "인증 방식({model})은 옮기지 않고 비밀번호 방식으로 두었습니다",
                "The authentication method ({model}) is not imported. Password authentication \
                 is used instead"
            ));
            LoginMethod::Password
        }
        _ => LoginMethod::Password,
    }
}

/// 호스트 칸에 넣을 이름. SQL Server의 `호스트\인스턴스`는 포트가 있으면 JDBC 드라이버도 인스턴스 이름을 보지 않으므로 뺀다.
/// 없으면 드라이버가 이름으로 포트를 찾는다(#181).
fn server(host: String, port: Option<&str>, form: HostForm) -> Result<String, String> {
    match host.split_once('\\') {
        None => Ok(host),
        Some((name, _)) if port.is_some() => Ok(name.to_owned()),
        Some(_) if form == HostForm::AddressOrInstance => Ok(host),
        Some((_, instance)) => Err(tr_format!(
            "명명된 인스턴스({instance})는 포트가 없으면 옮기지 못합니다",
            "A named instance ({instance}) cannot be imported without a port"
        )),
    }
}

/// `jdbc:<db>://호스트[:포트][/DB][?…]`과 SQL Server의 `…://호스트[:포트][;databaseName=DB;…]`.
fn parse_jdbc_url(url: &str) -> Option<(String, Option<String>, String)> {
    let (_, rest) = url.strip_prefix("jdbc:")?.split_once("://")?;
    let mut parts = rest.split(['?', ';']);
    let place = parts.next().unwrap_or_default();
    let (authority, database) = place.split_once('/').unwrap_or_else(|| {
        let named = parts
            .filter_map(|part| part.split_once('='))
            .find(|(key, _)| ["databasename", "database"].contains(&&*key.to_ascii_lowercase()));
        (place, named.map_or("", |(_, name)| name))
    });
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port.to_owned())),
        None => (authority, None),
    };
    (!host.is_empty()).then(|| (host.to_owned(), port, database.to_owned()))
}

/// DB 비밀번호를 두는 곳을 정하고 옮길 비밀번호를 돌려준다.
fn db_password(
    source: &SourceConnection,
    stored: &super::credentials::StoredSecrets,
    input: &mut ProfileInput,
    keychain: bool,
    notes: &mut Vec<String>,
) -> Option<Password> {
    if !keychain || !source.save_password {
        return None;
    }
    let password = stored.password.clone().or_else(|| source.password.clone());
    if let Some(password) = password {
        input.password = PasswordStorage::Keychain;
        Some(password)
    } else {
        notes.push(NO_PASSWORD_NOTE.get().to_owned());
        None
    }
}

/// SSH 칸. 키체인에 넣을 비밀값(서버마다 비밀번호나 키 암호)은 `secrets`에 넣는다. 옮기지 못하는 터널이면 까닭.
fn ssh_input(
    handler: &Handler,
    stored: super::credentials::StoredSecrets,
    keychain: bool,
    secrets: &mut Secrets,
    notes: &mut Vec<String>,
) -> Result<SshInput, String> {
    if handler.text("remoteHost").is_some() || handler.text("remotePort").is_some() {
        return Err(tr!(
            "SSH 터널의 원격 주소 지정(remoteHost, remotePort)은 옮기지 못합니다",
            "SSH tunnel remote addresses (remoteHost, remotePort) cannot be imported"
        )
        .to_owned());
    }
    let mut jumps = JumpServers::default();
    for (index, jump) in stored
        .jumps
        .into_iter()
        .enumerate()
        .take(jump_count(handler)?)
    {
        let in_server = |reason: String| {
            tr_format!(
                "SSH 점프 서버 {}: {reason}",
                "SSH jump server {}: {reason}",
                index + 1
            )
        };
        let source = SshSource {
            handler,
            prefix: format!("jumpServer{index}."),
            user: handler.text(&format!("jumpServer{index}.name")),
            password: jump.password,
            key_inside: jump.key_inside,
            // DBeaver 앱은 점프 서버의 비밀번호를 늘 저장한다.
            saved: keychain,
        };
        let (input, secret) =
            ssh_server(source, NO_JUMP_PASSWORD_NOTE, notes).map_err(in_server)?;
        let server = check_ssh_server(&input).map_err(|err| in_server(err.text().to_owned()))?;
        let auth = server.auth.clone();
        // 많아야 MAX_JUMPS개라 늘 들어간다.
        if let (Some(slot), Some(secret)) = (jumps.add(server), secret)
            && let Some(kind) = auth.jump_secret(slot)
        {
            secrets.set(kind, secret);
        }
    }
    let source = SshSource {
        handler,
        prefix: String::new(),
        user: stored.ssh_user.or_else(|| handler.text("user")),
        password: stored.ssh_password,
        key_inside: stored.ssh_key_inside,
        saved: keychain && handler.save_password,
    };
    let (server, secret) = ssh_server(source, NO_SSH_PASSWORD_NOTE, notes)?;
    let kind = match server.auth {
        SshAuthKind::Password => Some(SecretKind::SshPassword),
        SshAuthKind::Key => Some(SecretKind::SshPassphrase),
        SshAuthKind::Agent => None,
    };
    if let (Some(kind), Some(secret)) = (kind, secret) {
        secrets.set(kind, secret);
    }
    Ok(SshInput {
        enabled: true,
        server,
        jumps,
    })
}

/// `DBeaver`의 SSH 서버 하나를 읽을 곳.
struct SshSource<'a> {
    handler: &'a Handler,
    /// 처리기 속성 이름의 앞부분. 점프 서버는 `jumpServer0.` 꼴이고, 마지막 서버는 비었다.
    prefix: String,
    user: Option<String>,
    /// 저장된 비밀번호나 키 암호.
    password: Option<Password>,
    /// 키를 DBeaver 안에 두었는지.
    key_inside: bool,
    /// 비밀값을 키체인에 옮길지.
    saved: bool,
}

/// SSH 서버 하나의 칸과 옮길 비밀값. 비밀번호 방식인데 저장된 비밀번호가 없으면 `no_password`를 알린다.
fn ssh_server(
    source: SshSource<'_>,
    no_password: Text,
    notes: &mut Vec<String>,
) -> Result<(SshServerInput, Option<Password>), String> {
    let text = |key: &str| source.handler.text(&format!("{}{key}", source.prefix));
    let auth_type = text("authType").unwrap_or_else(|| "PASSWORD".to_owned());
    let (auth, key_file) = match auth_type.as_str() {
        "PASSWORD" => (SshAuthKind::Password, String::new()),
        "PUBLIC_KEY" => match text("keyPath") {
            Some(path) => (SshAuthKind::Key, path),
            None if source.key_inside || text("keyValue").is_some() => {
                return Err(tr!(
                    "SSH 키가 파일이 아니라 DBeaver 안에 저장되어 있어 옮기지 못합니다",
                    "The SSH key is stored inside DBeaver instead of in a file, so it cannot \
                         be imported"
                )
                .to_owned());
            }
            None => (SshAuthKind::Key, String::new()),
        },
        "AGENT" => (SshAuthKind::Agent, String::new()),
        other => {
            return Err(tr_format!(
                "SSH 인증 방식({other})은 옮기지 못합니다",
                "The SSH authentication method ({other}) cannot be imported"
            ));
        }
    };
    // 키 방식에서 저장했는데 키 암호가 없으면 암호 없는 키다. DA-DB 새 연결처럼 빈 키 암호를 키체인에 둔다.
    let secret = match (auth, source.password) {
        (SshAuthKind::Agent, _) => None,
        (_, Some(secret)) if source.saved => Some(secret),
        (SshAuthKind::Key, None) if source.saved => Some(Password::new("")),
        (SshAuthKind::Password, None) if source.saved => {
            let note = no_password.get();
            if !notes.iter().any(|noted| noted == note) {
                notes.push(note.to_owned());
            }
            None
        }
        _ => None,
    };
    let input = SshServerInput {
        host: text("host").unwrap_or_default(),
        port: text("port").unwrap_or_else(|| SSH_DEFAULT_PORT.to_string()),
        user: source.user.unwrap_or_default(),
        auth,
        key_file,
        secret: if secret.is_some() {
            PasswordStorage::Keychain
        } else {
            PasswordStorage::Ask
        },
    };
    Ok((input, secret))
}

/// 연결 유형에서 운영 표시와 커밋 방식. 파일의 정의를 먼저 쓰고([`BUILTIN_TYPES`]), 판단이 기본 유형의 처음 값과
/// 다르거나 사용자가 만든 유형이면 근거를 알림에 넣는다.
fn connection_type(
    source: &SourceConnection,
    types: &[ConnectionType],
    notes: &mut Vec<String>,
) -> (ConnectionTag, CommitMode) {
    let id = source.connection_type.as_deref().unwrap_or(DEFAULT_TYPE);
    let builtin = BUILTIN_TYPES.iter().find(|builtin| builtin.id == id);
    let (production, auto_commit) = match (types.iter().find(|kind| kind.id == id), builtin) {
        (Some(kind), _) => {
            let name = kind.name.as_deref().unwrap_or(id);
            let reason = if kind.confirm_execute {
                Some(tr!(
                    "실행 확인이 켜져 있어",
                    "it asks for confirmation before running SQL"
                ))
            } else if kind.confirm_data_change {
                Some(tr!(
                    "데이터 변경 확인이 켜져 있어",
                    "it asks for confirmation before changing data"
                ))
            } else if looks_production(id) || looks_production(name) {
                Some(tr!(
                    "이름에 운영 표시가 있어",
                    "its name suggests production"
                ))
            } else {
                None
            };
            let production = reason.is_some();
            if builtin.is_none_or(|builtin| builtin.production != production) {
                notes.push(match reason {
                    Some(reason) => tr_format!(
                        "연결 유형 '{name}': {reason} 운영으로 두었습니다",
                        "Connection type '{name}': marked as production because {reason}"
                    ),
                    None => tr_format!(
                        "연결 유형 '{name}': 확인 설정이 꺼져 있어 운영이 아닙니다",
                        "Connection type '{name}': not marked as production because its \
                         confirmations are off"
                    ),
                });
            }
            let auto_commit = kind
                .auto_commit
                .or(builtin.map(|builtin| builtin.auto_commit))
                .unwrap_or(true);
            (production, auto_commit)
        }
        (None, Some(builtin)) => (builtin.production, builtin.auto_commit),
        (None, None) => {
            notes.push(tr_format!(
                "연결 유형 '{id}'의 정의를 찾지 못해 운영으로 두었습니다",
                "The definition of connection type '{id}' was not found, so it was marked as \
                 production"
            ));
            (true, true)
        }
    };
    let tag = if production {
        ConnectionTag::Production
    } else {
        ConnectionTag::Untagged
    };
    let commit = if source.bootstrap.autocommit.unwrap_or(auto_commit) {
        CommitMode::Auto
    } else {
        CommitMode::Manual
    };
    (tag, commit)
}

/// 옮기지 않은 드라이버 속성의 알림. 없으면 `None`이다.
fn properties_note(properties: &[String]) -> Option<String> {
    let properties_en = plural(properties.len(), "property", "properties");
    (!properties.is_empty()).then(|| {
        tr_format!(
            "드라이버 속성 {}개({})는 옮기지 않았습니다",
            "{} driver {properties_en} ({}) not imported",
            properties.len(),
            properties.join(", ")
        )
    })
}

fn looks_production(text: &str) -> bool {
    text.to_lowercase().contains("prod") || text.contains("운영")
}

/// 폴더 경로를 이름들로. 빈 이름은 건너뛰고 알린다.
fn folder_names(path: Option<&str>, notes: &mut Vec<String>) -> Vec<String> {
    let Some(path) = path else {
        return Vec::new();
    };
    let parts: Vec<&str> = path.split('/').map(str::trim).collect();
    let names: Vec<String> = parts
        .iter()
        .filter(|name| !name.is_empty())
        .map(|name| (*name).to_owned())
        .collect();
    if names.len() != parts.len() {
        notes.push(EMPTY_FOLDER_NOTE.get().to_owned());
    }
    names
}

/// 화면에 보일 DB 이름. 표에 없으면 아는 이름이나 `provider/driver`다.
fn db_name(source: &SourceConnection) -> String {
    let provider = source.provider.as_deref().unwrap_or_default();
    let driver = source.driver.as_deref().unwrap_or_default();
    if let Some(database) = DATABASES.iter().find(|database| {
        database.providers.contains(&provider) && database.drivers.contains(&driver)
    }) {
        return database.name.to_owned();
    }
    let known = match (provider, driver) {
        ("sqlserver", "azure") | ("mssql", "mssql_jdbc_azure") => Some("Azure SQL"),
        ("sqlserver", "babelfish") => Some("Babelfish"),
        ("oracle", _) => Some("Oracle"),
        ("mysql", "mariaDB") => Some("MariaDB"),
        _ => None,
    };
    match known {
        Some(name) => name.to_owned(),
        None if provider.is_empty() => tr!("알 수 없음", "Unknown").to_owned(),
        None => format!("{provider}/{driver}"),
    }
}

/// 고른 행(`chosen`, 목록 번호)을 `list`에 더한다. DBeaver 폴더 경로의 폴더를 이름으로 찾고 없으면 만든다. 이름이 겹치면
/// `이름 (2)`부터 빈 번호를 붙인다. 가져오지 못하는 행은 건너뛴다.
pub fn apply_import(
    list: &mut ConnectionList,
    plan: ImportPlan,
    chosen: &[usize],
    now: SystemTime,
) -> ImportOutcome {
    let mut outcome = ImportOutcome::default();
    for (index, item) in plan.items.into_iter().enumerate() {
        if !chosen.contains(&index) {
            continue;
        }
        let Some(mut profile) = item.profile else {
            continue;
        };
        let folder = ensure_folders(list, &item.folder, now, &mut outcome.folders);
        profile.name = list.unique_name(&profile.name);
        profile.id = ConnectionId::new_unique(list.connections().iter().map(|p| p.id), now);
        let id = profile.id;
        list.upsert(profile, folder);
        outcome.imported.push(id);
        outcome.secrets.push((id, SecretChanges::set(item.secrets)));
    }
    outcome
}

/// 경로의 폴더를 맨 위부터 찾거나 만들고 마지막 폴더를 돌려준다. 찾거나 만든 폴더를 `touched`에 모은다.
fn ensure_folders(
    list: &mut ConnectionList,
    path: &[String],
    now: SystemTime,
    touched: &mut Vec<FolderId>,
) -> Option<FolderId> {
    let mut parent = None;
    for name in path {
        let found = list
            .folders()
            .iter()
            .find(|folder| folder.parent == parent && folder.name == *name)
            .map(|folder| folder.id);
        let id = match found {
            Some(id) => id,
            // 이름은 비지 않았고 같은 이름이 없어 실패하지 않는다. 실패하면 그 위에 둔다.
            None => match list.add_folder(name, parent, now) {
                Ok(id) => id,
                Err(_) => break,
            },
        };
        if !touched.contains(&id) {
            touched.push(id);
        }
        parent = Some(id);
    }
    parent
}

#[cfg(test)]
mod tests;
