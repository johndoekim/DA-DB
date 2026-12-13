use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dadb_core::{AccessMode, CommitMode, NetworkDefaults, TargetForm, TlsMode};

use super::*;
use crate::dbeaver::test_workspace;
use crate::keychain::SecretKind;
use crate::profile::{ProfileTarget, SecretChange};
use crate::ssh::SshAuthProfile;

fn network(port: u16) -> TargetForm {
    TargetForm::Network(NetworkDefaults {
        port,
        user: "",
        database: "",
    })
}

fn drivers() -> Vec<(&'static str, TargetForm)> {
    vec![
        ("postgres", network(5432)),
        ("mysql", network(3306)),
        ("sqlite", TargetForm::File),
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

#[test]
fn table_ids_are_listed() {
    assert_eq!(
        dbeaver_driver_ids().collect::<Vec<_>>(),
        ["postgres", "mysql", "sqlite"]
    );
}

#[test]
fn unsupported_and_missing_drivers_are_blocked() {
    let text = source(&[
        (
            "a",
            r#"{"provider": "sqlserver", "driver": "microsoft", "name": "MS", "configuration": {"host": "h"}}"#,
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
    ]);
    let plan = plan(&text, None);

    assert_eq!(blocked(&plan, "MS"), "지원하지 않는 DB(SQL Server)");
    assert_eq!(item(&plan, "MS").db, "SQL Server");
    assert_eq!(blocked(&plan, "Maria"), "지원하지 않는 DB(MariaDB)");
    assert_eq!(
        blocked(&plan, "GP"),
        "지원하지 않는 DB(postgresql/postgres-greenplum-jdbc)"
    );
    assert!(blocked(&plan, "빈 것").contains("DB 종류"));
    assert!(item(&plan, "MS").profile.is_none());

    let only_sqlite = plan_import(
        test_workspace(&source(&[("a", &pg("회계", ""))]), None),
        &[("sqlite", TargetForm::File)],
        &ConnectionList::new(Vec::new()),
        true,
    );
    assert_eq!(
        blocked(&only_sqlite, "회계"),
        "이 빌드에 PostgreSQL 드라이버가 없다"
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
    assert_eq!(blocked(&plan, "Bad"), "JDBC URL을 읽지 못했다");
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
    assert!(notes("qa").contains("연결 유형 'QA': 실행 확인이 켜져 있어 운영으로 두었다"));
    assert!(notes("check").contains("데이터 변경 확인"));
    assert!(notes("safe").contains("운영이 아니다"));
    assert!(notes("my-prod").contains("이름에 운영 표시"));
    assert!(notes("ghost").contains("'ghost'의 정의를 찾지 못해 운영으로 두었다"));
    // 기본 유형은 유형 알림이 없고, 파일에 다시 적힌 정의를 따르지 않는다.
    assert!(!notes("prod").contains("연결 유형") && !notes("dev").contains("연결 유형"));
    assert_eq!(profile(&plan, "qa").tag, ConnectionTag::Production);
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
        (pw.host.as_str(), pw.port, pw.user.as_str()),
        ("bastion", 2222, "jump")
    );
    assert_eq!(pw.auth, SshAuthProfile::Password);
    assert_eq!(pw.secret, PasswordStorage::Keychain);
    let secrets = &item(&plan, "pw").secrets;
    assert_eq!(
        secrets.ssh_password.as_ref().map(Password::expose),
        Some("ssh-pw")
    );
    assert_eq!(
        secrets.password.as_ref().map(Password::expose),
        Some("db-pw")
    );
    assert!(secrets.ssh_passphrase.is_none());

    let key = profile(&plan, "key").ssh().unwrap();
    assert_eq!(
        key.auth,
        SshAuthProfile::KeyFile {
            path: PathBuf::from("~/.ssh/id_ed25519")
        }
    );
    let secrets = &item(&plan, "key").secrets;
    assert_eq!(
        secrets.ssh_passphrase.as_ref().map(Password::expose),
        Some("phrase")
    );
    // 저장했는데 키 암호가 없으면 암호 없는 키: 빈 키 암호를 키체인에 둔다.
    let bare = &item(&plan, "bare");
    assert_eq!(
        bare.secrets.ssh_passphrase.as_ref().map(Password::expose),
        Some("")
    );
    assert_eq!(
        bare.profile.as_ref().unwrap().ssh().unwrap().secret,
        PasswordStorage::Keychain
    );
    assert!(
        !bare.notes.contains(&NO_SSH_PASSWORD_NOTE.to_owned()),
        "{:?}",
        bare.notes
    );
}

#[test]
fn unsupported_tunnels_are_blocked() {
    let plan = plan(
        &source(&[
            ("agent", &pg("agent", &ssh(r#", "authType": "AGENT""#))),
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

    assert_eq!(blocked(&plan, "agent"), "SSH 에이전트 인증은 옮기지 못한다");
    assert!(blocked(&plan, "inline").contains("DBeaver 안에 저장"));
    assert_eq!(blocked(&plan, "jump"), "SSH 점프 서버는 옮기지 못한다");
    assert!(blocked(&plan, "remote").contains("원격 주소"));
    assert_eq!(
        blocked(&plan, "proxy"),
        "네트워크 처리기(socks_proxy)는 옮기지 못한다"
    );
    assert!(profile(&plan, "off").ssh().is_none(), "꺼진 처리기는 무시");
    // 사용자가 없으면 대화상자와 같은 검증으로 막는다.
    assert_eq!(blocked(&plan, "none"), "SSH 사용자를 입력한다");
}

#[test]
fn tls_handler_sets_require_and_notes() {
    let plan = plan(
        &source(&[
            (
                "a",
                &pg(
                    "tls",
                    r#", "handlers": {"postgre_ssl": {"enabled": true, "properties": {"sslMode": "verify-full"}}}"#,
                ),
            ),
            ("b", &pg("plain", "")),
        ]),
        None,
    );

    assert_eq!(
        profile(&plan, "tls").network().unwrap().tls,
        TlsMode::Require
    );
    assert!(
        item(&plan, "tls")
            .notes
            .iter()
            .any(|note| note.contains("TLS"))
    );
    assert_eq!(
        profile(&plan, "plain").network().unwrap().tls,
        TlsMode::Prefer
    );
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
            .password
            .as_ref()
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
            .contains(&NO_PASSWORD_NOTE.to_owned())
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
            .all(|item| item.secrets.password.is_none())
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
            .contains(&DUPLICATE_NOTE.to_owned())
    );
    let chosen: Vec<&str> = plan
        .initially_chosen()
        .into_iter()
        .map(|index| plan.items[index].name.as_str())
        .collect();
    assert_eq!(chosen, ["새것"]);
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
        notes.contains(&"드라이버 속성 2개(connectTimeout, ssl)는 옮기지 않았다".to_owned()),
        "{notes:?}"
    );
    assert!(notes.contains(&BOOTSTRAP_NOTE.to_owned()));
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

    assert_eq!(blocked(&plan, "주소 없음"), "호스트를 입력한다");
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
    assert!(only.notes.contains(&EMPTY_FOLDER_NOTE.to_owned()));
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
