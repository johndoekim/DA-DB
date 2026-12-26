//! 행 추가(#104) 4단계: 새 행 저장. `INSERT`는 받은 행의 문장 뒤에 보내고, 넣은 행을 다시 읽어 받은 행 끝에 붙인다.
//! 가짜 드라이버는 PostgreSQL 방언(`RETURNING`)이고, `FakeState.dialect`를 정하면 그 방언(MySQL과 SQL Server는 뒤 `SELECT`)이다.

use std::sync::Arc;

use dadb_core::{SqlDialect, Value, quote_identifier};
use gpui_kit::component::table::TableSelection;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::add_row::{add_row, new_rows};
use super::edit::{
    ID, ITEMS, NAME_EN, connect_items, dispatch, edit, edit_count, items, select_cell, selection,
    type_in_editor,
};
use super::edit_save::executed_since;
use super::{
    ConnectionStatus, Fixture, click, connect_with, executed, live_cell, open_main_view, press,
    query_state, row_count, run_sql, set_catalog, settle, shown, wait_gone, wait_notice,
    wait_shown,
};
use crate::confirm_dialog::SAVE_SQL_LABEL;
use crate::fake_driver::{FakeCatalog, FakeState, FakeWrite};
use crate::fake_result::fake_columns;
use crate::main_view::MainView;
use crate::query_state::QueryState;
use crate::result_panel::{FilterByValue, SetCellEmpty};

/// `fake_items`의 열 이름을 `dialect`대로 따옴표 쳐 `, `로 잇는다(다시 읽는 열 목록).
fn column_list(dialect: SqlDialect) -> String {
    fake_columns()
        .iter()
        .map(|column| quote_identifier(&column.name, dialect))
        .collect::<Vec<_>>()
        .join(", ")
}

/// 서버가 돌려준 새 행: `id`와 `name_en`만 값이 있다.
fn server_row(id: i64, name_en: &str) -> Vec<Value> {
    (0..fake_columns().len())
        .map(|col| match col {
            ID => Value::Int(id),
            NAME_EN => Value::Text(name_en.into()),
            _ => Value::Null,
        })
        .collect()
}

/// `dialect`로 연결하고(방언은 연결할 때 정해진다) `fake_items` 다섯 행을 받는다.
fn items_in(
    cx: &mut TestAppContext,
    dialect: SqlDialect,
) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
    let (handle, view, state, fixture) = open_main_view(cx);
    let mut catalog = FakeCatalog::default();
    catalog.add_fake_items();
    set_catalog(&state, catalog);
    state.dialect.set(dialect).expect("방언을 한 번 정한다");
    let status = connect_with(cx, handle, &view, &state, "pw");
    assert!(
        matches!(status, ConnectionStatus::Connected { .. }),
        "{status:?}"
    );
    run_sql(cx, handle, &view, ITEMS);
    (handle, view, state, fixture)
}

fn push_writes(state: &FakeState, writes: impl IntoIterator<Item = FakeWrite>) {
    state.write_results.lock().unwrap().extend(writes);
}

/// 새 행을 더하고 `id` 칸에 `id`를 넣는다.
fn add_row_with_id(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    id: &str,
) {
    add_row(cx, handle, view);
    type_in_editor(cx, handle, id);
    press(cx, handle, "enter");
}

pub(super) fn shown_sql(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find_by_label(SAVE_SQL_LABEL.get())
            .and_then(|editor| editor.value().map(str::to_owned))
    })
    .unwrap()
}

fn saving(cx: &mut TestAppContext, view: &Entity<MainView>) -> bool {
    cx.update(|cx| view.read(cx).results(cx).read(cx).saving_run(cx).is_some())
}

/// 변경 줄의 [저장]을 눌러 확인 창을 띄운다.
pub(super) fn open_save(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "edit-save");
    wait_shown(cx, handle, "save-run");
}

/// 확인 창의 [저장]을 누르고 저장의 답이 올 때까지 돌린다.
fn confirm_save(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    click(cx, handle, "save-run");
    wait_gone(cx, handle, "save-run");
    settle(cx, |cx| !saving(cx, view));
}

/// 빈 글로 바꾼 칸은 `INSERT`에 `''`로 들어간다(#124).
#[gpui_kit::test]
fn empty_text_is_inserted(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = items(cx);
    add_row_with_id(cx, handle, &view, "77");
    select_cell(cx, handle, &view, 5, NAME_EN);
    dispatch(cx, handle, &SetCellEmpty);

    open_save(cx, handle);

    let sql = shown_sql(cx, handle).unwrap_or_default();
    assert!(
        sql.starts_with("INSERT INTO public.fake_items (id, name_en) VALUES (77, '') "),
        "{sql}"
    );
}

#[gpui_kit::test]
fn saved_new_row_is_read_back(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    add_row_with_id(cx, handle, &view, "77");
    push_writes(
        &state,
        [FakeWrite::Returned(vec![server_row(77, "server")])],
    );
    let insert = format!(
        "INSERT INTO public.fake_items (id) VALUES (77) RETURNING {}",
        column_list(SqlDialect::Postgres)
    );
    let before = executed(&state).len();

    open_save(cx, handle);
    assert_eq!(
        shown(cx, handle, "save-heading").as_deref(),
        Some("로컬 PG에 변경 1건을 저장합니다")
    );
    assert_eq!(shown_sql(cx, handle), Some(format!("{insert};")));
    confirm_save(cx, handle, &view);

    assert_eq!(
        executed(&state)[before..],
        ["BEGIN", insert.as_str(), "COMMIT"]
    );
    assert_eq!(wait_notice(cx, handle), "변경 1건을 저장했습니다");
    assert_eq!(edit_count(cx, &view), 0);
    assert_eq!(new_rows(cx, &view), 0);
    // 다시 읽은 행이 받은 행 끝에 붙는다. 주지 않은 칸은 서버가 정한 값이다. 상태 줄의 행 수도 는다.
    assert_eq!(row_count(cx, &view), 6);
    assert_eq!(query_state(cx, &view), QueryState::Done { rows: 6 });
    assert_eq!(live_cell(cx, &view, 5, ID).as_deref(), Some("77"));
    assert_eq!(live_cell(cx, &view, 5, NAME_EN).as_deref(), Some("server"));
    assert_eq!(live_cell(cx, &view, 5, 1).as_deref(), Some("NULL"));
}

/// 식 열(테이블 열이 아닌 열)이 든 결과: 다시 읽는 열은 테이블 열뿐이고, 다시 읽은 새 행의 식 열 칸은 NULL이다.
/// 저장 글 뒤에 알린다.
#[gpui_kit::test]
fn saved_new_row_blanks_expression_column(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connect_items(cx);
    run_sql(cx, handle, &view, "select * from fake_items calc limit 5");
    add_row_with_id(cx, handle, &view, "77");
    let calc = fake_columns().len() - 1;
    let mut back = server_row(77, "server");
    back.truncate(calc);
    push_writes(&state, [FakeWrite::Returned(vec![back])]);
    let list = fake_columns()
        .iter()
        .take(calc)
        .map(|column| quote_identifier(&column.name, SqlDialect::Postgres))
        .collect::<Vec<_>>()
        .join(", ");

    open_save(cx, handle);
    assert_eq!(
        shown_sql(cx, handle),
        Some(format!(
            "INSERT INTO public.fake_items (id) VALUES (77) RETURNING {list};"
        ))
    );
    confirm_save(cx, handle, &view);

    assert_eq!(
        wait_notice(cx, handle),
        "변경 1건을 저장했습니다. 새 행의 식 열은 NULL로 두었습니다(다시 실행하면 보입니다)"
    );
    assert_eq!(row_count(cx, &view), 6);
    assert_eq!(live_cell(cx, &view, 5, NAME_EN).as_deref(), Some("server"));
    assert_eq!(live_cell(cx, &view, 5, calc).as_deref(), Some("NULL"));
}

#[gpui_kit::test]
fn update_delete_then_insert_same_key(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    select_cell(cx, handle, &view, 2, ID);
    press(cx, handle, "delete");
    // 지울 행(id 3)의 키로 새 행을 넣는다. `DELETE` 뒤라 저장된다.
    add_row_with_id(cx, handle, &view, "3");
    push_writes(
        &state,
        [
            FakeWrite::Rows(Some(1)),
            FakeWrite::Rows(Some(1)),
            FakeWrite::Returned(vec![server_row(3, "again")]),
        ],
    );
    let before = executed(&state).len();

    open_save(cx, handle);
    confirm_save(cx, handle, &view);

    let sent = executed_since(&state, before);
    assert_eq!(
        sent[..3],
        [
            "BEGIN",
            "UPDATE public.fake_items SET name_en = 'renamed' WHERE id = 1",
            "DELETE FROM public.fake_items WHERE id = 3",
        ]
    );
    assert!(sent[3].starts_with("INSERT INTO public.fake_items (id) VALUES (3) RETURNING "));
    assert_eq!(wait_notice(cx, handle), "변경 3건을 저장했습니다");
    assert_eq!(row_count(cx, &view), 5);
    assert_eq!(live_cell(cx, &view, 4, ID).as_deref(), Some("3"));
    assert_eq!(live_cell(cx, &view, 4, NAME_EN).as_deref(), Some("again"));
}

#[gpui_kit::test]
fn saved_new_row_stays_in_filtered_view(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    select_cell(cx, handle, &view, 0, NAME_EN);
    dispatch(cx, handle, &FilterByValue);
    assert_eq!(live_cell(cx, &view, 1, ID), None);
    add_row_with_id(cx, handle, &view, "77");
    push_writes(
        &state,
        [FakeWrite::Returned(vec![server_row(77, "server")])],
    );

    open_save(cx, handle);
    confirm_save(cx, handle, &view);

    // 거르기 조건에 맞지 않아도 저장한 새 행은 보이는 행 끝에 남는다.
    assert_eq!(wait_notice(cx, handle), "변경 1건을 저장했습니다");
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("user1"));
    assert_eq!(live_cell(cx, &view, 1, ID).as_deref(), Some("77"));
    assert_eq!(new_rows(cx, &view), 0);
}

#[gpui_kit::test]
fn mysql_rereads_given_key_and_leaves_out_unread_row(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items_in(cx, SqlDialect::MySql);
    // 키를 주지 않은 새 행은 다시 읽을 길이 없다(자동 번호 열인지 모른다).
    add_row(cx, handle, &view);
    press(cx, handle, "escape");
    add_row_with_id(cx, handle, &view, "77");
    push_writes(
        &state,
        [
            FakeWrite::Rows(Some(1)),
            FakeWrite::Rows(Some(1)),
            FakeWrite::Returned(vec![server_row(77, "server")]),
        ],
    );

    open_save(cx, handle);
    let list = column_list(SqlDialect::MySql);
    assert_eq!(
        shown_sql(cx, handle),
        Some(format!(
            "INSERT INTO public.fake_items () VALUES ();\n\
             INSERT INTO public.fake_items (id) VALUES (77);\n\
             SELECT {list} FROM public.fake_items WHERE id = 77;"
        ))
    );
    confirm_save(cx, handle, &view);

    assert_eq!(
        wait_notice(cx, handle),
        "변경 2건을 저장했습니다. 새 행 1개는 다시 읽지 못해 표에 넣지 않았습니다(다시 실행하면 \
         보입니다)"
    );
    assert_eq!(row_count(cx, &view), 6);
    assert_eq!(live_cell(cx, &view, 5, ID).as_deref(), Some("77"));
    assert_eq!(new_rows(cx, &view), 0);
    // 고른 칸(둘째 새 행, 보이는 6행)은 표 밖이 되므로 푼다.
    assert_eq!(selection(cx, &view), TableSelection::None);
}

#[gpui_kit::test]
fn reread_finding_no_row_is_not_failure(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items_in(cx, SqlDialect::MySql);
    add_row_with_id(cx, handle, &view, "77");
    push_writes(
        &state,
        [FakeWrite::Rows(Some(1)), FakeWrite::Returned(Vec::new())],
    );

    open_save(cx, handle);
    confirm_save(cx, handle, &view);

    assert_eq!(
        wait_notice(cx, handle),
        "변경 1건을 저장했습니다. 새 행 1개는 다시 읽지 못해 표에 넣지 않았습니다(다시 실행하면 \
         보입니다)"
    );
    assert_eq!(row_count(cx, &view), 5);
    assert_eq!(edit_count(cx, &view), 0);
    assert_eq!(selection(cx, &view), TableSelection::None);
}

#[gpui_kit::test]
fn failed_save_keeps_new_rows(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    add_row_with_id(cx, handle, &view, "77");
    // `RETURNING`이 행을 내지 않고 영향받은 행 수만 왔다. 되돌린다.
    push_writes(&state, [FakeWrite::Rows(Some(1))]);
    let before = executed(&state).len();

    open_save(cx, handle);
    confirm_save(cx, handle, &view);

    assert_eq!(
        executed(&state)[before..].last().map(String::as_str),
        Some("ROLLBACK")
    );
    assert_eq!(edit_count(cx, &view), 1);
    assert_eq!(new_rows(cx, &view), 1);
    assert_eq!(row_count(cx, &view), 5);
    assert!(wait_notice(cx, handle).starts_with("1번째 문장"));
}
