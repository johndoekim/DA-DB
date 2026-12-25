//! 결과 도구 줄의 글(#146): 문제는 줄이지 않고 보이고, 어떤 글이 와도 단추가 창 안에 남는다.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Pixels, TestAppContext, px, size,
};

use super::{click, connected, exists, run_sql, settle, shown, status_line};
use crate::main_view::MainView;

/// 창이 좁을 때의 너비. 왼쪽 연결 패널을 뺀 나머지가 도구 줄이다.
const NARROW: f32 = 900.;

fn bounds(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) -> Bounds<Pixels> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).bounds()
    })
    .unwrap()
}

/// 고른 탭의 결과 패널에 알림을 띄운다.
fn notify(cx: &mut TestAppContext, view: &Entity<MainView>, text: &str, problem: bool) {
    cx.update(|cx| {
        let results = view.read(cx).results(cx);
        results.update(cx, |results, cx| {
            if problem {
                results.set_problem(text.to_owned(), cx);
            } else {
                results.set_notice(text.to_owned(), cx);
            }
        });
    });
}

/// 긴 글이 와도 단추의 자리와 높이가 그대로다. 보통 글은 한 줄로 줄이고, 문제는 여러 줄로 다 보인다.
#[gpui_kit::test]
fn long_messages_keep_buttons_in_place(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    cx.simulate_window_resize(handle, size(px(NARROW), px(620.)));
    run_sql(cx, handle, &view, "fake rows 10");
    let before = bounds(cx, handle, "export-open");
    assert!(before.right() <= px(NARROW), "{before:?}");
    let long = "열 \"nmae\"이(가) 없습니다. ".repeat(12);

    notify(cx, &view, &long, false);
    let line = bounds(cx, handle, "result-notice");
    assert_eq!(bounds(cx, handle, "export-open"), before);
    assert!(line.size.height <= px(24.), "한 줄이다: {line:?}");

    notify(cx, &view, &long, true);
    let whole = bounds(cx, handle, "result-notice");
    assert_eq!(bounds(cx, handle, "export-open"), before);
    assert!(whole.size.height > px(40.), "여러 줄이다: {whole:?}");
    assert!(whole.right() <= before.left(), "{whole:?}");
    assert_eq!(shown(cx, handle, "result-notice").as_deref(), Some(&*long));
}

/// 아주 긴 문제 글은 정해 둔 높이까지만 차지해 아래의 거르기 줄과 결과 표를 창 밖으로 밀어내지 않는다.
#[gpui_kit::test]
fn very_long_problem_scrolls_inside(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    click(cx, handle, "filter-open");
    let top = bounds(cx, handle, "export-open").top();

    notify(cx, &view, &"오류 설명이 아주 길다. ".repeat(400), true);

    let below = bounds(cx, handle, "filter-close").top() - top;
    assert!(below > px(100.) && below <= px(180.), "{below:?}");
}

/// 실패한 실행은 상태 자리에 까닭을 보이고, 다시 성공하면 보통 상태로 돌아온다.
#[gpui_kit::test]
fn failed_run_is_shown_until_the_next_run(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    let normal = bounds(cx, handle, "query-status");

    run_sql(cx, handle, &view, "fake error");
    settle(cx, |cx| {
        status_line(cx, handle).is_some_and(|status| status.starts_with("오류: "))
    });
    let failed = bounds(cx, handle, "query-status");
    assert!(
        failed.left() > normal.left(),
        "앞에 아이콘이 있다: {failed:?}"
    );
    assert!(!exists(cx, handle, "result-notice"));

    run_sql(cx, handle, &view, "fake rows 10");
    assert_eq!(bounds(cx, handle, "query-status").left(), normal.left());
}
