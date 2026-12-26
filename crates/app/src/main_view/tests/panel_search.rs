//! 트리 이름 찾기(#85): 찾기 칸에 쓴 글로 연결 패널 목록을 거르고, 지우면 찾기 전 펼침으로 돌아간다.

use std::sync::atomic::Ordering;

use gpui_kit::component::input::InputState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, EntityInputHandler as _, Focusable as _,
    TestAppContext,
};

use super::{
    calls, child_count, click, connected, disabled, exists, expand_public, press, render, settle,
    shown, toggle, tree_node, wait_tree,
};
use crate::connection_panel::NO_MATCH_TEXT;
use crate::main_view::MainView;

/// 패널 행(들여쓰기, 고른 행은 `*`, 이름).
fn outline(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    cx.update(|cx| view.read(cx).panel.read(cx).outline(cx))
}

/// 고른 표시를 뺀 패널 행.
fn names(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    outline(cx, view)
        .into_iter()
        .map(|row| row.replacen('*', "", 1))
        .collect()
}

fn search_input(cx: &mut TestAppContext, view: &Entity<MainView>) -> Entity<InputState> {
    cx.update(|cx| view.read(cx).panel.read(cx).search_input())
}

/// 찾기 칸에 포커스를 주고 글을 모두 `text`로 바꾼다.
pub(super) fn search(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    text: &str,
) {
    let input = search_input(cx, view);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        input.read(cx).focus_handle(cx).focus(window, cx);
        window.press("ctrl-a", cx);
        if text.is_empty() {
            window.press("backspace", cx);
        } else {
            window.input(text, cx);
        }
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 찾기 글이 든 이름과 그 조상만 보인다. 접어 둔 자리도 불러온 노드면 보이고, 찾는 동안 펼침 화살표는 없다.
#[gpui_kit::test]
fn typing_filters_rows(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    let public = expand_public(cx, handle, &view);
    toggle(cx, handle, public);
    assert_eq!(names(cx, &view), ["로컬 PG", "  audit", "  public"]);

    search(cx, handle, &view, "ORD");

    assert_eq!(names(cx, &view), ["로컬 PG", "  public", "    orders"]);
    assert!(!exists(cx, handle, "conn-search-empty"));
    assert!(
        !exists(cx, handle, ("tree-toggle", public as usize)),
        "찾는 동안에는 펼치거나 접지 않는다"
    );
}

/// 찾기 글을 지우면 찾기 전 펼침 그대로다. 찾는 동안 펼친 것처럼 보인 자리는 접힌 채로 돌아간다.
#[gpui_kit::test]
fn clearing_restores_expansion(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let audit = tree_node(cx, &view, &["audit"]);
    toggle(cx, handle, audit);
    settle(cx, |cx| child_count(cx, &view, audit) == 1);
    toggle(cx, handle, audit);
    let before = names(cx, &view);
    assert_eq!(
        before,
        [
            "로컬 PG",
            "  audit",
            "  public",
            "    active_users",
            "    orders",
            "    users"
        ]
    );

    search(cx, handle, &view, "log");
    assert_eq!(names(cx, &view), ["로컬 PG", "  audit", "    log"]);

    search(cx, handle, &view, "");
    assert_eq!(names(cx, &view), before);
}

/// 찾기 칸에서 Esc를 누르면 글을 지우고 목록이 돌아온다.
#[gpui_kit::test]
fn esc_clears_query(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let before = names(cx, &view);
    search(cx, handle, &view, "users");
    assert_eq!(
        names(cx, &view),
        ["로컬 PG", "  public", "    active_users", "    users"]
    );

    press(cx, handle, "escape");

    let input = search_input(cx, &view);
    assert_eq!(cx.update(|cx| input.read(cx).value().to_string()), "");
    assert_eq!(names(cx, &view), before);
}

/// Enter는 이름이 맞는 첫 행(조상이 아닌)을 고르고 목록으로 포커스를 옮긴다.
#[gpui_kit::test]
fn enter_selects_first_match(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    search(cx, handle, &view, "users");

    press(cx, handle, "enter");
    assert_eq!(
        outline(cx, &view),
        ["로컬 PG", "  public", "    *active_users", "    users"]
    );

    press(cx, handle, "down");
    assert_eq!(
        outline(cx, &view)[3],
        "    *users",
        "목록에서 ↓가 다음 행으로 간다"
    );
}

/// 찾기 칸의 ↓도 첫 결과로 간다. 목록에서 ←는 접지 않고 부모로 간다.
#[gpui_kit::test]
fn down_moves_to_results_without_folding(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let before = names(cx, &view);
    search(cx, handle, &view, "orders");

    press(cx, handle, "down");
    assert_eq!(outline(cx, &view), ["로컬 PG", "  public", "    *orders"]);
    press(cx, handle, "left");
    press(cx, handle, "left");
    press(cx, handle, "enter");
    assert_eq!(outline(cx, &view), ["*로컬 PG", "  public", "    orders"]);

    search(cx, handle, &view, "");
    assert_eq!(
        names(cx, &view),
        before,
        "찾는 동안의 키가 펼침을 바꾸지 않았다"
    );
}

/// 맞는 이름이 없으면 목록 자리에 까닭을 보인다.
#[gpui_kit::test]
fn no_match_shows_hint(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    expand_public(cx, handle, &view);

    search(cx, handle, &view, "zzz");
    assert_eq!(names(cx, &view), Vec::<String>::new());
    assert_eq!(
        shown(cx, handle, "conn-search-empty").as_deref(),
        Some(NO_MATCH_TEXT.get())
    );

    search(cx, handle, &view, "");
    assert!(!exists(cx, handle, "conn-search-empty"));
}

/// 고른 행은 찾기 결과에 있으면 고른 채로 보이고, 빠졌다가도 찾기 글을 지우면 다시 고른 채로 보인다.
#[gpui_kit::test]
fn selection_survives_filter(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let orders = tree_node(cx, &view, &["public", "orders"]);
    click(cx, handle, ("tree-name", orders as usize));
    render(cx, handle);
    assert!(outline(cx, &view).contains(&"    *orders".to_owned()));

    search(cx, handle, &view, "ord");
    assert_eq!(outline(cx, &view), ["로컬 PG", "  public", "    *orders"]);

    search(cx, handle, &view, "users");
    assert!(
        outline(cx, &view).iter().all(|row| !row.contains('*')),
        "결과에서 빠진 행은 보이지 않는다"
    );

    search(cx, handle, &view, "");
    assert!(outline(cx, &view).contains(&"    *orders".to_owned()));
}

/// 찾는 동안 결과에서 빠져 보이지 않는 선택에는 아래 단추가 듣지 않는다(최종 검토). 보이는 선택과, 찾기 글을
/// 지운 뒤의 선택에는 듣는다.
#[gpui_kit::test]
fn hidden_selection_does_not_act(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    click(cx, handle, ("conn-item", 0usize));
    render(cx, handle);
    let actions = [
        "conn-connect",
        "conn-disconnect",
        "conn-edit",
        "conn-delete",
    ];
    let enabled = |cx: &mut TestAppContext| actions.map(|id| !disabled(cx, handle, id));
    assert_eq!(enabled(cx), [true; 4]);

    search(cx, handle, &view, "로컬");
    assert_eq!(enabled(cx), [true; 4], "보이는 선택은 그대로 듣는다");

    search(cx, handle, &view, "zzz");
    assert_eq!(enabled(cx), [false; 4]);

    search(cx, handle, &view, "");
    assert_eq!(enabled(cx), [true; 4]);
}

/// 찾는 동안 결과에서 빠진 관계에는 Alt+Enter가 듣지 않는다(최종 검토). 보이는 관계는 연다.
#[gpui_kit::test]
fn hidden_selection_is_not_inspected(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let orders = tree_node(cx, &view, &["public", "orders"]);
    click(cx, handle, ("tree-name", orders as usize));
    let focus_list = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| {
            let panel = view.read(cx).panel.clone();
            panel.update(cx, |panel, cx| panel.focus_list(window, cx));
        })
        .unwrap();
    };

    search(cx, handle, &view, "users");
    focus_list(cx);
    press(cx, handle, "alt-enter");
    cx.run_until_parked();
    assert_eq!(calls(&state, "details:public.orders"), 0);

    search(cx, handle, &view, "ord");
    focus_list(cx);
    press(cx, handle, "alt-enter");
    settle(cx, |_| calls(&state, "details:public.orders") == 1);
}

/// 찾는 중에 불러온 자식도 찾기 글로 거른다.
#[gpui_kit::test]
fn new_children_loaded_while_searching_are_filtered(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    wait_tree(cx, handle, &view);
    let public = tree_node(cx, &view, &["public"]);
    state.hold_catalog_calls.store(true, Ordering::SeqCst);
    toggle(cx, handle, public);
    settle(cx, |_| calls(&state, "relations:public") == 1);

    search(cx, handle, &view, "orders");
    assert_eq!(names(cx, &view), Vec::<String>::new());
    assert!(exists(cx, handle, "conn-search-empty"));

    state.release_catalog_calls();
    settle(cx, |cx| child_count(cx, &view, public) == 3);
    render(cx, handle);
    assert_eq!(names(cx, &view), ["로컬 PG", "  public", "    orders"]);
    assert!(!exists(cx, handle, "conn-search-empty"));
}

/// 한글을 조합하는 중에는 거르지 않고, 글자가 확정되면 거른다.
#[gpui_kit::test]
fn composing_text_waits_for_commit(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let before = names(cx, &view);
    let input = search_input(cx, &view);

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        input.read(cx).focus_handle(cx).focus(window, cx);
        input.update(cx, |state, cx| {
            state.replace_and_mark_text_in_range(None, "ord", None, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(names(cx, &view), before, "조합 중에는 거르지 않는다");

    cx.update_window(handle, |_, window, cx| {
        input.update(cx, |state, cx| {
            state.replace_text_in_range(None, "ord", window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(names(cx, &view), ["로컬 PG", "  public", "    orders"]);
}
