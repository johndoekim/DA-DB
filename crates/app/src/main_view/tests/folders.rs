//! 연결 폴더(#73): 폴더가 있는 연결 파일 읽기와 저장.

use dadb_config::{
    ConnectionFolder, ConnectionId, ConnectionList, ConnectionProfile, ConnectionTag, FolderId,
    NetworkProfile, PasswordStorage, ProfileTarget, SecretChange, SecretChanges,
};
use dadb_core::{AccessMode, CommitMode, LoginMethod, TlsMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};

use super::{
    Fixture, FormField, Probes, answer_prompt, click, connection_status, disabled, double_click,
    exists, fill, let_settle, open_form, open_with, press, profiles, settle, shown, wait_connected,
    wait_prompt, wait_ready, wait_saved,
};
use crate::connection_panel::ConnectionStatus;
use crate::folder_dialog::FolderForm;
use crate::live::LiveKey;
use crate::main_view::MainView;

fn profile(id: u64, name: &str) -> ConnectionProfile {
    ConnectionProfile {
        id: ConnectionId(id),
        name: name.into(),
        driver: "fake".into(),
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

fn folder(id: u64, name: &str, parent: Option<u64>) -> ConnectionFolder {
    ConnectionFolder {
        id: FolderId(id),
        name: name.into(),
        parent: parent.map(FolderId),
    }
}

/// 운영(10) ⊃ 서울(11) ⊃ `서울 PG`(2), 운영 ⊃ `운영 PG`(1), 개발(12), 맨 위 `로컬`(3).
fn seeded() -> ConnectionList {
    ConnectionList::from_parts(
        vec![
            (profile(1, "운영 PG"), Some(FolderId(10))),
            (profile(2, "서울 PG"), Some(FolderId(11))),
            (profile(3, "로컬"), None),
        ],
        vec![
            folder(10, "운영", None),
            folder(11, "서울", Some(10)),
            folder(12, "개발", None),
        ],
    )
    .unwrap()
}

/// [`seeded`] 파일을 둔 설정 폴더로 창을 열고 목록을 읽을 때까지 기다린다.
pub(super) fn open_seeded(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
    open_list(cx, &seeded())
}

/// `list` 파일을 둔 설정 폴더로 창을 열고 목록을 읽을 때까지 기다린다.
fn open_list(
    cx: &mut TestAppContext,
    list: &ConnectionList,
) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fx = Fixture::new();
    dadb_config::save_connections(fx.dir.path(), list).unwrap();
    let (handle, view, _) = open_with(cx, &fx, Probes::default());
    wait_ready(cx, &view);
    (handle, view, fx)
}

fn list(cx: &mut TestAppContext, view: &Entity<MainView>) -> ConnectionList {
    cx.update(|cx| view.read(cx).store.read(cx).list().clone())
}

/// 연결을 고쳐 저장해도 폴더와 배치가 파일에 남는다(편집은 폴더를 바꾸지 않는다).
#[gpui_kit::test]
fn saving_keeps_folders(cx: &mut TestAppContext) {
    let (_, view, fx) = open_seeded(cx);
    assert_eq!(list(cx, &view), seeded());
    let store = cx.update(|cx| view.read(cx).store.clone());
    let mut edited = profiles(cx, &view)[1].clone();
    edited.name = "서울 PG 2".into();

    store.update(cx, |store, cx| {
        store.upsert(edited, SecretChanges::password(SecretChange::Keep), cx);
    });
    wait_saved(cx, &view);

    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    assert_eq!(saved.folders(), seeded().folders());
    assert_eq!(saved.folder_of(ConnectionId(2)), Some(FolderId(11)));
    assert_eq!(saved.connections()[1].name, "서울 PG 2");
    assert_eq!(list(cx, &view), saved);
}

pub(super) fn outline(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    cx.update(|cx| view.read(cx).panel.read(cx).outline(cx))
}

/// 연결된 트리의 스키마가 나올 때까지 기다린다. 불러오는 동안에도 `…` 줄이 있어 줄 수로는 알 수 없다.
fn wait_schemas(cx: &mut TestAppContext, view: &Entity<MainView>) {
    settle(cx, |cx| {
        outline(cx, view)
            .iter()
            .any(|line| line.trim_start() == "public")
    });
}

/// 폴더가 먼저, 연결이 나중이고, 폴더 깊이만큼 들여쓴다. 처음엔 모두 펼쳐 있다.
#[gpui_kit::test]
fn seeded_folders_are_listed(cx: &mut TestAppContext) {
    let (_, view, _fx) = open_seeded(cx);

    assert_eq!(
        outline(cx, &view),
        [
            "▾ 운영",
            "  ▾ 서울",
            "    서울 PG",
            "  운영 PG",
            "▾ 개발",
            "로컬"
        ]
    );
}

/// 화살표, 두 번 누르기, Enter, ←·→가 폴더를 펼치고 접는다.
#[gpui_kit::test]
fn folder_toggles_by_mouse_and_keys(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);

    click(cx, handle, ("folder-toggle", 1usize));
    assert_eq!(
        outline(cx, &view),
        ["▾ 운영", "  ▸ 서울", "  운영 PG", "▾ 개발", "로컬"]
    );
    click(cx, handle, ("folder-item", 0usize));
    press(cx, handle, "left");
    assert_eq!(outline(cx, &view), ["*▸ 운영", "▾ 개발", "로컬"]);
    press(cx, handle, "right");
    press(cx, handle, "right");
    assert_eq!(
        outline(cx, &view),
        ["▾ 운영", "  *▸ 서울", "  운영 PG", "▾ 개발", "로컬"],
        "펼친 폴더의 →는 첫 자식으로 간다"
    );
    press(cx, handle, "enter");
    assert_eq!(outline(cx, &view)[1], "  *▾ 서울");
    press(cx, handle, "down");
    press(cx, handle, "left");
    assert_eq!(
        outline(cx, &view)[1],
        "  *▾ 서울",
        "연결의 ←는 든 폴더로 간다"
    );
    cx.update_window(handle, |_, window, cx| {
        window.double_click(("folder-item", 2usize), cx);
    })
    .unwrap();
    assert_eq!(outline(cx, &view)[4], "*▸ 개발");
}

/// 접은 폴더 안의 열린 연결은 그대로이고, 고른 행은 폴더로 옮기며, 폴더 행에 열린 수가 보인다. 다시 펼치면 그
/// 연결의 트리 펼침이 되살아난다.
#[gpui_kit::test]
fn collapse_keeps_connection_and_selection_moves_to_folder(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    double_click(cx, handle, 1);
    wait_prompt(cx, handle);
    answer_prompt(cx, handle, &view, "pw");
    wait_connected(cx, &view);
    wait_schemas(cx, &view);
    let before = outline(cx, &view);
    assert!(before.contains(&"      public".to_owned()), "{before:?}");
    assert!(!exists(cx, handle, ("folder-open", 0usize)));

    click(cx, handle, ("folder-toggle", 0usize));

    assert_eq!(outline(cx, &view), ["*▸ 운영", "▾ 개발", "로컬"]);
    assert_eq!(
        shown(cx, handle, ("folder-open", 0usize)).as_deref(),
        Some("열림 1")
    );
    assert!(matches!(
        connection_status(cx, &view),
        ConnectionStatus::Connected { .. }
    ));
    click(cx, handle, ("folder-toggle", 0usize));
    let mut expected: Vec<String> = before.iter().map(|line| line.replace('*', "")).collect();
    expected[0] = format!("*{}", expected[0]);
    assert_eq!(outline(cx, &view), expected, "고른 행은 폴더에 남는다");
}

/// 다른 연결을 고치거나 더하거나 지워도 접은 폴더는 접힌 채다.
#[gpui_kit::test]
fn expansion_survives_edits(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    click(cx, handle, ("folder-toggle", 1usize));
    let store = cx.update(|cx| view.read(cx).store.clone());
    let mut local = profiles(cx, &view)[2].clone();
    local.name = "로컬 2".into();

    store.update(cx, |store, cx| {
        store.upsert(local, SecretChanges::password(SecretChange::Keep), cx);
        store.upsert(
            profile(4, "새 연결"),
            SecretChanges::password(SecretChange::Keep),
            cx,
        );
        store.remove(ConnectionId(1), cx);
    });
    wait_saved(cx, &view);

    assert_eq!(
        outline(cx, &view),
        ["▾ 운영", "  ▸ 서울", "▾ 개발", "로컬 2", "새 연결"]
    );
}

/// 폴더 대화상자가 뜰 때까지 기다려 그 폼을 돌려준다.
fn folder_form(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> Entity<FolderForm> {
    settle(cx, |cx| exists(cx, handle, "folder-form-save"));
    cx.update(|cx| view.read(cx).panel.read(cx).folder_form().unwrap())
}

/// 폴더 대화상자에 이름을 적고 저장을 누른다.
fn save_folder(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    form: &Entity<FolderForm>,
    name: &str,
) {
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| form.fill(name, window, cx));
    })
    .unwrap();
    click(cx, handle, "folder-form-save");
}

fn form_error(cx: &mut TestAppContext, form: &Entity<FolderForm>) -> Option<String> {
    cx.update(|cx| form.read(cx).error().map(str::to_owned))
}

/// `row`의 오른쪽 클릭 메뉴에서 `label` 항목에 마우스를 올려 하위 메뉴를 열고, 그 항목 글을 돌려준다. 메뉴는
/// 열어 둔다.
pub(super) fn open_submenu(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    row: impl Into<ElementId>,
    label: &str,
) -> Vec<String> {
    let row = row.into();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(row, cx);
    })
    .unwrap();
    hover_submenu(cx, handle, label)
}

/// 열어 둔 메뉴의 `label` 항목에 마우스를 올려 하위 메뉴를 열고, 그 항목 글을 돌려준다.
pub(super) fn hover_submenu(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    label: &str,
) -> Vec<String> {
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let at = {
            let scope = window.within("popup-menu");
            (0usize..)
                .map_while(|ix| scope.try_find(ix))
                .position(|item| item.label() == Some(label))
                .unwrap()
        };
        window.within("popup-menu").hover(at, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let scope = window.within("submenu");
        (0usize..)
            .map_while(|ix| scope.try_find(ix))
            .map(|item| item.label().unwrap_or_default().to_owned())
            .collect()
    })
    .unwrap()
}

/// 열어 둔 하위 메뉴의 `index`번째 항목을 누른다.
fn click_submenu(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.within("submenu").click(index, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// `row`의 오른쪽 클릭 메뉴에서 하위 메뉴 `label`의 `item` 항목을 누른다.
pub(super) fn pick_submenu(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    row: impl Into<ElementId>,
    label: &str,
    item: &str,
) {
    let items = open_submenu(cx, handle, row, label);
    click_named(cx, handle, &items, item);
}

/// 열어 둔 하위 메뉴의 항목 `items`에서 `item`을 누른다.
pub(super) fn click_named(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    items: &[String],
    item: &str,
) {
    let index = items.iter().position(|text| text == item);
    click_submenu(cx, handle, index.expect("하위 메뉴에 그 항목이 있다"));
}

/// 패널 머리글의 `⋯` 메뉴에서 `index`번째 항목을 누른다: 새 폴더(0), 가져오기(1).
pub(super) fn pick_more(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
    click(cx, handle, "conn-more");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(index, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 고른 폴더 안에 새 폴더를 만든다: 대화상자에 그 위치가 보이고, 저장하면 파일에 남고 새 폴더가 골라진다.
#[gpui_kit::test]
fn new_folder_is_saved_in_selected_folder(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    click(cx, handle, ("folder-toggle", 0usize));
    click(cx, handle, ("folder-item", 0usize));

    pick_more(cx, handle, 0);
    let form = folder_form(cx, handle, &view);
    assert_eq!(
        shown(cx, handle, "folder-form-place").as_deref(),
        Some("위치: 운영")
    );
    save_folder(cx, handle, &form, "부산");
    wait_saved(cx, &view);

    assert!(!exists(cx, handle, "folder-form-save"));
    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    let busan = saved.folders().iter().find(|f| f.name == "부산").unwrap();
    assert_eq!(busan.parent, Some(FolderId(10)));
    assert_eq!(
        outline(cx, &view),
        [
            "▾ 운영",
            "  ▾ 서울",
            "    서울 PG",
            "  *▾ 부산",
            "  운영 PG",
            "▾ 개발",
            "로컬"
        ],
        "접혀 있던 위 폴더를 펼친다"
    );
}

/// 아무것도 고르지 않았으면 새 폴더는 맨 위에, 폴더들 뒤에 생긴다.
#[gpui_kit::test]
fn new_folder_at_root_without_selection(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);

    pick_more(cx, handle, 0);
    let form = folder_form(cx, handle, &view);
    assert_eq!(
        shown(cx, handle, "folder-form-place").as_deref(),
        Some("위치: 맨 위")
    );
    save_folder(cx, handle, &form, "테스트");
    wait_saved(cx, &view);

    assert_eq!(
        outline(cx, &view),
        [
            "▾ 운영",
            "  ▾ 서울",
            "    서울 PG",
            "  운영 PG",
            "▾ 개발",
            "*▾ 테스트",
            "로컬"
        ]
    );
}

/// 빈 이름과 같은 곳의 같은 이름은 저장하지 않고 대화상자에 까닭을 보인다. 앞뒤 빈칸은 떼고 저장한다.
#[gpui_kit::test]
fn folder_dialog_refuses_empty_and_taken_names(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    click(cx, handle, ("folder-item", 0usize));
    pick_more(cx, handle, 0);
    let form = folder_form(cx, handle, &view);

    save_folder(cx, handle, &form, "  ");
    assert_eq!(
        form_error(cx, &form).as_deref(),
        Some("폴더 이름을 입력하세요")
    );
    assert!(exists(cx, handle, "folder-form-save"));
    save_folder(cx, handle, &form, "서울");
    assert_eq!(
        form_error(cx, &form).as_deref(),
        Some("같은 곳에 이름이 같은 폴더가 있습니다")
    );
    assert!(exists(cx, handle, "folder-form-save"));
    assert_eq!(list(cx, &view).folders().len(), 3);

    save_folder(cx, handle, &form, " 개발 ");
    wait_saved(cx, &view);

    assert!(!exists(cx, handle, "folder-form-save"));
    let names: Vec<_> = list(cx, &view)
        .folders()
        .iter()
        .map(|f| (f.name.clone(), f.parent))
        .collect();
    assert!(
        names.contains(&("개발".to_owned(), Some(FolderId(10)))),
        "다른 곳에 같은 이름은 된다: {names:?}"
    );
}

/// 편집 버튼은 고른 폴더의 이름을 바꾼다. 안의 것은 그대로다.
#[gpui_kit::test]
fn rename_folder_keeps_contents(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    click(cx, handle, ("folder-item", 1usize));

    click(cx, handle, "conn-edit");
    let form = folder_form(cx, handle, &view);
    assert_eq!(
        shown(cx, handle, "folder-form-place").as_deref(),
        Some("위치: 운영")
    );
    save_folder(cx, handle, &form, "서울 지점");
    wait_saved(cx, &view);

    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    assert_eq!(saved.folder(FolderId(11)).unwrap().name, "서울 지점");
    assert_eq!(saved.folder_of(ConnectionId(2)), Some(FolderId(11)));
    assert_eq!(outline(cx, &view)[1], "  *▾ 서울 지점");
}

/// 폴더 삭제는 안에 든 것과 그것이 갈 곳을 말하고 확인받는다. 지우면 안의 것은 위로 올라간다.
#[gpui_kit::test]
fn delete_folder_moves_contents_up(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    click(cx, handle, ("folder-item", 0usize));

    click(cx, handle, "conn-delete");
    settle(cx, |cx| exists(cx, handle, "folder-delete-confirm"));
    assert_eq!(
        shown(cx, handle, "folder-delete-question").as_deref(),
        Some("'운영' 폴더를 삭제할까요?")
    );
    assert_eq!(
        shown(cx, handle, "folder-delete-detail").as_deref(),
        Some("안의 폴더 1개와 연결 1개는 지우지 않고 '맨 위'로 옮깁니다")
    );
    click(cx, handle, "folder-delete-confirm");
    wait_saved(cx, &view);

    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    assert_eq!(saved.folder(FolderId(10)), None);
    assert_eq!(saved.folder(FolderId(11)).unwrap().parent, None);
    assert_eq!(saved.folder_of(ConnectionId(1)), None);
    assert_eq!(saved.folder_of(ConnectionId(2)), Some(FolderId(11)));
    assert_eq!(
        outline(cx, &view),
        ["▾ 서울", "  서울 PG", "▾ 개발", "운영 PG", "로컬"]
    );
}

/// 빈 폴더를 지울 때는 옮길 것이 없어 덧붙이는 글이 없다. 취소하면 그대로다.
#[gpui_kit::test]
fn delete_empty_folder_has_no_detail_and_cancel_keeps_it(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    click(cx, handle, ("folder-item", 2usize));

    click(cx, handle, "conn-delete");
    settle(cx, |cx| exists(cx, handle, "folder-delete-confirm"));
    assert!(!exists(cx, handle, "folder-delete-detail"));
    click(cx, handle, "folder-delete-cancel");
    settle(cx, |cx| !exists(cx, handle, "folder-delete-confirm"));

    assert_eq!(list(cx, &view), seeded());
}

/// 연결 메뉴의 "폴더로 옮기기"는 맨 위와 모든 폴더를 경로로 보이고, 지금 있는 곳은 고를 수 없다. 옮기면 그 폴더를
/// 펼치고 옮긴 연결을 고른다.
#[gpui_kit::test]
fn move_connection_by_menu_reveals_target(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    click(cx, handle, ("folder-toggle", 2usize));

    let items = open_submenu(cx, handle, ("conn-item", 2usize), "폴더로 옮기기");
    assert_eq!(items, ["맨 위", "운영", "운영 / 서울", "개발"]);
    click_submenu(cx, handle, 0);
    assert!(
        exists(cx, handle, "submenu"),
        "지금 있는 곳(맨 위)은 고를 수 없어 메뉴가 닫히지 않는다"
    );
    assert_eq!(list(cx, &view), seeded());
    press(cx, handle, "escape");
    open_submenu(cx, handle, ("conn-item", 2usize), "폴더로 옮기기");
    click_submenu(cx, handle, 3);
    wait_saved(cx, &view);

    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    assert_eq!(saved.folder_of(ConnectionId(3)), Some(FolderId(12)));
    assert_eq!(
        outline(cx, &view),
        [
            "▾ 운영",
            "  ▾ 서울",
            "    서울 PG",
            "  운영 PG",
            "▾ 개발",
            "  *로컬"
        ]
    );
}

/// 폴더를 옮길 곳에는 그 폴더와 그 아래 폴더가 없다. 폴더를 다른 폴더 안으로 옮기면 안의 것도 함께 간다.
#[gpui_kit::test]
fn move_folder_menu_excludes_itself_and_below(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);

    let items = open_submenu(cx, handle, ("folder-item", 0usize), "폴더로 옮기기");
    assert_eq!(items, ["맨 위", "개발"]);
    click_submenu(cx, handle, 1);
    wait_saved(cx, &view);

    assert_eq!(
        list(cx, &view).folder(FolderId(10)).unwrap().parent,
        Some(FolderId(12))
    );
    assert_eq!(
        outline(cx, &view),
        [
            "▾ 개발",
            "  *▾ 운영",
            "    ▾ 서울",
            "      서울 PG",
            "    운영 PG",
            "로컬"
        ]
    );
}

/// 폴더가 없으면 연결 메뉴에 "폴더로 옮기기"가 없다. 폴더 메뉴는 새 폴더, 이름 바꾸기, 옮기기, 삭제다.
#[gpui_kit::test]
fn menus_show_folder_items(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = open_seeded(cx);

    assert_eq!(
        super::tree_gaps::menu_texts(cx, handle, ("folder-item", 1usize)),
        ["새 폴더…", "이름 바꾸기…", "폴더로 옮기기", "삭제"]
    );
    assert_eq!(
        super::tree_gaps::menu_texts(cx, handle, ("conn-item", 2usize)),
        ["연결", "편집", "복제", "폴더로 옮기기", "삭제"]
    );
}

/// 폴더 메뉴의 "새 폴더"는 그 폴더 안에 만든다.
#[gpui_kit::test]
fn folder_menu_new_folder_goes_inside(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(("folder-item", 2usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.within("popup-menu").click(0usize, cx);
    })
    .unwrap();
    let form = folder_form(cx, handle, &view);
    assert_eq!(
        shown(cx, handle, "folder-form-place").as_deref(),
        Some("위치: 개발")
    );
    save_folder(cx, handle, &form, "스테이징");
    wait_saved(cx, &view);

    assert_eq!(outline(cx, &view)[5], "  *▾ 스테이징");
}

/// 새 연결은 고른 폴더(접혀 있으면 펼친다)나 고른 연결이 든 폴더에 생긴다.
#[gpui_kit::test]
fn new_connection_goes_to_selected_folder(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    click(cx, handle, ("folder-toggle", 1usize));
    click(cx, handle, ("folder-item", 1usize));

    let form = open_form(cx, handle, &view, "conn-new");
    fill(cx, handle, &form, &[(FormField::Name, "부산 PG")]);
    click(cx, handle, "conn-form-save");
    wait_saved(cx, &view);
    click(cx, handle, ("conn-item", 0usize));
    let form = open_form(cx, handle, &view, "conn-new");
    fill(cx, handle, &form, &[(FormField::Name, "운영 PG 2")]);
    click(cx, handle, "conn-form-save");
    wait_saved(cx, &view);

    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    let folder_of = |name: &str| {
        let id = saved
            .connections()
            .iter()
            .find(|p| p.name == name)
            .unwrap()
            .id;
        saved.folder_of(id)
    };
    assert_eq!(folder_of("부산 PG"), Some(FolderId(11)));
    assert_eq!(folder_of("운영 PG 2"), Some(FolderId(10)));
    assert_eq!(
        outline(cx, &view)
            .iter()
            .map(|line| line.replace('*', ""))
            .collect::<Vec<_>>(),
        [
            "▾ 운영",
            "  ▾ 서울",
            "    서울 PG",
            "    부산 PG",
            "  운영 PG",
            "  운영 PG 2",
            "▾ 개발",
            "로컬"
        ]
    );
}

/// 대화상자로 연결을 고쳐도 폴더는 그대로다.
#[gpui_kit::test]
fn edit_keeps_folder(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    click(cx, handle, ("conn-item", 1usize));

    let form = open_form(cx, handle, &view, "conn-edit");
    fill(cx, handle, &form, &[(FormField::Name, "서울 PG 2")]);
    click(cx, handle, "conn-form-save");
    wait_saved(cx, &view);

    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    assert_eq!(saved.connections()[1].name, "서울 PG 2");
    assert_eq!(saved.folder_of(ConnectionId(2)), Some(FolderId(11)));
}

/// 폴더를 고르면 편집·삭제는 쓸 수 있고 연결은 못 쓴다.
#[gpui_kit::test]
fn folder_buttons_follow_selection(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = open_seeded(cx);
    assert!(disabled(cx, handle, "conn-edit"));

    click(cx, handle, ("folder-item", 0usize));
    assert!(!disabled(cx, handle, "conn-edit"));
    assert!(!disabled(cx, handle, "conn-delete"));
    assert!(disabled(cx, handle, "conn-connect"));
    assert!(!disabled(cx, handle, "conn-more"));

    click(cx, handle, ("conn-item", 2usize));
    assert!(!disabled(cx, handle, "conn-connect"));
}

/// 접힌 폴더 안의 폴더로 옮기면 그 위 폴더까지 모두 펼친다.
#[gpui_kit::test]
fn move_into_nested_folder_reveals_its_parents(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    click(cx, handle, ("folder-toggle", 1usize));
    click(cx, handle, ("folder-toggle", 0usize));

    open_submenu(cx, handle, ("conn-item", 2usize), "폴더로 옮기기");
    click_submenu(cx, handle, 2);
    wait_saved(cx, &view);

    assert_eq!(
        outline(cx, &view),
        [
            "▾ 운영",
            "  ▾ 서울",
            "    서울 PG",
            "    *로컬",
            "  운영 PG",
            "▾ 개발"
        ]
    );
}

/// 연결 파일을 읽지 못했으면 폴더도 만들거나 옮길 수 없고, 파일은 그대로다.
#[gpui_kit::test]
fn folders_cannot_change_unreadable_list(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fx = Fixture::new();
    let path = fx.dir.path().join(dadb_config::CONNECTIONS_FILE);
    let newer = format!("version = {}\n", dadb_config::FORMAT_VERSION + 1);
    std::fs::write(&path, &newer).unwrap();
    let (handle, view, _) = open_with(cx, &fx, Probes::default());
    settle(cx, |cx| {
        matches!(
            super::store_state(cx, &view),
            crate::connection_store::StoreState::Unreadable { .. }
        )
    });

    assert!(disabled(cx, handle, "conn-more"));
    let store = cx.update(|cx| view.read(cx).store.clone());
    let added = store.update(cx, |store, cx| store.add_folder("운영", None, cx));
    assert_eq!(
        added,
        Err("연결 목록을 편집할 수 없습니다(파일을 읽지 못했습니다)".to_owned())
    );
    let_settle(cx);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
}

/// 연결 없이 폴더만 있으면 "저장된 연결이 없다"를 보이지 않는다(폴더 행 위에 뜨지 않게).
#[gpui_kit::test]
fn folder_only_list_is_not_empty(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fx = Fixture::new();
    let (handle, view, _) = open_with(cx, &fx, Probes::default());
    wait_ready(cx, &view);
    assert!(exists(cx, handle, "conn-empty"));

    pick_more(cx, handle, 0);
    let form = folder_form(cx, handle, &view);
    save_folder(cx, handle, &form, "운영");
    wait_saved(cx, &view);

    assert!(!exists(cx, handle, "conn-empty"));
    assert_eq!(outline(cx, &view), ["*▾ 운영"]);
}

/// 폴더를 옮길 곳에 같은 이름의 폴더가 있으면 그 항목은 까닭을 붙이고 고를 수 없다(누르면 메뉴가 닫히지 않고 아무것도
/// 바뀌지 않는다). 다른 곳으로는 옮긴다.
#[gpui_kit::test]
fn move_folder_menu_marks_taken_names(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    let store = cx.update(|cx| view.read(cx).store.clone());
    store
        .update(cx, |store, cx| {
            store.add_folder("서울", Some(FolderId(12)), cx)
        })
        .unwrap();
    wait_saved(cx, &view);
    let before = list(cx, &view);

    let items = open_submenu(cx, handle, ("folder-item", 3usize), "폴더로 옮기기");
    assert_eq!(
        items,
        [
            "맨 위",
            "운영 (같은 이름이 있습니다)",
            "운영 / 서울",
            "개발"
        ]
    );
    click_submenu(cx, handle, 1);
    assert!(exists(cx, handle, "submenu"), "고를 수 없는 항목이다");
    assert_eq!(list(cx, &view), before);
    press(cx, handle, "escape");

    open_submenu(cx, handle, ("folder-item", 3usize), "폴더로 옮기기");
    click_submenu(cx, handle, 0);
    wait_saved(cx, &view);
    let moved = list(cx, &view);
    let busan = moved
        .folders()
        .iter()
        .find(|f| f.id != FolderId(11) && f.name == "서울");
    assert_eq!(busan.map(|f| f.parent), Some(None));
}

/// 트리 노드를 고른 채 위 폴더를 접으면 선택은 그 연결을 거쳐 보이는 폴더로 간다.
#[gpui_kit::test]
fn tree_selection_moves_to_folder_when_hidden(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    double_click(cx, handle, 1);
    wait_prompt(cx, handle);
    answer_prompt(cx, handle, &view, "pw");
    wait_connected(cx, &view);
    wait_schemas(cx, &view);
    click(cx, handle, ("conn-item", 1usize));
    press(cx, handle, "down");
    assert!(
        outline(cx, &view).contains(&"      *audit".to_owned()),
        "{:?}",
        outline(cx, &view)
    );

    click(cx, handle, ("folder-toggle", 0usize));

    assert_eq!(outline(cx, &view), ["*▸ 운영", "▾ 개발", "로컬"]);
}

/// 접은 폴더 안의 열린 연결이 운영이 아니면 `열림 N`만 있고 운영 표시는 없다.
#[gpui_kit::test]
fn hidden_plain_connection_has_no_mark(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open_seeded(cx);
    double_click(cx, handle, 1);
    wait_prompt(cx, handle);
    answer_prompt(cx, handle, &view, "pw");
    wait_connected(cx, &view);

    click(cx, handle, ("folder-toggle", 0usize));

    assert_eq!(
        shown(cx, handle, ("folder-open", 0usize)).as_deref(),
        Some("열림 1")
    );
    assert!(!exists(cx, handle, ("folder-tag", 0usize)));
}

/// 저장된 연결은 닫혀 있고 그 서버의 다른 DB만 열려 있어도(#161) 접은 폴더 행에 열린 수와 운영 표시가 보인다.
#[gpui_kit::test]
fn hidden_production_database_is_marked(cx: &mut TestAppContext) {
    let mut seed = seeded();
    let mut production = profile(2, "서울 PG");
    production.tag = ConnectionTag::Production;
    seed.upsert(production, None);
    let (handle, view, _fx) = open_list(cx, &seed);
    let sales = LiveKey::on_server(ConnectionId(2), Some("sales"));
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| view.connect_saved(sales, window, cx));
    })
    .unwrap();
    wait_prompt(cx, handle);
    answer_prompt(cx, handle, &view, "pw");
    wait_connected(cx, &view);

    click(cx, handle, ("folder-toggle", 0usize));

    assert_eq!(
        shown(cx, handle, ("folder-tag", 0usize)).as_deref(),
        Some("운영")
    );
    assert_eq!(
        shown(cx, handle, ("folder-open", 0usize)).as_deref(),
        Some("열림 1")
    );
}

/// 접은 폴더 안에 열린 운영 연결이 있으면 폴더 행에 운영 표시가 붙는다(CLAUDE.md 7절). 운영이 아니면 없다.
#[gpui_kit::test]
fn hidden_production_connection_is_marked(cx: &mut TestAppContext) {
    let mut seed = seeded();
    let mut production = profile(2, "서울 PG");
    production.tag = ConnectionTag::Production;
    seed.upsert(production, None);
    let (handle, view, _fx) = open_list(cx, &seed);

    click(cx, handle, ("folder-toggle", 0usize));
    assert!(
        !exists(cx, handle, ("folder-tag", 0usize)),
        "열린 연결이 없습니다"
    );
    click(cx, handle, ("folder-toggle", 0usize));
    double_click(cx, handle, 1);
    wait_prompt(cx, handle);
    answer_prompt(cx, handle, &view, "pw");
    wait_connected(cx, &view);
    click(cx, handle, ("folder-toggle", 0usize));

    assert_eq!(
        shown(cx, handle, ("folder-tag", 0usize)).as_deref(),
        Some("운영")
    );
    assert_eq!(
        shown(cx, handle, ("folder-open", 0usize)).as_deref(),
        Some("열림 1")
    );
    click(cx, handle, ("folder-toggle", 0usize));
    assert!(
        !exists(cx, handle, ("folder-tag", 0usize)),
        "펼친 폴더에는 없다"
    );
    assert!(
        !exists(cx, handle, ("folder-tag", 1usize)),
        "연결이 보이는 폴더에도 없다"
    );
}

/// 같은 이름으로 바꾸면 바뀐 것이 없어 파일을 쓰지 않는다. 다른 곳에서 바뀐 파일이어도 저장 실패가 뜨지 않는다.
#[gpui_kit::test]
fn unchanged_rename_does_not_write(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    let path = fx.dir.path().join(dadb_config::CONNECTIONS_FILE);
    let changed = format!(
        "{}# 다른 곳에서 고침\n",
        std::fs::read_to_string(&path).unwrap()
    );
    std::fs::write(&path, &changed).unwrap();
    click(cx, handle, ("folder-item", 1usize));

    click(cx, handle, "conn-edit");
    let form = folder_form(cx, handle, &view);
    save_folder(cx, handle, &form, "서울");
    settle(cx, |cx| !exists(cx, handle, "folder-form-save"));
    let_settle(cx);

    assert!(!exists(cx, handle, "conn-store-error"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
}
