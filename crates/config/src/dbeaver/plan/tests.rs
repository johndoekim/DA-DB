use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dadb_core::{
    AccessMode, CommitMode, HostForm, Language, LoginMethod, NetworkDefaults, TargetForm, TlsMode,
    with_language,
};

use super::tls::{CERT_NOT_MOVED_NOTE, TLS_VERIFY_NOTE};
use super::*;
use crate::client_cert::ClientCertProfile;
use crate::dbeaver::test_workspace;
use crate::profile::{ProfileTarget, SecretChange};
use crate::proxy::{ProxyLoginProfile, ProxyProfile};
use crate::ssh::SshAuthProfile;

fn network(port: u16) -> TargetForm {
    TargetForm::Network(NetworkDefaults {
        port,
        user: "",
        database: "",
        logins: LoginMethod::PASSWORD_ONLY,
        host: HostForm::Address,
        client_cert: ClientCertSupport::Supported,
    })
}

const WINDOWS: &[LoginMethod] = &[LoginMethod::Password, LoginMethod::WindowsAccount];

fn sqlserver(host: HostForm, logins: &'static [LoginMethod]) -> TargetForm {
    TargetForm::Network(NetworkDefaults {
        port: 1433,
        user: "sa",
        database: "",
        logins,
        host,
        client_cert: ClientCertSupport::Unsupported,
    })
}

fn drivers() -> Vec<(&'static str, TargetForm)> {
    vec![
        ("postgres", network(5432)),
        ("mysql", network(3306)),
        ("sqlite", TargetForm::File),
        ("sqlserver", sqlserver(HostForm::AddressOrInstance, WINDOWS)),
        ("clickhouse", network(8123)),
        ("duckdb", TargetForm::File),
    ]
}

/// `connections` 표(연결 id, JSON 객체)와 다른 맨 위 칸으로 연결 파일 글을 만든다.
fn source_with(connections: &[(&str, &str)], extra: &str) -> String {
    let body: Vec<String> = connections
        .iter()
        .map(|(id, json)| format!("\"{id}\": {json}"))
        .collect();
    format!(r#"{{"connections": {{{}}}{extra}}}"#, body.join(","))
}

fn source(connections: &[(&str, &str)]) -> String {
    source_with(connections, "")
}

fn pg(name: &str, config: &str) -> String {
    format!(
        r#"{{"provider": "postgresql", "driver": "postgres-jdbc", "name": "{name}", "save-password": true,
            "configuration": {{"host": "db.example", "port": "5433", "database": "app" {config}}}}}"#
    )
}

fn plan_with(
    data_sources: &str,
    credentials: Option<&str>,
    list: &ConnectionList,
    keychain: bool,
) -> ImportPlan {
    plan_import(
        test_workspace(data_sources, credentials),
        &drivers(),
        list,
        keychain,
    )
}

fn plan(data_sources: &str, credentials: Option<&str>) -> ImportPlan {
    plan_with(
        data_sources,
        credentials,
        &ConnectionList::new(Vec::new()),
        true,
    )
}

fn item<'a>(plan: &'a ImportPlan, name: &str) -> &'a ImportItem {
    plan.items
        .iter()
        .find(|item| item.name == name)
        .unwrap_or_else(|| panic!("{name} 없음"))
}

fn profile<'a>(plan: &'a ImportPlan, name: &str) -> &'a ConnectionProfile {
    item(plan, name).profile.as_ref().expect("가져올 수 있다")
}

fn blocked(plan: &ImportPlan, name: &str) -> String {
    match &item(plan, name).state {
        ItemState::Blocked(reason) => reason.clone(),
        other => panic!("{name}: {other:?}"),
    }
}

fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_hours(500_000)
}

#[test]
fn maps_supported_drivers() {
    let plan = plan(
        &source(&[
            ("a", &pg("회계", r#", "user": "plain-user""#)),
            (
                "b",
                r#"{"provider": "mysql", "driver": "mysql8", "name": "주문", "configuration": {"host": "m", "database": "shop"}}"#,
            ),
            (
                "c",
                r#"{"provider": "sqlite", "driver": "sqlite_jdbc", "name": "로컬", "configuration": {"database": "/data/a.db"}}"#,
            ),
            (
                "d",
                r#"{"provider": "generic", "driver": "sqlite_jdbc", "name": "옛 SQLite", "configuration": {"url": "jdbc:sqlite:/data/b.db"}}"#,
            ),
        ]),
        None,
    );

    let pg = profile(&plan, "회계");
    assert_eq!(pg.driver, "postgres");
    let network = pg.network().unwrap();
    assert_eq!(
        (
            network.host.as_str(),
            network.port,
            network.database.as_str()
        ),
        ("db.example", 5433, "app")
    );
    assert_eq!(network.user, "plain-user");
    assert_eq!(item(&plan, "회계").db, "PostgreSQL");
    let mysql = profile(&plan, "주문");
    assert_eq!(mysql.driver, "mysql");
    assert_eq!(
        mysql.network().unwrap().port,
        3306,
        "포트가 없으면 드라이버 기본값"
    );
    assert_eq!(
        profile(&plan, "로컬").target,
        ProfileTarget::File {
            path: PathBuf::from("/data/a.db")
        }
    );
    assert_eq!(
        profile(&plan, "옛 SQLite").target,
        ProfileTarget::File {
            path: PathBuf::from("/data/b.db")
        }
    );
    assert!(plan.items.iter().all(|item| item.state == ItemState::Ready));
}

/// 파일은 `database`나 JDBC 주소에 있다. 파일이 아닌 `DuckDB`는 옮기지 않고, 주소에 든 토큰을 보이지 않는다.
#[test]
fn duckdb_files_are_mapped() {
    let duck = |name: &str, configuration: &str| {
        format!(
            r#"{{"provider": "generic", "driver": "duckdb_jdbc", "name": "{name}", "configuration": {{{configuration}}}}}"#
        )
    };
    let plan = plan(
        &source(&[
            ("a", &duck("파일", r#""database": "/data/a.duckdb""#)),
            ("b", &duck("주소", r#""url": "jdbc:duckdb:/data/b.db""#)),
            ("c", &duck("메모리", r#""url": "jdbc:duckdb::memory:""#)),
            (
                "d",
                &duck("원격", r#""database": "md:shop?motherduck_token=t0ken""#),
            ),
            ("e", &duck("빈 것", r#""url": "jdbc:duckdb:""#)),
        ]),
        None,
    );

    for (name, path) in [("파일", "/data/a.duckdb"), ("주소", "/data/b.db")] {
        let profile = profile(&plan, name);
        assert_eq!(profile.driver, "duckdb");
        assert_eq!(
            profile.target,
            ProfileTarget::File {
                path: PathBuf::from(path)
            }
        );
    }
    for name in ["메모리", "원격"] {
        let reason = blocked(&plan, name);
        assert!(reason.contains("파일이 아닌"), "{reason}");
        assert!(!reason.contains("t0ken"), "{reason}");
    }
    assert_ne!(blocked(&plan, "빈 것"), "");
}

#[test]
fn table_ids_are_listed() {
    assert_eq!(
        dbeaver_driver_ids().collect::<Vec<_>>(),
        [
            "postgres",
            "mysql",
            "sqlite",
            "sqlserver",
            "clickhouse",
            "duckdb"
        ]
    );
}

#[test]
fn unsupported_and_missing_drivers_are_blocked() {
    let text = source(&[
        (
            "a",
            r#"{"provider": "oracle", "driver": "oracle_thin", "name": "Ora", "configuration": {"host": "h"}}"#,
        ),
        (
            "b",
            r#"{"provider": "mysql", "driver": "mariaDB", "name": "Maria", "configuration": {"host": "h"}}"#,
        ),
        (
            "c",
            r#"{"provider": "postgresql", "driver": "postgres-greenplum-jdbc", "name": "GP", "configuration": {"host": "h"}}"#,
        ),
        ("d", r#"{"name": "빈 것"}"#),
        (
            "e",
            r#"{"provider": "sqlserver", "driver": "azure", "name": "Az", "configuration": {"host": "h"}}"#,
        ),
    ]);
    let plan = plan(&text, None);

    assert_eq!(blocked(&plan, "Ora"), "지원하지 않는 DB(Oracle)");
    assert_eq!(item(&plan, "Ora").db, "Oracle");
    assert_eq!(blocked(&plan, "Az"), "지원하지 않는 DB(Azure SQL)");
    assert_eq!(blocked(&plan, "Maria"), "지원하지 않는 DB(MariaDB)");
    assert_eq!(
        blocked(&plan, "GP"),
        "지원하지 않는 DB(postgresql/postgres-greenplum-jdbc)"
    );
    assert!(blocked(&plan, "빈 것").contains("DB 종류"));
    assert!(item(&plan, "Ora").profile.is_none());

    let only_sqlite = plan_import(
        test_workspace(&source(&[("a", &pg("회계", ""))]), None),
        &[("sqlite", TargetForm::File)],
        &ConnectionList::new(Vec::new()),
        true,
    );
    assert_eq!(
        blocked(&only_sqlite, "회계"),
        "이 빌드에 PostgreSQL 드라이버가 없습니다"
    );
}

#[test]
fn url_configuration_is_read() {
    let url = |name: &str, provider: &str, driver: &str, url: &str| {
        format!(
            r#"{{"provider": "{provider}", "driver": "{driver}", "name": "{name}",
                "configuration": {{"configurationType": "URL", "url": "{url}", "host": "무시"}}}}"#
        )
    };
    let plan = plan(
        &source(&[
            (
                "a",
                &url(
                    "PG",
                    "postgresql",
                    "postgres-jdbc",
                    "jdbc:postgresql://pg.local:6543/app?ssl=true",
                ),
            ),
            (
                "b",
                &url("My", "mysql", "mysql8", "jdbc:mysql://my.local/shop"),
            ),
            ("c", &url("Bad", "postgresql", "postgres-jdbc", "not a url")),
        ]),
        None,
    );

    let pg = profile(&plan, "PG").network().unwrap();
    assert_eq!(
        (pg.host.as_str(), pg.port, pg.database.as_str()),
        ("pg.local", 6543, "app")
    );
    let my = profile(&plan, "My").network().unwrap();
    assert_eq!((my.host.as_str(), my.port), ("my.local", 3306));
    assert_eq!(blocked(&plan, "Bad"), "JDBC URL을 읽지 못했습니다");
}

/// SQL Server: 지금 이름과 옛 이름의 드라이버, 세미콜론으로 잇는 URL, 인스턴스 이름, 인증 방식, 인증서 신뢰.
#[test]
fn sqlserver_connections_are_read() {
    let ms = |name: &str, driver: &str, config: &str| {
        format!(
            r#"{{"provider": "{}", "driver": "{driver}", "name": "{name}", "configuration": {{{config}}}}}"#,
            if driver.starts_with("mssql") {
                "mssql"
            } else {
                "sqlserver"
            }
        )
    };
    let url = |url: &str| format!(r#""configurationType": "URL", "url": "{url}""#);
    let ssl = r#""host": "h", "handlers": {"mssql_ssl": {"enabled": true, "properties": {}}}"#;
    let plan = plan(
        &source(&[
            (
                "a",
                &ms(
                    "new",
                    "microsoft",
                    r#""host": "h", "database": "shop", "auth-model": "sqlserver_database""#,
                ),
            ),
            (
                "b",
                &ms(
                    "old",
                    "mssql_jdbc_ms_new",
                    &url("jdbc:sqlserver://h:1444;encrypt=false;DatabaseName=erp;x=1"),
                ),
            ),
            (
                "c",
                &ms(
                    "jtds",
                    "jtds",
                    &url("jdbc:jtds:sqlserver://h:1445/crm;ssl=request"),
                ),
            ),
            (
                "d",
                &ms(
                    "instance",
                    "microsoft",
                    r#""host": "h\\sales", "port": "1500""#,
                ),
            ),
            ("e", &ms("browser", "microsoft", r#""host": "h\\sales""#)),
            (
                "f",
                &ms(
                    "windows",
                    "microsoft",
                    r#""host": "h", "auth-model": "sqlserver_windows""#,
                ),
            ),
            ("g", &ms("verified", "microsoft", ssl)),
            (
                "h",
                &ms(
                    "trusting",
                    "microsoft",
                    &format!(
                        r#"{ssl}, "provider-properties": {{"sslTrustServerCertificate": "true"}}"#
                    ),
                ),
            ),
        ]),
        None,
    );

    for (name, host, port, database) in [
        ("new", "h", 1433, "shop"),
        ("old", "h", 1444, "erp"),
        ("jtds", "h", 1445, "crm"),
        ("instance", "h", 1500, ""),
        ("browser", r"h\sales", 1433, ""),
    ] {
        let profile = profile(&plan, name);
        assert_eq!(profile.driver, "sqlserver");
        let network = profile.network().unwrap();
        assert_eq!(
            (&*network.host, network.port, &*network.database),
            (host, port, database),
            "{name}"
        );
        assert_eq!(network.tls, TlsMode::Prefer, "{name}");
        assert_eq!(item(&plan, name).db, "SQL Server");
    }
    let notes = |name: &str| item(&plan, name).notes.join("\n");
    assert!(!notes("new").contains("인증 방식"), "{}", notes("new"));
    assert!(
        !notes("windows").contains("인증 방식"),
        "{}",
        notes("windows")
    );
    let login = |name: &str| profile(&plan, name).network().unwrap().login;
    assert_eq!(login("windows"), LoginMethod::WindowsAccount);
    assert_eq!(login("new"), LoginMethod::Password);
    let tls = |name: &str| profile(&plan, name).network().unwrap().tls.clone();
    assert_eq!(tls("verified"), TlsMode::VerifyFull { ca_file: None });
    assert_eq!(tls("trusting"), TlsMode::Require);
}

/// ClickHouse: 두 드라이버와 옛 `generic`, 빈 사용자, URL, TLS 처리기. 트랜잭션이 없어 운영 유형의 수동 커밋은 옮기지 않는다.
#[test]
fn clickhouse_connections_are_read() {
    let ch = |name: &str, driver: &str, config: &str| {
        let provider = if name == "generic" {
            "generic"
        } else {
            "clickhouse"
        };
        format!(
            r#"{{"provider": "{provider}", "driver": "{driver}", "name": "{name}", "configuration": {{{config}}}}}"#
        )
    };
    let ssl = |properties: &str| {
        format!(
            r#""host": "h", "port": "8443", "handlers": {{"clickhouse-ssl": {{"enabled": true, "properties": {{{properties}}}}}}}"#
        )
    };
    let plan = plan(
        &source(&[
            (
                "a",
                &ch(
                    "new",
                    "com_clickhouse",
                    r#""host": "h", "port": "8124", "database": "shop", "user": "dev", "type": "prod""#,
                ),
            ),
            ("b", &ch("old", "yandex_clickhouse", r#""host": "h""#)),
            ("c", &ch("generic", "yandex_clickhouse", r#""host": "h""#)),
            (
                "d",
                &ch(
                    "url",
                    "com_clickhouse",
                    r#""configurationType": "URL", "url": "jdbc:clickhouse:https://h:8443/shop?compress=1""#,
                ),
            ),
            ("e", &ch("strict", "com_clickhouse", &ssl(""))),
            (
                "f",
                &ch(
                    "inside",
                    "com_clickhouse",
                    &ssl(r#""ssl.mode": "STRICT", "ssl.ca.cert.value": "-----BEGIN""#),
                ),
            ),
            (
                "g",
                &ch("none", "com_clickhouse", &ssl(r#""ssl.mode": "NONE""#)),
            ),
        ]),
        None,
    );

    for (name, port, user, database) in [
        ("new", 8124, "dev", "shop"),
        ("old", 8123, "default", ""),
        ("generic", 8123, "default", ""),
        ("url", 8443, "default", "shop"),
    ] {
        let profile = profile(&plan, name);
        assert_eq!(profile.driver, "clickhouse");
        assert_eq!(profile.commit, CommitMode::Auto, "{name}");
        let network = profile.network().unwrap();
        assert_eq!(
            (
                &*network.host,
                network.port,
                &*network.user,
                &*network.database
            ),
            ("h", port, user, database),
            "{name}"
        );
        assert_eq!(network.tls, TlsMode::Prefer, "{name}");
        assert_eq!(item(&plan, name).db, "ClickHouse");
    }
    assert_eq!(profile(&plan, "new").tag, ConnectionTag::Production);
    let tls = |name: &str| profile(&plan, name).network().unwrap().tls.clone();
    let verified = TlsMode::VerifyFull { ca_file: None };
    assert_eq!(
        (tls("strict"), tls("inside"), tls("none")),
        (verified.clone(), verified, TlsMode::Require)
    );
    let missed = |name: &str| {
        let notes = &item(&plan, name).notes;
        notes.iter().any(|note| note == CERT_NOT_MOVED_NOTE.get())
    };
    assert_eq!((missed("strict"), missed("inside")), (false, true));
}

/// Windows 계정을 받지 않는 OS나 인스턴스를 찾지 않는 드라이버면 지금처럼 알린다.
#[test]
fn unsupported_logins_and_instances_are_told() {
    let text = source(&[
        (
            "a",
            r#"{"provider": "sqlserver", "driver": "microsoft", "name": "windows", "configuration": {"host": "h", "auth-model": "sqlserver_windows"}}"#,
        ),
        (
            "b",
            r#"{"provider": "sqlserver", "driver": "microsoft", "name": "browser", "configuration": {"host": "h\\sales"}}"#,
        ),
    ]);
    let form = sqlserver(HostForm::Address, LoginMethod::PASSWORD_ONLY);

    let plan = plan_import(
        test_workspace(&text, None),
        &[("sqlserver", form)],
        &ConnectionList::new(Vec::new()),
        true,
    );

    let windows = item(&plan, "windows").notes.join("\n");
    assert!(
        windows.contains("인증 방식(sqlserver_windows)"),
        "{windows}"
    );
    assert_eq!(
        blocked(&plan, "browser"),
        "명명된 인스턴스(sales)는 포트가 없으면 옮기지 못합니다"
    );
}

#[test]
fn connection_types_map_to_tag() {
    let with_type = |name: &str, kind: Option<&str>| {
        let kind = kind.map_or(String::new(), |kind| format!(r#", "type": "{kind}""#));
        pg(name, &kind)
    };
    let types = r#", "connection-types": {
        "qa": {"name": "QA", "confirm-execute": true},
        "check": {"name": "Check", "confirm-data-change": true},
        "safe": {"name": "Sandbox"},
        "my-prod": {"name": "Live"},
        "kr": {"name": "운영 DB"},
        "prod": {"name": "덮어쓴 이름", "confirm-execute": false}
    }"#;
    let plan = plan(
        &source_with(
            &[
                ("a", &with_type("dev", Some("dev"))),
                ("b", &with_type("test", Some("test"))),
                ("c", &with_type("prod", Some("prod"))),
                ("d", &with_type("qa", Some("qa"))),
                ("e", &with_type("check", Some("check"))),
                ("f", &with_type("safe", Some("safe"))),
                ("g", &with_type("my-prod", Some("my-prod"))),
                ("h", &with_type("kr", Some("kr"))),
                ("i", &with_type("ghost", Some("ghost"))),
                ("j", &with_type("none", None)),
            ],
            types,
        ),
        None,
    );

    let tag = |name: &str| item(&plan, name).tag;
    for name in ["dev", "test", "safe", "none"] {
        assert_eq!(tag(name), ConnectionTag::Untagged, "{name}");
    }
    for name in ["prod", "qa", "check", "my-prod", "kr", "ghost"] {
        assert_eq!(tag(name), ConnectionTag::Production, "{name}");
    }
    let notes = |name: &str| item(&plan, name).notes.join("\n");
    assert!(notes("qa").contains("연결 유형 'QA': 실행 확인이 켜져 있어 운영으로 두었습니다"));
    assert!(notes("check").contains("데이터 변경 확인"));
    assert!(notes("safe").contains("운영이 아닙니다"));
    assert!(notes("my-prod").contains("이름에 운영 표시"));
    assert!(notes("ghost").contains("'ghost'의 정의를 찾지 못해 운영으로 두었습니다"));
    // 판단이 기본 유형의 처음 값과 같으면 유형 알림이 없다. `prod`는 확인을 꺼도 이름으로 운영이다.
    assert!(!notes("prod").contains("연결 유형") && !notes("dev").contains("연결 유형"));
    assert_eq!(profile(&plan, "qa").tag, ConnectionTag::Production);
}

/// DBeaver 앱은 기본 유형(dev, test, prod)도 사용자가 바꾼 값 그대로 파일에 적는다. 그 정의를 따른다.
#[test]
fn builtin_types_follow_file_definition() {
    let with_type = |name: &str, kind: &str| pg(name, &format!(r#", "type": "{kind}""#));
    let plan = plan(
        &source_with(
            &[
                ("a", &with_type("test-checked", "test")),
                ("b", &with_type("prod-auto", "prod")),
                ("c", &with_type("dev-plain", "dev")),
            ],
            r#", "connection-types": {
                "test": {"name": "Test", "auto-commit": true, "confirm-execute": true},
                "prod": {"name": "Production", "auto-commit": true, "confirm-execute": true},
                "dev": {"name": "Development", "auto-commit": false}
            }"#,
        ),
        None,
    );

    assert_eq!(item(&plan, "test-checked").tag, ConnectionTag::Production);
    assert!(
        item(&plan, "test-checked")
            .notes
            .join("\n")
            .contains("연결 유형 'Test': 실행 확인이 켜져 있어 운영으로 두었습니다")
    );
    assert_eq!(profile(&plan, "prod-auto").commit, CommitMode::Auto);
    assert_eq!(item(&plan, "prod-auto").tag, ConnectionTag::Production);
    assert_eq!(profile(&plan, "dev-plain").commit, CommitMode::Manual);
    assert_eq!(item(&plan, "dev-plain").tag, ConnectionTag::Untagged);
    assert!(
        !item(&plan, "dev-plain")
            .notes
            .join("\n")
            .contains("연결 유형")
    );
}

#[test]
fn commit_follows_bootstrap_then_type() {
    let with = |name: &str, kind: &str, bootstrap: &str| {
        pg(name, &format!(r#", "type": "{kind}" {bootstrap}"#))
    };
    let plan = plan(
        &source_with(
            &[
                ("a", &with("prod", "prod", "")),
                (
                    "b",
                    &with(
                        "prod-auto",
                        "prod",
                        r#", "bootstrap": {"autocommit": true}"#,
                    ),
                ),
                (
                    "c",
                    &with(
                        "dev-manual",
                        "dev",
                        r#", "bootstrap": {"autocommit": false}"#,
                    ),
                ),
                ("d", &with("custom", "slow", "")),
                ("e", &with("dev", "dev", "")),
            ],
            r#", "connection-types": {"slow": {"name": "Slow", "auto-commit": false}}"#,
        ),
        None,
    );

    let commit = |name: &str| profile(&plan, name).commit;
    assert_eq!(commit("prod"), CommitMode::Manual);
    assert_eq!(commit("prod-auto"), CommitMode::Auto);
    assert_eq!(commit("dev-manual"), CommitMode::Manual);
    assert_eq!(commit("custom"), CommitMode::Manual);
    assert_eq!(commit("dev"), CommitMode::Auto);
}

#[test]
fn read_only_is_kept() {
    let plan = plan(
        &source(&[
            (
                "a",
                r#"{"provider": "sqlite", "driver": "sqlite_jdbc", "name": "ro", "read-only": true, "configuration": {"database": "/a.db"}}"#,
            ),
            ("b", &pg("rw", "")),
        ]),
        None,
    );

    assert_eq!(item(&plan, "ro").access, AccessMode::ReadOnly);
    assert_eq!(profile(&plan, "ro").access, AccessMode::ReadOnly);
    assert_eq!(profile(&plan, "rw").access, AccessMode::ReadWrite);
}

fn ssh(properties: &str) -> String {
    format!(
        r#", "handlers": {{"ssh_tunnel": {{"type": "TUNNEL", "enabled": true, "save-password": true,
            "properties": {{"host": "bastion", "port": 2222.0 {properties}}}}}}}"#
    )
}

#[test]
fn ssh_password_and_key_are_mapped() {
    let plan = plan(
        &source(&[
            ("pw", &pg("pw", &ssh(r#", "authType": "PASSWORD""#))),
            (
                "key",
                &pg(
                    "key",
                    &ssh(r#", "authType": "PUBLIC_KEY", "keyPath": "~/.ssh/id_ed25519""#),
                ),
            ),
            (
                "bare",
                &pg(
                    "bare",
                    &ssh(r#", "authType": "PUBLIC_KEY", "keyPath": "~/.ssh/id_rsa""#),
                ),
            ),
        ]),
        Some(
            r##"{"pw": {"#connection": {"user": "app", "password": "db-pw"},
                       "network/ssh_tunnel": {"user": "jump", "password": "ssh-pw"}},
                "key": {"network/ssh_tunnel": {"user": "jump", "password": "phrase"}},
                "bare": {"network/ssh_tunnel": {"user": "jump"}}}"##,
        ),
    );

    let pw = profile(&plan, "pw").ssh().unwrap();
    assert_eq!(
        (
            pw.server.host.as_str(),
            pw.server.port,
            pw.server.user.as_str()
        ),
        ("bastion", 2222, "jump")
    );
    assert_eq!(pw.server.auth, SshAuthProfile::Password);
    assert_eq!(pw.server.secret, PasswordStorage::Keychain);
    let secrets = &item(&plan, "pw").secrets;
    assert_eq!(
        secrets.get(SecretKind::SshPassword).map(Password::expose),
        Some("ssh-pw")
    );
    assert_eq!(
        secrets.get(SecretKind::Password).map(Password::expose),
        Some("db-pw")
    );
    assert!(secrets.get(SecretKind::SshPassphrase).is_none());

    let key = profile(&plan, "key").ssh().unwrap();
    assert_eq!(
        key.server.auth,
        SshAuthProfile::KeyFile {
            path: PathBuf::from("~/.ssh/id_ed25519")
        }
    );
    let secrets = &item(&plan, "key").secrets;
    assert_eq!(
        secrets.get(SecretKind::SshPassphrase).map(Password::expose),
        Some("phrase")
    );
    // 저장했는데 키 암호가 없으면 암호 없는 키: 빈 키 암호를 키체인에 둔다.
    let bare = &item(&plan, "bare");
    assert_eq!(
        bare.secrets
            .get(SecretKind::SshPassphrase)
            .map(Password::expose),
        Some("")
    );
    assert_eq!(
        bare.profile.as_ref().unwrap().ssh().unwrap().server.secret,
        PasswordStorage::Keychain
    );
    assert!(
        !bare.notes.contains(&NO_SSH_PASSWORD_NOTE.get().to_owned()),
        "{:?}",
        bare.notes
    );
}

#[test]
fn unsupported_tunnels_are_blocked() {
    let plan = plan(
        &source(&[
            (
                "inline",
                &pg(
                    "inline",
                    &ssh(r#", "authType": "PUBLIC_KEY", "keyValue": "-----BEGIN""#),
                ),
            ),
            ("jump", &pg("jump", &ssh(r#", "jumpServer.count": 1.0"#))),
            (
                "remote",
                &pg("remote", &ssh(r#", "remoteHost": "10.0.0.5""#)),
            ),
            (
                "proxy",
                &pg(
                    "proxy",
                    r#", "handlers": {"socks_proxy": {"enabled": true, "properties": {}}}"#,
                ),
            ),
            (
                "other",
                &pg(
                    "other",
                    r#", "handlers": {"kubernetes": {"enabled": true, "properties": {}}}"#,
                ),
            ),
            (
                "off",
                &pg(
                    "off",
                    r#", "handlers": {"socks_proxy": {"enabled": false}, "ssh_tunnel": {"enabled": false}}"#,
                ),
            ),
            ("none", &pg("none", &ssh(r#", "jumpServer.count": 0.0"#))),
        ]),
        None,
    );

    assert!(blocked(&plan, "inline").contains("DBeaver 안에 저장"));
    assert_eq!(
        blocked(&plan, "jump"),
        "SSH 점프 서버 1의 설정이 없어 옮기지 못합니다"
    );
    assert!(blocked(&plan, "remote").contains("원격 주소"));
    assert_eq!(blocked(&plan, "proxy"), "프록시 호스트를 입력하세요");
    assert_eq!(
        blocked(&plan, "other"),
        "네트워크 처리기(kubernetes)는 옮기지 못합니다"
    );
    assert!(profile(&plan, "off").ssh().is_none(), "꺼진 처리기는 무시");
    // 사용자가 없으면 대화상자와 같은 검증으로 막는다.
    assert_eq!(blocked(&plan, "none"), "SSH 사용자를 입력하세요");
}

/// 프록시의 주소와 계정을 옮긴다(#184). SSH 터널과 함께 쓴 것도 옮긴다.
#[test]
fn socks_proxy_is_mapped() {
    let handler = |more: &str| {
        format!(
            r#"{{"type": "PROXY", "enabled": true, "save-password": true, "properties": {{"socks-host": "proxy.example" {more}}}}}"#
        )
    };
    let proxied = |handler: &str| format!(r#", "handlers": {{"socks_proxy": {handler}}}"#);
    let plan = plan(
        &source(&[
            (
                "full",
                &pg("full", &proxied(&handler(r#", "socks-port": 1081.0"#))),
            ),
            ("open", &pg("open", &proxied(&handler("")))),
            ("lost", &pg("lost", &proxied(&handler("")))),
            (
                "both",
                &pg(
                    "both",
                    &ssh(r#", "authType": "AGENT", "user": "dev""#).replacen(
                        r#""handlers": {"#,
                        &format!(r#""handlers": {{"socks_proxy": {}, "#, handler("")),
                        1,
                    ),
                ),
            ),
        ]),
        Some(
            r#"{"full": {"network/socks_proxy": {"user": "socks", "password": "proxy-pw"}},
                "lost": {"network/socks_proxy": {"user": "socks"}}}"#,
        ),
    );

    let proxy = |name| profile(&plan, name).proxy().unwrap();
    let login = |secret| {
        Some(ProxyLoginProfile {
            user: "socks".into(),
            secret,
        })
    };
    assert_eq!(
        *proxy("full"),
        ProxyProfile {
            host: "proxy.example".into(),
            port: 1081,
            login: login(PasswordStorage::Keychain),
        }
    );
    let secret =
        |name| (item(&plan, name).secrets.get(SecretKind::ProxyPassword)).map(Password::expose);
    assert_eq!(secret("full"), Some("proxy-pw"));
    assert_eq!((proxy("open").port, &proxy("open").login), (1080, &None));
    assert_eq!(proxy("lost").login, login(PasswordStorage::Ask));
    assert_eq!(secret("lost"), None);
    let asks =
        |name| (item(&plan, name).notes.iter()).any(|note| note.contains("프록시 비밀번호가 없어"));
    assert_eq!(
        [asks("full"), asks("open"), asks("lost")],
        [false, false, true]
    );
    assert_eq!(proxy("both").host, "proxy.example");
    assert!(profile(&plan, "both").ssh().is_some());
}

/// 에이전트에는 비밀값이 없다. 저장된 것이 남아 있어도 옮기지 않는다.
#[test]
fn ssh_agent_is_mapped() {
    let plan = plan(
        &source(&[(
            "a",
            &pg("agent", &ssh(r#", "authType": "AGENT", "user": "dev""#)),
        )]),
        Some(r#"{"a": {"network/ssh_tunnel": {"password": "old"}}}"#),
    );

    let ssh = profile(&plan, "agent").ssh().unwrap();
    assert_eq!(ssh.server.auth, SshAuthProfile::Agent);
    assert_eq!(ssh.server.user, "dev");
    let secrets = &item(&plan, "agent").secrets;
    assert!(secrets.get(SecretKind::SshPassword).is_none());
    assert!(secrets.get(SecretKind::SshPassphrase).is_none());
}

/// 점프 서버를 순서대로 옮긴다. 비밀값은 서버마다 제 번호에 넣는다. 수보다 뒤에 남은 옛 점프 서버는 DBeaver 앱처럼 읽지
/// 않는다.
#[test]
fn jump_servers_are_mapped() {
    let plan = plan(
        &source(&[(
            "a",
            &pg(
                "jumps",
                &ssh(r#", "user": "u", "jumpServer.count": 3.0,
                    "jumpServer0.enabled": true, "jumpServer0.host": "gate", "jumpServer0.port": 2200.0,
                    "jumpServer0.name": "g", "jumpServer0.authType": "PASSWORD",
                    "jumpServer1.enabled": "true", "jumpServer1.host": "middle",
                    "jumpServer1.name": "m", "jumpServer1.authType": "PUBLIC_KEY",
                    "jumpServer1.keyPath": "~/.ssh/middle",
                    "jumpServer2.enabled": true, "jumpServer2.host": "last",
                    "jumpServer2.name": "l", "jumpServer2.authType": "AGENT",
                    "jumpServer3.enabled": true, "jumpServer3.host": "stale""#),
            ),
        )]),
        Some(
            r#"{"a": {"network/ssh_tunnel": {"password": "ssh-pw", "jumpServer0.password": "gate-pw",
                "jumpServer1.password": "phrase"}}}"#,
        ),
    );

    let ssh = profile(&plan, "jumps").ssh().unwrap();
    let jumps: Vec<_> = (ssh.jumps.iter())
        .map(|jump| (jump.server.address(), jump.server.user.as_str()))
        .collect();
    assert_eq!(
        jumps,
        [
            ("gate:2200".to_owned(), "g"),
            ("middle:22".to_owned(), "m"),
            ("last:22".to_owned(), "l")
        ]
    );
    let secrets = &item(&plan, "jumps").secrets;
    let stored: Vec<_> = SecretKind::ALL
        .into_iter()
        .filter_map(|kind| Some((kind, secrets.get(kind)?.expose())))
        .collect();
    let slots: Vec<_> = ssh.jumps.iter().map(|jump| jump.slot).collect();
    assert_eq!(
        stored,
        [
            (SecretKind::SshPassword, "ssh-pw"),
            (SecretKind::JumpPassword(slots[0]), "gate-pw"),
            (SecretKind::JumpPassphrase(slots[1]), "phrase"),
        ]
    );
}

/// 점프 서버의 수가 없으면 DBeaver 앱은 켜진 동안 읽는다(`SSHUtils`). 저장된 비밀번호가 없는 점프 서버는 연결할 때 묻는다.
#[test]
fn jump_servers_without_count_follow_the_enabled_ones() {
    let one = r#", "user": "u", "jumpServer0.enabled": true, "jumpServer0.host": "gate",
        "jumpServer0.name": "g", "jumpServer2.enabled": true"#;
    let off = r#", "user": "u", "jumpServer0.enabled": false, "jumpServer0.host": "gate""#;
    let plan = plan(
        &source(&[("a", &pg("one", &ssh(one))), ("b", &pg("off", &ssh(off)))]),
        None,
    );

    let ssh = profile(&plan, "one").ssh().unwrap();
    assert_eq!(ssh.jumps.len(), 1);
    let gate = ssh.jumps.iter().next().unwrap();
    assert_eq!(gate.server.secret, PasswordStorage::Ask);
    assert!(
        (item(&plan, "one").notes).contains(&NO_JUMP_PASSWORD_NOTE.get().to_owned()),
        "{:?}",
        item(&plan, "one").notes
    );
    assert!(profile(&plan, "off").ssh().unwrap().jumps.is_empty());
}

/// 점프 서버 하나라도 옮기지 못하면 연결을 옮기지 않고, 어느 서버인지 알린다.
#[test]
fn unusable_jump_servers_are_blocked() {
    let jump = |rest: &str| {
        ssh(&format!(
            r#", "user": "u", "jumpServer.count": 1.0, "jumpServer0.enabled": true {rest}"#
        ))
    };
    let named = r#", "jumpServer0.host": "gate", "jumpServer0.name": "g""#;
    let plan = plan(
        &source(&[
            ("a", &pg("no-host", &jump(r#", "jumpServer0.name": "g""#))),
            (
                "b",
                &pg(
                    "inside",
                    &jump(&format!(r#"{named}, "jumpServer0.authType": "PUBLIC_KEY""#)),
                ),
            ),
            (
                "c",
                &pg("many", &ssh(r#", "user": "u", "jumpServer.count": 6.0"#)),
            ),
        ]),
        Some(r#"{"b": {"network/ssh_tunnel": {"jumpServer0.keyValue": "-----BEGIN"}}}"#),
    );

    assert_eq!(
        blocked(&plan, "no-host"),
        "SSH 점프 서버 1: SSH 호스트를 입력하세요"
    );
    let inside = blocked(&plan, "inside");
    assert!(inside.starts_with("SSH 점프 서버 1: "), "{inside}");
    assert!(inside.contains("DBeaver 안에 저장"), "{inside}");
    assert_eq!(
        blocked(&plan, "many"),
        "SSH 점프 서버가 5개를 넘어 옮기지 못합니다"
    );
}

/// TLS 처리기의 검증 설정을 옮긴다. 검증하던 연결은 CA 파일 없이 `인증서 검증(전체)`(OS 인증서 저장소)로 둔다.
#[test]
fn tls_handler_keeps_verification() {
    let tls = |name: &str, properties: &str| {
        pg(
            name,
            &format!(
                r#", "handlers": {{"postgre_ssl": {{"enabled": true, "properties": {{{properties}}}}}}}"#
            ),
        )
    };
    let mysql = |name: &str, properties: &str| {
        format!(
            r#"{{"provider": "mysql", "driver": "mysql8", "name": "{name}",
                "configuration": {{"host": "my.example", "database": "app", "user": "root",
                "handlers": {{"mysql_ssl": {{"enabled": true, "properties": {{{properties}}}}}}}}}}}"#
        )
    };
    let plan = plan(
        &source(&[
            ("a", &tls("full", r#""sslMode": "verify-full""#)),
            ("b", &tls("ca", r#""sslMode": "VERIFY-CA""#)),
            ("c", &tls("require", r#""sslMode": "require""#)),
            ("d", &tls("prefer", r#""sslMode": "prefer""#)),
            ("e", &tls("disable", r#""sslMode": "disable""#)),
            ("f", &tls("unknown", "")),
            ("g", &mysql("my-default", "")),
            ("h", &mysql("my-verify", r#""ssl.verify.server": "true""#)),
            ("i", &mysql("my-off", r#""ssl.verify.server": false"#)),
            ("j", &pg("plain", "")),
        ]),
        None,
    );

    let mode = |name: &str| profile(&plan, name).network().unwrap().tls.clone();
    let notes = |name: &str| item(&plan, name).notes.join("\n");
    for name in ["full", "ca", "my-default", "my-verify"] {
        assert_eq!(mode(name), TlsMode::VerifyFull { ca_file: None }, "{name}");
        assert!(notes(name).contains(TLS_VERIFY_NOTE.get()), "{name}");
    }
    for name in ["require", "unknown", "my-off"] {
        assert_eq!(mode(name), TlsMode::Require, "{name}");
        assert!(notes(name).contains("TLS는 '필수'로 옮겼습니다"), "{name}");
    }
    assert_eq!(mode("prefer"), TlsMode::Prefer);
    assert_eq!(mode("disable"), TlsMode::Disable);
    assert_eq!(mode("plain"), TlsMode::Prefer);
    assert!(!notes("plain").contains("TLS"));
}

/// TLS 처리기 하나를 켠 연결들을 읽는다. 연결은 (이름, 제품, 처리기 속성)이다.
fn tls_plan(connections: &[(&str, &str, &str)]) -> ImportPlan {
    let written: Vec<(&str, String)> = connections
        .iter()
        .map(|(name, product, properties)| {
            let (driver, handler) = match *product {
                "postgresql" => ("postgres-jdbc", "postgre_ssl"),
                "mysql" => ("mysql8", "mysql_ssl"),
                _ => ("microsoft", "mssql_ssl"),
            };
            let json = format!(
                r#"{{"provider": "{product}", "driver": "{driver}", "name": "{name}",
                    "configuration": {{"host": "h", "user": "u", "handlers":
                    {{"{handler}": {{"enabled": true, "properties": {{{properties}}}}}}}}}}}"#
            );
            (*name, json)
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = written
        .iter()
        .map(|(id, json)| (*id, json.as_str()))
        .collect();
    plan(&source(&borrowed), None)
}

/// CA 파일, 클라이언트 인증서, 키의 경로를 옮긴다(#182). 호스트 이름을 보지 않던 연결은 CA가 있으면 그대로 옮긴다.
#[test]
fn tls_handler_keeps_certificate_files() {
    let files =
        r#""ssl.ca.cert": "~/ca.pem", "ssl.client.cert": "~/me.crt", "ssl.client.key": "~/me.key""#;
    let old = r#""rootCert": "~/ca.pem", "clientCert": "~/me.crt", "clientKey": "~/me.key""#;
    let plan = tls_plan(&[
        (
            "full",
            "postgresql",
            &format!(r#""sslMode": "verify-full", {files}"#),
        ),
        (
            "ca",
            "postgresql",
            &format!(r#""sslMode": "verify-ca", {files}"#),
        ),
        (
            "old",
            "postgresql",
            &format!(r#""sslMode": "verify-full", {old}"#),
        ),
        (
            "require",
            "postgresql",
            &format!(r#""sslMode": "require", {files}"#),
        ),
        (
            "off",
            "postgresql",
            &format!(r#""sslMode": "disable", {files}"#),
        ),
        ("my", "mysql", files),
        ("ms", "sqlserver", files),
    ]);
    let network = |name: &str| profile(&plan, name).network().unwrap();
    let ca_file = PathBuf::from("~/ca.pem");
    let client = ClientCertProfile {
        cert_file: "~/me.crt".into(),
        key_file: "~/me.key".into(),
        secret: PasswordStorage::Keychain,
    };
    let full = TlsMode::VerifyFull {
        ca_file: Some(ca_file.clone()),
    };
    let ca_only = TlsMode::VerifyCa { ca_file };
    for (name, tls, presents) in [
        ("full", &full, true),
        ("ca", &ca_only, true),
        ("old", &full, true),
        // 검증하지 않으면 CA 파일을 쓰지 않는다.
        ("require", &TlsMode::Require, true),
        ("off", &TlsMode::Disable, false),
        ("my", &ca_only, true),
        // 이 드라이버는 클라이언트 인증서를 받지 않는다.
        ("ms", &full, false),
    ] {
        assert_eq!(&network(name).tls, tls, "{name}");
        let expected = presents.then_some(&client);
        assert_eq!(network(name).client_cert.as_deref(), expected, "{name}");
        let notes = &item(&plan, name).notes;
        assert!(
            !notes.contains(&CERT_NOT_MOVED_NOTE.get().to_owned()),
            "{name}: {notes:?}"
        );
        // DBeaver는 암호가 걸린 키를 쓰지 못한다. 묻지 않게 빈 암호를 저장한다.
        let passphrase = item(&plan, name)
            .secrets
            .get(SecretKind::ClientKeyPassphrase);
        assert_eq!(passphrase.map(Password::expose), presents.then_some(""));
    }
}

/// 옮길 수 없는 인증서가 있으면 알린다. 쓰지 않는 파일이면 알리지 않는다.
#[test]
fn unusable_certificate_files_are_told() {
    let plan = tls_plan(&[
        (
            "store",
            "postgresql",
            r#""sslMode": "require", "ssl.method": "KEYSTORE", "ssl.keystore": "~/k.jks",
               "ssl.client.cert": "~/me.crt", "ssl.client.key": "~/me.key""#,
        ),
        (
            "inside",
            "postgresql",
            r#""sslMode": "verify-full", "ssl.ca.cert.value": "-----BEGIN""#,
        ),
        (
            "relative",
            "mysql",
            r#""ssl.client.cert": "me.crt", "ssl.client.key": "~/me.key""#,
        ),
        ("half", "mysql", r#""ssl.client.cert": "~/me.crt""#),
        (
            "unused-ca",
            "postgresql",
            r#""sslMode": "require", "ssl.ca.cert": "ca.pem""#,
        ),
    ]);
    for (name, told) in [
        ("store", true),
        ("inside", true),
        ("relative", true),
        ("half", true),
        ("unused-ca", false),
    ] {
        let notes = &item(&plan, name).notes;
        let has = notes.contains(&CERT_NOT_MOVED_NOTE.get().to_owned());
        assert_eq!(has, told, "{name}: {notes:?}");
        assert_eq!(profile(&plan, name).client_cert(), None, "{name}");
    }
    assert_eq!(
        profile(&plan, "inside").network().unwrap().tls,
        TlsMode::VerifyFull { ca_file: None }
    );
}

/// 네트워크 프로필을 쓰는 연결은 처리기 설정이 연결 파일에 없어(켜짐만 적힌다) 프로필 이름을 들어 막는다.
#[test]
fn network_profile_handlers_are_blocked() {
    let plan = plan(
        &source(&[
            (
                "a",
                &pg(
                    "profiled",
                    r#", "config-profile": "사무실", "handlers": {"ssh_tunnel": {"type": "TUNNEL", "enabled": true}}"#,
                ),
            ),
            (
                "b",
                &pg(
                    "profile-off",
                    r#", "config-profile": "사무실", "handlers": {"ssh_tunnel": {"enabled": false}}"#,
                ),
            ),
        ]),
        None,
    );

    assert_eq!(
        blocked(&plan, "profiled"),
        "DBeaver 네트워크 프로필('사무실')의 설정은 옮기지 못합니다"
    );
    assert!(profile(&plan, "profile-off").ssh().is_none());
}

#[test]
fn passwords_follow_save_flag_and_keychain() {
    let text = source(&[
        ("saved", &pg("saved", "")),
        (
            "unsaved",
            &pg("unsaved", "").replace(r#""save-password": true"#, r#""save-password": false"#),
        ),
        ("missing", &pg("missing", "")),
        ("plain", &pg("plain", r#", "password": "old-pw""#)),
    ]);
    let credentials = r##"{"saved": {"#connection": {"user": "u", "password": "pw"}},
                          "unsaved": {"#connection": {"user": "u", "password": "pw"}}}"##;
    let plan = plan(&text, Some(credentials));

    let storage = |name: &str| profile(&plan, name).network().unwrap().password;
    let password = |name: &str| {
        item(&plan, name)
            .secrets
            .get(SecretKind::Password)
            .map(|password| password.expose().to_owned())
    };
    assert_eq!(storage("saved"), PasswordStorage::Keychain);
    assert_eq!(password("saved").as_deref(), Some("pw"));
    assert_eq!(storage("unsaved"), PasswordStorage::Ask);
    assert_eq!(password("unsaved"), None);
    assert_eq!(storage("missing"), PasswordStorage::Ask);
    assert!(
        item(&plan, "missing")
            .notes
            .contains(&NO_PASSWORD_NOTE.get().to_owned())
    );
    assert_eq!(
        password("plain").as_deref(),
        Some("old-pw"),
        "옛 판의 평문 비밀번호"
    );

    let no_keychain = plan_with(
        &text,
        Some(credentials),
        &ConnectionList::new(Vec::new()),
        false,
    );
    assert!(
        no_keychain
            .notices
            .iter()
            .any(|notice| notice.contains("키체인"))
    );
    assert!(
        no_keychain
            .items
            .iter()
            .all(|item| item.secrets.get(SecretKind::Password).is_none())
    );
    assert!(
        no_keychain
            .items
            .iter()
            .filter_map(|item| item.profile.as_ref())
            .all(|profile| profile.network().unwrap().password == PasswordStorage::Ask)
    );
}

#[test]
fn duplicate_names_start_unselected() {
    let mut list = ConnectionList::new(Vec::new());
    let existing = plan(&source(&[("x", &pg("회계", ""))]), None);
    apply_import(&mut list, existing, &[0], now());

    let plan = plan_with(
        &source(&[("a", &pg("회계", "")), ("b", &pg("새것", ""))]),
        None,
        &list,
        true,
    );

    assert_eq!(item(&plan, "회계").state, ItemState::Duplicate);
    assert!(
        item(&plan, "회계")
            .notes
            .contains(&DUPLICATE_NOTE.get().to_owned())
    );
    let chosen: Vec<&str> = plan
        .initially_chosen()
        .into_iter()
        .map(|index| plan.items[index].name.as_str())
        .collect();
    assert_eq!(chosen, ["새것"]);
}

/// DBeaver 안에서 이름이 겹치는 행은 함께 골라져 있고, 함께 고르면 번호가 붙는다고 알린다. 막힌 행은 세지 않는다.
#[test]
fn same_names_in_workspace_are_noted() {
    let plan = plan(
        &source(&[
            ("a", &pg("local", "")),
            ("b", &pg("local", r#", "type": "dev""#)),
            ("c", &pg("solo", "")),
            (
                "d",
                r#"{"provider": "oracle", "driver": "oracle_thin", "name": "solo"}"#,
            ),
        ]),
        None,
    );

    let noted: Vec<(&str, bool)> = plan
        .items
        .iter()
        .map(|item| {
            (
                item.name.as_str(),
                item.notes.contains(&SAME_NAME_NOTE.get().to_owned()),
            )
        })
        .collect();
    assert_eq!(
        noted,
        [
            ("local", true),
            ("local", true),
            ("solo", false),
            ("solo", false)
        ]
    );
    assert_eq!(plan.initially_chosen().len(), 3);
}

#[test]
fn notes_list_unmoved_settings() {
    let plan = plan(
        &source(&[(
            "a",
            &pg(
                "많음",
                r#", "auth-model": "postgres_pgpass", "properties": {"connectTimeout": "20", "ssl": "true"},
                    "bootstrap": {"defaultSchema": "acc"}"#,
            ),
        )]),
        None,
    );

    let notes = &item(&plan, "많음").notes;
    assert!(
        notes.contains(&"드라이버 속성 2개(connectTimeout, ssl)는 옮기지 않았습니다".to_owned()),
        "{notes:?}"
    );
    assert!(notes.contains(&BOOTSTRAP_NOTE.get().to_owned()));
    assert!(
        notes
            .iter()
            .any(|note| note.contains("인증 방식(postgres_pgpass)"))
    );
}

#[test]
fn invalid_profile_is_blocked() {
    let plan = plan(
        &source(&[(
            "a",
            r#"{"provider": "postgresql", "driver": "postgres-jdbc", "name": "주소 없음", "configuration": {}}"#,
        )]),
        None,
    );

    assert_eq!(blocked(&plan, "주소 없음"), "호스트를 입력하세요");
    assert_eq!(item(&plan, "주소 없음").notes, Vec::<String>::new());
}

#[test]
fn empty_name_uses_target_and_empty_folder_parts_are_noted() {
    let plan = plan(
        &source(&[(
            "a",
            &pg("", "").replace(r#""name": """#, r#""name": "", "folder": "운영//서울""#),
        )]),
        None,
    );

    let only = &plan.items[0];
    assert_eq!(only.name, "@db.example:5433/app");
    assert_eq!(only.folder, ["운영", "서울"]);
    assert!(only.notes.contains(&EMPTY_FOLDER_NOTE.get().to_owned()));
}

#[test]
fn items_are_sorted_by_folder_then_name() {
    let in_folder = |name: &str, folder: &str| {
        pg(name, "").replace(
            &format!(r#""name": "{name}""#),
            &format!(r#""name": "{name}", "folder": "{folder}""#),
        )
    };
    let plan = plan(
        &source(&[
            ("1", &pg("b", "")),
            ("2", &in_folder("z", "B")),
            ("3", &pg("A", "")),
            ("4", &in_folder("y", "a")),
        ]),
        None,
    );

    let order: Vec<&str> = plan.items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(order, ["A", "b", "y", "z"]);
}

#[test]
fn apply_creates_and_reuses_folders() {
    let mut list = ConnectionList::new(Vec::new());
    let prod = list.add_folder("prod", None, now()).unwrap();
    let in_folder = |name: &str, folder: &str| {
        pg(name, "").replace(
            &format!(r#""name": "{name}""#),
            &format!(r#""name": "{name}", "folder": "{folder}""#),
        )
    };
    let plan = plan(
        &source(&[
            ("a", &in_folder("회계1", "prod/finance")),
            ("b", &in_folder("회계2", "prod/finance")),
            ("c", &pg("맨 위", "")),
        ]),
        None,
    );

    let outcome = apply_import(&mut list, plan, &[0, 1, 2], now());

    assert_eq!(outcome.imported.len(), 3);
    assert_eq!(list.folders().len(), 2, "prod는 다시 쓰고 finance만 만든다");
    let finance = list
        .folders()
        .iter()
        .find(|folder| folder.name == "finance")
        .unwrap();
    assert_eq!(finance.parent, Some(prod));
    assert_eq!(outcome.folders, [prod, finance.id]);
    let placed: Vec<Option<FolderId>> = outcome
        .imported
        .iter()
        .map(|id| list.folder_of(*id))
        .collect();
    assert_eq!(placed, [None, Some(finance.id), Some(finance.id)]);
}

#[test]
fn apply_numbers_duplicate_names() {
    let mut list = ConnectionList::new(Vec::new());
    let first = plan(&source(&[("x", &pg("A", ""))]), None);
    apply_import(&mut list, first, &[0], now());
    let plan = plan_with(
        &source(&[("a", &pg("A", "")), ("b", &pg("A", ""))]),
        None,
        &list,
        true,
    );

    let outcome = apply_import(&mut list, plan, &[0, 1], now());

    let names: Vec<&str> = list
        .connections()
        .iter()
        .map(|profile| profile.name.as_str())
        .collect();
    assert_eq!(names, ["A", "A (2)", "A (3)"]);
    let mut ids: Vec<ConnectionId> = list.connections().iter().map(|p| p.id).collect();
    ids.dedup();
    assert_eq!(ids.len(), 3, "id가 겹치지 않는다");
    assert_eq!(outcome.imported.len(), 2);
}

#[test]
fn apply_returns_secrets_for_chosen_only() {
    let plan = plan(
        &source(&[
            ("a", &pg("a", "")),
            ("b", &pg("b", "")),
            (
                "c",
                r#"{"provider": "oracle", "driver": "oracle_thin", "name": "c"}"#,
            ),
        ]),
        Some(
            r##"{"a": {"#connection": {"password": "pa"}}, "b": {"#connection": {"password": "pb"}}}"##,
        ),
    );
    let mut list = ConnectionList::new(Vec::new());

    // 1번(b)과 막힌 2번(c)을 고른다.
    let outcome = apply_import(&mut list, plan, &[1, 2], now());

    assert_eq!(list.connections().len(), 1);
    assert_eq!(list.connections()[0].name, "b");
    let [(id, changes)] = outcome.secrets.as_slice() else {
        panic!("하나만");
    };
    assert_eq!(*id, list.connections()[0].id);
    assert!(
        matches!(changes.get(SecretKind::Password), SecretChange::Set(password) if password.expose() == "pb")
    );
    assert!(matches!(
        changes.get(SecretKind::SshPassword),
        SecretChange::Keep
    ));
}

/// 영어는 하나와 여럿을 가른다. 없으면 알리지 않는다.
#[test]
fn properties_note_counts_in_english() {
    let note = |names: &[&str]| {
        let names: Vec<String> = names.iter().map(|&name| name.into()).collect();
        with_language(Language::English, || properties_note(&names))
    };
    assert_eq!(note(&[]), None);
    assert_eq!(
        note(&["ssl"]).as_deref(),
        Some("1 driver property (ssl) not imported")
    );
    assert_eq!(
        note(&["ssl", "timeout"]).as_deref(),
        Some("2 driver properties (ssl, timeout) not imported")
    );
}
