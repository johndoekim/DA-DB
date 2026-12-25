//! 값 패널(#66): F7로 열고 닫는다. 결과 표에서 고른 셀의 값을 자르지 않고, JSON은 정리해서, 바이트는 16진으로
//! 보인다. NULL과 빈 문자열을 가르고, 큰 값은 앞부분만 보이며 알린다. Shift+F7은 고른 행을 열 목록으로 보이는
//! 레코드 보기(`행` 탭)다.

use dadb_core::{VIEW_LIMITS, Value, hex_dump, pretty_json};
use gpui_kit::component::table::{TableSelection, TableState};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, Focusable as _, KeyUpEvent, Keystroke,
    PlatformInput, TestAppContext,
};

use super::{
    Fixture, click, click_sort, connected, exists, press, render, run_all_statements, run_sql,
    select_shown, settle, shown,
};
use crate::fake_result::fake_chunk;
use crate::main_view::MainView;
use crate::result_panel::CELL_TEXT_MAX_CHARS;
use crate::test_window::without_screen_reader;
use crate::value_panel::ValuePanel;

/// 가짜 결과 열(`fake rows`)의 번호.
const ID: usize = 0;
const EMAIL: usize = 3;
const PAYLOAD: usize = 13;
const AVATAR: usize = 14;
const MEMO: usize = 15;
const NOTE: usize = 19;

/// `fake rows`의 `row`행 `col`열 값.
fn fake_cell(row: usize, col: usize) -> Value {
    fake_chunk(row, 1)
        .row(0)
        .and_then(|values| values.get(col).cloned())
        .expect("가짜 결과에 있는 칸이다")
}

fn text_of(value: Value) -> String {
    match value {
        Value::Text(text) | Value::Json(text) => text.into(),
        other => panic!("글자 값이 아니다: {other:?}"),
    }
}

/// 값 패널 에디터의 글. 패널이 없거나 글을 보이지 않으면(안내, NULL, 빈 값) `None`.
fn panel_text(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<String> {
    cx.update(|cx| view.read(cx).results(cx).read(cx).value_panel_text(cx))
}

/// 보이는 표의 셀을 고르고, 패널이 값을 만들 때까지 돌린다.
fn pick(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    row: usize,
    col: usize,
) {
    select_shown(cx, handle, view, |table, cx| {
        table.set_selected_cell(row, col, cx);
    });
    cx.run_until_parked();
}

/// 연결해 `sql`을 실행하고 F7로 값 패널을 연다.
fn opened(sql: &str, cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
    let (handle, view, _state, fixture) = connected(cx);
    run_sql(cx, handle, &view, sql);
    press(cx, handle, "f7");
    (handle, view, fixture)
}

#[gpui_kit::test]
fn f7_opens_and_closes_value_panel(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    assert!(!exists(cx, handle, "value-panel"));

    press(cx, handle, "f7");
    assert!(exists(cx, handle, "value-panel"));
    assert_eq!(
        shown(cx, handle, "value-hint").as_deref(),
        Some("셀을 선택하면 값이 보입니다")
    );

    press(cx, handle, "f7");
    assert!(!exists(cx, handle, "value-panel"));
}

#[gpui_kit::test]
fn selected_cell_shows_full_value(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    let memo = text_of(fake_cell(1, MEMO));
    // 표 셀에는 앞 200자까지만 만든다.
    assert!(memo.chars().count() > CELL_TEXT_MAX_CHARS && memo.contains('\n'));

    pick(cx, handle, &view, 1, MEMO);

    assert_eq!(panel_text(cx, &view).as_deref(), Some(memo.as_str()));
    assert_eq!(
        shown(cx, handle, "value-header"),
        Some(format!("memo · text · {}자", memo.chars().count()))
    );
}

#[gpui_kit::test]
fn opening_panel_shows_already_selected_cell(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    pick(cx, handle, &view, 0, EMAIL);

    press(cx, handle, "f7");
    cx.run_until_parked();

    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1@example.com"));
}

#[gpui_kit::test]
fn json_cell_is_pretty_and_raw_on_request(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    let raw = text_of(fake_cell(0, PAYLOAD));
    let pretty = pretty_json(&raw).expect("가짜 JSON은 정리된다");
    assert_ne!(raw, pretty);

    pick(cx, handle, &view, 0, PAYLOAD);
    assert_eq!(panel_text(cx, &view), Some(pretty.clone()));

    click(cx, handle, "value-raw");
    cx.run_until_parked();
    assert_eq!(panel_text(cx, &view), Some(raw.clone()));

    // 고른 형식은 다음 셀에도 이어진다.
    pick(cx, handle, &view, 1, PAYLOAD);
    assert_eq!(panel_text(cx, &view), Some(text_of(fake_cell(1, PAYLOAD))));

    click(cx, handle, "value-pretty");
    cx.run_until_parked();
    assert_eq!(
        panel_text(cx, &view),
        pretty_json(&text_of(fake_cell(1, PAYLOAD)))
    );
}

#[gpui_kit::test]
fn null_and_empty_are_told_apart(cx: &mut TestAppContext) {
    // `fake tricky` 2행의 amount는 NULL이다.
    let (handle, view, _fx) = opened("fake tricky", cx);
    pick(cx, handle, &view, 1, 2);
    assert_eq!(shown(cx, handle, "value-null").as_deref(), Some("NULL"));
    assert!(!exists(cx, handle, "value-empty"));
    assert_eq!(panel_text(cx, &view), None);

    // `fake rows` 1행의 note_ko는 빈 글자다.
    run_sql(cx, handle, &view, "fake rows 3");
    assert_eq!(fake_cell(0, NOTE), Value::Text("".into()));
    pick(cx, handle, &view, 0, NOTE);
    assert_eq!(
        shown(cx, handle, "value-empty").as_deref(),
        Some("빈 문자열(길이 0)")
    );
    assert!(!exists(cx, handle, "value-null"));
}

#[gpui_kit::test]
fn bytes_cell_shows_hex(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    let Value::Bytes(bytes) = fake_cell(2, AVATAR) else {
        panic!("avatar는 바이트열이다");
    };

    pick(cx, handle, &view, 2, AVATAR);

    assert_eq!(panel_text(cx, &view), Some(hex_dump(&bytes)));
    assert_eq!(
        shown(cx, handle, "value-header"),
        Some(format!("avatar · bytea · {}바이트", bytes.len()))
    );
}

#[gpui_kit::test]
fn large_value_is_cut_and_told(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake big", cx);

    // 1 MiB가 넘는 한 줄 글자: 1 MiB까지 받고, 줄이 길어 그 줄의 앞부분만 넣는다.
    pick(cx, handle, &view, 0, 0);
    let text = panel_text(cx, &view).expect("앞부분을 보인다");
    assert_eq!(text.len(), VIEW_LIMITS.line_bytes);
    assert!(
        shown(cx, handle, "value-truncated")
            .is_some_and(|notice| notice.starts_with("줄이 길어 그 줄의 앞 128 KiB까지만"))
    );

    // 한도 안의 JSON은 자르지 않고 정리한다.
    pick(cx, handle, &view, 0, 1);
    let json = panel_text(cx, &view).expect("정리한 글을 보인다");
    assert!(json.starts_with("[\n  {\n    \"id\": 1,"));
    assert!(!exists(cx, handle, "value-truncated"));

    pick(cx, handle, &view, 0, 2);
    let hex = panel_text(cx, &view).expect("앞부분을 보인다");
    assert_eq!(hex.lines().count(), VIEW_LIMITS.bytes / 16);
    assert!(exists(cx, handle, "value-truncated"));

    // 작은 값으로 옮기면 알림이 사라진다.
    pick(cx, handle, &view, 0, 3);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("small"));
    assert!(!exists(cx, handle, "value-truncated"));
}

/// 측정용: 큰 값을 패널에 열고 다음 프레임을 그릴 때까지의 시간. 헤드리스라 글자 모양 만들기(DirectWrite)와
/// 그리기(GPU)는 빠지고, 값 글자 만들기(정리, 16진), 에디터에 넣기, 줄 나누기와 레이아웃만 든다.
/// `cargo test -p dadb-app --release -- --ignored big_value_open_time --nocapture`
#[gpui_kit::test]
#[ignore = "측정용: 큰 값 열기 시간(release로 돌린다)"]
fn big_value_open_time(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake big", cx);
    for (col, name) in [
        (0, "한 줄 글자 1 MiB"),
        (1, "한 줄 JSON 1 MiB(정리)"),
        (2, "바이트 64 KiB(16진)"),
        (3, "짧은 글자"),
    ] {
        // 매번 다른 셀을 먼저 골라 둔다.
        let other = if col == 3 { 2 } else { 3 };
        let mut times: Vec<std::time::Duration> = (0..5)
            .map(|_| {
                pick(cx, handle, &view, 0, other);
                let started = std::time::Instant::now();
                pick(cx, handle, &view, 0, col);
                shown(cx, handle, "value-header");
                started.elapsed()
            })
            .collect();
        times.sort();
        println!("{name}: 가운데 {:?}, 가장 긴 {:?}", times[2], times[4]);
    }
}

#[gpui_kit::test]
fn sorted_table_shows_visible_cell(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 10", cx);
    // 내림차순
    click_sort(cx, handle, ID);

    pick(cx, handle, &view, 0, ID);

    assert_eq!(panel_text(cx, &view).as_deref(), Some("10"));
}

#[gpui_kit::test]
fn new_run_clears_value_panel(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    pick(cx, handle, &view, 0, EMAIL);
    assert!(panel_text(cx, &view).is_some());

    run_sql(cx, handle, &view, "fake rows 3");

    assert_eq!(panel_text(cx, &view), None);
    assert_eq!(
        shown(cx, handle, "value-hint").as_deref(),
        Some("셀을 선택하면 값이 보입니다")
    );
}

/// 앞 셀의 값이 늦게 만들어져도 뒤에 고른 셀의 값이 남는다.
#[gpui_kit::test]
fn stale_value_is_dropped(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    let panel = cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .value_panel()
            .expect("열었다")
            .clone()
    });
    panel.update(cx, |panel, _| panel.hold_jobs());

    pick(cx, handle, &view, 0, MEMO);
    pick(cx, handle, &view, 0, EMAIL);
    // 뒤 작업을 먼저, 앞 작업을 나중에 끝낸다.
    panel.update(cx, |panel, _| panel.release_job(1));
    cx.run_until_parked();
    panel.update(cx, |panel, _| panel.release_job(0));
    cx.run_until_parked();

    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1@example.com"));
}

#[gpui_kit::test]
fn typing_in_value_panel_changes_nothing(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    pick(cx, handle, &view, 0, EMAIL);
    let editor = cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .value_panel()
            .expect("열었다")
            .read(cx)
            .editor()
            .expect("값을 보인다")
            .clone()
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        editor.read(cx).focus_handle(cx).focus(window, cx);
        window.input("xyz", cx);
        window.press("backspace", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx, |_| true);

    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1@example.com"));
}

/// 레코드 보기에서 보이는 `col`번째 줄의 값.
fn record_value(cx: &mut TestAppContext, handle: AnyWindowHandle, col: usize) -> Option<String> {
    shown(cx, handle, ("record-value", col))
}

/// 보이는 결과 탭 표의 선택.
fn selection(cx: &mut TestAppContext, view: &Entity<MainView>) -> TableSelection {
    cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .shown_table()
            .read(cx)
            .selection()
    })
}

#[gpui_kit::test]
fn shift_f7_opens_record_view(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    pick(cx, handle, &view, 1, EMAIL);

    press(cx, handle, "shift-f7");

    assert!(exists(cx, handle, "record-view"));
    assert_eq!(
        shown(cx, handle, "record-header").as_deref(),
        Some("2번째 행")
    );
    assert_eq!(
        shown(cx, handle, ("record-name", ID)).as_deref(),
        Some("id")
    );
    assert_eq!(record_value(cx, handle, ID).as_deref(), Some("2"));
    assert_eq!(
        record_value(cx, handle, EMAIL).as_deref(),
        Some("user2@example.com")
    );

    // F7은 값 탭으로 바꾼다. Shift+F7은 행 탭으로 돌아가고, 한 번 더 누르면 닫는다.
    press(cx, handle, "f7");
    cx.run_until_parked();
    assert!(!exists(cx, handle, "record-view"));
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user2@example.com"));
    press(cx, handle, "shift-f7");
    assert!(exists(cx, handle, "record-view"));
    press(cx, handle, "shift-f7");
    assert!(!exists(cx, handle, "value-panel"));
}

#[gpui_kit::test]
fn record_view_follows_selected_row(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    press(cx, handle, "shift-f7");
    assert_eq!(
        shown(cx, handle, "record-hint").as_deref(),
        Some("셀이나 행을 선택하면 그 행이 보입니다")
    );

    pick(cx, handle, &view, 2, ID);
    assert_eq!(record_value(cx, handle, ID).as_deref(), Some("3"));

    // 행 머리를 눌러 행을 골라도 따른다.
    select_shown(cx, handle, &view, |table, cx| table.set_selected_row(0, cx));
    assert_eq!(record_value(cx, handle, ID).as_deref(), Some("1"));
}

#[gpui_kit::test]
fn next_and_previous_row_move_selection(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    pick(cx, handle, &view, 0, EMAIL);
    press(cx, handle, "shift-f7");

    click(cx, handle, "record-next");
    cx.run_until_parked();
    assert_eq!(selection(cx, &view), TableSelection::Cell(1, EMAIL));
    assert_eq!(record_value(cx, handle, ID).as_deref(), Some("2"));

    press(cx, handle, "alt-down");
    assert_eq!(selection(cx, &view), TableSelection::Cell(2, EMAIL));
    assert_eq!(record_value(cx, handle, ID).as_deref(), Some("3"));
    // 마지막 행에서는 그대로다.
    press(cx, handle, "alt-down");
    assert_eq!(selection(cx, &view), TableSelection::Cell(2, EMAIL));

    press(cx, handle, "alt-up");
    assert_eq!(selection(cx, &view), TableSelection::Cell(1, EMAIL));
    click(cx, handle, "record-previous");
    cx.run_until_parked();
    click(cx, handle, "record-previous");
    cx.run_until_parked();
    assert_eq!(selection(cx, &view), TableSelection::Cell(0, EMAIL));
    assert_eq!(record_value(cx, handle, ID).as_deref(), Some("1"));
}

#[gpui_kit::test]
fn clicking_record_row_shows_value(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    pick(cx, handle, &view, 0, ID);
    press(cx, handle, "shift-f7");

    click(cx, handle, ("record-row", EMAIL));
    cx.run_until_parked();

    assert_eq!(selection(cx, &view), TableSelection::Cell(0, EMAIL));
    assert!(!exists(cx, handle, "record-view"));
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1@example.com"));
}

#[gpui_kit::test]
fn record_view_with_moved_columns(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    pick(cx, handle, &view, 0, ID);
    press(cx, handle, "shift-f7");

    select_shown(cx, handle, &view, |table, cx| {
        table.delegate_mut().reorder_column(EMAIL, 0);
        table.refresh(cx);
        cx.notify();
    });

    assert_eq!(
        shown(cx, handle, ("record-name", 0usize)).as_deref(),
        Some("email")
    );
    assert_eq!(
        shown(cx, handle, ("record-name", 1usize)).as_deref(),
        Some("id")
    );
    assert_eq!(
        record_value(cx, handle, 0).as_deref(),
        Some("user1@example.com")
    );
}

#[gpui_kit::test]
fn close_button_closes_panel(cx: &mut TestAppContext) {
    let (handle, _view, _fx) = opened("fake rows 3", cx);

    click(cx, handle, "value-panel-close");
    cx.run_until_parked();
    assert!(!exists(cx, handle, "value-panel"));

    press(cx, handle, "f7");
    assert!(exists(cx, handle, "value-panel"));
}

/// 결과 탭을 바꾸면 그 탭에서 고른 셀을 보인다.
#[gpui_kit::test]
fn switching_result_tab_shows_its_selection(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    run_all_statements(cx, handle, &view, "fake rows 3; fake rows 5");
    press(cx, handle, "f7");
    pick(cx, handle, &view, 1, ID);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("2"));

    let click_tab = |cx: &mut TestAppContext, ix: usize| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("result-tabs").click(ix, cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    click_tab(cx, 0);
    assert_eq!(panel_text(cx, &view), None);
    assert!(exists(cx, handle, "value-hint"));
    pick(cx, handle, &view, 2, ID);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("3"));

    click_tab(cx, 1);
    assert_eq!(panel_text(cx, &view).as_deref(), Some("2"));
}

/// 실제 앱처럼, 창이 그려 달라고 했을 때만 프레임을 그린다(`frames`번). 다른 도우미(`shown`, `exists`, `press`)는
/// 그려 달라고 하지 않았어도 그리거나, `render_frame`으로 다시 쓰기를 무시하고 모두 새로 그린다.
/// GPUI는 키 이벤트를 보내기 전에 그릴 일이 있으면 그린다. 그래서 아무것에도 묶이지 않은 키를 뗀다.
pub(super) fn requested_frames(cx: &mut TestAppContext, handle: AnyWindowHandle, frames: usize) {
    for _ in 0..frames {
        cx.update_window(handle, |_, window, cx| {
            assert!(
                !window.is_a11y_active(),
                "스크린 리더가 붙으면 지난 프레임을 다시 쓰지 않는다. 창을 열기 전에 \
                 without_screen_reader를 부른다"
            );
            let keystroke = Keystroke::parse("f12").expect("키 이름이다");
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}

/// 마지막에 그린 화면에서 `id`의 글. 새로 그리지 않는다.
pub(super) fn last_drawn(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    cx.update_window(handle, |_, window, _| {
        window
            .try_find(id)
            .and_then(|element| element.value().map(str::to_owned))
    })
    .unwrap()
}

/// 표에서 키보드로 선택을 옮기면(표만 바뀐다) 다음 프레임들에 레코드 보기가 그 행을 그린다. 패널은 캐시해
/// 그리므로, 결과 패널이 그리는 동안 패널에 알리면 그 알림이 프레임을 부르지 않아 앞 행이 남았다(#66 최종 검토).
#[gpui_kit::test]
fn record_view_redraws_after_keyboard_move(cx: &mut TestAppContext) {
    without_screen_reader(cx);
    let (handle, view, _state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 3");
    pick(cx, handle, &view, 0, EMAIL);
    press(cx, handle, "shift-f7");
    assert_eq!(
        shown(cx, handle, "record-header").as_deref(),
        Some("1번째 행")
    );

    let table = cx.update(|cx| view.read(cx).results(cx).read(cx).shown_table().clone());
    cx.update(|cx| table.update(cx, |table, cx| table.set_selected_cell(1, EMAIL, cx)));
    requested_frames(cx, handle, 3);

    assert_eq!(
        last_drawn(cx, handle, "record-header").as_deref(),
        Some("2번째 행")
    );
    assert_eq!(
        last_drawn(cx, handle, ("record-value", EMAIL)).as_deref(),
        Some("user2@example.com")
    );
}

/// 값 탭에서 NULL을 보이다가 선택이 풀리면(표만 바뀐다) 다음 프레임들에 안내를 그린다.
#[gpui_kit::test]
fn value_tab_redraws_after_selection_cleared(cx: &mut TestAppContext) {
    without_screen_reader(cx);
    let (handle, view, _fx) = opened("fake tricky", cx);
    pick(cx, handle, &view, 1, 2);
    assert_eq!(shown(cx, handle, "value-null").as_deref(), Some("NULL"));

    let table = cx.update(|cx| view.read(cx).results(cx).read(cx).shown_table().clone());
    cx.update(|cx| table.update(cx, TableState::clear_selection));
    requested_frames(cx, handle, 3);

    assert_eq!(last_drawn(cx, handle, "value-null"), None);
    assert_eq!(
        last_drawn(cx, handle, "value-hint").as_deref(),
        Some("셀을 선택하면 값이 보입니다")
    );
}

fn value_panel(cx: &mut TestAppContext, view: &Entity<MainView>) -> Entity<ValuePanel> {
    cx.update(|cx| {
        view.read(cx)
            .results(cx)
            .read(cx)
            .value_panel()
            .expect("열었다")
            .clone()
    })
}

/// 보일 글자가 있을 때만 에디터를 둔다. 빈 값을 고르거나, 패널을 닫거나, SQL 탭을 옮기면 에디터(큰 값의 글자
/// 모양 메모리)를 버린다(#66 최종 검토).
#[gpui_kit::test]
fn editor_is_dropped_when_nothing_is_shown(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    let panel = value_panel(cx, &view);
    let has_editor = |cx: &mut TestAppContext| cx.update(|cx| panel.read(cx).editor().is_some());
    pick(cx, handle, &view, 0, EMAIL);
    assert!(has_editor(cx));

    pick(cx, handle, &view, 0, NOTE);
    assert!(exists(cx, handle, "value-empty"));
    assert!(!has_editor(cx));

    pick(cx, handle, &view, 0, EMAIL);
    assert!(has_editor(cx));
    press(cx, handle, "f7");
    cx.run_until_parked();
    assert!(!has_editor(cx));

    // 다시 열면 고른 셀을 다시 보인다.
    press(cx, handle, "f7");
    cx.run_until_parked();
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1@example.com"));

    // 새 SQL 탭으로 옮기면 앞 탭의 패널이 에디터를 버리고, 돌아오면 다시 보인다.
    press(cx, handle, "ctrl-t");
    cx.run_until_parked();
    assert!(!has_editor(cx));
    press(cx, handle, "ctrl-tab");
    cx.run_until_parked();
    render(cx, handle);
    cx.run_until_parked();
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1@example.com"));
}

/// 처음 고른 값을 만드는 동안 안내 대신 빈 칸을 보인다. 안내가 잠깐 보였다 사라지지 않는다.
#[gpui_kit::test]
fn pending_value_shows_blank_not_hint(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    let panel = value_panel(cx, &view);
    panel.update(cx, |panel, _| panel.hold_jobs());

    pick(cx, handle, &view, 0, EMAIL);
    assert!(exists(cx, handle, "value-pending"));
    assert!(!exists(cx, handle, "value-hint"));

    panel.update(cx, |panel, _| panel.release_job(0));
    cx.run_until_parked();
    assert!(!exists(cx, handle, "value-pending"));
    assert_eq!(panel_text(cx, &view).as_deref(), Some("user1@example.com"));
}

/// 값 패널의 에디터에 포커스가 있을 때 패널을 닫으면(에디터를 버린다) SQL 에디터로 포커스가 돌아간다.
#[gpui_kit::test]
fn closing_focused_panel_returns_focus_to_sql_editor(cx: &mut TestAppContext) {
    let (handle, view, _fx) = opened("fake rows 3", cx);
    pick(cx, handle, &view, 0, EMAIL);
    let panel = value_panel(cx, &view);
    let editor = cx.update(|cx| panel.read(cx).editor().expect("값을 보인다").clone());
    let sql_focused = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| {
            view.read(cx).editor(cx).read(cx).is_focused(window, cx)
        })
        .unwrap()
    };
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        editor.read(cx).focus_handle(cx).focus(window, cx);
    })
    .unwrap();
    assert!(!sql_focused(cx));
    drop(editor);

    press(cx, handle, "f7");
    cx.run_until_parked();
    render(cx, handle);
    cx.run_until_parked();

    assert!(sql_focused(cx));
}

/// 표를 스크롤해도(표만 바뀐다) 캐시한 패널은 다시 그리지 않는다. 두 탭 모두 본다. 측정 도구(frame-probe)는 매
/// 프레임 창을 새로 고쳐(`Window::refresh`) 모든 캐시를 무시하므로 이것을 재지 못한다(#66 최종 보고서).
#[gpui_kit::test]
fn table_scroll_does_not_redraw_panel(cx: &mut TestAppContext) {
    without_screen_reader(cx);
    let (handle, view, _fx) = opened("fake rows 300", cx);
    pick(cx, handle, &view, 0, EMAIL);
    let panel = value_panel(cx, &view);
    let table = cx.update(|cx| view.read(cx).results(cx).read(cx).shown_table().clone());
    let first_row =
        |cx: &mut TestAppContext| cx.update(|cx| table.read(cx).visible_range().rows().start);

    for (key, target) in [("shift-f7", 150), ("f7", 0)] {
        press(cx, handle, key);
        requested_frames(cx, handle, 2);
        let renders = cx.update(|cx| panel.read(cx).renders());
        let start = first_row(cx);

        cx.update(|cx| table.update(cx, |table, cx| table.scroll_to_row(target, cx)));
        requested_frames(cx, handle, 3);

        assert_ne!(first_row(cx), start, "{key}: 표가 스크롤됐다");
        assert_eq!(cx.update(|cx| panel.read(cx).renders()), renders, "{key}");
    }
}
