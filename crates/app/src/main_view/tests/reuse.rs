//! 바뀌지 않은 패널 다시 쓰기(#30): 결과 표를 스크롤하는 동안 SQL 에디터, 연결 패널, 에디터 위의 탭 줄과 도구 줄은
//! 다시 그리지 않고 지난 프레임을 다시 쓴다. 다시 쓴 뒤에도 입력을 받고, 바뀌면 다음 프레임에 바뀐 대로 보인다.
//!
//! 시험 도구의 `render_frame`은 다시 쓰기를 무시하고 모두 새로 그린다. 여기서는 실제 앱처럼 창이 그려 달라고 했을
//! 때만 그린다([`requested_frames`]).

use dadb_core::CommitMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, EntityInputHandler as _, Keystroke, TestAppContext,
    WindowAppearance, px,
};

use super::value_panel::requested_frames;
use super::{Fixture, click, connected, drawn_tab, follow, run_sql, settle};
use crate::main_view::header::HEIGHT;
use crate::main_view::{MainView, NewSql};
use crate::test_window::without_screen_reader;

/// 300행 결과가 떠 있는 창.
fn with_result(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
    without_screen_reader(cx);
    let (handle, view, _, fixture) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 300");
    requested_frames(cx, handle, 2);
    (handle, view, fixture)
}

/// 결과 표만 스크롤하고 창이 바라는 프레임을 그린다.
fn scroll_results(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    row: usize,
) {
    let table = cx.update(|cx| view.read(cx).results(cx).read(cx).shown_table().clone());
    let first_row =
        |cx: &mut TestAppContext| cx.update(|cx| table.read(cx).visible_range().rows().start);
    let start = first_row(cx);
    cx.update(|cx| table.update(cx, |table, cx| table.scroll_to_row(row, cx)));
    requested_frames(cx, handle, 3);
    assert_ne!(first_row(cx), start, "표가 스크롤됐다");
}

/// 키를 누른다. 화면은 그리지 않는다.
fn type_key(cx: &mut TestAppContext, handle: AnyWindowHandle, key: &'static str) {
    let keystroke = Keystroke::parse(key).expect("키 이름이다");
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(keystroke, cx);
    })
    .unwrap();
}

/// 결과 표 둘레의 패널을 그린 횟수.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Renders {
    editor: usize,
    panel: usize,
    header: usize,
}

fn renders(cx: &mut TestAppContext, view: &Entity<MainView>) -> Renders {
    cx.update(|cx| {
        let view = view.read(cx);
        Renders {
            editor: view.editor(cx).read(cx).renders(),
            panel: view.panel.read(cx).renders(),
            header: view.header.read(cx).renders(),
        }
    })
}

#[gpui_kit::test]
fn scrolling_results_redraws_nothing_around_the_table(cx: &mut TestAppContext) {
    let (handle, view, _fx) = with_result(cx);
    let before = renders(cx, &view);

    scroll_results(cx, handle, &view, 150);
    scroll_results(cx, handle, &view, 0);

    assert_eq!(renders(cx, &view), before);
}

/// 화살표로 고른 행을 옮기면 패널을 다시 그린다. 고른 표시는 화면에만 있어, 패널이 바뀐 것을 알리지 않으면 옛
/// 자리에 남는다. 키보드 입력으로 바뀔 때는 GPUI가 창 전체를 새로 그리므로 화살표를 한 번 누른 뒤부터 센다.
#[gpui_kit::test]
fn moving_selection_redraws_connection_panel(cx: &mut TestAppContext) {
    let (handle, view, _fx) = with_result(cx);
    click(cx, handle, ("conn-item", 0usize));
    type_key(cx, handle, "down");
    requested_frames(cx, handle, 2);
    let before = renders(cx, &view).panel;

    type_key(cx, handle, "up");
    requested_frames(cx, handle, 2);

    let after = renders(cx, &view).panel;
    assert!(after > before, "고른 행이 바뀐 패널을 그린다");
}

/// 새로 그리지 않고, 마지막 프레임의 탭 줄에서 고른 탭의 이름.
fn header_tab(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    cx.update_window(handle, |_, window, _| drawn_tab(window))
        .unwrap()
}

/// 탭 줄과 도구 줄에 보일 것은 여러 곳에서 온다. 바뀌면 다음 프레임이 아니라 바뀐 그 프레임에 보인다.
#[gpui_kit::test]
fn header_shows_changes_in_the_same_frame(cx: &mut TestAppContext) {
    let (handle, view, _fx) = with_result(cx);
    scroll_results(cx, handle, &view, 150);
    assert_eq!(header_tab(cx, handle).as_deref(), Some("새 SQL 1"));

    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| view.new_sql(&NewSql, window, cx));
    })
    .unwrap();
    requested_frames(cx, handle, 1);

    assert_eq!(header_tab(cx, handle).as_deref(), Some("새 SQL 2"));
}

/// 새 탭은 에디터에 포커스를 줘서 GPUI가 창 전체를 새로 그린다. 커밋 방식은 포커스를 옮기지 않고 바뀌므로, 두 줄이
/// 스스로 새로 그려야 보인다.
#[gpui_kit::test]
fn header_shows_changes_without_a_window_refresh(cx: &mut TestAppContext) {
    let (handle, view, _fx) = with_result(cx);
    let label = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, _| {
            window
                .try_find("commit-mode")
                .and_then(|button| button.label().map(str::to_owned))
        })
        .unwrap()
    };
    assert_eq!(label(cx).as_deref(), Some("자동 커밋"));
    let editor = renders(cx, &view).editor;

    cx.update(|cx| view.update(cx, MainView::toggle_commit_mode));
    settle(cx, |cx| {
        let bar = cx.update(|cx| view.read(cx).transaction_bar(cx));
        bar.is_some_and(|bar| bar.commit == CommitMode::Manual)
    });
    requested_frames(cx, handle, 1);

    assert_eq!(label(cx).as_deref(), Some("수동 커밋"));
    assert_eq!(
        renders(cx, &view).editor,
        editor,
        "창 전체를 새로 그리지 않았다"
    );
}

/// 다시 쓰는 뷰는 내용이 아니라 정해 둔 높이로 자리를 잡는다. 줄의 실제 높이와 다르면 에디터와 겹치거나 틈이 생긴다.
#[gpui_kit::test]
fn header_height_matches_its_rows(cx: &mut TestAppContext) {
    let (handle, _, _fx) = with_result(cx);
    let (tab, tool) = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            (
                window.find("tab-new").bounds(),
                window.find("settings-open").bounds(),
            )
        })
        .unwrap();

    // 위에 띠나 알림이 없으면 창의 맨 위에서 시작한다. 단추 위아래의 여백은 4 px다.
    assert!(tab.top() >= px(0.) && tab.bottom() < tool.top(), "{tab:?}");
    assert_eq!(tool.bottom() + px(4.), HEIGHT);
}

/// 이 패널들은 테마가 바뀐 것을 스스로 알리지 않는다. 그래도 새 색으로 그린다.
#[gpui_kit::test]
fn theme_change_redraws_everything_around_the_table(cx: &mut TestAppContext) {
    let (handle, view, _fx) = with_result(cx);
    let before = renders(cx, &view);

    follow(cx, handle, &view, WindowAppearance::Dark);
    requested_frames(cx, handle, 2);

    let after = renders(cx, &view);
    assert!(
        after.editor > before.editor && after.panel > before.panel && after.header > before.header,
        "{before:?} {after:?}"
    );
}

/// 다시 쓴 프레임에도 입력 처리기가 남아 글자를 받는다. 한글을 조합하는 중이어도 조합이 끊기지 않는다.
#[gpui_kit::test]
fn editor_takes_text_while_results_scroll(cx: &mut TestAppContext) {
    let (handle, view, _fx) = with_result(cx);
    let editor = cx.update(|cx| view.read(cx).editor(cx).clone());
    let state = cx.update(|cx| editor.read(cx).state().clone());
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            editor.restore("", 0, window, cx);
            editor.focus(window, cx);
        });
    })
    .unwrap();
    requested_frames(cx, handle, 2);

    scroll_results(cx, handle, &view, 150);
    type_key(cx, handle, "a");
    assert_eq!(cx.update(|cx| editor.read(cx).text(cx)), "a");

    cx.update_window(handle, |_, window, cx| {
        state.update(cx, |state, cx| {
            state.replace_and_mark_text_in_range(None, "하", None, window, cx);
        });
    })
    .unwrap();
    scroll_results(cx, handle, &view, 0);
    let marked = cx
        .update_window(handle, |_, window, cx| {
            state.update(cx, |state, cx| state.marked_text_range(window, cx))
        })
        .unwrap();
    assert_eq!(marked, Some(1..2), "조합 중인 글자가 그대로다");
    cx.update_window(handle, |_, window, cx| {
        state.update(cx, |state, cx| {
            state.replace_text_in_range(None, "한", window, cx);
        });
    })
    .unwrap();
    assert_eq!(cx.update(|cx| editor.read(cx).text(cx)), "a한");
}
