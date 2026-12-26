//! 서버에서 찾기 창의 데이터 탭(#168): 테이블 고르기, 차례로 찾기, 행 열기, 멈추기, 시간 제한, 실패와 끊김.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use dadb_core::{ColumnKey, Nullability, RelationKind};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, Window};

use super::{
    Fixture, calls, child_count, click, connect_with, disabled, editor_text, executed, exists,
    menu_named, open_main_view, press, render, set_catalog, settle, shown, toggle, tree_node,
    type_keys, wait_tree,
};
use crate::fake_driver::{FakeCatalog, FakeState};
use crate::main_view::MainView;
use crate::server_search::data::{CHOOSE_TEXT, DataSearch};

const STATUS: &str = "find-status";

/// `public`에 테이블 `orders`, `users`, `codes`(숫자 열뿐)와 뷰 `totals`, `sales`에 테이블 `orders`.
fn catalog() -> FakeCatalog {
    let mut catalog = FakeCatalog::with_schemas(&["audit", "public", "sales"]);
    catalog.set_relations(
        "public",
        &[
            ("codes", RelationKind::Table),
            ("orders", RelationKind::Table),
            ("totals", RelationKind::View),
            ("users", RelationKind::Table),
        ],
    );
    catalog.set_relations("sales", &[("orders", RelationKind::Table)]);
    let id = ("id", "int8", Nullability::NotNull, ColumnKey::Primary);
    let text = |name| (name, "text", Nullability::Nullable, ColumnKey::Plain);
    catalog.set_columns("public", "codes", &[id]);
    catalog.set_columns("public", "orders", &[id, text("memo")]);
    catalog.set_columns("public", "totals", &[id, text("name")]);
    catalog.set_columns("public", "users", &[id, text("name"), text("email")]);
    catalog.set_columns("sales", "orders", &[id, text("memo")]);
    catalog
        .value_counts
        .insert("public.users".into(), vec![3, 2, 1]);
    catalog
}

type Opened = (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture);

fn opened(cx: &mut TestAppContext) -> Opened {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, catalog());
    connect_with(cx, handle, &view, &state, "pw");
    (handle, view, state, fixture)
}

/// 연결하고 데이터 탭을 연 채로 테이블 목록을 기다린다.
fn opened_on_data(cx: &mut TestAppContext) -> Opened {
    let opened = opened(cx);
    let (handle, view) = (opened.0, &opened.1);
    press(cx, handle, "ctrl-p");
    show_data_tab(cx, handle, view);
    settle(cx, |cx| !lines(cx, view).is_empty());
    opened
}

fn show_data_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    let search = cx
        .update(|cx| view.read(cx).server_search.clone())
        .expect("찾기 창을 연 적이 있다");
    cx.update_window(handle, |_, window, cx| {
        search.update(cx, |search, cx| search.pick_data_tab(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
}

fn data(cx: &mut TestAppContext, view: &Entity<MainView>) -> Entity<DataSearch> {
    cx.update(|cx| {
        let search = view.read(cx).server_search.as_ref();
        let search = search.expect("찾기 창을 연 적이 있다");
        search.read(cx).data().clone()
    })
}

fn on_data(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    change: impl FnOnce(&mut DataSearch, &mut Window, &mut gpui_kit::Context<DataSearch>),
) {
    let data = data(cx, view);
    cx.update_window(handle, |_, window, cx| {
        data.update(cx, |data, cx| change(data, window, cx));
    })
    .unwrap();
    cx.run_until_parked();
}

/// 떠 있는 창에 `text`를 넣고 Enter를 누른다.
fn enter(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>, text: &str) {
    on_data(cx, handle, view, |data, window, cx| {
        data.type_text(text, window, cx);
    });
    press(cx, handle, "enter");
}

fn lines(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    data(cx, view).read_with(cx, |data, _| data.lines())
}

fn status(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    shown(cx, handle, STATUS).unwrap_or_default()
}

fn wait_status(cx: &mut TestAppContext, handle: AnyWindowHandle, expected: &str) {
    settle(cx, |cx| status(cx, handle).starts_with(expected));
}

/// 처음에는 서버가 이름을 찾는 스키마의 테이블을 모두 고른다. 뷰는 고르지 않는다. 고른 것만 차례로 찾고, 찾은 테이블만
/// 보인다. Enter는 맞는 행을 새 탭에 연다.
#[gpui_kit::test]
fn value_is_found_in_chosen_tables(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_on_data(cx);
    let picked = data(cx, &view).read_with(cx, DataSearch::picked_schema);
    assert_eq!(picked.as_deref(), Some("public"));
    assert_eq!(
        lines(cx, &view),
        ["[x] codes", "[x] orders", "[ ] totals", "[x] users"]
    );
    assert!(status(cx, handle).starts_with("테이블 3개에서 찾습니다"));

    enter(cx, handle, &view, " kim ");
    wait_status(cx, handle, "테이블 3개 중 1개에서 찾았습니다");

    assert_eq!(lines(cx, &view), ["users 3행 · name, email"]);
    // 숫자 열뿐인 테이블은 열만 알아보고 행을 세지 않는다.
    assert_eq!(calls(&state, "probe:public.codes"), 1);
    assert_eq!(calls(&state, "value:public.codes"), 0);
    assert_eq!(calls(&state, "value:public.orders"), 1);
    assert_eq!(calls(&state, "probe:public.totals"), 0);

    press(cx, handle, "enter");
    settle(cx, |cx| !exists(cx, handle, STATUS));
    let sql = "SELECT * FROM public.users WHERE STRPOS(LOWER(name), LOWER('kim')) > 0 \
               OR STRPOS(LOWER(email), LOWER('kim')) > 0";
    settle(cx, |_| {
        executed(&state).last().map(String::as_str) == Some(sql)
    });
    assert!(editor_text(cx, &view).starts_with(sql));
}

/// 이름으로 거르고, 보이는 것만 한꺼번에 고르거나 뺀다. 고른 것이 없으면 찾지 않는다.
#[gpui_kit::test]
fn tables_are_filtered_and_chosen(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_on_data(cx);
    on_data(cx, handle, &view, DataSearch::focus_filter);
    type_keys(cx, handle, "O");
    assert_eq!(lines(cx, &view), ["[x] codes", "[x] orders", "[ ] totals"]);

    click(cx, handle, "find-all-tables");
    assert_eq!(lines(cx, &view), ["[x] codes", "[x] orders", "[x] totals"]);
    click(cx, handle, "find-all-tables");
    on_data(cx, handle, &view, DataSearch::focus_filter);
    press(cx, handle, "backspace");
    assert_eq!(
        lines(cx, &view),
        ["[ ] codes", "[ ] orders", "[ ] totals", "[x] users"]
    );

    click(cx, handle, ("find-table", 3usize));
    assert_eq!(status(cx, handle), CHOOSE_TEXT.get());
    enter(cx, handle, &view, "kim");
    assert!(disabled(cx, handle, "find-start"));
    assert_eq!(status(cx, handle), CHOOSE_TEXT.get());
    assert_eq!(calls(&state, "probe:public.users"), 0);
}

/// 다른 스키마를 고르면 그 테이블을 새로 읽는다.
#[gpui_kit::test]
fn another_schema_lists_its_tables(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_on_data(cx);
    on_data(cx, handle, &view, |data, window, cx| {
        data.pick_schema("sales", window, cx);
    });
    settle(cx, |cx| lines(cx, &view) == ["[x] orders"]);

    enter(cx, handle, &view, "kim");
    wait_status(cx, handle, "테이블 1개에서 찾지 못했습니다: kim");
    assert_eq!(calls(&state, "value:sales.orders"), 1);

    // 테이블이 없는 스키마도 알린다.
    click(cx, handle, "find-choose");
    on_data(cx, handle, &view, |data, window, cx| {
        data.pick_schema("audit", window, cx);
    });
    wait_status(cx, handle, "이 스키마에는 테이블이 없습니다");
}

/// 테이블 메뉴로 열면 그 테이블만, 스키마 메뉴로 열면 그 스키마의 테이블을 고른다.
#[gpui_kit::test]
fn tree_menu_chooses_the_table(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = opened(cx);
    wait_tree(cx, handle, &view);
    let public = tree_node(cx, &view, &["public"]);
    toggle(cx, handle, public);
    settle(cx, |cx| child_count(cx, &view, public) == 4);
    render(cx, handle);
    let orders = tree_node(cx, &view, &["public", "orders"]);

    menu_named(cx, handle, ("tree-node", orders as usize), "데이터 찾기…");
    settle(cx, |cx| {
        lines(cx, &view) == ["[ ] codes", "[x] orders", "[ ] totals", "[ ] users"]
    });
    settle(cx, |cx| {
        data(cx, &view)
            .read_with(cx, DataSearch::picked_schema)
            .as_deref()
            == Some("public")
    });
    press(cx, handle, "escape");
    settle(cx, |cx| !exists(cx, handle, STATUS));

    menu_named(cx, handle, ("tree-node", public as usize), "데이터 찾기…");
    settle(cx, |cx| {
        lines(cx, &view) == ["[x] codes", "[x] orders", "[ ] totals", "[x] users"]
    });
}

/// 실패한 테이블은 이유를 보이고 다음으로 간다. 그 줄에서는 열 행이 없다.
#[gpui_kit::test]
fn failed_table_does_not_stop_the_search(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_on_data(cx);
    state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push("value:public.orders".to_owned());

    enter(cx, handle, &view, "kim");
    wait_status(
        cx,
        handle,
        "테이블 3개 중 1개에서 찾았습니다. 1개는 찾아보지 못했습니다",
    );

    let shown = lines(cx, &view);
    assert!(shown[0].starts_with("orders ") && shown[0].contains("permission denied"));
    assert_eq!(shown[1], "users 3행 · name, email");
    assert!(disabled(cx, handle, "find-rows"));
    press(cx, handle, "down");
    assert!(!disabled(cx, handle, "find-rows"));
}

/// 오래 걸리는 테이블은 건너뛰고 서버의 조회를 취소한다. 하나만 골랐으면 기다린다.
#[gpui_kit::test]
fn slow_table_is_skipped(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_on_data(cx);
    let slow = "value:public.orders";
    state
        .stuck_catalog_calls
        .lock()
        .unwrap()
        .push(slow.to_owned());

    enter(cx, handle, &view, "kim");
    settle(cx, |_| calls(&state, slow) == 1);
    assert_eq!(
        status(cx, handle),
        "테이블 3개 중 1개를 찾아봤습니다. 지금은 orders 차례입니다"
    );
    cx.executor().advance_clock(Duration::from_secs(31));
    wait_status(cx, handle, "테이블 3개 중 1개에서 찾았습니다");
    assert_eq!(
        lines(cx, &view),
        [
            "orders 30초 안에 끝나지 않아 건너뛰었습니다",
            "users 3행 · name, email"
        ]
    );
    assert_eq!(state.catalog_cancels.load(Ordering::SeqCst), 1);

    click(cx, handle, "find-choose");
    for ix in [0usize, 3] {
        click(cx, handle, ("find-table", ix));
    }
    press(cx, handle, "enter");
    settle(cx, |_| calls(&state, slow) == 2);
    cx.executor().advance_clock(Duration::from_secs(90));
    cx.run_until_parked();
    assert!(exists(cx, handle, "find-stop"), "하나만 골랐으면 기다린다");
}

/// 멈추면 찾은 것은 남고, 창을 닫으면 서버의 조회를 취소한다. 같은 값으로 다시 찾을 수 있다.
#[gpui_kit::test]
fn stopping_and_closing_cancel_the_search(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_on_data(cx);
    let slow = "probe:public.users";
    state
        .stuck_catalog_calls
        .lock()
        .unwrap()
        .push(slow.to_owned());
    enter(cx, handle, &view, "kim");
    settle(cx, |_| calls(&state, slow) == 1);

    click(cx, handle, "find-stop");
    settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 1);
    assert_eq!(
        status(cx, handle),
        "멈췄습니다. 테이블 3개 중 2개를 찾아봤습니다"
    );

    press(cx, handle, "enter");
    settle(cx, |_| calls(&state, slow) == 2);
    press(cx, handle, "escape");
    settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 2);

    // 다시 열면 하던 자리가 보인다.
    press(cx, handle, "ctrl-p");
    assert!(status(cx, handle).starts_with("멈췄습니다"));
}

/// 연결을 잃으면 이유를 알리고 남은 테이블을 묻지 않는다.
#[gpui_kit::test]
fn lost_connection_ends_the_search(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened_on_data(cx);
    state.lose_catalog.store(true, Ordering::SeqCst);

    enter(cx, handle, &view, "kim");
    settle(cx, |cx| exists(cx, handle, "find-start"));

    settle(cx, |cx| status(cx, handle).starts_with("찾지 못했습니다: "));
    assert_eq!(calls(&state, "probe:public.users"), 0);
}

/// 목록을 읽지 못하면 이유를 보이고 다시 읽을 수 있다.
#[gpui_kit::test]
fn failed_table_list_can_be_read_again(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx);
    state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push("relations:public".to_owned());
    press(cx, handle, "ctrl-p");
    show_data_tab(cx, handle, &view);
    wait_status(cx, handle, "테이블 목록을 불러오지 못했습니다: ");

    state.fail_catalog_calls.lock().unwrap().clear();
    click(cx, handle, "find-reload");
    settle(cx, |cx| lines(cx, &view).len() == 4);
}
