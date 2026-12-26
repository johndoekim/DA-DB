//! 고른 범위나 열의 통계(#160): 무엇을 셈하는지, 보이는 값으로 셈하는지, 누르면 복사하는지, 언제 사라지는지.

use std::time::Instant;

use dadb_core::FilterOp;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::edit::{self, ID, NAME_EN};
use super::range::shift_select;
use super::server_filter::{filter, id};
use super::{
    button_label, click, clipboard, connected, exists, press, render, row_count, run_all, run_sql,
    select_shown, settle, shown, wait_notice,
};
use crate::main_view::MainView;

/// 생일(날짜) 열.
const BIRTHDAY: usize = 8;
#[cfg(target_os = "macos")]
const LAST_ROW: &str = "cmd-down";
#[cfg(not(target_os = "macos"))]
const LAST_ROW: &str = "ctrl-end";

/// 셀 수의 글과, 보이는 통계 단추들의 글.
fn stats(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Vec<String> {
    let mut texts: Vec<String> = shown(cx, handle, "selection-stats").into_iter().collect();
    texts.extend(
        ["stat-sum", "stat-average", "stat-min", "stat-max"]
            .into_iter()
            .filter_map(|id| button_label(cx, handle, id)),
    );
    texts
}

fn select_col(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    col: usize,
) {
    select_shown(cx, handle, view, |table, cx| {
        table.set_selected_col(col, cx);
    });
}

#[gpui_kit::test]
fn range_and_column_show_their_numbers(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    shift_select(cx, handle, (1, ID), (4, ID));
    assert_eq!(
        stats(cx, handle),
        ["셀 4개", "합계 14", "평균 3.5", "최소 2", "최대 5"]
    );

    select_col(cx, handle, &view, ID);
    assert_eq!(
        stats(cx, handle),
        ["셀 10개", "합계 55", "평균 5.5", "최소 1", "최대 10"]
    );

    // 셀 하나와 행은 셈하지 않는다.
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(1, ID, cx);
    });
    assert_eq!(stats(cx, handle), [""; 0]);
    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_row(1, cx);
    });
    assert_eq!(stats(cx, handle), [""; 0]);
}

#[gpui_kit::test]
fn other_kinds_are_counted_but_not_added(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");

    // `id`, `name_ko`, `name_en`. 글자는 셈에 넣지 않는다.
    shift_select(cx, handle, (0, ID), (3, NAME_EN));
    assert_eq!(
        stats(cx, handle),
        [
            "셀 12개 · 숫자 4개",
            "합계 10",
            "평균 2.5",
            "최소 1",
            "최대 4"
        ]
    );

    select_col(cx, handle, &view, NAME_EN);
    assert_eq!(stats(cx, handle), ["셀 10개"]);

    // 날짜는 가장 이른 날과 늦은 날만 보인다.
    select_col(cx, handle, &view, BIRTHDAY);
    let texts = stats(cx, handle);
    assert_eq!(texts.len(), 3, "{texts:?}");
    let day = |text: &str, name: &str| text.strip_prefix(name).map(str::to_owned);
    let (first, last) = (day(&texts[1], "최소 "), day(&texts[2], "최대 "));
    assert!(first.is_some() && first < last, "{texts:?}");
}

#[gpui_kit::test]
fn column_follows_filter_and_arriving_rows(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 2500");
    select_col(cx, handle, &view, ID);
    assert_eq!(
        stats(cx, handle)[..2],
        ["셀 1,000개(받은 행만)", "합계 500,500"]
    );

    // 더 받으면 늘고, 다 받으면 "받은 행만"이 없어진다. 묶음마다 따로 기다린다. 한꺼번에 기다리면 바쁜 PC에서는
    // 화면을 그리는 시간만으로 제한 시간이 찬다.
    for rows in [2_000, 2_500] {
        press(cx, handle, LAST_ROW);
        select_col(cx, handle, &view, ID);
        settle(cx, |cx| {
            render(cx, handle);
            row_count(cx, &view) == rows
        });
    }
    // 2,000셀이 넘어 백그라운드에서 셈한다.
    settle(cx, |cx| {
        shown(cx, handle, "selection-stats").as_deref() == Some("셀 2,500개")
    });
    assert_eq!(
        stats(cx, handle)[1..],
        ["합계 3,126,250", "평균 1,250.5", "최소 1", "최대 2,500"]
    );

    filter(cx, handle, &view, vec![id(FilterOp::LessOrEqual, "4")]);
    select_col(cx, handle, &view, ID);
    assert_eq!(stats(cx, handle)[..2], ["셀 4개", "합계 10"]);
}

#[gpui_kit::test]
fn unsaved_edits_are_counted_as_shown(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = edit::items(cx);
    select_col(cx, handle, &view, ID);
    assert_eq!(stats(cx, handle)[..2], ["셀 5개", "합계 15"]);

    edit::edit(cx, handle, &view, (0, ID), "101");

    select_col(cx, handle, &view, ID);
    assert_eq!(stats(cx, handle)[..2], ["셀 5개", "합계 115"]);
}

#[gpui_kit::test]
fn clicking_copies_the_plain_value(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 1000");
    select_col(cx, handle, &view, ID);

    click(cx, handle, "stat-sum");

    assert_eq!(wait_notice(cx, handle), "합계 값을 복사했습니다");
    assert_eq!(clipboard(cx).as_deref(), Some("500500"), "쉼표는 뺀다");
    assert!(exists(cx, handle, "stat-sum"), "고른 것은 그대로다");
}

#[gpui_kit::test]
fn new_result_clears_statistics(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    select_col(cx, handle, &view, ID);
    assert!(exists(cx, handle, "selection-stats"));

    run_sql(cx, handle, &view, "fake rows 20");

    assert_eq!(stats(cx, handle), [""; 0]);
}

/// 10만 행에서 열과 20열 전체를 고를 때 멈추는 시간과 셈이 끝나는 시간. 화면 시험의 창이라 GPU로 그리는 시간은 들지 않는다.
#[gpui_kit::test]
#[ignore = "측정용(#160): cargo test -p dadb-app --release -- --ignored selection_stats_timing --nocapture"]
fn selection_stats_timing(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_all(cx, &view, "fake rows 100000");
    let cols = crate::fake_result::fake_columns().len();
    let to_last_row = if cfg!(target_os = "macos") {
        "cmd-shift-down"
    } else {
        "ctrl-shift-end"
    };
    // 실수, 소수, 정수 열과 전체.
    for col in [Some(6), Some(7), Some(ID), None, None, None] {
        select_shown(cx, handle, &view, |table, cx| {
            table.set_selected_cell(0, 0, cx);
        });
        if col.is_none() {
            for _ in 1..cols {
                press(cx, handle, "shift-right");
            }
        }
        let start = Instant::now();
        match col {
            Some(col) => select_col(cx, handle, &view, col),
            None => press_once(cx, handle, to_last_row),
        }
        let stopped = start.elapsed();
        settle(cx, |cx| exists(cx, handle, "stat-sum"));
        println!(
            "{:?}: 고르고 그리기 {stopped:?}, 값이 보일 때까지 {:?}",
            stats(cx, handle)[0],
            start.elapsed()
        );
    }
}

/// 키를 누르고 한 번 그린다. 백그라운드 작업은 기다리지 않는다.
fn press_once(cx: &mut TestAppContext, handle: AnyWindowHandle, key: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.press(key, cx);
        window.render_frame(cx);
    })
    .expect("창이 열려 있다");
}
