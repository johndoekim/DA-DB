//! 외래 키로 연결된 행 열기(#158): 목록의 차례와 까닭, 새 탭에서 실행, 돌아가기, 열 수 없는 때의 알림.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_core::{
    ConstraintKind, ForeignTarget, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope,
    ReferencingKey,
};
use gpui_kit::component::table::TableSelection;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::edit::{ID, ITEMS, NAME_EN, edit, select_cell, selection};
use super::filter::menu_labels;
use super::multi::{click_tab, tab_connection};
use super::{
    ConnectionStatus, Fixture, add_marked_connection, click, connect_item, connect_with,
    editor_focused, editor_text, executed, exists, live_cell, open_main_view, press, query_state,
    run_sql, set_catalog, settle, shown, wait_notice,
};
use crate::fake_driver::{FakeCatalog, FakeState};
use crate::main_view::MainView;
use crate::query_state::{
    LINKED_PICK_TEXT, LINKED_PINNED_TEXT, LINKED_ROWS_LABEL, LINKED_SEARCHING_TEXT,
    NO_FOREIGN_KEY_TEXT, NOT_LINKED_COLUMN_TEXT, QueryState,
};
use crate::test_window::cell_id;

const AGE: usize = 5;
/// `fake_items calc`의 마지막 열. 식이라 출처가 없다.
const CALC: usize = 19;
const KEY: &str = "f4";
const REFERENCING_CALL: &str = "referencing:public.fake_items";

fn names(names: &[&str]) -> Box<[Box<str>]> {
    names.iter().map(|&name| name.into()).collect()
}

fn foreign_key(columns: &[&str], (schema, relation): (&str, &str), targets: &[&str]) -> ObjectInfo {
    ObjectInfo {
        name: Some("fk".into()),
        detail: ObjectDetail::Constraint {
            kind: ConstraintKind::ForeignKey(ForeignTarget {
                schema: schema.into(),
                relation: relation.into(),
                columns: names(targets),
            }),
            columns: names(columns),
        },
    }
}

/// `fake_items`의 외래 키: `age → audit.ages.age`, `name_en → public.people`(대상 열은 적지 않았고 기본 키는 `login`).
/// `public.orders.item_id`가 `fake_items.id`를 참조한다.
fn catalog() -> FakeCatalog {
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    let relation = |relation: &'static str| ObjectScope::Relation {
        schema: "public",
        relation,
    };
    catalog.set_objects(
        relation("fake_items"),
        ObjectGroup::Constraints,
        vec![
            foreign_key(&["age"], ("audit", "ages"), &["age"]),
            foreign_key(&["name_en"], ("public", "people"), &[]),
        ],
    );
    catalog.set_objects(
        relation("people"),
        ObjectGroup::Constraints,
        vec![ObjectInfo {
            name: Some("people_pk".into()),
            detail: ObjectDetail::Constraint {
                kind: ConstraintKind::PrimaryKey,
                columns: names(&["login"]),
            },
        }],
    );
    catalog.referencing.insert(
        ("public".to_owned(), "fake_items".to_owned()),
        vec![ReferencingKey {
            schema: "public".into(),
            relation: "orders".into(),
            columns: names(&["item_id"]),
            targets: names(&["id"]),
        }],
    );
    catalog
}

/// [`catalog`]에 연결해 `sql`을 실행했다. 연결된 행은 세 행씩이다.
fn opened(
    cx: &mut TestAppContext,
    sql: &str,
) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, catalog());
    state.table_rows.store(3, Ordering::SeqCst);
    let status = connect_with(cx, handle, &view, &state, "pw");
    assert!(matches!(status, ConnectionStatus::Connected { .. }));
    run_sql(cx, handle, &view, sql);
    (handle, view, state, fixture)
}

/// 떠 있는 목록의 줄. 창이 뜰 때까지 기다린다.
fn wait_lines(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> Vec<String> {
    settle(cx, |cx| exists(cx, handle, "linked-open"));
    cx.update(|cx| {
        view.read(cx)
            .linked
            .view
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade)
            .expect("목록이 떠 있다")
            .read(cx)
            .lines()
    })
}

/// 찾는 중이 아닌 알림을 기다린다.
fn wait_answer(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    let mut notice = String::new();
    settle(cx, |cx| {
        notice = wait_notice(cx, handle);
        notice != LINKED_SEARCHING_TEXT.get()
    });
    notice
}

fn last_sent(state: &FakeState) -> String {
    executed(state).pop().expect("실행한 문장이 있다")
}

fn wait_three_rows(cx: &mut TestAppContext, view: &Entity<MainView>) {
    settle(cx, |cx| {
        query_state(cx, view) == QueryState::Done { rows: 3 }
    });
}

/// 외래 키 셀에서 F4와 Enter로 가리키는 행이 새 탭에 열린다. 고른 셀의 외래 키가 맨 앞이고, 탭을 닫으면 보던 탭과 고른
/// 셀로 돌아온다.
#[gpui_kit::test]
fn f4_and_enter_open_target_and_closing_returns(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx, ITEMS);
    // 사이에 다른 탭을 두어, 닫을 때 이웃 탭이 아니라 연 탭으로 가는지 본다.
    press(cx, handle, "ctrl-t");
    click_tab(cx, handle, 0);
    select_cell(cx, handle, &view, 1, NAME_EN);

    press(cx, handle, KEY);
    assert_eq!(
        wait_lines(cx, handle, &view),
        [
            "가리키는 행 people login = 'user2'",
            &age_line(cx, &view, 1),
            "참조하는 행 orders item_id = 2",
        ]
    );
    press(cx, handle, "enter");
    wait_three_rows(cx, &view);

    assert_eq!(
        last_sent(&state),
        "SELECT * FROM public.people WHERE login = 'user2'"
    );
    assert_eq!(
        editor_text(cx, &view),
        "SELECT * FROM public.people WHERE login = 'user2';"
    );
    assert!(editor_focused(cx, handle, &view));
    assert_eq!(tab_connection(cx, &view, 2), tab_connection(cx, &view, 0));

    press(cx, handle, "ctrl-w");
    settle(cx, |cx| editor_text(cx, &view) == ITEMS);
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 5 });
    assert_eq!(selection(cx, &view), TableSelection::Cell(1, NAME_EN));
}

/// `row`행의 `age` 줄. 가짜 값이 NULL인 행이 있어 받은 값으로 만든다.
fn age_line(cx: &mut TestAppContext, view: &Entity<MainView>, row: usize) -> String {
    match live_cell(cx, view, row, AGE).expect("받은 행의 칸이다") {
        age if age == "NULL" => "가리키는 행 audit.ages (age 값이 NULL입니다)".to_owned(),
        age => format!("가리키는 행 audit.ages age = {age}"),
    }
}

/// 메뉴로도 열고, 화살표로 다른 줄을 고른다. 고른 셀이 키 열이면 참조하는 쪽이 맨 앞이다.
#[gpui_kit::test]
fn menu_opens_referencing_rows(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx, ITEMS);

    super::add_row::click_menu(cx, handle, cell_id(2, ID), LINKED_ROWS_LABEL.get());
    let lines = wait_lines(cx, handle, &view);
    assert_eq!(lines[0], "참조하는 행 orders item_id = 3");
    assert_eq!(lines.len(), 3);

    press(cx, handle, "down");
    press(cx, handle, "up");
    press(cx, handle, "enter");
    wait_three_rows(cx, &view);
    assert_eq!(
        last_sent(&state),
        "SELECT * FROM public.orders WHERE item_id = 3"
    );
}

/// 저장하지 않은 편집이 있으면 보이는 값으로 찾는다. NULL이면 열 수 없고 까닭을 보인다. 열 수 없는 줄에서는 Enter를 눌러도
/// 창이 그대로다.
#[gpui_kit::test]
fn edited_and_null_values(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx, ITEMS);
    edit(cx, handle, &view, (0, NAME_EN), "o\'neil");
    select_cell(cx, handle, &view, 0, NAME_EN);
    press(cx, handle, KEY);
    assert_eq!(
        wait_lines(cx, handle, &view)[0],
        "가리키는 행 people login = 'o\'\'neil'"
    );
    press(cx, handle, "escape");
    settle(cx, |cx| !exists(cx, handle, "linked-open"));

    super::edit::dispatch(cx, handle, &crate::result_panel::SetCellNull);
    let sent = executed(&state).len();
    press(cx, handle, KEY);
    let lines = wait_lines(cx, handle, &view);
    assert_eq!(lines[0], "가리키는 행 people (name_en 값이 NULL입니다)");
    // 열 수 있는 첫 줄을 골라 두므로 맨 위로 옮긴다.
    press(cx, handle, "up");
    press(cx, handle, "up");
    press(cx, handle, "enter");
    assert!(exists(cx, handle, "linked-open"));
    assert_eq!(executed(&state).len(), sent);
}

/// 읽기 전용 연결에서도 열린다. 읽기만 하는 일이다.
#[gpui_kit::test]
fn read_only_connection_opens_linked_rows(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    set_catalog(&state, catalog());
    state.table_rows.store(3, Ordering::SeqCst);
    add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
    connect_item(cx, handle, &view, &state, 0);
    run_sql(cx, handle, &view, ITEMS);
    select_cell(cx, handle, &view, 0, ID);

    press(cx, handle, KEY);
    wait_lines(cx, handle, &view);
    click(cx, handle, "linked-open");
    wait_three_rows(cx, &view);
    assert_eq!(
        last_sent(&state),
        "SELECT * FROM public.orders WHERE item_id = 1"
    );
}

/// 셀을 고르지 않았거나, 테이블 열이 아니거나, 고정한 결과면 묻지 않고 알린다. 메뉴에도 없다.
#[gpui_kit::test]
fn refusals_do_not_ask_the_server(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx, "select * from fake_items calc limit 5");
    super::select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_row(1, cx);
    });
    press(cx, handle, KEY);
    assert_eq!(wait_notice(cx, handle), LINKED_PICK_TEXT.get());

    select_cell(cx, handle, &view, 0, CALC);
    press(cx, handle, KEY);
    assert_eq!(wait_notice(cx, handle), NOT_LINKED_COLUMN_TEXT.get());

    let label = LINKED_ROWS_LABEL.get().to_owned();
    assert!(menu_labels(cx, handle, cell_id(0, ID)).contains(&label));
    // 고정하면 고정한 탭이 보인다.
    click(cx, handle, "pin-tab");
    settle(cx, |cx| exists(cx, handle, "unpin-tab"));
    assert!(!menu_labels(cx, handle, cell_id(0, ID)).contains(&label));
    select_cell(cx, handle, &view, 0, ID);
    press(cx, handle, KEY);
    assert_eq!(wait_notice(cx, handle), LINKED_PINNED_TEXT.get());
    assert!(
        !state
            .catalog_calls
            .lock()
            .unwrap()
            .iter()
            .any(|call| call == REFERENCING_CALL)
    );
}

/// 외래 키가 없거나 조회가 실패하면 알리고 창을 띄우지 않는다.
#[gpui_kit::test]
fn nothing_linked_or_failed_lookup_is_told(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx, ITEMS);
    let mut empty = FakeCatalog::default();
    empty.add_fake_items();
    set_catalog(&state, empty);
    select_cell(cx, handle, &view, 0, ID);
    press(cx, handle, KEY);
    assert_eq!(wait_answer(cx, handle), NO_FOREIGN_KEY_TEXT.get());

    state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push(REFERENCING_CALL.to_owned());
    press(cx, handle, KEY);
    let mut notice = String::new();
    settle(cx, |cx| {
        notice = wait_answer(cx, handle);
        notice != NO_FOREIGN_KEY_TEXT.get()
    });
    assert!(
        notice.starts_with("연결된 행을 찾지 못했습니다: "),
        "{notice}"
    );
    assert!(!exists(cx, handle, "linked-open"));
}

/// 답이 오기 전에 다른 탭으로 가면 목록 창이 하던 일을 가로막지 않는다. 알림도 남지 않는다.
#[gpui_kit::test]
fn late_answer_does_not_interrupt_another_tab(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = opened(cx, ITEMS);
    select_cell(cx, handle, &view, 0, ID);
    state.hold_catalog_calls.store(true, Ordering::SeqCst);
    press(cx, handle, KEY);
    assert_eq!(wait_notice(cx, handle), LINKED_SEARCHING_TEXT.get());
    press(cx, handle, "ctrl-t");

    state.release_catalog_calls();
    settle(cx, |cx| {
        cx.update(|cx| view.read(cx).linked.lookup.is_none())
    });
    cx.run_until_parked();

    assert!(!exists(cx, handle, "linked-open"));
    click_tab(cx, handle, 0);
    assert_eq!(shown(cx, handle, "result-notice"), None);
}
