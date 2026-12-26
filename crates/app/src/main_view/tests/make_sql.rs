//! SQL 만들기(#164): 트리에서 넣는 문장의 틀, 결과 표의 `다른 형식으로 복사`. 만든 글은 실행하지 않는다.

use std::sync::atomic::Ordering;
use std::time::Instant;

use dadb_core::{ColumnKey, ColumnKind, FilterOp, Nullability, RelationKind, RowFilter};
use gpui_kit::component::table::TableSelection;
use gpui_kit::test::{ClickOptions, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, MouseButton, TestAppContext, point, px,
};

use super::edit::{ID, ITEMS, NAME_EN, connect_items, edit, items, select_cell, selection};
use super::folders::{click_named, hover_submenu, open_submenu, pick_submenu};
use super::range::shift_select;
use super::several_results::select_tab;
use super::{
    ConnectionStatus, add_marked_connection, calls, click, click_sort, clipboard, connect_item,
    connected, editor_focused, editor_text, executed, exists, expand_public, let_settle, press,
    query_state, run_all_statements, run_sql, select_shown, set_catalog, settle, shown, tree_node,
    type_sql, wait_notice, wait_shown,
};
use crate::fake_driver::FakeCatalog;
use crate::main_view::MainView;
use crate::query_state::{COPYING_TEXT, EDIT_READ_ONLY_TEXT, QueryState};
use crate::test_window::cell_id;

const EMAIL: usize = 3;
const INSERT_SQL: &str = "SQL 넣기";
const COPY_AS: &str = "다른 형식으로 복사";
const COLUMNS_CALL: &str = "columns:public.fake_items";

const INSERT_USERS: &str =
    "INSERT INTO public.users (id, email, note)\nVALUES (:id, :email, :note);";
const DELETE_USERS: &str = "DELETE FROM public.users\nWHERE id = :id;";

/// `public.users`의 트리 행.
fn users(cx: &mut TestAppContext, view: &Entity<MainView>) -> ElementId {
    ElementId::from((
        "tree-node",
        tree_node(cx, view, &["public", "users"]) as usize,
    ))
}

fn wait_text(cx: &mut TestAppContext, view: &Entity<MainView>, expected: &str) {
    settle(cx, |cx| editor_text(cx, view) == expected);
}

/// 고른 것을 그대로 두고 `at`을 오른쪽 눌러 `form`으로 복사한 뒤의 알림.
fn copy_as(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    at: impl Into<ElementId>,
    form: &str,
) -> String {
    pick_submenu(cx, handle, at, COPY_AS, form);
    wait_copied(cx, handle)
}

/// `row`행의 행 머리(셀 왼쪽의 좁은 칸)를 오른쪽 눌러 `form`으로 복사한 뒤의 알림.
fn copy_row_as(cx: &mut TestAppContext, handle: AnyWindowHandle, row: usize, form: &str) -> String {
    let at = ClickOptions::new()
        .with_button(MouseButton::Right)
        .with_offset(point(px(4.), px(10.)));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click_with_options(("row", row), at, cx);
    })
    .unwrap();
    let forms = hover_submenu(cx, handle, COPY_AS);
    click_named(cx, handle, &forms, form);
    wait_copied(cx, handle)
}

fn wait_copied(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    let mut notice = String::new();
    settle(cx, |cx| {
        notice = wait_notice(cx, handle);
        notice != COPYING_TEXT.get()
    });
    notice
}

#[track_caller]
fn assert_copied(cx: &mut TestAppContext, expected: &str) {
    assert_eq!(clipboard(cx).as_deref(), Some(expected));
}

fn select_row(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    row: usize,
) {
    select_shown(cx, handle, view, |table, cx| {
        table.set_selected_row(row, cx);
    });
}

// ---- 트리

/// 네 문장 모두 커서가 있는 문장 뒤에 들어가고, 되돌리기 한 번으로 빠지고, 실행하지 않는다.
#[gpui_kit::test]
fn templates_go_after_the_statement(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let users = users(cx, &view);
    type_sql(cx, handle, &view, "SELECT 1");
    let_settle(cx);

    assert_eq!(
        open_submenu(cx, handle, users.clone(), INSERT_SQL),
        ["SELECT", "INSERT", "UPDATE", "DELETE"]
    );
    press(cx, handle, "escape");
    press(cx, handle, "escape");
    for (item, sql) in [
        ("SELECT", "SELECT * FROM public.users LIMIT 200;"),
        ("INSERT", INSERT_USERS),
        (
            "UPDATE",
            "UPDATE public.users\nSET email = :email, note = :note\nWHERE id = :id;",
        ),
        ("DELETE", DELETE_USERS),
    ] {
        pick_submenu(cx, handle, users.clone(), INSERT_SQL, item);
        wait_text(cx, &view, &format!("SELECT 1;\n{sql}"));
        assert!(editor_focused(cx, handle, &view), "{item}");
        press(cx, handle, "ctrl-z");
        assert_eq!(editor_text(cx, &view), "SELECT 1", "{item}");
    }
    assert_eq!(executed(&state), [] as [String; 0]);
}

/// 구체화 뷰의 행은 바꿀 수 없다.
#[gpui_kit::test]
fn materialized_views_only_have_select(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = super::open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.set_relations("public", &[("daily", RelationKind::MaterializedView)]);
    set_catalog(&state, catalog);
    super::connect_with(cx, handle, &view, &state, "pw");
    super::wait_tree(cx, handle, &view);
    let public = tree_node(cx, &view, &["public"]);
    super::toggle(cx, handle, public);
    settle(cx, |cx| super::child_count(cx, &view, public) == 1);
    let daily = tree_node(cx, &view, &["public", "daily"]);

    assert_eq!(
        open_submenu(cx, handle, ("tree-node", daily as usize), INSERT_SQL),
        ["SELECT"]
    );
}

/// 열이 늦게 와도 누른 때의 탭에 누른 차례로 들어간다. 옮겨 간 탭의 글과 포커스는 그대로다. 그새 닫은 탭의 것은 버린다.
#[gpui_kit::test]
fn late_templates_go_to_the_tab_they_were_picked_in(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let users = users(cx, &view);
    state.hold_catalog_calls.store(true, Ordering::SeqCst);
    pick_submenu(cx, handle, users.clone(), INSERT_SQL, "INSERT");
    pick_submenu(cx, handle, users.clone(), INSERT_SQL, "DELETE");
    press(cx, handle, "ctrl-t");
    pick_submenu(cx, handle, users, INSERT_SQL, "UPDATE");
    press(cx, handle, "ctrl-w");
    press(cx, handle, "ctrl-t");

    state.release_catalog_calls();
    settle(cx, |cx| cx.update(|cx| view.read(cx).templates.is_empty()));

    assert_eq!(editor_text(cx, &view), "");
    super::multi::click_tab(cx, handle, 0);
    assert_eq!(
        editor_text(cx, &view),
        format!("{INSERT_USERS}\n{DELETE_USERS}")
    );
    assert!(!exists(cx, handle, "template-failed"));
}

#[gpui_kit::test]
fn failed_templates_say_why(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let users = users(cx, &view);
    let orders = tree_node(cx, &view, &["public", "orders"]);

    // `orders`는 트리를 펼친 뒤에 지워졌다.
    pick_submenu(
        cx,
        handle,
        ("tree-node", orders as usize),
        INSERT_SQL,
        "DELETE",
    );
    wait_shown(cx, handle, "template-failed");
    assert_eq!(
        shown(cx, handle, "template-failed").as_deref(),
        Some("orders의 SQL을 만들지 못했습니다: 열을 찾지 못했습니다. 트리를 새로고침하세요")
    );

    state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push("columns:public.users".to_owned());
    pick_submenu(cx, handle, users, INSERT_SQL, "INSERT");
    settle(cx, |cx| cx.update(|cx| view.read(cx).templates.is_empty()));
    assert_eq!(editor_text(cx, &view), "");
}

/// 답을 기다리는 동안 연결을 끊으면 기다림이 남지 않고 알린다.
#[gpui_kit::test]
fn disconnecting_ends_the_wait(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let users = users(cx, &view);
    state.hold_catalog_calls.store(true, Ordering::SeqCst);
    pick_submenu(cx, handle, users, INSERT_SQL, "INSERT");
    super::menu_named(cx, handle, ("conn-item", 0usize), "끊기");

    wait_shown(cx, handle, "template-failed");
    assert_eq!(
        shown(cx, handle, "template-failed").as_deref(),
        Some("users의 SQL을 만들지 못했습니다: 트리 연결이 없습니다")
    );
    assert!(cx.update(|cx| view.read(cx).templates.is_empty()));
    assert_eq!(editor_text(cx, &view), "");
}

// ---- 결과 표

/// 셀 하나면 일곱, 여러 열이면 `IN 목록`을 뺀 여섯이다.
#[gpui_kit::test]
fn forms_follow_the_selection(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);
    assert_eq!(
        open_submenu(cx, handle, cell_id(0, NAME_EN), COPY_AS),
        [
            "JSON",
            "Markdown 표",
            "IN 목록",
            "INSERT 문",
            "UPDATE 문",
            "DELETE 문",
            "SELECT 문"
        ]
    );
    press(cx, handle, "escape");
    press(cx, handle, "escape");

    shift_select(cx, handle, (0, NAME_EN), (1, EMAIL));
    assert_eq!(
        open_submenu(cx, handle, cell_id(1, NAME_EN), COPY_AS),
        [
            "JSON",
            "Markdown 표",
            "INSERT 문",
            "UPDATE 문",
            "DELETE 문",
            "SELECT 문"
        ]
    );
}

/// 고른 셀만, 보이는 행 순서로 나온다.
#[gpui_kit::test]
fn ranges_become_json_and_markdown(cx: &mut TestAppContext) {
    let (handle, _, state, _fx) = items(cx);
    // 내림차순: 5, 4, 3, 2, 1
    click_sort(cx, handle, ID);
    shift_select(cx, handle, (1, NAME_EN), (2, EMAIL));

    let at = cell_id(1, NAME_EN);
    assert_eq!(
        copy_as(cx, handle, at.clone(), "JSON"),
        "JSON으로 복사했습니다(2행)"
    );
    assert_copied(
        cx,
        "[\n{\"name_en\":\"user4\",\"email\":\"user4@example.com\"},\n\
         {\"name_en\":\"user3\",\"email\":\"user3@example.com\"}\n]",
    );
    assert_eq!(
        copy_as(cx, handle, at, "Markdown 표"),
        "Markdown 표로 복사했습니다(2행)"
    );
    assert_copied(
        cx,
        "| name_en | email |\n| --- | --- |\n| user4 | user4@example.com |\n\
         | user3 | user3@example.com |",
    );
    assert_eq!(executed(&state), [ITEMS]);
}

/// 옮긴 열은 보이는 차례로 나온다. 조건의 키도 옮긴 자리에서 찾는다.
#[gpui_kit::test]
fn moved_columns_keep_the_shown_order(cx: &mut TestAppContext) {
    let (handle, _, _, _fx) = items(cx);
    // id를 name_en 뒤로 옮긴다: name_ko, name_en, id, email, …
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.drag_to(("col-header", ID), ("col-header", NAME_EN), cx);
        window.render_frame(cx);
    })
    .unwrap();
    shift_select(cx, handle, (0, 1), (0, EMAIL));

    copy_as(cx, handle, cell_id(0, 1), "JSON");
    assert_copied(
        cx,
        "[\n{\"name_en\":\"user1\",\"id\":1,\"email\":\"user1@example.com\"}\n]",
    );
    copy_as(cx, handle, cell_id(0, 1), "UPDATE 문");
    assert_copied(
        cx,
        "UPDATE public.fake_items SET name_en = 'user1', email = 'user1@example.com' WHERE id = 1;",
    );
}

/// 열을 고르고 그 열을 오른쪽 누르면 고른 열이 그대로다. 필터에 맞는 행만 나온다.
#[gpui_kit::test]
fn columns_become_an_in_list(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    let below_four =
        RowFilter::new(ID, FilterOp::Less, "4", ColumnKind::Int).expect("맞는 조건이다");
    select_shown(cx, handle, &view, |table, cx| {
        table.delegate_mut().apply_filters(vec![below_four]);
        table.set_selected_col(ID, cx);
    });

    assert_eq!(
        copy_as(cx, handle, cell_id(1, ID), "IN 목록"),
        "IN 목록으로 복사했습니다(값 3개)"
    );
    assert_copied(cx, "(1, 2, 3)");
    assert_eq!(selection(cx, &view), TableSelection::Column(ID));
}

/// NULL은 빼고 그 수를 알린다. NULL뿐이면 클립보드를 건드리지 않는다.
#[gpui_kit::test]
fn in_lists_leave_nulls_out(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "same");
    edit(cx, handle, &view, (1, NAME_EN), "same");
    select_cell(cx, handle, &view, 2, NAME_EN);
    super::edit::dispatch(cx, handle, &crate::result_panel::SetCellNull);
    shift_select(cx, handle, (0, NAME_EN), (2, NAME_EN));

    assert_eq!(
        copy_as(cx, handle, cell_id(0, NAME_EN), "IN 목록"),
        "IN 목록으로 복사했습니다(값 1개, NULL 1개는 제외)"
    );
    assert_copied(cx, "('same')");

    select_cell(cx, handle, &view, 2, NAME_EN);
    assert_eq!(
        copy_as(cx, handle, cell_id(2, NAME_EN), "IN 목록"),
        "IN 목록으로 복사하지 못했습니다: NULL만 있습니다"
    );
    assert_copied(cx, "('same')");
}

/// `INSERT`는 고른 셀이 든 행을 모두 쓴다.
#[gpui_kit::test]
fn inserts_have_whole_rows(cx: &mut TestAppContext) {
    let (handle, _, _, _fx) = items(cx);
    shift_select(cx, handle, (0, ID), (1, ID));

    assert_eq!(
        copy_as(cx, handle, cell_id(0, ID), "INSERT 문"),
        "INSERT 문으로 복사했습니다(2행)"
    );
    let text = clipboard(cx).expect("복사했다");
    let lines: Vec<&str> = text
        .split_inclusive(");")
        .map(str::trim_start)
        .filter(|line| line.starts_with("INSERT"))
        .collect();
    assert_eq!(lines.len(), 2, "{text}");
    for (line, id) in lines.iter().zip(1..) {
        assert!(
            line.starts_with("INSERT INTO fake_items (id, name_ko, name_en, email, "),
            "{line}"
        );
        assert!(line.contains(&format!("VALUES ({id}, ")), "{line}");
        assert!(line.contains(&format!("'user{id}@example.com'")), "{line}");
    }
    assert!(text.ends_with(");"), "{text}");
}

/// 키를 트리 연결에 물어 만든다. 답은 셀 편집을 열지 않는다.
#[gpui_kit::test]
fn statements_point_at_rows_by_key(cx: &mut TestAppContext) {
    let (handle, _, state, _fx) = items(cx);
    shift_select(cx, handle, (1, NAME_EN), (2, EMAIL));
    let at = cell_id(1, NAME_EN);

    assert_eq!(
        copy_as(cx, handle, at.clone(), "UPDATE 문"),
        "UPDATE 문으로 복사했습니다(2행)"
    );
    assert_copied(
        cx,
        "UPDATE public.fake_items SET name_en = 'user2', email = 'user2@example.com' WHERE id = 2;\n\
         UPDATE public.fake_items SET name_en = 'user3', email = 'user3@example.com' WHERE id = 3;",
    );
    assert_eq!(calls(&state, COLUMNS_CALL), 1);

    assert_eq!(
        copy_as(cx, handle, at.clone(), "DELETE 문"),
        "DELETE 문으로 복사했습니다(2행)"
    );
    assert_copied(
        cx,
        "DELETE FROM public.fake_items WHERE id = 2;\nDELETE FROM public.fake_items WHERE id = 3;",
    );
    assert_eq!(
        copy_as(cx, handle, at, "SELECT 문"),
        "SELECT 문으로 복사했습니다(2행)"
    );
    assert_copied(cx, "SELECT * FROM public.fake_items\nWHERE id IN (2, 3);");
    assert_eq!(executed(&state), [ITEMS]);
}

/// 행 머리를 오른쪽 누르면 그 행을 고르고 메뉴가 열린다. `UPDATE`에는 키가 아닌 열이 모두 들어간다.
#[gpui_kit::test]
fn row_headers_pick_the_whole_row(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);

    copy_row_as(cx, handle, 2, "UPDATE 문");

    assert_eq!(selection(cx, &view), TableSelection::Row(2));
    let text = clipboard(cx).expect("복사했다");
    assert!(
        text.starts_with("UPDATE public.fake_items SET name_ko = "),
        "{text}"
    );
    assert!(text.contains(", name_en = 'user3', email = "), "{text}");
    assert!(text.contains(", note_ko = "), "{text}");
    assert!(text.ends_with(" WHERE id = 3;"), "{text}");
}

/// 저장하지 않은 변경은 보이는 값으로, 조건은 받은 키로 쓴다. 키만 골랐으면 바꿀 수 있는 열을 모두 넣는다.
#[gpui_kit::test]
fn unsaved_edits_are_used(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "it's");
    edit(cx, handle, &view, (0, ID), "77");
    let asked = calls(&state, COLUMNS_CALL);
    shift_select(cx, handle, (0, ID), (1, NAME_EN));

    copy_as(cx, handle, cell_id(0, ID), "UPDATE 문");

    let text = clipboard(cx).expect("복사했다");
    let (first, second) = text.split_once('\n').expect("두 문장이다");
    assert!(
        first.starts_with("UPDATE public.fake_items SET id = 77, name_ko = "),
        "{first}"
    );
    assert!(
        first.ends_with(", name_en = 'it''s' WHERE id = 1;"),
        "{first}"
    );
    assert!(
        second.starts_with("UPDATE public.fake_items SET name_ko = "),
        "{second}"
    );
    // 셀을 고칠 때 이미 알아 둔 키를 쓴다.
    assert_eq!(calls(&state, COLUMNS_CALL), asked);

    select_cell(cx, handle, &view, 1, ID);
    copy_as(cx, handle, cell_id(1, ID), "UPDATE 문");
    let text = clipboard(cx).expect("복사했다");
    assert!(
        text.starts_with("UPDATE public.fake_items SET name_ko = ")
            && text.ends_with(" WHERE id = 2;"),
        "{text}"
    );
}

/// 저장하지 않은 새 행만 고르면 복사할 것이 없다.
#[gpui_kit::test]
fn new_rows_are_left_out(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    super::add_row::add_row(cx, handle, &view);
    press(cx, handle, "escape");
    select_row(cx, handle, &view, 5);

    assert_eq!(
        copy_row_as(cx, handle, 5, "JSON"),
        "복사할 행이 없습니다. 저장하지 않은 새 행은 넣지 않습니다"
    );
    assert_eq!(clipboard(cx), None);
}

/// 키를 모르면 까닭을 알리고 클립보드를 건드리지 않는다.
#[gpui_kit::test]
fn unknown_keys_say_why(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connect_items(cx);
    let failed = |reason: &str| format!("DELETE 문으로 복사하지 못했습니다: {reason}");
    let copy = |cx: &mut TestAppContext| {
        select_cell(cx, handle, &view, 0, NAME_EN);
        copy_as(cx, handle, cell_id(0, NAME_EN), "DELETE 문")
    };
    let mut catalog = FakeCatalog::default();
    catalog.set_columns(
        "public",
        "fake_items",
        &[("id", "int8", Nullability::Nullable, ColumnKey::Plain)],
    );

    run_sql(cx, handle, &view, ITEMS);
    set_catalog(&state, catalog);
    assert_eq!(
        copy(cx),
        failed("테이블에 기본 키도, 열이 모두 NOT NULL인 고유 제약도 없습니다")
    );

    state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push(COLUMNS_CALL.to_owned());
    let refused = copy(cx);
    assert!(
        refused.starts_with("DELETE 문으로 복사하지 못했습니다: "),
        "{refused}"
    );

    super::menu_named(cx, handle, ("conn-item", 0usize), "끊기");
    cx.run_until_parked();
    assert_eq!(clipboard(cx), None);
}

/// 식만 있는 결과에는 키가 필요한 문장이 메뉴에 없다. 고정한 결과도 그렇다.
#[gpui_kit::test]
fn results_without_a_table_have_no_keyed_statements(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    let without_key = ["JSON", "Markdown 표", "IN 목록", "INSERT 문"];
    click(cx, handle, "pin-tab");
    select_tab(cx, handle, 0);
    select_cell(cx, handle, &view, 0, NAME_EN);
    assert_eq!(
        open_submenu(cx, handle, cell_id(0, NAME_EN), COPY_AS),
        without_key
    );
    press(cx, handle, "escape");
    press(cx, handle, "escape");

    run_sql(cx, handle, &view, "fake rows 5");
    select_cell(cx, handle, &view, 0, ID);
    assert_eq!(
        open_submenu(cx, handle, cell_id(0, ID), COPY_AS),
        without_key
    );
    press(cx, handle, "escape");
    press(cx, handle, "escape");
    // 문장이 테이블을 읽지 않으면 이름 자리만 둔다.
    copy_as(cx, handle, cell_id(0, ID), "INSERT 문");
    let text = clipboard(cx).expect("복사했다");
    assert!(text.starts_with("INSERT INTO table_name (id, "), "{text}");
}

/// 앞 문장의 결과 탭은 그 문장으로 키를 묻는다.
#[gpui_kit::test]
fn earlier_results_use_their_own_statement(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connect_items(cx);
    run_all_statements(cx, handle, &view, &format!("{ITEMS};\nfake rows 3"));
    settle(cx, |cx| {
        matches!(query_state(cx, &view), QueryState::Done { .. })
    });
    select_tab(cx, handle, 0);
    select_cell(cx, handle, &view, 3, NAME_EN);

    copy_as(cx, handle, cell_id(3, NAME_EN), "SELECT 문");

    assert_copied(cx, "SELECT * FROM public.fake_items\nWHERE id = 4;");
}

/// 답을 기다리는 동안 다시 실행하거나 다른 것을 복사하면 앞의 복사는 버린다.
#[gpui_kit::test]
fn later_actions_drop_a_waiting_copy(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    let start = |cx: &mut TestAppContext| {
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        select_cell(cx, handle, &view, 0, NAME_EN);
        pick_submenu(cx, handle, cell_id(0, NAME_EN), COPY_AS, "UPDATE 문");
        assert_eq!(wait_notice(cx, handle), COPYING_TEXT.get());
    };

    start(cx);
    select_cell(cx, handle, &view, 1, NAME_EN);
    press(cx, handle, "ctrl-c");
    state.release_catalog_calls();
    let_settle(cx);
    assert_copied(cx, "user2");
    assert_eq!(wait_notice(cx, handle), "셀을 복사했습니다");

    start(cx);
    run_sql(cx, handle, &view, ITEMS);
    state.release_catalog_calls();
    let_settle(cx);
    assert_copied(cx, "user2");
    assert_eq!(shown(cx, handle, "result-notice"), None);
}

/// 읽기 전용 연결에서도 만든다. 그 뒤에도 셀은 편집할 수 없다.
#[gpui_kit::test]
fn read_only_connections_can_make_statements(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = super::open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    set_catalog(&state, catalog);
    add_marked_connection(cx, handle, &view, "읽기", false, true);
    let status = connect_item(cx, handle, &view, &state, 0);
    assert!(
        matches!(status, ConnectionStatus::Connected { .. }),
        "{status:?}"
    );
    run_sql(cx, handle, &view, ITEMS);
    select_cell(cx, handle, &view, 0, NAME_EN);

    assert_eq!(
        copy_as(cx, handle, cell_id(0, NAME_EN), "UPDATE 문"),
        "UPDATE 문으로 복사했습니다(1행)"
    );
    assert_copied(
        cx,
        "UPDATE public.fake_items SET name_en = 'user1' WHERE id = 1;",
    );

    press(cx, handle, "f2");
    settle(cx, |cx| {
        wait_notice(cx, handle) == EDIT_READ_ONLY_TEXT.get()
    });
}

/// 10만 행 20열의 `INSERT`와 `UPDATE`를 만들어 클립보드에 넣는 시간. 화면이 멈추는 시간은 누른 뒤 한 번 그릴 때까지다.
#[gpui_kit::test]
#[ignore = "측정용(#164): cargo test -p dadb-app --release -- --ignored copy_as_timing --nocapture"]
fn copy_as_timing(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connect_items(cx);
    super::run_all(cx, &view, "select * from fake_items limit 100000");
    for form in ["INSERT 문", "INSERT 문", "UPDATE 문", "SELECT 문", "JSON"] {
        select_shown(cx, handle, &view, |table, cx| {
            table.set_selected_col(ID, cx);
        });
        let items = open_submenu(cx, handle, cell_id(0, ID), COPY_AS);
        let at = items.iter().position(|text| text == form).unwrap();
        let start = Instant::now();
        cx.update_window(handle, |_, window, cx| {
            window.within("submenu").click(at, cx);
            window.render_frame(cx);
        })
        .unwrap();
        let stopped = start.elapsed();
        wait_copied(cx, handle);
        println!(
            "{form}: 누르고 그리기 {stopped:?}, 복사할 때까지 {:?}, {} MB",
            start.elapsed(),
            clipboard(cx).unwrap_or_default().len() / 1_000_000
        );
    }
}
