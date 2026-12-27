//! 에디터 위 줄(#146): `실행` 단추와 메뉴, `파일` 메뉴, 좁은 창.

use std::path::PathBuf;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, px, size};

use super::workspace::{open_fixture, prepare};
use super::{
    button_label, click, connected, executed, exists, open_main_view, run_sql, settle, status_line,
    type_sql,
};

/// 열어 둔 메뉴의 항목 이름. 나누는 선은 뺀다.
pub(super) fn menu_items(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Vec<String> {
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let menu = window.within("popup-menu");
        (0usize..10)
            .filter_map(|ix| menu.try_find(ix))
            .filter_map(|item| item.label().map(str::to_owned))
            .filter(|label| !label.is_empty())
            .collect()
    })
    .unwrap()
}

/// `파일` 메뉴를 열고 항목 이름을 돌려준다.
fn open_file_menu(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Vec<String> {
    click(cx, handle, "file-menu");
    menu_items(cx, handle)
}

/// 열어 둔 메뉴의 `index`번째 항목을 누른다. 나누는 선도 센다.
pub(super) fn pick(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.within("popup-menu").click(index, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// `실행`은 커서가 있는 문장만, 메뉴의 `전체 실행`은 글 전체를 실행한다.
#[gpui_kit::test]
fn run_button_runs_statement_and_menu_runs_all(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    type_sql(cx, handle, &view, "fake update;\nselect 2;");

    click(cx, handle, "run");
    settle(cx, |_| !executed(&state).is_empty());
    assert_eq!(executed(&state).len(), 1, "{:?}", executed(&state));

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("run-split").click("popup", cx);
    })
    .unwrap();
    assert_eq!(
        menu_items(cx, handle),
        [
            "문장 실행",
            "전체 실행",
            "실행 계획 보기",
            "실제로 실행해 계획 보기",
            "저장한 작업…",
            "작업으로 저장…"
        ]
    );
    pick(cx, handle, 1);

    settle(cx, |_| executed(&state).len() == 3);
}

/// 연결이 없는 탭에서 누르면 먼저 연결하라고 알린다.
#[gpui_kit::test]
fn run_without_connection_says_so(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    type_sql(cx, handle, &view, "select 1");

    click(cx, handle, "run");

    assert_eq!(status_line(cx, handle).as_deref(), Some("먼저 연결하세요"));
}

/// 메뉴로도 새 탭을 열고 파일을 연다. 최근 파일이 없으면 고를 수 없는 항목이 알린다.
#[gpui_kit::test]
fn file_menu_opens_and_saves(cx: &mut TestAppContext) {
    let fixture = prepare(cx);
    let (handle, view) = open_fixture(cx, &fixture);

    let items = open_file_menu(cx, handle);
    assert_eq!(
        items,
        [
            "새 SQL",
            "열기…",
            "최근 파일 없음",
            "저장",
            "다른 이름으로 저장…"
        ]
    );
    pick(cx, handle, 0);
    let tabs = cx.update(|cx| view.read(cx).workspace.read(cx).tab_views().len());
    assert_eq!(tabs, 2);
    assert!(super::editor_focused(cx, handle, &view));

    open_file_menu(cx, handle);
    pick(cx, handle, 1);
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None::<Vec<PathBuf>>);
    cx.run_until_parked();

    open_file_menu(cx, handle);
    pick(cx, handle, 5);
    assert!(cx.did_prompt_for_new_path());
}

/// 창이 좁고 수동 커밋이라 단추가 가장 많을 때도 모두 창 안에 있다.
#[gpui_kit::test]
fn all_buttons_fit_in_a_narrow_window(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    run_sql(cx, handle, &view, "begin");
    cx.simulate_window_resize(handle, size(px(900.), px(620.)));

    let ids = [
        "run",
        "tab-connection",
        "commit-mode",
        "tx-commit",
        "tx-rollback",
        "file-menu",
        "history-open",
        "settings-open",
    ];
    let bounds = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            ids.map(|id| window.find(id).bounds())
        })
        .unwrap();

    for (pair, names) in bounds.windows(2).zip(ids.windows(2)) {
        assert!(pair[0].right() <= pair[1].left(), "{names:?}: {pair:?}");
    }
    assert!(bounds[7].right() <= px(900.), "{:?}", bounds[7]);
    assert!(exists(cx, handle, "tx-commit"));
    assert_eq!(
        button_label(cx, handle, "file-menu").as_deref(),
        Some("파일 메뉴")
    );
}
