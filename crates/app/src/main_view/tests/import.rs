//! DBeaver 연결 가져오기(#74): 대화상자, 고르기, 저장. DBeaver 파일은 테스트의 임시 폴더에만 만든다.

use std::path::{Path, PathBuf};

use dadb_config::{
    ConnectionId, ConnectionList, ConnectionProfile, ConnectionTag, NetworkProfile,
    PasswordStorage, ProfileTarget, SecretChange, SecretKind, plan_import, read_dbeaver,
    write_dbeaver_fixture,
};
use dadb_core::{
    AccessMode, CommitMode, HostForm, LoginMethod, NetworkDefaults, TargetForm, TlsMode,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};

use super::{
    Fixture, Probes, break_file, click, exists, open_with_drivers, press, profiles, resave,
    restore_file, settle, shown, store_error, wait_ready, wait_saved,
};
use crate::connection_store::StoreState;
use crate::fake_driver::FakeDriver;
use crate::main_view::MainView;

/// 운영 폴더 안의 운영 PostgreSQL(비밀번호 저장), 맨 위의 읽기 전용 PostgreSQL(비밀번호 묻기), 옮기지 못하는
/// Oracle.
const SOURCES: &str = r#"{
  "folders": {"운영": {}, "운영/서울": {"parent": "운영"}},
  "connections": {
    "pg-orders": {"provider": "postgresql", "driver": "postgres-jdbc", "name": "주문 DB",
      "folder": "운영/서울", "save-password": true,
      "configuration": {"host": "db.example", "port": "5433", "database": "orders", "type": "prod"}},
    "pg-stats": {"provider": "postgresql", "driver": "postgres-jdbc", "name": "분석",
      "read-only": true,
      "configuration": {"host": "stats.example", "database": "stats", "type": "dev"}},
    "erp": {"provider": "oracle", "driver": "oracle_thin", "name": "ERP",
      "configuration": {"host": "erp.example", "database": "erp"}}
  }
}"#;
const CREDENTIALS: &str =
    r##"{"pg-orders": {"#connection": {"user": "app", "password": "orders-pw"}}}"##;

/// 목록 순서(폴더 경로, 이름): 맨 위의 `ERP`, `분석`, 그다음 `운영/서울`의 `주문 DB`.
const ERP: usize = 0;
const STATS: usize = 1;
const ORDERS: usize = 2;

/// 이 빌드처럼 DBeaver 대응 표의 id를 쓰는 가짜 드라이버들.
fn drivers() -> Vec<FakeDriver> {
    vec![
        FakeDriver::with_form("postgres", "PostgreSQL", pg_form()),
        FakeDriver::with_form(
            "mysql",
            "MySQL",
            TargetForm::Network(NetworkDefaults {
                port: 3306,
                user: "root",
                database: "",
                logins: LoginMethod::PASSWORD_ONLY,
                host: HostForm::Address,
                client_cert: dadb_core::ClientCertSupport::Unsupported,
            }),
        ),
        FakeDriver::with_form("sqlite", "SQLite", TargetForm::File),
    ]
}

fn pg_form() -> TargetForm {
    TargetForm::Network(NetworkDefaults {
        port: 5432,
        user: "postgres",
        database: "postgres",
        logins: LoginMethod::PASSWORD_ONLY,
        host: HostForm::Address,
        client_cert: dadb_core::ClientCertSupport::Unsupported,
    })
}

/// 기본 위치(`DBeaverData`) 아래 DBeaver 앱과 같은 자리의 `.dbeaver` 폴더.
fn project(fx: &Fixture) -> PathBuf {
    fx.dbeaver()
        .join("workspace6")
        .join("General")
        .join(".dbeaver")
}

fn local(id: u64, name: &str) -> ConnectionProfile {
    ConnectionProfile {
        id: ConnectionId(id),
        name: name.into(),
        driver: "postgres".into(),
        target: ProfileTarget::Network(NetworkProfile {
            host: "localhost".into(),
            port: 5432,
            login: LoginMethod::Password,
            user: "postgres".into(),
            database: "postgres".into(),
            password: PasswordStorage::Ask,
            tls: TlsMode::Prefer,
            client_cert: None,
            ssh: None,
            proxy: None,
        }),
        access: AccessMode::ReadWrite,
        tag: ConnectionTag::Untagged,
        commit: CommitMode::Auto,
    }
}

/// 연결 목록 `list`와 기본 위치의 DBeaver 파일(있으면)로 창을 열고 목록을 읽을 때까지 기다린다.
fn open(
    cx: &mut TestAppContext,
    list: &ConnectionList,
    dbeaver: bool,
) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fx = Fixture::new();
    if !list.connections().is_empty() || !list.folders().is_empty() {
        dadb_config::save_connections(fx.dir.path(), list).unwrap();
    }
    if dbeaver {
        write_dbeaver_fixture(&project(&fx), SOURCES, Some(CREDENTIALS)).unwrap();
    }
    let (handle, view) = open_with_drivers(cx, &fx, Probes::default(), drivers());
    wait_ready(cx, &view);
    (handle, view, fx)
}

/// 패널 머리글의 `⋯` 메뉴에서 가져오기를 누른다.
fn open_import_menu(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    super::folders::pick_more(cx, handle, 1);
}

/// 가져오기 목록이나 읽지 못한 까닭이 보일 때까지 기다린다.
fn wait_loaded(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    settle(cx, |cx| {
        exists(cx, handle, "import-source") || exists(cx, handle, "import-error")
    });
}

/// 메뉴로 대화상자를 열고 목록을 읽을 때까지 기다린다.
fn open_dialog(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    open_import_menu(cx, handle);
    wait_loaded(cx, handle);
}

fn checked(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) -> bool {
    state_of(cx, handle, ("import-check", index), |element| {
        element.checked() == Some(true)
    })
}

fn is_disabled(cx: &mut TestAppContext, handle: AnyWindowHandle, id: impl Into<ElementId>) -> bool {
    state_of(cx, handle, id, |element| element.disabled() == Some(true))
}

fn state_of(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    id: impl Into<ElementId>,
    test: impl FnOnce(&gpui_kit::test::ElementSnapshot) -> bool,
) -> bool {
    let id = id.into();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        test(&window.find(id))
    })
    .unwrap()
}

fn names(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Vec<String> {
    (0usize..)
        .map_while(|index| shown(cx, handle, ("import-name", index)))
        .collect()
}

fn ok_label(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window
            .find("import-ok")
            .label()
            .unwrap_or_default()
            .to_owned()
    })
    .unwrap()
}

/// `가져오기`를 누르고 대화상자가 닫혀 저장이 끝날 때까지 기다린다.
fn import(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    click(cx, handle, "import-ok");
    settle(cx, |cx| !exists(cx, handle, "import-ok"));
    wait_saved(cx, view);
}

fn list(cx: &mut TestAppContext, view: &Entity<MainView>) -> ConnectionList {
    cx.update(|cx| view.read(cx).store.read(cx).list().clone())
}

fn outline(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    cx.update(|cx| view.read(cx).panel.read(cx).outline(cx))
}

fn saved_list(fx: &Fixture) -> ConnectionList {
    dadb_config::parse_connections(&fx.file()).unwrap()
}

/// `⋯` 메뉴가 대화상자를 열고, 행마다 이름·DB와 폴더·운영·읽기 전용을 보인다. 가져올 수 있는 행은 골라져 있다.
#[gpui_kit::test]
fn import_menu_opens_dialog_with_connections(cx: &mut TestAppContext) {
    let (handle, _view, fx) = open(cx, &ConnectionList::default(), true);

    open_dialog(cx, handle);

    assert_eq!(names(cx, handle), ["ERP", "분석", "주문 DB"]);
    let source = shown(cx, handle, "import-source").unwrap();
    assert_eq!(source, format!("읽은 곳: {}", project(&fx).display()));
    assert_eq!(
        shown(cx, handle, ("import-detail", ORDERS)).as_deref(),
        Some("PostgreSQL · 운영 / 서울")
    );
    assert_eq!(
        shown(cx, handle, ("import-detail", STATS)).as_deref(),
        Some("PostgreSQL")
    );
    assert!(exists(cx, handle, ("import-production", ORDERS)));
    assert!(!exists(cx, handle, ("import-production", STATS)));
    assert!(exists(cx, handle, ("import-read-only", STATS)));
    assert!(!exists(cx, handle, ("import-read-only", ORDERS)));
    assert!(checked(cx, handle, STATS));
    assert!(checked(cx, handle, ORDERS));
    assert_eq!(ok_label(cx, handle), "가져오기 (2)");
}

/// 연결이 하나도 없으면 결과 자리의 안내에 가져오기 버튼이 있고, 누르면 대화상자가 열린다. 연결이 있으면 버튼이 없다.
#[gpui_kit::test]
fn empty_list_offers_import(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = open(cx, &ConnectionList::default(), true);

    click(cx, handle, "welcome-import");
    wait_loaded(cx, handle);
    assert_eq!(names(cx, handle).len(), 3);

    let seeded = ConnectionList::from_parts(vec![(local(1, "로컬"), None)], Vec::new()).unwrap();
    let (handle, _view, _fx) = open(cx, &seeded, true);
    assert!(!exists(cx, handle, "welcome-import"));
}

/// 옮기지 못하는 연결은 까닭을 보이고 칸이 꺼져 있다. 눌러도, `모두 고르기`로도 골라지지 않는다.
#[gpui_kit::test]
fn blocked_rows_cannot_be_checked(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open(cx, &ConnectionList::default(), true);
    open_dialog(cx, handle);

    assert_eq!(
        shown(cx, handle, ("import-note", ERP)).as_deref(),
        Some("지원하지 않는 DB(Oracle)")
    );
    assert!(is_disabled(cx, handle, ("import-check", ERP)));
    assert!(!checked(cx, handle, ERP));
    click(cx, handle, ("import-check", ERP));
    assert!(!checked(cx, handle, ERP));

    // 모두 끄고 다시 켜도 막힌 행은 빠진다.
    assert!(state_of(cx, handle, "import-all", |all| all.checked() == Some(true)));
    click(cx, handle, "import-all");
    assert!(!checked(cx, handle, STATS) && !checked(cx, handle, ORDERS));
    assert_eq!(ok_label(cx, handle), "가져오기 (0)");
    assert!(is_disabled(cx, handle, "import-ok"));
    click(cx, handle, "import-all");
    assert!(!checked(cx, handle, ERP));
    assert_eq!(ok_label(cx, handle), "가져오기 (2)");

    import(cx, handle, &view);
    let names: Vec<String> = profiles(cx, &view).into_iter().map(|p| p.name).collect();
    assert!(!names.contains(&"ERP".to_owned()), "{names:?}");
}

/// 같은 이름의 연결이 있으면 처음에 고르지 않고 까닭을 보인다. 골라 가져오면 이름에 번호를 붙인다.
#[gpui_kit::test]
fn duplicates_start_unchecked(cx: &mut TestAppContext) {
    let seeded = ConnectionList::from_parts(vec![(local(1, "분석"), None)], Vec::new()).unwrap();
    let (handle, view, _fx) = open(cx, &seeded, true);
    open_dialog(cx, handle);

    assert!(!checked(cx, handle, STATS));
    assert!(!is_disabled(cx, handle, ("import-check", STATS)));
    assert_eq!(
        shown(cx, handle, ("import-note", STATS)).as_deref(),
        Some("같은 이름의 연결이 있습니다. 선택하면 이름에 번호를 붙입니다")
    );
    assert!(checked(cx, handle, ORDERS));
    assert_eq!(ok_label(cx, handle), "가져오기 (1)");

    click(cx, handle, ("import-check", STATS));
    assert!(checked(cx, handle, STATS));
    import(cx, handle, &view);

    let mut names: Vec<String> = profiles(cx, &view).into_iter().map(|p| p.name).collect();
    names.sort();
    assert_eq!(names, ["분석", "분석 (2)", "주문 DB"]);
}

/// 가져오면 연결과 폴더가 파일에, 저장한 비밀번호가 키체인에 들어가고 알림이 뜬다. 운영·읽기 전용·커밋 방식이
/// 따라온다.
#[gpui_kit::test]
fn import_saves_connections_folders_and_passwords(cx: &mut TestAppContext) {
    let (handle, view, fx) = open(cx, &ConnectionList::default(), true);
    open_dialog(cx, handle);

    import(cx, handle, &view);

    assert_eq!(
        shown(cx, handle, "import-done").as_deref(),
        Some("DBeaver에서 연결 2개를 가져왔습니다")
    );
    let saved = saved_list(&fx);
    assert_eq!(saved, list(cx, &view));
    let folders: Vec<Vec<&str>> = saved
        .folders()
        .iter()
        .map(|folder| saved.path(folder.id))
        .collect();
    assert_eq!(folders, [vec!["운영"], vec!["운영", "서울"]]);
    let orders = saved
        .connections()
        .iter()
        .find(|p| p.name == "주문 DB")
        .unwrap();
    let ProfileTarget::Network(network) = &orders.target else {
        panic!("네트워크 연결이어야 한다");
    };
    assert_eq!(
        (network.host.as_str(), network.port, network.user.as_str()),
        ("db.example", 5433, "app")
    );
    assert_eq!(network.password, PasswordStorage::Keychain);
    assert_eq!(orders.tag, ConnectionTag::Production);
    assert_eq!(orders.commit, CommitMode::Manual);
    assert_eq!(
        saved.path(saved.folder_of(orders.id).unwrap()),
        ["운영", "서울"]
    );
    assert_eq!(fx.password(orders.id).as_deref(), Some("orders-pw"));

    let stats = saved
        .connections()
        .iter()
        .find(|p| p.name == "분석")
        .unwrap();
    assert_eq!(stats.access, AccessMode::ReadOnly);
    assert_eq!(saved.folder_of(stats.id), None);
    let ProfileTarget::Network(network) = &stats.target else {
        panic!("네트워크 연결이어야 한다");
    };
    assert_eq!(network.password, PasswordStorage::Ask);
    assert_eq!(fx.password(stats.id), None);
    assert_eq!(
        fx.keychain
            .get_secret(stats.id, SecretKind::SshPassword)
            .unwrap()
            .map(|_| ()),
        None
    );

    assert_eq!(
        outline(cx, &view),
        ["▾ 운영", "  ▾ 서울", "    주문 DB", "분석"]
    );
}

/// 같은 작업 공간을 다시 가져오면 있는 폴더를 다시 쓰고, 접어 둔 폴더를 펼친다.
#[gpui_kit::test]
fn reimport_reuses_folders(cx: &mut TestAppContext) {
    let (handle, view, fx) = open(cx, &ConnectionList::default(), true);
    open_dialog(cx, handle);
    import(cx, handle, &view);
    click(cx, handle, ("folder-toggle", 0usize));
    assert_eq!(outline(cx, &view), ["▸ 운영", "분석"]);

    open_dialog(cx, handle);
    // 이번에는 이름이 모두 겹쳐 아무것도 골라져 있지 않다.
    assert_eq!(ok_label(cx, handle), "가져오기 (0)");
    click(cx, handle, "import-all");
    import(cx, handle, &view);

    let saved = saved_list(&fx);
    assert_eq!(saved.folders().len(), 2);
    let mut names: Vec<String> = saved.connections().iter().map(|p| p.name.clone()).collect();
    names.sort();
    assert_eq!(names, ["분석", "분석 (2)", "주문 DB", "주문 DB (2)"]);
    assert_eq!(
        outline(cx, &view),
        [
            "▾ 운영",
            "  ▾ 서울",
            "    주문 DB",
            "    주문 DB (2)",
            "분석",
            "분석 (2)"
        ]
    );
}

/// 기본 위치에 DBeaver 파일이 없으면 까닭을 보이고 가져올 수 없다. `다른 폴더…`로 고른 폴더를 읽는다.
#[gpui_kit::test]
fn missing_workspace_shows_reason(cx: &mut TestAppContext) {
    let (handle, _view, fx) = open(cx, &ConnectionList::default(), false);
    open_dialog(cx, handle);

    let error = shown(cx, handle, "import-error").unwrap();
    assert_eq!(
        error,
        format!(
            "{}에서 DBeaver 연결 파일(data-sources.json)을 찾지 못했습니다",
            fx.dbeaver().display()
        )
    );
    assert!(is_disabled(cx, handle, "import-ok"));

    let other = fx.dir.path().join("다른 곳");
    write_dbeaver_fixture(&other.join(".dbeaver"), SOURCES, None).unwrap();
    click(cx, handle, "import-pick");
    assert!(cx.did_prompt_for_paths());
    answer(cx, &other);
    settle(cx, |cx| exists(cx, handle, "import-source"));

    assert_eq!(names(cx, handle).len(), 3);
    assert_eq!(
        shown(cx, handle, ("import-notice", 0usize)).as_deref(),
        Some("credentials-config.json이 없어 저장된 비밀번호를 옮기지 않습니다")
    );
}

fn answer(cx: &mut TestAppContext, path: &Path) {
    let path = path.to_owned();
    cx.simulate_path_prompt_response(move |_| Some(vec![path]));
    cx.run_until_parked();
}

/// 목록 파일을 쓰지 못하면 가져온 비밀번호를 키체인에 먼저 쓰지 않고 남긴다. 다음 저장이 되면 그때 쓴다.
#[gpui_kit::test]
fn failed_save_keeps_imported_passwords_for_next_save(cx: &mut TestAppContext) {
    let seeded = ConnectionList::from_parts(vec![(local(1, "로컬"), None)], Vec::new()).unwrap();
    let (handle, view, fx) = open(cx, &seeded, true);
    open_dialog(cx, handle);
    let text = break_file(&fx);

    import(cx, handle, &view);

    let error = shown(cx, handle, "conn-store-error").unwrap_or_default();
    assert!(
        error.starts_with("연결 목록을 저장하지 못했습니다"),
        "{error}"
    );
    let orders = list(cx, &view)
        .connections()
        .iter()
        .find(|profile| profile.name == "주문 DB")
        .map(|profile| profile.id)
        .unwrap();
    assert_eq!(fx.password(orders), None);

    restore_file(&fx, &text);
    resave(cx, &view, "로컬 2", SecretChange::Keep);

    assert_eq!(store_error(cx, &view), None);
    assert_eq!(fx.password(orders).as_deref(), Some("orders-pw"));
    assert!(fx.file().contains("주문 DB"), "{}", fx.file());
}

/// 취소하면 아무것도 더하지 않고 파일도 쓰지 않는다.
#[gpui_kit::test]
fn cancel_imports_nothing(cx: &mut TestAppContext) {
    let (handle, view, fx) = open(cx, &ConnectionList::default(), true);
    open_dialog(cx, handle);

    click(cx, handle, "import-cancel");
    settle(cx, |cx| !exists(cx, handle, "import-ok"));
    wait_saved(cx, &view);

    assert_eq!(profiles(cx, &view).len(), 0);
    assert_eq!(fx.file(), "");
    assert!(!exists(cx, handle, "import-done"));
}

/// 목록이 뜬 뒤 바로 친 Enter는 가져오기다. 목록을 읽는 동안에는 누를 것이 `취소`뿐이라 거기에 포커스가 남기 쉽다.
#[gpui_kit::test]
fn enter_imports_chosen_connections(cx: &mut TestAppContext) {
    let (handle, view, fx) = open(cx, &ConnectionList::default(), true);
    open_dialog(cx, handle);

    press(cx, handle, "enter");
    settle(cx, |cx| !exists(cx, handle, "import-ok"));
    wait_saved(cx, &view);

    assert_eq!(saved_list(&fx).connections().len(), 2);
}

/// 연결 목록을 읽지 못한 실행에서는 가져오기를 열 수 없고, 가져오기도 거절한다(파일을 덮어쓰지 않는다).
#[gpui_kit::test]
fn import_refused_when_list_unreadable(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fx = Fixture::new();
    let broken = "version = \"망가짐\"";
    std::fs::write(fx.dir.path().join(dadb_config::CONNECTIONS_FILE), broken).unwrap();
    write_dbeaver_fixture(&project(&fx), SOURCES, Some(CREDENTIALS)).unwrap();
    let (handle, view) = open_with_drivers(cx, &fx, Probes::default(), drivers());
    settle(cx, |cx| {
        matches!(
            cx.update(|cx| view.read(cx).store.read(cx).state().clone()),
            StoreState::Unreadable { .. }
        )
    });

    assert!(is_disabled(cx, handle, "conn-more"));
    assert!(!exists(cx, handle, "welcome-import"));

    let workspace = read_dbeaver(&project(&fx)).unwrap();
    let plan = plan_import(
        workspace,
        &[("postgres", pg_form())],
        &ConnectionList::default(),
        true,
    );
    let store = cx.update(|cx| view.read(cx).store.clone());
    let result = store.update(cx, |store, cx| store.import(plan, &[1, 2], cx));
    assert_eq!(
        result,
        Err("연결 목록을 편집할 수 없습니다(파일을 읽지 못했습니다)".to_owned())
    );
    wait_saved(cx, &view);
    assert_eq!(fx.file(), broken);
}

/// DBeaver 대응 표의 드라이버 id가 이 빌드의 드라이버에 있다(id를 바꾸면 가져오기가 모두 막힌다).
#[test]
fn dbeaver_ids_match_build_drivers() {
    let built: Vec<&str> = dadb_drivers::drivers()
        .iter()
        .map(|driver| driver.id())
        .collect();
    for id in dadb_config::dbeaver_driver_ids() {
        assert!(built.contains(&id), "{id}가 빌드에 없다: {built:?}");
    }
}
