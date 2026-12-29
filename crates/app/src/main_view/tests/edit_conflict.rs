//! 저장하려는 칸을 받은 뒤 다른 곳에서 바꿨을 때(#121). 저장은 쓰기 전에 지금 값을 읽어 견주고, 다르면 아무것도 쓰지 않고
//! 묻는다.

use dadb_core::Value;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::confirm_keys::assert_keys_keep_dialog;
use super::edit::{
    ID, ITEMS, NAME_EN, cell_edited, connect_items, edit, edit_count, items, row_deleted,
    select_cell,
};
use super::edit_save::{confirm_save, open_save};
use super::{
    button_label, click, executed, exists, live_cell, press, row_count, run_sql, settle, shown,
    wait_gone, wait_notice, wait_shown,
};
use crate::fake_driver::FakeState;
use crate::main_view::MainView;
use crate::result_panel::ResultPanel;

const READ_FIRST: &str = "SELECT name_en FROM public.fake_items WHERE id = 1 FOR NO KEY UPDATE";
const UPDATE_FIRST: &str = "UPDATE public.fake_items SET name_en = 'renamed' WHERE id = 1";
const UPDATE_SECOND: &str = "UPDATE public.fake_items SET name_en = 'second' WHERE id = 2";

/// 다른 세션이 `id`의 `name_en`을 바꿨다.
fn change_name(state: &FakeState, id: i64, value: &str) {
    state
        .changed_items
        .lock()
        .unwrap()
        .insert((id, "name_en".into()), Value::Text(value.into()));
}

/// 변경을 저장하고 묻는 창이 뜰 때까지 돌린다.
fn save_into_conflict(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    open_save(cx, handle);
    confirm_save(cx, handle, view);
    wait_shown(cx, handle, "conflict-take");
}

/// 묻는 창의 첫 칸: 열 이름, 받은 값, 지금 값, 내 값.
fn values(cx: &mut TestAppContext, handle: AnyWindowHandle) -> [String; 4] {
    [
        "conflict-column",
        "conflict-received",
        "conflict-current",
        "conflict-mine",
    ]
    .map(|id| shown(cx, handle, (id, 0_usize)).unwrap())
}

/// 묻는 창의 단추를 누른다.
fn choose(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) {
    click(cx, handle, id);
    wait_gone(cx, handle, id);
}

/// `before`번째 뒤에 실행한 문장들.
fn executed_since(state: &FakeState, before: usize) -> Vec<String> {
    executed(state).split_off(before)
}

/// 바뀐 칸이 있으면 쓰지 않고 묻는다. 키로는 고르지 못하고, Esc는 변경을 그대로 둔다.
#[gpui_kit::test]
fn changed_cell_asks_and_writes_nothing(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    change_name(&state, 1, "남이 고침");
    let before = executed(&state).len();

    save_into_conflict(cx, handle, &view);

    assert_eq!(
        executed_since(&state, before),
        ["BEGIN", READ_FIRST, "ROLLBACK"]
    );
    assert_eq!(
        shown(cx, handle, ("conflict-key", 0_usize)).as_deref(),
        Some("id = 1")
    );
    assert_eq!(
        values(cx, handle),
        ["name_en", "user1", "남이 고침", "renamed"]
    );
    assert!(!exists(cx, handle, "conflict-tag"));
    assert!(!exists(cx, handle, "conflict-missing"));
    assert!(!exists(cx, handle, "conflict-saved-before"));
    assert_keys_keep_dialog(
        cx,
        handle,
        &["conflict-cancel", "conflict-take", "conflict-overwrite"],
    );

    press(cx, handle, "escape");
    wait_gone(cx, handle, "conflict-take");
    assert_eq!(edit_count(cx, &view), 1);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("renamed"));
    assert!(cell_edited(cx, &view, 0, NAME_EN));
}

/// `지금 값으로`는 그 칸의 내 변경만 버린다. 다른 행의 변경은 남아 이어서 저장된다.
#[gpui_kit::test]
fn take_shows_current_value_and_keeps_other_edits(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    edit(cx, handle, &view, (1, NAME_EN), "second");
    change_name(&state, 1, "남이 고침");
    save_into_conflict(cx, handle, &view);

    choose(cx, handle, "conflict-take");

    assert_eq!(
        wait_notice(cx, handle),
        "저장하지 않은 변경이 1건 남았습니다"
    );
    assert_eq!(
        live_cell(cx, &view, 0, NAME_EN).as_deref(),
        Some("남이 고침")
    );
    assert!(!cell_edited(cx, &view, 0, NAME_EN));
    assert!(cell_edited(cx, &view, 1, NAME_EN));

    let before = executed(&state).len();
    open_save(cx, handle);
    confirm_save(cx, handle, &view);
    let sent = executed_since(&state, before);
    assert_eq!(sent.last().map(String::as_str), Some("COMMIT"));
    assert!(sent.iter().any(|sql| sql == UPDATE_SECOND), "{sent:?}");
    assert!(!sent.iter().any(|sql| sql == UPDATE_FIRST), "{sent:?}");
}

/// `덮어쓰기`는 확인 창 없이 바로 저장한다. 그사이 또 바뀌었으면 다시 묻는다.
#[gpui_kit::test]
fn overwrite_saves_unless_changed_again(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    change_name(&state, 1, "남이 고침");
    save_into_conflict(cx, handle, &view);

    change_name(&state, 1, "또 고침");
    let before = executed(&state).len();
    click(cx, handle, "conflict-overwrite");
    settle(cx, |_| executed(&state).len() >= before + 3);
    wait_shown(cx, handle, "conflict-take");
    assert_eq!(
        executed_since(&state, before),
        ["BEGIN", READ_FIRST, "ROLLBACK"]
    );
    // 받은 값은 앞 창에서 본 지금 값이다.
    assert_eq!(
        values(cx, handle),
        ["name_en", "남이 고침", "또 고침", "renamed"]
    );

    let before = executed(&state).len();
    choose(cx, handle, "conflict-overwrite");
    settle(cx, |_| executed(&state).len() >= before + 4);
    assert_eq!(
        executed_since(&state, before),
        ["BEGIN", READ_FIRST, UPDATE_FIRST, "COMMIT"]
    );
    assert_eq!(wait_notice(cx, handle), "변경 1건을 저장했습니다");
    assert_eq!(edit_count(cx, &view), 0);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("renamed"));
}

/// 열린 트랜잭션에서도 묻는다. 저장점까지만 되돌리고, `덮어쓰기`는 같은 트랜잭션에서 저장한다.
#[gpui_kit::test]
fn asks_inside_open_transaction(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connect_items(cx);
    click(cx, handle, "commit-mode");
    settle(cx, |cx| {
        button_label(cx, handle, "commit-mode").as_deref() == Some("수동 커밋")
    });
    run_sql(cx, handle, &view, ITEMS);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    change_name(&state, 1, "남이 고침");
    let before = executed(&state).len();

    save_into_conflict(cx, handle, &view);

    assert_eq!(
        executed_since(&state, before)[..3],
        [
            "SAVEPOINT dadb_edit",
            READ_FIRST,
            "ROLLBACK TO SAVEPOINT dadb_edit"
        ]
    );
    let status = shown(cx, handle, "conn-status").unwrap_or_default();
    assert!(status.ends_with(" · 트랜잭션 안"), "{status}");

    let before = executed(&state).len();
    choose(cx, handle, "conflict-overwrite");
    settle(cx, |_| executed(&state).len() >= before + 4);
    assert_eq!(
        executed_since(&state, before),
        [
            "SAVEPOINT dadb_edit",
            READ_FIRST,
            UPDATE_FIRST,
            "RELEASE SAVEPOINT dadb_edit"
        ]
    );
}

/// 지울 행은 다른 칸이 바뀌어도 묻는다. `지금 값으로`는 지울 표시를 풀고 지금 값을 보인다.
#[gpui_kit::test]
fn deleted_row_with_changed_cell_asks(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    select_cell(cx, handle, &view, 2, ID);
    press(cx, handle, "delete");
    settle(cx, |cx| row_deleted(cx, &view, 2));
    change_name(&state, 3, "남이 고침");
    save_into_conflict(cx, handle, &view);
    assert_eq!(
        values(cx, handle),
        ["name_en", "user3", "남이 고침", "행 지우기"]
    );

    choose(cx, handle, "conflict-take");

    assert!(!row_deleted(cx, &view, 2));
    assert_eq!(edit_count(cx, &view), 0);
    assert_eq!(row_count(cx, &view), 5);
    assert_eq!(
        live_cell(cx, &view, 2, NAME_EN).as_deref(),
        Some("남이 고침")
    );
}

/// 찾지 못한 행뿐이면 덮어쓸 곳이 없다. 그 행의 변경만 버릴 수 있다.
#[gpui_kit::test]
fn missing_row_offers_only_to_drop_edits(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    state.gone_items.lock().unwrap().insert(1);
    save_into_conflict(cx, handle, &view);
    assert!(exists(cx, handle, ("conflict-gone", 0_usize)));
    assert!(exists(cx, handle, "conflict-missing"));
    assert!(!exists(cx, handle, "conflict-overwrite"));

    choose(cx, handle, "conflict-take");

    assert_eq!(
        wait_notice(cx, handle),
        "찾지 못한 행 1개의 변경은 버렸습니다. 저장할 변경이 없습니다"
    );
    assert_eq!(edit_count(cx, &view), 0);
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("user1"));
}

/// 앞서 여기서 저장한 칸이 다르게 나오면 DB가 다르게 적었을 수 있다고 알린다.
#[gpui_kit::test]
fn cell_saved_here_before_is_noted(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    open_save(cx, handle);
    confirm_save(cx, handle, &view);
    assert_eq!(edit_count(cx, &view), 0);
    change_name(&state, 1, "renamed   ");

    edit(cx, handle, &view, (0, NAME_EN), "again");
    save_into_conflict(cx, handle, &view);

    assert!(exists(cx, handle, "conflict-saved-before"));
}

/// 창이 떠 있는 사이 편집을 버렸으면(연결 끊기, 다시 실행) 창의 단추가 결과를 고치지 않는다.
#[gpui_kit::test]
fn stale_choice_changes_nothing(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");
    change_name(&state, 1, "남이 고침");
    save_into_conflict(cx, handle, &view);
    cx.update(|cx| {
        let results = view.read(cx).results(cx).clone();
        results.update(cx, ResultPanel::discard_edits);
    });
    let before = executed(&state).len();

    choose(cx, handle, "conflict-overwrite");
    cx.run_until_parked();

    assert_eq!(executed_since(&state, before), Vec::<String>::new());
    assert_eq!(live_cell(cx, &view, 0, NAME_EN).as_deref(), Some("user1"));
}

/// 저장 확인 창은 견준다는 것을 알린다.
#[gpui_kit::test]
fn save_confirm_tells_about_comparison(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = items(cx);
    edit(cx, handle, &view, (0, NAME_EN), "renamed");

    open_save(cx, handle);

    assert!(exists(cx, handle, "save-compares"));
    assert!(!exists(cx, handle, "save-unseen"));
}
