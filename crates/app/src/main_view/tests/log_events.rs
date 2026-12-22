//! 연결과 실행이 로그에 남기는 사건(#115). 값, 이름, 주소, 비밀번호는 남지 않는다.

use gpui_kit::TestAppContext;

use super::{connect_with, open_main_view, run_all_statements, run_sql, settle};
use crate::diagnostics::{Event, capture};

/// 남긴 사건의 줄. 걸린 시간은 돌릴 때마다 달라 뺀다.
fn lines(events: Vec<Event>) -> Vec<String> {
    events
        .into_iter()
        .map(|event| {
            event
                .to_string()
                .split(' ')
                .filter(|word| !word.starts_with("ms="))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

/// 연결 실패부터 끊김까지 무엇이 남는지 통째로 본다. 여기 없는 글은 로그에 가지 않는다.
#[gpui_kit::test]
fn connection_and_runs_leave_only_kinds_and_numbers(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    capture::take();

    connect_with(cx, handle, &view, &state, "wrong-secret");
    connect_with(cx, handle, &view, &state, "secret");
    run_sql(cx, handle, &view, "select fake rows 5");
    run_all_statements(cx, handle, &view, "fake update; fake error");
    run_sql(cx, handle, &view, "fake lost");
    settle(cx, |cx| {
        cx.update(|cx| view.read(cx).lives.iter().all(|live| !live.is_open()))
    });

    assert_eq!(
        lines(capture::take()),
        [
            "connecting connection=1 driver=fake via=direct",
            "connect failed connection=1 error=rejected sqlstate=28P01",
            "connecting connection=2 driver=fake via=direct",
            "connected connection=2",
            "run started run=1 connection=2 statements=1",
            "run ended run=1 end=rows rows=5",
            "run started run=2 connection=2 statements=2",
            "run failed run=2 statement=2 error=server sqlstate=42601",
            "run started run=3 connection=2 statements=1",
            "run failed run=3 statement=1 error=connection-lost",
            "disconnected connection=2",
        ]
    );
}
