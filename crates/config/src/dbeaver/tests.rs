use std::collections::BTreeMap;

use dadb_core::{HostForm, LoginMethod, NetworkDefaults, TargetForm};
use tempfile::TempDir;

use super::*;
use crate::folder::ConnectionList;

const ONE: &str = r#"{"connections": {"pg-1": {"provider": "postgresql", "driver": "postgres-jdbc",
    "name": "회계", "save-password": true, "configuration": {"host": "h", "database": "d"}}}}"#;
const CREDENTIALS: &str = r##"{"pg-1": {"#connection": {"user": "u", "password": "pw"}}}"##;

fn project(root: &Path) -> PathBuf {
    root.join("workspace6").join("General").join(".dbeaver")
}

#[test]
fn finds_workspace_from_parent_folders() {
    let temp = TempDir::new().unwrap();
    let dir = project(temp.path());
    write_dbeaver_fixture(&dir, ONE, None).unwrap();

    for chosen in [
        temp.path().to_path_buf(),
        temp.path().join("workspace6"),
        temp.path().join("workspace6").join("General"),
        dir.clone(),
    ] {
        assert_eq!(
            find_dbeaver_dir(&chosen).as_deref(),
            Some(dir.as_path()),
            "{chosen:?}"
        );
    }
    assert_eq!(find_dbeaver_dir(&temp.path().join("없음")), None);
}

#[test]
fn data_dir_follows_os() {
    let home = Path::new("/home/u");
    let data = Path::new("/data");
    let expected = if cfg!(target_os = "macos") {
        home.join("Library").join("DBeaverData")
    } else {
        data.join("DBeaverData")
    };
    assert_eq!(dbeaver_data_dir(Some(home), Some(data)), Some(expected));
}

#[test]
fn reads_connections_with_credentials() {
    let temp = TempDir::new().unwrap();
    write_dbeaver_fixture(temp.path(), ONE, Some(CREDENTIALS)).unwrap();

    let workspace = read_dbeaver(temp.path()).unwrap();

    assert_eq!(workspace.len(), 1);
    assert!(workspace.notices.is_empty(), "{:?}", workspace.notices);
    let secrets = &workspace.connections[0].secrets;
    assert_eq!(secrets.user.as_deref(), Some("u"));
    assert_eq!(
        secrets.password.as_ref().map(dadb_core::Password::expose),
        Some("pw")
    );
}

#[test]
fn reads_extra_storages_with_their_credentials() {
    let temp = TempDir::new().unwrap();
    write_dbeaver_fixture(temp.path(), ONE, Some(CREDENTIALS)).unwrap();
    // 추가 저장소 `-team`과 그 비밀번호 파일. 비밀번호는 저장소마다 그 저장소의 파일에서 붙는다.
    fs::write(
        temp.path().join("data-sources-team.json"),
        ONE.replace("회계", "팀").replace("pg-1", "pg-2"),
    )
    .unwrap();
    fs::write(
        temp.path().join("credentials-config-team.json"),
        credentials::encrypt_credentials(
            br##"{"pg-1": {"#connection": {"user": "x", "password": "other-pw"}},
                 "pg-2": {"#connection": {"user": "t", "password": "team-pw"}}}"##,
            [1; 16],
        ),
    )
    .unwrap();
    fs::write(temp.path().join("data-sources-broken.json"), "{").unwrap();

    let workspace = read_dbeaver(temp.path()).unwrap();

    let passwords: BTreeMap<&str, &str> = workspace
        .connections
        .iter()
        .map(|connection| {
            (
                connection.source.name.as_str(),
                connection
                    .secrets
                    .password
                    .as_ref()
                    .map_or("", |p| p.expose()),
            )
        })
        .collect();
    assert_eq!(
        passwords,
        BTreeMap::from([("팀", "team-pw"), ("회계", "pw")])
    );
    assert_eq!(workspace.notices.len(), 1, "{:?}", workspace.notices);
    assert!(workspace.notices[0].contains("data-sources-broken.json"));
}

/// DBeaver 앱은 연결을 id로 하나만 둔다. 다른 저장소(백업 사본 등)에 같은 id가 또 있으면 처음 읽은 것만 남기고
/// 알린다.
#[test]
fn same_id_in_later_storage_is_skipped() {
    let temp = TempDir::new().unwrap();
    write_dbeaver_fixture(temp.path(), ONE, Some(CREDENTIALS)).unwrap();
    fs::write(
        temp.path().join("data-sources - copy.json"),
        ONE.replace("회계", "사본"),
    )
    .unwrap();

    let workspace = read_dbeaver(temp.path()).unwrap();

    let names: Vec<&str> = workspace
        .connections
        .iter()
        .map(|connection| connection.source.name.as_str())
        .collect();
    assert_eq!(names, ["회계"]);
    assert!(
        workspace.notices.iter().any(|notice| {
            notice.contains("data-sources - copy.json")
                && notice.ends_with("id가 같은 연결 1개는 건너뛰었습니다")
        }),
        "{:?}",
        workspace.notices
    );
}

/// 비밀번호나 키 글을 담은 JSON 값을 다 쓰면 글을 모두 지운다.
#[test]
fn wipe_json_clears_every_text() {
    let mut value: serde_json::Value = serde_json::from_str(
        r#"{"password": "s3cret", "list": [1, "key", {"inner": "pw"}], "flag": true}"#,
    )
    .unwrap();

    wipe_json(&mut value);

    assert_eq!(
        value,
        serde_json::json!({"password": "", "list": [1, "", {"inner": ""}], "flag": true})
    );
}

#[test]
fn missing_or_broken_credentials_are_notices() {
    let temp = TempDir::new().unwrap();
    write_dbeaver_fixture(temp.path(), ONE, None).unwrap();

    let workspace = read_dbeaver(temp.path()).unwrap();
    assert_eq!(
        workspace.notices,
        ["credentials-config.json이 없어 저장된 비밀번호를 옮기지 않습니다"]
    );
    assert!(workspace.connections[0].secrets.password.is_none());

    fs::write(temp.path().join("credentials-config.json"), [0u8; 48]).unwrap();
    let workspace = read_dbeaver(temp.path()).unwrap();
    assert_eq!(workspace.notices.len(), 1);
    assert!(workspace.notices[0].starts_with("credentials-config.json: "));
}

#[test]
fn missing_and_broken_main_file_are_errors() {
    let temp = TempDir::new().unwrap();
    assert!(matches!(
        read_dbeaver(temp.path()),
        Err(DbeaverError::NotFound(_))
    ));

    fs::write(
        temp.path().join(DATA_SOURCES_FILE),
        "{\n\"connections\": {\"a\": \"s3cret\"",
    )
    .unwrap();
    let err = read_dbeaver(temp.path()).err().unwrap();
    let text = err.to_string();
    assert!(text.contains("2행"), "{text}");
    assert!(!text.contains("s3cret"));
}

/// 실제 DBeaver 작업 공간 확인(#74 1단계). `DADB_DBEAVER_DIR`(없으면 OS 기본 위치)을 읽어 수와 분류만 출력한다.
/// 연결 이름, 주소, 비밀번호는 출력하지 않는다.
///
/// `cargo test -p dadb-config real_workspace -- --ignored --nocapture`
#[test]
#[ignore = "이 PC의 DBeaver 작업 공간을 읽는다"]
fn real_workspace() {
    let chosen = std::env::var_os("DADB_DBEAVER_DIR").map_or_else(
        || {
            dbeaver_data_dir(dirs::home_dir().as_deref(), dirs::data_dir().as_deref())
                .expect("기본 위치")
        },
        PathBuf::from,
    );
    let dir = find_dbeaver_dir(&chosen).expect("data-sources.json이 있는 폴더");
    let workspace = read_dbeaver(&dir).expect("읽기");
    println!(
        "연결 {}개, 작업 공간 알림 {}개",
        workspace.len(),
        workspace.notices.len()
    );
    let with_password = workspace
        .connections
        .iter()
        .filter(|connection| connection.secrets.password.is_some())
        .count();
    println!("비밀번호 파일에서 DB 비밀번호를 읽은 연결 {with_password}개");
    let drivers = [
        (
            "postgres",
            TargetForm::Network(NetworkDefaults {
                port: 5432,
                user: "",
                database: "",
                logins: LoginMethod::PASSWORD_ONLY,
                host: HostForm::Address,
                client_cert: dadb_core::ClientCertSupport::Unsupported,
            }),
        ),
        (
            "mysql",
            TargetForm::Network(NetworkDefaults {
                port: 3306,
                user: "",
                database: "",
                logins: LoginMethod::PASSWORD_ONLY,
                host: HostForm::Address,
                client_cert: dadb_core::ClientCertSupport::Unsupported,
            }),
        ),
        ("sqlite", TargetForm::File),
    ];
    let plan = plan_import(workspace, &drivers, &ConnectionList::new(Vec::new()), true);
    let mut states: BTreeMap<String, usize> = BTreeMap::new();
    let mut notes: BTreeMap<String, usize> = BTreeMap::new();
    for item in &plan.items {
        let state = match &item.state {
            ItemState::Ready => format!("가져올 수 있음({})", item.db),
            ItemState::Duplicate => "이름 겹침".to_owned(),
            ItemState::Blocked(reason) => format!("막힘: {reason}"),
        };
        *states.entry(state).or_default() += 1;
        for note in &item.notes {
            // 알림의 앞부분(분류)만 센다.
            let kind: String = note
                .chars()
                .take_while(|c| *c != '(' && *c != '\'')
                .collect();
            *notes.entry(kind).or_default() += 1;
        }
    }
    println!("행 상태: {states:#?}");
    println!("알림 분류: {notes:#?}");
    let production = plan
        .items
        .iter()
        .filter(|item| item.tag == crate::profile::ConnectionTag::Production)
        .count();
    println!("운영 표시 {production}개");
}
