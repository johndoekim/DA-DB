//! 저장된 연결의 서버에서 다른 DB 열기(#161): 트리의 폴더, DB마다 따로 여는 연결, 지금 DB를 보이는 이름, 함께 끊기, 다시
//! 열기.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_config::{ConnectionProfile, ConnectionTag, PasswordStorage, SecretChange, SecretChanges};
use dadb_core::{AccessMode, CommitMode, TransactionStatus};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::history::wait_history;
use super::multi::{choose_connection, click_tab, reopen, saved, status_of, tab_connection};
use super::panel_search::search;
use super::tree_gaps::menu_texts;
use super::{
    Fixture, answer_prompt, button_label, calls, catalog, child_count, click, clipboard,
    connect_item, connected_name, connection_status, exists, hold_io, let_settle, menu_named,
    open_main_view, press, profiles, query_state, render, row_shown, run_sql, save_profile,
    schema_child_count, set_catalog, settle, shown, toggle, tree_node, wait_connected, wait_gone,
    wait_prompt, wait_ready, wait_row, wait_saved, wait_shown, wait_tree,
};
use crate::catalog_tree::{LoadState, Parent};
use crate::connection_panel::ConnectionStatus;
use crate::fake_driver::{FakeCatalog, FakeState};
use crate::live::LiveKey;
use crate::main_view::MainView;
use crate::query_state::QueryState;

/// 가짜 서버의 DB들. 저장된 연결은 `postgres`에 연결한다.
fn put_databases(state: &FakeState) {
    *state.databases.lock().unwrap() = ["archive", "postgres", "sales"].map(String::from).to_vec();
}

/// DB가 여럿인 서버의 `로컬 PG`에 연결한 창.
fn server(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    put_databases(&state);
    save_profile(cx, &view, "로컬 PG", PasswordStorage::Keychain, Some("pw"));
    connect_item(cx, handle, &view, &state, 0);
    (handle, view, state, fixture)
}

/// 첫 저장된 연결의 서버에서 연 `name`의 열쇠.
fn database(cx: &mut TestAppContext, view: &Entity<MainView>, name: &str) -> LiveKey {
    let id = saved(cx, view, 0).saved();
    LiveKey::on_server(id.unwrap(), Some(name))
}

/// 고른 탭에서 `name` DB를 열어 달라고 한다. 기다리지 않는다.
fn ask_open(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    name: &str,
) -> LiveKey {
    let key = database(cx, view, name);
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| view.connect_saved(key, window, cx));
    })
    .unwrap();
    key
}

/// 고른 탭이 `name` DB를 쓰게 하고 연결될 때까지 기다린다.
fn open_database(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    name: &str,
) -> LiveKey {
    let key = ask_open(cx, handle, view, name);
    settle(cx, |cx| is_connected(cx, view, key));
    key
}

fn is_connected(cx: &mut TestAppContext, view: &Entity<MainView>, key: LiveKey) -> bool {
    matches!(
        status_of(cx, view, key),
        Some(ConnectionStatus::Connected { .. })
    )
}

fn attempts(state: &FakeState) -> usize {
    state.connects.load(Ordering::SeqCst)
}

/// 탭의 선택 상자에 보이는 이름.
fn tab_label(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    button_label(cx, handle, "tab-connection")
}

/// 연결한 DB의 이름을 늘 보이고, 연 DB는 고른 탭만 쓴다. 이미 연 DB는 다시 연결하지 않고 탭만 붙인다.
#[gpui_kit::test]
fn each_tab_uses_its_database(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = server(cx);
    let main = saved(cx, &view, 0);
    assert_eq!(tab_label(cx, handle).as_deref(), Some("로컬 PG / postgres"));
    press(cx, handle, "ctrl-t");

    let sales = open_database(cx, handle, &view, "sales");

    // 에디터 연결과 트리 연결을 함께 연다.
    let databases = state.connect_databases.lock().unwrap().clone();
    assert_eq!(databases, ["postgres", "postgres", "sales", "sales"]);
    assert_eq!(tab_connection(cx, &view, 0), Some(main));
    assert_eq!(tab_connection(cx, &view, 1), Some(sales));
    assert_eq!(tab_label(cx, handle).as_deref(), Some("로컬 PG / sales"));

    click_tab(cx, handle, 0);
    assert_eq!(tab_label(cx, handle).as_deref(), Some("로컬 PG / postgres"));
    open_database(cx, handle, &view, "sales");
    assert_eq!(tab_connection(cx, &view, 0), Some(sales));
    assert_eq!(attempts(&state), 4);
    assert!(is_connected(cx, &view, main));
}

/// 저장된 연결은 닫힌 채로 그 서버의 `sales`만 연 창(되살린 탭에서 연결하는 길).
fn only_database(
    cx: &mut TestAppContext,
    change: impl FnOnce(&mut ConnectionProfile),
) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    put_databases(&state);
    save_profile(cx, &view, "운영 PG", PasswordStorage::Keychain, Some("pw"));
    let mut profile = profiles(cx, &view)[0].clone();
    change(&mut profile);
    let store = cx.update(|cx| view.read(cx).store.clone());
    store.update(cx, |store, cx| {
        store.upsert(profile, SecretChanges::password(SecretChange::Keep), cx);
    });
    wait_saved(cx, &view);
    open_database(cx, handle, &view, "sales");
    (handle, view, state, fixture)
}

/// 읽기 전용과 운영 표시는 연결 설정 그대로 연 DB에도 걸린다.
#[gpui_kit::test]
fn database_keeps_read_only_and_production(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = only_database(cx, |profile| {
        profile.access = AccessMode::ReadOnly;
        profile.tag = ConnectionTag::Production;
    });

    assert_eq!(
        *state.connect_accesses.lock().unwrap(),
        [AccessMode::ReadOnly; 2]
    );
    let ConnectionStatus::Connected { access, tag, .. } = connection_status(cx, &view) else {
        panic!("연결되어야 한다");
    };
    assert_eq!(
        (access, tag),
        (AccessMode::ReadOnly, ConnectionTag::Production)
    );
    assert_eq!(
        shown(cx, handle, "prod-band").as_deref(),
        Some("운영 · 운영 PG / sales · 읽기 전용")
    );
    let main = saved(cx, &view, 0);
    assert_eq!(status_of(cx, &view, main), None);
}

/// 수동 커밋도 따른다. 연 DB의 쓰기는 커밋하기 전까지 트랜잭션에 남는다.
#[gpui_kit::test]
fn database_keeps_manual_commit(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = only_database(cx, |profile| {
        profile.commit = CommitMode::Manual;
    });

    run_sql(cx, handle, &view, "insert into fake_items values (1)");

    let ConnectionStatus::Connected {
        commit,
        transaction,
        ..
    } = connection_status(cx, &view)
    else {
        panic!("연결되어야 한다");
    };
    assert_eq!(
        (commit, transaction),
        (CommitMode::Manual, TransactionStatus::InTransaction)
    );
}

/// `USE`로 DB를 바꾸면 이름이 따라 바뀐다. 실패한 `USE`에는 그대로고, 다시 연결하면 연결 설정의 DB다.
#[gpui_kit::test]
fn name_follows_the_database_in_use(cx: &mut TestAppContext) {
    let (handle, view, state, fixture) = server(cx);

    run_sql(cx, handle, &view, "use archive");
    assert_eq!(tab_label(cx, handle).as_deref(), Some("로컬 PG / archive"));
    assert_eq!(
        connected_name(cx, &view).as_deref(),
        Some("로컬 PG / archive")
    );
    run_sql(cx, handle, &view, "use missing");
    assert_eq!(tab_label(cx, handle).as_deref(), Some("로컬 PG / archive"));
    run_sql(cx, handle, &view, "select fake rows 1");
    let entries = wait_history(cx, fixture.dir.path(), 3);
    assert_eq!(entries[2].connection, "로컬 PG / archive");

    connect_item(cx, handle, &view, &state, 0);
    wait_connected(cx, &view);
    assert_eq!(
        connected_name(cx, &view).as_deref(),
        Some("로컬 PG / postgres")
    );
}

/// 저장된 연결을 끊으면 거기서 연 DB도 끊는다. 잃는 작업은 어느 DB의 것인지 이름을 붙여 한 번에 묻는다.
#[gpui_kit::test]
fn disconnecting_the_connection_closes_its_databases(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = server(cx);
    let main = saved(cx, &view, 0);
    run_sql(cx, handle, &view, "begin");
    press(cx, handle, "ctrl-t");
    let sales = open_database(cx, handle, &view, "sales");
    run_sql(cx, handle, &view, "begin");

    click(cx, handle, ("conn-item", 0usize));
    click(cx, handle, "conn-disconnect");
    wait_shown(cx, handle, "losing-confirm");
    assert_eq!(
        shown(cx, handle, ("losing-connection", 0usize)).as_deref(),
        Some("로컬 PG / postgres")
    );
    assert_eq!(
        shown(cx, handle, ("losing-connection", 1usize)).as_deref(),
        Some("로컬 PG / sales")
    );
    click(cx, handle, "losing-confirm");

    settle(cx, |cx| status_of(cx, &view, sales).is_none());
    assert_eq!(status_of(cx, &view, main), None);
    assert_eq!(tab_connection(cx, &view, 0), None);
    assert_eq!(tab_connection(cx, &view, 1), None);
}

/// 연 DB의 행을 끊으면 그 DB만 끊는다.
#[gpui_kit::test]
fn disconnecting_a_database_keeps_the_connection(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = server(cx);
    let main = saved(cx, &view, 0);
    let sales = open_database(cx, handle, &view, "sales");

    // 연 순서로 저장된 연결이 0, `sales`가 1이다.
    click(cx, handle, ("db-item", 1usize));
    click(cx, handle, "conn-disconnect");

    settle(cx, |cx| status_of(cx, &view, sales).is_none());
    assert!(is_connected(cx, &view, main));
    assert_eq!(tab_connection(cx, &view, 0), None);
}

/// 다른 DB를 여느라 비밀번호를 읽는 사이에 저장된 연결을 끊으면 그 DB도 연결하지 않는다.
#[gpui_kit::test]
fn disconnecting_drops_a_database_still_being_opened(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = server(cx);
    let main = saved(cx, &view, 0);
    let release = hold_io(cx, &view);
    let sales = ask_open(cx, handle, &view, "sales");

    click(cx, handle, ("conn-item", 0usize));
    click(cx, handle, "conn-disconnect");
    settle(cx, |cx| status_of(cx, &view, main).is_none());
    drop(release);
    let_settle(cx);

    assert_eq!(status_of(cx, &view, sales), None);
    assert_eq!(attempts(&state), 2);
}

/// 연결을 지울 때도 연 DB의 트랜잭션을 알리고 함께 끊는다.
#[gpui_kit::test]
fn deleting_the_connection_asks_about_its_databases(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = server(cx);
    let sales = open_database(cx, handle, &view, "sales");
    run_sql(cx, handle, &view, "begin");

    click(cx, handle, ("conn-item", 0usize));
    click(cx, handle, "conn-delete");
    wait_shown(cx, handle, "conn-delete-confirm");
    assert!(exists(cx, handle, "conn-delete-transaction"));
    click(cx, handle, "conn-delete-confirm");
    wait_saved(cx, &view);

    assert_eq!(profiles(cx, &view).len(), 0);
    assert_eq!(status_of(cx, &view, sales), None);
    assert_eq!(tab_connection(cx, &view, 0), None);
}

/// 다시 열면 탭이 쓰던 DB를 가리키기만 하고, 선택 상자에서 그 DB로 연결한다.
#[gpui_kit::test]
fn reopened_tab_points_at_its_database(cx: &mut TestAppContext) {
    let (handle, view, _, fixture) = server(cx);
    let sales = open_database(cx, handle, &view, "sales");

    let (handle, view, state) = reopen(cx, handle, view, &fixture);
    wait_ready(cx, &view);
    put_databases(&state);

    assert_eq!(tab_connection(cx, &view, 0), Some(sales));
    assert_eq!(
        tab_label(cx, handle).as_deref(),
        Some("로컬 PG / sales (연결 안 됨)")
    );
    assert_eq!(attempts(&state), 0);

    // 연결 없음, "로컬 PG / sales"에 연결
    choose_connection(cx, handle, 1);
    wait_connected(cx, &view);
    assert_eq!(*state.connect_databases.lock().unwrap(), ["sales"; 2]);
    run_sql(cx, handle, &view, "fake rows 3");
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 3 });
}

/// 비밀번호를 저장하지 않은 연결은 DB를 열 때도 묻는다. 어느 DB인지 보인다.
#[gpui_kit::test]
fn database_of_ask_connection_prompts(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    put_databases(&state);
    save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);

    let sales = ask_open(cx, handle, &view, "sales");
    wait_prompt(cx, handle);
    let prompt = cx.update(|cx| view.read(cx).prompt.clone()).unwrap();
    let asked = cx.update(|cx| prompt.upgrade().unwrap().read(cx).name().to_owned());
    assert_eq!(asked, "묻기 PG / sales");
    assert_eq!(attempts(&state), 0);
    answer_prompt(cx, handle, &view, "pw");
    wait_gone(cx, handle, "conn-prompt-connect");

    settle(cx, |cx| is_connected(cx, &view, sales));
    assert_eq!(state.last_password.lock().unwrap().as_deref(), Some("pw"));
}

/// 트리 맨 앞의 폴더를 펼쳐 DB 이름들을 불러 두고 그 번호를 돌려준다.
fn expand_folder(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) -> u32 {
    wait_tree(cx, handle, view);
    let folder = tree_node(cx, view, &[""]);
    toggle(cx, handle, folder);
    settle(cx, |cx| child_count(cx, view, folder) == 2);
    render(cx, handle);
    folder
}

fn double_click_node(cx: &mut TestAppContext, handle: AnyWindowHandle, id: u32) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.double_click(("tree-node", id as usize), cx);
    })
    .unwrap();
}

/// 폴더는 접힌 채 맨 앞에 오고, 펼칠 때만 목록을 읽는다. 지금 연결한 DB는 없다.
#[gpui_kit::test]
fn folder_reads_databases_when_opened(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = server(cx);
    wait_tree(cx, handle, &view);
    let folder = tree_node(cx, &view, &[""]);

    assert_eq!(wait_row(cx, handle, folder), "다른 데이터베이스");
    let model = catalog(cx, &view).unwrap();
    let first = cx.update(|cx| model.read(cx).tree().children(Parent::Root)[0]);
    assert_eq!(first.0, folder);
    assert_eq!(calls(&state, "databases"), 0, "펼치기 전에는 읽지 않는다");

    // 스키마처럼 두 번 누르면 펼치고 접는다.
    double_click_node(cx, handle, folder);
    settle(cx, |cx| child_count(cx, &view, folder) == 2);
    let (archive, sales) = (
        tree_node(cx, &view, &["", "archive"]),
        tree_node(cx, &view, &["", "sales"]),
    );
    assert_eq!(wait_row(cx, handle, archive), "archive");
    assert_eq!(wait_row(cx, handle, sales), "sales");
    assert_eq!(calls(&state, "databases"), 1);
    double_click_node(cx, handle, folder);
    assert!(!row_shown(cx, handle, sales));
    assert_eq!(attempts(&state), 2, "펼쳐도 연결하지 않는다");
}

/// 스키마가 하나뿐이면 폴더가 있어도 그 스키마를 펼친다. 폴더는 펼치지 않는다.
#[gpui_kit::test]
fn only_schema_is_expanded_beside_the_folder(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    put_databases(&state);
    let mut only_public = FakeCatalog::default();
    only_public
        .schemas
        .retain(|schema| &*schema.name == "public");
    set_catalog(&state, only_public);
    save_profile(cx, &view, "로컬 PG", PasswordStorage::Keychain, Some("pw"));

    connect_item(cx, handle, &view, &state, 0);
    wait_tree(cx, handle, &view);

    settle(cx, |cx| schema_child_count(cx, &view, "public") == 3);
    assert_eq!(calls(&state, "databases"), 0);
}

/// 이름을 두 번 누르거나 Enter를 누르면 그 DB로 연결하고 고른 탭이 쓴다. 연 DB의 트리에는 폴더가 없다.
#[gpui_kit::test]
fn activating_a_name_opens_the_database(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = server(cx);
    let main = saved(cx, &view, 0);
    expand_folder(cx, handle, &view);
    let (archive, sales) = (
        tree_node(cx, &view, &["", "archive"]),
        tree_node(cx, &view, &["", "sales"]),
    );

    double_click_node(cx, handle, sales);

    let key = database(cx, &view, "sales");
    settle(cx, |cx| is_connected(cx, &view, key));
    assert_eq!(tab_connection(cx, &view, 0), Some(key));
    assert_eq!(
        shown(cx, handle, ("db-name", 1usize)).as_deref(),
        Some("sales")
    );
    // 고른 탭이 `sales`를 쓰므로 `catalog`는 `sales`의 트리다.
    settle(cx, |cx| schema_names(cx, &view).is_some());
    assert_eq!(schema_names(cx, &view).unwrap(), ["audit", "public"]);

    // 이미 고른 탭이 쓰는 DB는 다시 연결하지 않는다.
    double_click_node(cx, handle, sales);
    cx.run_until_parked();
    assert_eq!(attempts(&state), 4);

    press(cx, handle, "ctrl-t");
    click(cx, handle, ("tree-node", archive as usize));
    press(cx, handle, "enter");
    let key = database(cx, &view, "archive");
    settle(cx, |cx| is_connected(cx, &view, key));
    assert_eq!(tab_connection(cx, &view, 1), Some(key));
    assert!(is_connected(cx, &view, main));
}

/// 고른 탭이 쓰는 연결의 트리 맨 위에 있는 이름들. 스키마 목록을 불러왔을 때만 `Some`이다. 폴더는 이름이 빈 글이다.
fn schema_names(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<Vec<String>> {
    let model = catalog(cx, view)?;
    cx.update(|cx| {
        let tree = model.read(cx).tree();
        (*tree.state(Parent::Root) == LoadState::Loaded).then(|| {
            tree.children(Parent::Root)
                .iter()
                .map(|id| tree.node(*id).name.to_string())
                .collect()
        })
    })
}

/// 폴더 안의 이름을 고르면 아래 단추가 그 DB에 듣는다. 저장된 연결을 끊지 않는다.
#[gpui_kit::test]
fn buttons_act_on_the_chosen_name(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = server(cx);
    let main = saved(cx, &view, 0);
    expand_folder(cx, handle, &view);
    let sales = tree_node(cx, &view, &["", "sales"]);
    let key = database(cx, &view, "sales");

    click(cx, handle, ("tree-node", sales as usize));
    assert_eq!(
        button_label(cx, handle, "conn-connect").as_deref(),
        Some("연결")
    );
    click(cx, handle, "conn-disconnect");
    cx.run_until_parked();
    assert!(
        is_connected(cx, &view, main),
        "열지 않은 DB는 끊을 것이 없다"
    );

    click(cx, handle, "conn-connect");
    settle(cx, |cx| is_connected(cx, &view, key));
    click(cx, handle, ("tree-node", sales as usize));
    assert_eq!(
        button_label(cx, handle, "conn-connect").as_deref(),
        Some("다시 연결")
    );
    click(cx, handle, "conn-disconnect");
    settle(cx, |cx| status_of(cx, &view, key).is_none());
    assert!(is_connected(cx, &view, main));
}

/// 오른쪽 클릭 메뉴로도 연결하고 끊고 이름을 복사한다. 폴더는 새로고침만 있다.
#[gpui_kit::test]
fn menu_connects_and_disconnects(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = server(cx);
    let folder = expand_folder(cx, handle, &view);
    let sales = tree_node(cx, &view, &["", "sales"]);
    let row = ("tree-node", sales as usize);
    let key = database(cx, &view, "sales");

    assert_eq!(
        menu_texts(cx, handle, ("tree-node", folder as usize)),
        ["새로고침"]
    );
    press(cx, handle, "escape");
    assert_eq!(menu_texts(cx, handle, row), ["연결", "이름 복사"]);
    press(cx, handle, "escape");
    menu_named(cx, handle, row, "이름 복사");
    assert_eq!(clipboard(cx).as_deref(), Some("sales"));

    menu_named(cx, handle, row, "연결");
    settle(cx, |cx| is_connected(cx, &view, key));
    assert_eq!(
        menu_texts(cx, handle, row),
        ["다시 연결", "끊기", "이름 복사"]
    );
    press(cx, handle, "escape");
    menu_named(cx, handle, ("db-item", 1usize), "끊기");
    settle(cx, |cx| status_of(cx, &view, key).is_none());
}

/// 연결 행을 접으면 연 DB의 행도 숨으므로 몇 개인지 연결 행에 보인다.
#[gpui_kit::test]
fn folded_connection_tells_open_databases(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = server(cx);
    open_database(cx, handle, &view, "sales");
    open_database(cx, handle, &view, "archive");
    let note = ("conn-databases", 0usize);
    assert!(exists(cx, handle, ("db-item", 1usize)));
    assert!(!exists(cx, handle, note));

    click(cx, handle, "conn-toggle");

    assert_eq!(shown(cx, handle, note).as_deref(), Some("DB 2개 열림"));
    assert!(!exists(cx, handle, ("db-item", 1usize)));
    click(cx, handle, "conn-toggle");
    assert!(!exists(cx, handle, note));
    assert!(exists(cx, handle, ("db-item", 1usize)));
}

/// 이름 찾기에 DB 이름이 걸리고, 찾은 자리에서 바로 연다.
#[gpui_kit::test]
fn search_finds_database_names(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = server(cx);
    expand_folder(cx, handle, &view);
    let (archive, sales) = (
        tree_node(cx, &view, &["", "archive"]),
        tree_node(cx, &view, &["", "sales"]),
    );

    search(cx, handle, &view, "sal");

    assert!(row_shown(cx, handle, sales));
    assert!(!row_shown(cx, handle, archive));
    double_click_node(cx, handle, sales);
    let key = database(cx, &view, "sales");
    settle(cx, |cx| is_connected(cx, &view, key));
}

/// 목록을 읽지 못하면 그 자리에 까닭을 보이고, 스키마는 그대로 쓴다.
#[gpui_kit::test]
fn failed_list_stays_in_the_folder(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = server(cx);
    wait_tree(cx, handle, &view);
    let folder = tree_node(cx, &view, &[""]);
    let failed = ("tree-failed", folder as usize + 1);
    state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push("databases".to_owned());

    toggle(cx, handle, folder);
    settle(cx, |cx| exists(cx, handle, failed));

    let public = tree_node(cx, &view, &["public"]);
    assert_eq!(wait_row(cx, handle, public), "public");
    state.fail_catalog_calls.lock().unwrap().clear();
    click(cx, handle, failed);
    settle(cx, |cx| child_count(cx, &view, folder) == 2);
}
