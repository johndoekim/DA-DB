//! SQL의 이름에서 정의 열기(#167): 키·메뉴·Ctrl+클릭, 별칭과 스키마 규칙, 불러오기를 기다림, 함수 고르기, 열지 못할 때의
//! 알림.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_core::{
    GroupParent, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope, RelationKind, RoutineKind,
    SchemaInfo,
};
use gpui_kit::component::input::GoToDefinition;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext,
};

use super::multi::click_tab;
use super::{
    Fixture, calls, connect_with, edit_sql, editor_focused, editor_text, exists, open_main_view,
    press, render, run_sql, set_catalog, settle, shown,
};
use crate::fake_driver::{FakeCatalog, FakeState};
use crate::main_view::MainView;
use crate::main_view::definition::{NO_NAME_TEXT, NOT_CONNECTED_TEXT};

const KEY: &str = "f4";
const NOTE: &str = "definition-note";

fn function(name: &str, arguments: &str) -> ObjectInfo {
    ObjectInfo {
        name: Some(name.into()),
        detail: ObjectDetail::Routine {
            kind: RoutineKind::Function,
            arguments: arguments.into(),
        },
    }
}

/// `search_path`는 `audit`, `public`이다. `users`는 두 스키마에 있고 `orders`는 `public`에만 있다. 함수 `total`은 셋이다
/// (`public`에 둘, `audit`에 하나).
fn definition_catalog() -> FakeCatalog {
    let mut catalog = FakeCatalog::with_schemas(&["audit", "public", "sales"]);
    catalog.search_path = ["audit", "public"]
        .map(|name| SchemaInfo { name: name.into() })
        .into();
    let table = RelationKind::Table;
    catalog.set_relations("audit", &[("users", table)]);
    catalog.set_relations("public", &[("orders", table), ("users", table)]);
    catalog.set_relations("sales", &[("My Table", table), ("orders", table)]);
    catalog
        .groups
        .insert(GroupParent::Schema, &[ObjectGroup::Functions]);
    catalog.set_objects(
        ObjectScope::Schema("public"),
        ObjectGroup::Functions,
        vec![
            function("add_one", "n integer"),
            function("total", "integer"),
            function("total", "text"),
        ],
    );
    catalog.set_objects(
        ObjectScope::Schema("audit"),
        ObjectGroup::Functions,
        vec![function("total", "date")],
    );
    catalog
}

fn opened(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, definition_catalog());
    connect_with(cx, handle, &view, &state, "pw");
    (handle, view, state, fixture)
}

/// `|`에 커서를 두고 F4를 누른다.
fn look_up(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    marked: &str,
) {
    let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
    edit_sql(cx, handle, view, &marked.replacen('|', "", 1), cursor);
    press(cx, handle, KEY);
}

fn title(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    shown(cx, handle, "object-title")
}

/// 패널에 `expected`가 열릴 때까지 기다린다.
#[track_caller]
fn wait_title(cx: &mut TestAppContext, handle: AnyWindowHandle, expected: &str) {
    settle(cx, |cx| title(cx, handle).as_deref() == Some(expected));
}

/// 정의에 관한 알림이 `expected`로 바뀔 때까지 기다린다.
#[track_caller]
fn wait_note(cx: &mut TestAppContext, handle: AnyWindowHandle, expected: &str) {
    let mut seen = None;
    for _ in 0..200 {
        seen = shown(cx, handle, NOTE);
        if seen.as_deref() == Some(expected) {
            return;
        }
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("알림이 다르다: {seen:?}, 기대: {expected}");
}

/// 트리를 펼치지 않았어도 F4로 테이블의 `열` 탭이 열린다. 포커스와 글은 그대로다.
#[gpui_kit::test]
fn f4_opens_table_under_cursor(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx);

    look_up(cx, handle, &view, "SELECT * FROM or|ders WHERE id = 1");
    wait_title(cx, handle, "테이블 public.orders");

    settle(cx, |cx| {
        render(cx, handle);
        calls(&state, "details:public.orders") == 1
    });
    assert!(editor_focused(cx, handle, &view));
    assert_eq!(editor_text(cx, &view), "SELECT * FROM orders WHERE id = 1");
}

/// 별칭, 별칭이 붙은 열, 스키마를 쓴 이름, 따옴표 이름이 맞는 테이블을 연다. 스키마가 없으면 `search_path`에서 앞의 것이다.
#[gpui_kit::test]
fn names_follow_aliases_and_search_path(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = opened(cx);
    for (marked, expected) in [
        ("SELECT 1 FROM users|", "테이블 audit.users"),
        ("SELECT o|.id FROM orders o", "테이블 public.orders"),
        ("SELECT 1 FROM public.us|ers", "테이블 public.users"),
        ("SELECT o.i|d FROM sales.orders o", "테이블 sales.orders"),
        (
            r#"SELECT 1 FROM sales."My |Table""#,
            "테이블 sales.My Table",
        ),
    ] {
        look_up(cx, handle, &view, marked);
        wait_title(cx, handle, expected);
    }
}

/// 오른쪽 단추 메뉴의 항목도 같은 일을 한다.
#[gpui_kit::test]
fn menu_action_opens_definition(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = opened(cx);
    edit_sql(cx, handle, &view, "SELECT 1 FROM orders", 16);

    super::edit::dispatch(cx, handle, &GoToDefinition);

    wait_title(cx, handle, "테이블 public.orders");
}

/// 마우스를 `at`번째 글자 위에서 움직이고, `click`이면 누른다. Ctrl(macOS는 Cmd)을 누른 채다.
fn point_with_ctrl(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    at: usize,
    click: bool,
) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let bounds = view
            .read(cx)
            .editor(cx)
            .read(cx)
            .text_bounds(&(at..at + 1), cx)
            .expect("글이 화면에 있다");
        let (position, modifiers) = (bounds.center(), Modifiers::secondary_key(cx));
        if click {
            window.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers,
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
        } else {
            window.dispatch_event(
                MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers,
                }
                .to_platform_input(),
                cx,
            );
        }
    })
    .expect("창이 열려 있다");
    cx.run_until_parked();
}

/// Ctrl을 누르고 이름을 가리킨 뒤 클릭하면 열린다. 이름이 아닌 자리에서는 아무 일도 없다.
#[gpui_kit::test]
fn ctrl_click_opens_definition(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = opened(cx);
    edit_sql(cx, handle, &view, "SELECT id FROM orders", 0);

    point_with_ctrl(cx, handle, &view, 2, false);
    point_with_ctrl(cx, handle, &view, 2, true);
    assert_eq!(title(cx, handle), None);

    point_with_ctrl(cx, handle, &view, 17, false);
    point_with_ctrl(cx, handle, &view, 17, true);
    wait_title(cx, handle, "테이블 public.orders");
}

/// 함수는 `DDL` 탭으로 연다. 같은 이름이 여럿이면 `search_path` 스키마의 것을 모두 보이고 고른 것을 연다.
#[gpui_kit::test]
fn overloaded_functions_are_picked_from_a_list(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = opened(cx);
    look_up(cx, handle, &view, "SELECT add_|one(1)");
    wait_title(cx, handle, "함수 add_one(n integer)");

    look_up(cx, handle, &view, "SELECT tot|al('x')");
    settle(cx, |cx| exists(cx, handle, "pick-open"));
    let lines = cx.update(|cx| {
        view.read(cx)
            .definition
            .picks
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade)
            .expect("목록이 떠 있다")
            .read(cx)
            .lines()
    });
    assert_eq!(
        lines,
        [
            "함수 total(date) audit",
            "함수 total(integer) public",
            "함수 total(text) public",
        ]
    );
    assert_eq!(
        shown(cx, handle, "pick-note").as_deref(),
        Some("total 함수가 3개 있습니다. 정의를 볼 함수를 고르세요")
    );

    press(cx, handle, "down");
    press(cx, handle, "down");
    press(cx, handle, "enter");
    wait_title(cx, handle, "함수 total(text)");
    assert!(!exists(cx, handle, "pick-open"));
}

/// 앞 스키마의 목록을 읽지 못하면 뒤 스키마의 같은 이름을 열지 않는다. 다시 누르면 다시 읽는다.
#[gpui_kit::test]
fn unread_schema_is_not_skipped(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx);
    let call = "relations:audit".to_owned();
    state.fail_catalog_calls.lock().unwrap().push(call.clone());

    look_up(cx, handle, &view, "SELECT 1 FROM users|");
    wait_note(
        cx,
        handle,
        "목록을 읽지 못한 스키마가 있어 users 이름을 찾지 못했습니다. 연결 트리에서 다시 시도하세요",
    );
    assert_eq!(title(cx, handle), None);
    assert_eq!(calls(&state, &call), 1);

    state.fail_catalog_calls.lock().unwrap().clear();
    press(cx, handle, KEY);
    wait_title(cx, handle, "테이블 audit.users");
}

/// 목록이 오기 전에 다른 탭으로 가면 열지 않는다. 기다리는 동안 다른 이름을 찾으면 그 이름만 연다.
#[gpui_kit::test]
fn late_lists_open_only_the_last_name_in_the_same_tab(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx);
    settle(cx, |_| calls(&state, "schemas") == 1);
    cx.run_until_parked();

    state.hold_catalog_calls.store(true, Ordering::SeqCst);
    look_up(cx, handle, &view, "SELECT 1 FROM orders|");
    look_up(cx, handle, &view, "SELECT 1 FROM users|");
    state.release_catalog_calls();
    wait_title(cx, handle, "테이블 audit.users");

    state.hold_catalog_calls.store(true, Ordering::SeqCst);
    look_up(cx, handle, &view, "SELECT 1 FROM sales.orders|");
    press(cx, handle, "ctrl-t");
    state.release_catalog_calls();
    settle(cx, |_| calls(&state, "relations:sales") == 1);
    settle(cx, |cx| cx.update(|cx| view.read(cx).definition.is_idle()));
    click_tab(cx, handle, 0);
    assert_eq!(title(cx, handle).as_deref(), Some("테이블 audit.users"));
}

/// 열 정의가 없으면 이유를 알린다.
#[gpui_kit::test]
fn reasons_are_told(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = opened(cx);
    for (marked, expected) in [
        ("SEL|ECT 1", NO_NAME_TEXT.get()),
        (
            "WITH c AS (SELECT 1) SELECT * FROM c|",
            "c 이름은 이 SQL 안에서 만든 것이라 열 정의가 없습니다",
        ),
        (
            "SELECT * FROM nothing|",
            "nothing 이름의 테이블이나 함수를 찾지 못했습니다. 방금 만들었으면 연결 트리를 새로고침하세요",
        ),
        (
            "SELECT * FROM public.nothing|",
            "public.nothing 이름의 테이블이나 함수를 찾지 못했습니다. 방금 만들었으면 연결 트리를 새로고침하세요",
        ),
        (
            "SELECT count|(*) FROM orders",
            "count 함수는 DB의 내장 함수라 열 정의가 없습니다",
        ),
    ] {
        look_up(cx, handle, &view, marked);
        wait_note(cx, handle, expected);
    }
    assert_eq!(title(cx, handle), None);
}

/// 다른 DB의 이름이면 트리에 있는 같은 이름을 열지 않는다. `USE`로 DB를 바꾼 뒤에는 DB를 쓰지 않은 이름도 다른 DB의 것이다.
#[gpui_kit::test]
fn name_in_another_database_is_not_mixed_up(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    set_catalog(&state, definition_catalog());
    *state.databases.lock().unwrap() = ["postgres", "sales"].map(String::from).to_vec();
    connect_with(cx, handle, &view, &state, "pw");
    let current = state.connect_databases.lock().unwrap()[0].clone();

    look_up(cx, handle, &view, "SELECT * FROM elsewhere.public.orders|");
    wait_note(
        cx,
        handle,
        "elsewhere 데이터베이스에 있는 이름입니다. 연결 트리에서 그 데이터베이스를 연 뒤 찾으세요",
    );
    assert_eq!(title(cx, handle), None);

    look_up(
        cx,
        handle,
        &view,
        &format!(r#"SELECT * FROM "{current}".public.orders|"#),
    );
    wait_title(cx, handle, "테이블 public.orders");

    run_sql(cx, handle, &view, "use sales");
    look_up(cx, handle, &view, "SELECT * FROM users|");
    wait_note(
        cx,
        handle,
        "sales 데이터베이스에 있는 이름입니다. 연결 트리에서 그 데이터베이스를 연 뒤 찾으세요",
    );
    assert_eq!(title(cx, handle).as_deref(), Some("테이블 public.orders"));
}

/// 연결이 없는 탭에서는 알리기만 한다.
#[gpui_kit::test]
fn tab_without_connection_is_told(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = open_main_view(cx);
    look_up(cx, handle, &view, "SELECT 1 FROM orders|");
    wait_note(cx, handle, NOT_CONNECTED_TEXT.get());
}

/// 큰 스크립트에서 이름 하나를 읽는 시간. Ctrl을 누르고 마우스를 움직일 때마다 화면 스레드에서 도는 일이다.
#[gpui_kit::test]
#[ignore = "측정용(#167): cargo test -p dadb-app --release -- --ignored name_lookup_timing --nocapture"]
fn name_lookup_timing(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = opened(cx);
    let line =
        "SELECT o.id, u.email FROM orders o JOIN users u ON u.id = o.user_id WHERE o.id = 1;\n";
    for megabytes in [1, 10] {
        let count = megabytes * 1024 * 1024 / line.len();
        let text = line.repeat(count);
        edit_sql(cx, handle, &view, &text, 0);
        let name = line.find("users").expect("줄에 이름이 있다");
        for (what, at) in [
            ("처음", count - 1),
            ("끝", count - 1),
            ("가운데", count / 2),
        ] {
            let offset = at * line.len() + name;
            let started = std::time::Instant::now();
            let site = cx.update(|cx| view.read(cx).editor(cx).read(cx).name_at(offset, cx));
            let took = started.elapsed();
            assert!(site.is_some());
            eprintln!("{megabytes} MB, {what}: {took:?}");
        }
    }
    // 문장 하나가 큰 때. 문장 전체를 다시 읽는다.
    for rows in [1_000, 100_000] {
        let text = format!(
            "INSERT INTO users (id, email) VALUES {} (0, 'end')",
            "(1, 'user@example.com'),\n".repeat(rows)
        );
        edit_sql(cx, handle, &view, &text, 0);
        for what in ["처음", "다시"] {
            let started = std::time::Instant::now();
            let site = cx.update(|cx| view.read(cx).editor(cx).read(cx).name_at(14, cx));
            let took = started.elapsed();
            assert!(site.is_some());
            eprintln!(
                "한 문장 {rows}행({} KB), {what}: {took:?}",
                text.len() / 1024
            );
        }
    }
}
