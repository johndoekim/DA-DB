//! 닫은 것은 메모리에서 풀린다(#129). GPUI의 엔티티는 서로 붙잡으면 아무도 쓰지 않아도 남는다. 결과의 행이 남으면 결과
//! 메모리 한도도 차서, 탭을 닫아도 다음 묶음을 받지 못한다.

use gpui_kit::component::WindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, WeakEntity};

use super::several_results::select_tab;
use super::{click, connected, open_form, press, render, run_sql, settle, wait_shown};
use crate::main_view::{HISTORY_KEY, MainView, SETTINGS_KEY};
use crate::result_budget::ResultBudget;

/// 다시 그리면(앞 프레임의 요소가 풀린다) `entity`가 풀린다.
fn assert_released<T: 'static>(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    entity: &WeakEntity<T>,
    what: &str,
) {
    for _ in 0..5 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, _| window.refresh())
            .unwrap();
        render(cx, handle);
    }
    cx.run_until_parked();
    assert!(entity.upgrade().is_none(), "{what}이(가) 풀리지 않았다");
}

fn dialog_open(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, window, cx| window.has_active_dialog(cx))
        .unwrap()
}

/// Esc로 대화상자를 닫는다.
fn close_dialog(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    press(cx, handle, "escape");
    settle(cx, |cx| {
        render(cx, handle);
        !dialog_open(cx, handle)
    });
}

fn tables(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<WeakEntity<impl Sized + use<>>> {
    cx.update(|cx| view.read(cx).results(cx).read(cx).tables())
}

#[gpui_kit::test]
fn closed_sql_tab_is_released(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    let budget = cx.update(ResultBudget::global);
    press(cx, handle, "ctrl-t");
    run_sql(cx, handle, &view, "fake rows 5");
    let table = tables(cx, &view).pop().unwrap();
    let (results, editor) = cx.update(|cx| {
        let view = view.read(cx);
        (view.results(cx).downgrade(), view.editor(cx).downgrade())
    });
    assert!(budget.used() > 0);

    press(cx, handle, "ctrl-w");
    wait_shown(cx, handle, "unsaved-discard");
    click(cx, handle, "unsaved-discard");

    assert_released(cx, handle, &table, "결과 표");
    assert_released(cx, handle, &results, "결과 패널");
    assert_released(cx, handle, &editor, "에디터");
    assert_eq!(budget.used(), 0);
}

/// 다시 실행하면 버리는 앞 문장 탭과, 고정을 푼 탭.
#[gpui_kit::test]
fn dropped_result_tabs_are_released(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    run_sql(cx, handle, &view, "fake results rows 3 | rows 5");
    click(cx, handle, "pin-tab");
    render(cx, handle);
    let before = tables(cx, &view);
    let [pinned, earlier, live] = before.as_slice() else {
        panic!("고정, 앞 결과, 지금 결과: {}", before.len());
    };

    run_sql(cx, handle, &view, "fake rows 4");
    assert_released(cx, handle, earlier, "앞 결과 표");
    assert!(pinned.upgrade().is_some());
    assert!(live.upgrade().is_some());

    select_tab(cx, handle, 0);
    click(cx, handle, "unpin-tab");
    assert_released(cx, handle, pinned, "고정 풀린 표");
}

#[gpui_kit::test]
fn closed_dialogs_are_released(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);

    let form = open_form(cx, handle, &view, "conn-new").downgrade();
    close_dialog(cx, handle);
    assert_released(cx, handle, &form, "연결 창");

    press(cx, handle, HISTORY_KEY.0);
    settle(cx, |cx| dialog_open(cx, handle));
    let history = cx.update(|cx| view.read(cx).history_view.as_ref().unwrap().0.clone());
    assert!(history.upgrade().is_some());
    close_dialog(cx, handle);
    assert_released(cx, handle, &history, "실행 기록 창");

    press(cx, handle, SETTINGS_KEY.0);
    settle(cx, |cx| dialog_open(cx, handle));
    let settings = cx.update(|cx| view.read(cx).settings_form.clone().unwrap());
    assert!(settings.upgrade().is_some());
    close_dialog(cx, handle);
    assert_released(cx, handle, &settings, "설정 창");
}
