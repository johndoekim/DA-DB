//! 서버에서 찾기 창(#168): 트리에 펼치지 않은 이름 찾기, 고른 것 열기, 다시 열기, 멈추기, 못 찾은 때.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use dadb_core::{
    ColumnKey, GroupParent, Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope,
    RelationKind, RoutineKind,
};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{
    Fixture, add_marked_connection, calls, click, connect_item, connect_with, edit_sql,
    editor_focused, editor_text, executed, exists, menu_named, open_main_view, press, set_catalog,
    settle, shown, wait_tree,
};
use crate::fake_driver::{FakeCatalog, FakeState};
use crate::main_view::MainView;
use crate::main_view::server_search::NOT_CONNECTED_TEXT;
use crate::server_search::ServerSearch;
use crate::server_search::names::{NAME_LIMIT, SEARCHING_TEXT, START_TEXT};

const KEY: &str = "ctrl-p";
const STATUS: &str = "find-status";

/// `public.users`, `sales.orders`(열 `user_id`), 뷰 `sales.user_totals`, 함수 `public.find_user`.
fn catalog() -> FakeCatalog {
    let mut catalog = FakeCatalog::with_schemas(&["public", "sales"]);
    catalog.set_relations("public", &[("users", RelationKind::Table)]);
    catalog.set_relations(
        "sales",
        &[
            ("orders", RelationKind::Table),
            ("user_totals", RelationKind::View),
        ],
    );
    catalog.set_columns(
        "sales",
        "orders",
        &[
            ("id", "int8", Nullability::NotNull, ColumnKey::Primary),
            ("user_id", "int8", Nullability::Nullable, ColumnKey::Plain),
        ],
    );
    catalog
        .groups
        .insert(GroupParent::Schema, &[ObjectGroup::Functions]);
    catalog.set_objects(
        ObjectScope::Schema("public"),
        ObjectGroup::Functions,
        vec![ObjectInfo {
            name: Some("find_user".into()),
            detail: ObjectDetail::Routine {
                kind: RoutineKind::Function,
                arguments: "n integer".into(),
            },
        }],
    );
    catalog
}

fn opened_with(
    cx: &mut TestAppContext,
    catalog: FakeCatalog,
) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, catalog);
    connect_with(cx, handle, &view, &state, "pw");
    (handle, view, state, fixture)
}

fn search_view(cx: &mut TestAppContext, view: &Entity<MainView>) -> Entity<ServerSearch> {
    cx.update(|cx| view.read(cx).server_search.clone())
        .expect("찾기 창을 연 적이 있다")
}

/// 떠 있는 창에 `text`를 넣고 Enter를 누른다.
fn enter(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>, text: &str) {
    let names = search_view(cx, view).read_with(cx, |search, _| search.names().clone());
    cx.update_window(handle, |_, window, cx| {
        names.update(cx, |names, cx| names.type_text(text, window, cx));
    })
    .unwrap();
    press(cx, handle, "enter");
}

/// 창을 열어 `text`를 찾고 줄들을 돌려준다.
fn find(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    text: &str,
) -> Vec<String> {
    press(cx, handle, KEY);
    enter(cx, handle, view, text);
    settle(cx, |cx| {
        shown(cx, handle, STATUS).is_some_and(|status| status != SEARCHING_TEXT.get())
    });
    lines(cx, view)
}

fn lines(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    let search = search_view(cx, view);
    cx.update(|cx| search.read(cx).names().read(cx).lines())
}

fn wait_title(cx: &mut TestAppContext, handle: AnyWindowHandle, expected: &str) {
    settle(cx, |cx| {
        shown(cx, handle, "object-title").as_deref() == Some(expected)
    });
}

/// 트리를 펼치지 않고 찾는다. Enter는 고른 것을 객체 패널에 열고 창을 닫는다.
#[gpui_kit::test]
fn names_are_found_without_expanding_the_tree(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_with(cx, catalog());
    edit_sql(cx, handle, &view, "select 1", 0);

    press(cx, handle, KEY);
    assert_eq!(shown(cx, handle, STATUS).as_deref(), Some(START_TEXT.get()));
    // 입력하기 전에는 서버에 묻지 않고, 열 것도 없다.
    press(cx, handle, "enter");
    assert!(exists(cx, handle, STATUS));

    enter(cx, handle, &view, " user ");
    settle(cx, |cx| {
        shown(cx, handle, STATUS).as_deref() == Some("4개를 찾았습니다")
    });

    assert_eq!(calls(&state, "names:user"), 1);
    assert_eq!(calls(&state, "relations:sales"), 0);
    assert_eq!(
        lines(cx, &view),
        [
            "뷰 user_totals sales",
            "테이블 users public",
            "열 user_id sales.orders · int8",
            "함수 find_user(n integer) public",
        ]
    );
    press(cx, handle, "enter");
    wait_title(cx, handle, "뷰 sales.user_totals");
    assert!(!exists(cx, handle, STATUS));
    assert!(editor_focused(cx, handle, &view));
}

/// 화살표로 고른다. 열은 그 테이블을 연다. 다시 열면 앞에서 찾은 것과 고른 자리가 남아 있다.
#[gpui_kit::test]
fn picked_column_opens_its_table_and_results_stay(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_with(cx, catalog());
    find(cx, handle, &view, "user");

    press(cx, handle, "down");
    press(cx, handle, "down");
    press(cx, handle, "enter");
    wait_title(cx, handle, "테이블 sales.orders");

    press(cx, handle, KEY);
    assert_eq!(lines(cx, &view).len(), 4);
    press(cx, handle, "down");
    // 마지막 줄에서 더 내려가지 않는다.
    press(cx, handle, "down");
    press(cx, handle, "enter");
    wait_title(cx, handle, "함수 find_user(n integer)");
    assert_eq!(calls(&state, "names:user"), 1);
}

/// `데이터 보기`는 새 탭에서 모든 행을 읽는다. 함수에는 데이터가 없다.
#[gpui_kit::test]
fn data_of_a_found_column_opens_in_a_tab(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_with(cx, catalog());
    find(cx, handle, &view, "user");

    click(cx, handle, ("find-row", 3usize));
    click(cx, handle, "find-data");
    assert!(exists(cx, handle, STATUS), "함수의 데이터는 열지 않는다");

    click(cx, handle, ("find-row", 2usize));
    click(cx, handle, "find-data");
    settle(cx, |cx| !exists(cx, handle, STATUS));
    settle(cx, |_| !executed(&state).is_empty());
    let sql = "SELECT * FROM sales.orders";
    assert_eq!(executed(&state), [sql]);
    assert!(editor_text(cx, &view).starts_with(sql));
}

/// 멈추기와 창 닫기는 서버의 조회를 취소한다. 그 뒤에도 같은 연결에서 다시 찾는다.
#[gpui_kit::test]
fn stopping_and_closing_cancel_the_query(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_with(cx, catalog());
    // 트리의 첫 조회가 아래 설정에 걸려 멈추지 않게 먼저 끝낸다.
    wait_tree(cx, handle, &view);
    // 취소할 때까지 끝나지 않는 조회다.
    *state.catalog_delay.lock().unwrap() = Duration::MAX;
    press(cx, handle, KEY);
    enter(cx, handle, &view, "user");
    settle(cx, |_| calls(&state, "names:user") == 1);
    assert_eq!(
        shown(cx, handle, STATUS).as_deref(),
        Some(SEARCHING_TEXT.get())
    );

    click(cx, handle, "find-stop");
    settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 1);
    assert_eq!(shown(cx, handle, STATUS).as_deref(), Some(START_TEXT.get()));

    enter(cx, handle, &view, "order");
    settle(cx, |_| calls(&state, "names:order") == 1);
    press(cx, handle, "escape");
    settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 2);

    *state.catalog_delay.lock().unwrap() = Duration::ZERO;
    assert_eq!(find(cx, handle, &view, "order"), ["테이블 orders sales"]);
}

/// 실패한 이유를 보이고, 같은 글로 다시 찾을 수 있다. 없는 이름은 없다고 알린다.
#[gpui_kit::test]
fn failure_and_no_match_are_told(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_with(cx, catalog());
    state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push("names:user".to_owned());
    assert_eq!(find(cx, handle, &view, "user"), [""; 0]);
    let status = shown(cx, handle, STATUS).unwrap_or_default();
    assert!(status.starts_with("찾지 못했습니다: "), "{status}");

    state.fail_catalog_calls.lock().unwrap().clear();
    press(cx, handle, "enter");
    settle(cx, |cx| lines(cx, &view).len() == 4);

    enter(cx, handle, &view, "zzz");
    settle(cx, |cx| {
        shown(cx, handle, STATUS).as_deref() == Some("zzz 글자가 든 이름이 없습니다")
    });
}

/// 너무 많으면 앞의 것만 보이고 알린다.
#[gpui_kit::test]
fn too_many_names_are_cut(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..=NAME_LIMIT).map(|n| format!("t{n:04}")).collect();
    let relations: Vec<(&str, RelationKind)> = names
        .iter()
        .map(|name| (name.as_str(), RelationKind::Table))
        .collect();
    let mut catalog = FakeCatalog::with_schemas(&["public"]);
    catalog.set_relations("public", &relations);
    let (handle, view, _state, _fx) = opened_with(cx, catalog);

    assert_eq!(find(cx, handle, &view, "t").len(), NAME_LIMIT);

    assert_eq!(
        shown(cx, handle, STATUS).as_deref(),
        Some("500개까지만 보입니다. 더 있으니 이름을 더 입력해 좁히세요")
    );
}

#[gpui_kit::test]
fn search_needs_a_connection(cx: &mut TestAppContext) {
    let (handle, _view, _state, _fx) = open_main_view(cx);

    press(cx, handle, KEY);

    settle(cx, |cx| {
        shown(cx, handle, "find-note").as_deref() == Some(NOT_CONNECTED_TEXT.get())
    });
    assert!(!exists(cx, handle, STATUS));
}

/// 연결 메뉴로도 연다. 어느 연결에서 찾는지와 운영 표시를 보인다.
#[gpui_kit::test]
fn connection_menu_opens_the_search(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    set_catalog(&state, catalog());
    add_marked_connection(cx, handle, &view, "운영 PG", true, false);
    connect_item(cx, handle, &view, &state, 0);

    menu_named(cx, handle, ("conn-item", 0usize), "서버에서 찾기…");

    settle(cx, |cx| exists(cx, handle, STATUS));
    assert_eq!(shown(cx, handle, "find-tag").as_deref(), Some("운영"));
    assert_eq!(
        shown(cx, handle, "find-connection").as_deref(),
        Some("운영 PG")
    );
}
