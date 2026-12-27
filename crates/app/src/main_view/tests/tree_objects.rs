//! 트리의 객체 폴더(Task #68): 폴더를 펼치면 객체를 불러온다, 객체 이름 넣기와 복사, 이름 없는 제약, 폴더와
//! 관계 새로고침. P1 남은 일: 끊긴 뒤 다시 시도한 실패 행의 문구(24-12).

use std::sync::Arc;

use dadb_core::{
    ConstraintKind, GroupParent, IndexKey, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope,
    RelationKind, RoutineKind,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ClipboardItem, Entity, TestAppContext};

use super::tree_gaps::menu_texts;
use super::{
    Fixture, calls, catalog, child_count, click, clipboard, connect_with, edit_sql, editor_text,
    exists, has, let_settle, menu, menu_item, menu_named, open_main_view, press, render,
    set_catalog, settle, shown, toggle, tree_node, type_keys_then_names, type_sql, wait_row,
    wait_tree,
};
use crate::catalog_tree::{NodeId, Parent};
use crate::fake_driver::{FakeCatalog, FakeState};
use crate::main_view::MainView;

/// 기본 가짜 카탈로그에 폴더를 더한 것. 스키마에 함수 폴더, 테이블에 제약·인덱스 폴더가 있다. `public`에는
/// 함수 `add_one`, `users`에는 인덱스 `users_pkey`와 이름 없는 기본 키 제약이 있다.
pub(super) fn object_catalog() -> FakeCatalog {
    let mut catalog = FakeCatalog::default();
    catalog
        .groups
        .insert(GroupParent::Schema, &[ObjectGroup::Functions]);
    catalog.groups.insert(
        GroupParent::Relation(RelationKind::Table),
        &[ObjectGroup::Constraints, ObjectGroup::Indexes],
    );
    catalog.set_objects(
        ObjectScope::Schema("public"),
        ObjectGroup::Functions,
        vec![ObjectInfo {
            name: Some("add_one".into()),
            detail: ObjectDetail::Routine {
                kind: RoutineKind::Function,
                arguments: "n integer".into(),
            },
        }],
    );
    let users = ObjectScope::Relation {
        schema: "public",
        relation: "users",
    };
    catalog.set_objects(
        users,
        ObjectGroup::Indexes,
        vec![ObjectInfo {
            name: Some("users_pkey".into()),
            detail: ObjectDetail::Index {
                key: IndexKey::Primary,
                columns: Box::new(["id".into()]),
            },
        }],
    );
    catalog.set_objects(
        users,
        ObjectGroup::Constraints,
        vec![ObjectInfo {
            name: None,
            detail: ObjectDetail::Constraint {
                kind: ConstraintKind::PrimaryKey,
                columns: Box::new(["id".into()]),
            },
        }],
    );
    catalog
}

/// 폴더가 있는 카탈로그로 연결하고 `public`을 펼친 상태와 `public`의 번호.
fn with_folders(
    cx: &mut TestAppContext,
) -> (
    AnyWindowHandle,
    Entity<MainView>,
    Arc<FakeState>,
    Fixture,
    u32,
) {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, object_catalog());
    connect_with(cx, handle, &view, &state, "pw");
    wait_tree(cx, handle, &view);
    let public = tree_node(cx, &view, &["public"]);
    toggle(cx, handle, public);
    // 함수 폴더와 관계 셋
    settle(cx, |cx| child_count(cx, &view, public) == 4);
    render(cx, handle);
    (handle, view, state, fixture, public)
}

/// 노드 `parent`의 `at`번째 자식.
pub(super) fn child_at(
    cx: &mut TestAppContext,
    view: &Entity<MainView>,
    parent: u32,
    at: usize,
) -> u32 {
    let model = catalog(cx, view).unwrap();
    cx.update(|cx| model.read(cx).tree().children(Parent::Node(NodeId(parent)))[at].0)
}

/// 폴더나 관계 `id`를 펼쳐 자식 `count`개를 불러 둔다.
fn open(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    id: u32,
    count: usize,
) {
    toggle(cx, handle, id);
    settle(cx, |cx| child_count(cx, view, id) == count);
    render(cx, handle);
}

fn double_click_node(cx: &mut TestAppContext, handle: AnyWindowHandle, id: u32) {
    cx.update_window(handle, |_, window, cx| {
        window.double_click(("tree-node", id as usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn detail(cx: &mut TestAppContext, handle: AnyWindowHandle, id: u32) -> Option<String> {
    shown(cx, handle, ("tree-detail", id as usize))
}

#[gpui_kit::test]
fn folders_show_their_objects(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, public) = with_folders(cx);
    let functions = child_at(cx, &view, public, 0);
    let users = tree_node(cx, &view, &["public", "users"]);

    assert_eq!(wait_row(cx, handle, functions), "함수");
    open(cx, handle, &view, functions, 1);
    let add_one = child_at(cx, &view, functions, 0);
    assert_eq!(wait_row(cx, handle, add_one), "add_one");
    assert_eq!(detail(cx, handle, add_one).as_deref(), Some("(n integer)"));

    // 관계의 폴더는 열 뒤에 온다.
    open(cx, handle, &view, users, 5);
    let (constraints, indexes) = (child_at(cx, &view, users, 3), child_at(cx, &view, users, 4));
    assert_eq!(wait_row(cx, handle, constraints), "제약");
    assert_eq!(wait_row(cx, handle, indexes), "인덱스");
    open(cx, handle, &view, indexes, 1);
    let pkey = child_at(cx, &view, indexes, 0);
    assert_eq!(wait_row(cx, handle, pkey), "users_pkey");
    assert_eq!(detail(cx, handle, pkey).as_deref(), Some("기본 키 (id)"));
    assert_eq!(calls(&state, "objects:public:Functions"), 1);
    assert_eq!(calls(&state, "objects:public.users:Indexes"), 1);
    assert_eq!(
        calls(&state, "objects:public.users:Constraints"),
        0,
        "펼치지 않은 폴더는 불러오지 않는다"
    );
}

/// 함수는 `스키마.이름`, 인덱스는 이름만 넣는다. 폴더는 두 번 누르면 펼치거나 접는다.
#[gpui_kit::test]
fn object_names_are_inserted(cx: &mut TestAppContext) {
    let (handle, view, _, _fx, public) = with_folders(cx);
    let functions = child_at(cx, &view, public, 0);
    let users = tree_node(cx, &view, &["public", "users"]);

    double_click_node(cx, handle, functions);
    settle(cx, |cx| child_count(cx, &view, functions) == 1);
    render(cx, handle);
    let add_one = child_at(cx, &view, functions, 0);
    wait_row(cx, handle, add_one);
    double_click_node(cx, handle, add_one);
    settle(cx, |cx| editor_text(cx, &view) == "public.add_one");

    type_sql(cx, handle, &view, "");
    open(cx, handle, &view, users, 5);
    let indexes = child_at(cx, &view, users, 4);
    open(cx, handle, &view, indexes, 1);
    let pkey = child_at(cx, &view, indexes, 0);
    wait_row(cx, handle, pkey);
    click(cx, handle, ("tree-node", pkey as usize));
    press(cx, handle, "enter");
    settle(cx, |cx| editor_text(cx, &view) == "users_pkey");

    menu_item(cx, handle, ("tree-node", pkey as usize), 0);
    assert_eq!(clipboard(cx).as_deref(), Some("users_pkey"));
}

/// 이름 없는 제약은 이름 자리에 종류와 열을 보인다. 이름 넣기·복사는 아무것도 하지 않는다.
#[gpui_kit::test]
fn unnamed_constraint_has_nothing_to_insert(cx: &mut TestAppContext) {
    let (handle, view, _, _fx, _) = with_folders(cx);
    let users = tree_node(cx, &view, &["public", "users"]);
    open(cx, handle, &view, users, 5);
    let constraints = child_at(cx, &view, users, 3);
    open(cx, handle, &view, constraints, 1);
    let primary = child_at(cx, &view, constraints, 0);

    assert_eq!(wait_row(cx, handle, primary), "기본 키 (id)");
    assert!(!exists(cx, handle, ("tree-detail", primary as usize)));

    // 이름 복사는 꺼진 채로 보인다. 꺼졌는지는 눌러도 클립보드가 그대로인 것으로 본다. DDL 보기는 있다(#69).
    assert_eq!(
        menu_texts(cx, handle, ("tree-node", primary as usize)),
        ["이름 복사", "DDL 보기"]
    );
    cx.write_to_clipboard(ClipboardItem::new_string("before".to_owned()));
    double_click_node(cx, handle, primary);
    click(cx, handle, ("tree-node", primary as usize));
    press(cx, handle, "enter");
    menu_item(cx, handle, ("tree-node", primary as usize), 0);
    let_settle(cx);

    assert_eq!(editor_text(cx, &view), "");
    assert_eq!(clipboard(cx).as_deref(), Some("before"));
}

/// 폴더 새로고침은 그 폴더를, 관계·스키마 새로고침은 그 아래 펼쳐 둔 폴더도 다시 불러온다.
#[gpui_kit::test]
fn refresh_reloads_open_folders(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, public) = with_folders(cx);
    let functions = child_at(cx, &view, public, 0);
    let users = tree_node(cx, &view, &["public", "users"]);
    open(cx, handle, &view, functions, 1);
    open(cx, handle, &view, users, 5);
    let indexes = child_at(cx, &view, users, 4);
    open(cx, handle, &view, indexes, 1);

    assert_eq!(
        menu_texts(cx, handle, ("tree-node", functions as usize)),
        ["새로고침"]
    );
    // 폴더 메뉴: 새로고침
    menu_item(cx, handle, ("tree-node", functions as usize), 0);
    settle(cx, |_| calls(&state, "objects:public:Functions") == 2);

    menu_named(cx, handle, ("tree-node", users as usize), "새로고침");
    settle(cx, |_| {
        calls(&state, "columns:public.users") == 2
            && calls(&state, "objects:public.users:Indexes") == 2
    });

    // 스키마 메뉴: 이름 복사, 새로고침
    menu_named(cx, handle, ("tree-node", public as usize), "새로고침");
    settle(cx, |_| {
        calls(&state, "objects:public:Functions") == 3
            && calls(&state, "objects:public.users:Indexes") == 3
    });
    assert_eq!(calls(&state, "objects:public.users:Constraints"), 0);
    assert_eq!(
        child_at(cx, &view, public, 0),
        functions,
        "폴더는 새로고침 뒤에도 같은 노드다"
    );
}

/// 트리 연결이 끊긴 뒤 실패 행을 눌러 다시 시도해도 문구가 처음과 같다(24-12).
#[gpui_kit::test]
fn retry_after_lost_keeps_failure_text(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    set_catalog(&state, FakeCatalog::with_schemas(&["gone", "public"]));
    connect_with(cx, handle, &view, &state, "pw");
    wait_tree(cx, handle, &view);
    let gone = tree_node(cx, &view, &["gone"]);
    let failed = ("tree-failed", gone as usize + 1);

    toggle(cx, handle, gone);
    settle(cx, |cx| {
        render(cx, handle);
        exists(cx, handle, failed)
    });
    let first = shown(cx, handle, failed).unwrap();
    click(cx, handle, ("tree-failed-row", gone as usize + 1));
    render(cx, handle);

    assert!(first.contains("연결이 끊겼습니다"), "{first}");
    assert_eq!(shown(cx, handle, failed).unwrap(), first);
}

/// 자동완성이 함수 폴더를 불러와 사용자 함수를 낸다(#84). 폴더를 펼치지 않았어도 식 자리에서 친 글자로 불러오고,
/// 넣으면 이름 뒤에 여는 괄호가 붙는다.
#[gpui_kit::test]
fn completion_offers_user_functions_from_folder(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    set_catalog(&state, object_catalog());
    connect_with(cx, handle, &view, &state, "pw");
    wait_tree(cx, handle, &view);
    edit_sql(cx, handle, &view, "SELECT ", 7);

    type_keys_then_names(cx, handle, &state, "add_");

    settle(cx, |cx| has(&menu(cx, &view), "add_one"));
    assert_eq!(calls(&state, "objects:public:Functions"), 1);
    press(cx, handle, "enter");
    assert_eq!(editor_text(cx, &view), "SELECT add_one(");
}
