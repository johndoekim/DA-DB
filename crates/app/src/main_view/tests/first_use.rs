//! 처음 쓰는 화면(#146): 저장된 연결이 없을 때의 안내와 빈 결과 자리의 글.

use dadb_core::{Language, with_language};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, px, size};

use super::{
    Fixture, Probes, add_connection, click, connected, exists, open_form, open_main_view,
    open_with, press, run_sql, settle, shown, status_line, type_sql, wait_ready,
};
use crate::connection_store::StoreState;

fn empty_text(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
    cx.run_until_parked();
    shown(cx, handle, "result-empty")
}

/// 저장된 연결이 없으면 결과 자리에서 할 일을 알리고, 단추가 연결 창을 연다. 연결을 저장하면 결과 자리로 돌아간다.
#[gpui_kit::test]
fn welcome_opens_editor_until_a_connection_is_saved(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    wait_ready(cx, &view);
    assert!(exists(cx, handle, "welcome"));
    assert!(exists(cx, handle, "welcome-import"));

    open_form(cx, handle, &view, "welcome-new");
    press(cx, handle, "escape");

    add_connection(cx, handle, &view, "로컬 PG", "pw");
    assert!(!exists(cx, handle, "welcome"));
    assert!(empty_text(cx, handle).is_some());
}

/// 연결 없이 실행하면 안내에 가리지 않고 까닭을 알린다.
#[gpui_kit::test]
fn running_without_connection_shows_the_reason(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = open_main_view(cx);
    wait_ready(cx, &view);
    type_sql(cx, handle, &view, "select 1");

    click(cx, handle, "run");

    assert!(!exists(cx, handle, "welcome"));
    assert_eq!(status_line(cx, handle).as_deref(), Some("먼저 연결하세요"));
}

/// 연결 목록을 읽지 못했으면 처음 쓰는 것이 아니다. 새로 만들라고 하지 않는다.
#[gpui_kit::test]
fn unreadable_list_is_not_first_use(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fx = Fixture::new();
    std::fs::write(
        fx.dir.path().join(dadb_config::CONNECTIONS_FILE),
        "version = \"망가짐\"",
    )
    .unwrap();
    let (handle, view, _) = open_with(cx, &fx, Probes::default());
    settle(cx, |cx| {
        matches!(
            cx.update(|cx| view.read(cx).store.read(cx).state().clone()),
            StoreState::Unreadable { .. }
        )
    });

    assert!(exists(cx, handle, "conn-load-error"));
    assert!(!exists(cx, handle, "welcome"));
}

/// 빈 결과 자리의 글이 까닭을 가린다: 아직 실행하지 않음, 조회한 행이 없음, 행이 없는 문장. 행이 있거나 오류면 없다.
#[gpui_kit::test]
fn empty_result_says_why(cx: &mut TestAppContext) {
    let (handle, view, _state, _fx) = connected(cx);
    let idle = empty_text(cx, handle).unwrap();
    assert!(idle.contains("결과가 여기에 나옵니다"), "{idle}");

    run_sql(cx, handle, &view, "fake rows 0");
    assert_eq!(
        empty_text(cx, handle).as_deref(),
        Some("조회한 행이 없습니다")
    );

    run_sql(cx, handle, &view, "fake update");
    assert_eq!(
        empty_text(cx, handle).as_deref(),
        Some("결과 행이 없는 문장입니다")
    );

    run_sql(cx, handle, &view, "fake rows 3");
    assert_eq!(empty_text(cx, handle), None);

    run_sql(cx, handle, &view, "fake error");
    assert_eq!(empty_text(cx, handle), None);
}

/// 창이 좁아 연결 패널이 가장 좁을 때도 머리글의 단추가 패널 안에 있다.
#[gpui_kit::test]
fn panel_header_fits_in_a_narrow_window(cx: &mut TestAppContext) {
    assert_header_fits(cx);
}

/// 영어는 이름과 단추가 더 길다(#152).
#[gpui_kit::test]
fn english_panel_header_fits_in_a_narrow_window(cx: &mut TestAppContext) {
    with_language(Language::English, || assert_header_fits(cx));
}

fn assert_header_fits(cx: &mut TestAppContext) {
    let (handle, _view, _state, _fx) = connected(cx);
    cx.simulate_window_resize(handle, size(px(900.), px(620.)));

    let (title, new, more, run) = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let bounds = |id: &'static str| window.find(id).bounds();
            (
                bounds("conn-panel-title"),
                bounds("conn-new"),
                bounds("conn-more"),
                bounds("run"),
            )
        })
        .unwrap();

    assert!(title.right() <= new.left(), "{title:?} {new:?}");
    assert!(new.right() <= more.left(), "{new:?} {more:?}");
    // 패널 안쪽 여백(8px)만큼은 남는다.
    assert!(more.right() + px(8.) <= run.left(), "{more:?} {run:?}");
}
