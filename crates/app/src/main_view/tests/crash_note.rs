//! 앞 실행이 남긴 크래시 기록의 알림(#115).

use std::fs;

use gpui_kit::{AppContext as _, TestAppContext};

use super::{Fixture, Probes, exists, open_with, settle};

const NEW_RECORD: &str = "crash-20990101-000000000-7.new.txt";
const SEEN_RECORD: &str = "crash-20990101-000000000-7.txt";

/// 새 기록이 있으면 폴더를 여는 단추와 함께 알리고, 에디터의 포커스는 그대로다. 다음에 열 때는 알리지 않는다.
#[gpui_kit::test]
fn new_record_is_announced_once(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fixture = Fixture::new();
    let logs = fixture.dir.path().join("logs");
    fs::create_dir(&logs).unwrap();
    fs::write(logs.join(NEW_RECORD), "기록").unwrap();

    let (handle, view, _) = open_with(cx, &fixture, Probes::default());
    settle(cx, |cx| exists(cx, handle, "crash-record"));
    assert!(exists(cx, handle, "crash-record-open"));
    assert!(logs.join(SEEN_RECORD).exists());
    let focused = cx
        .update_window(handle, |_, window, cx| {
            view.read(cx).editor(cx).read(cx).is_focused(window, cx)
        })
        .unwrap();
    assert!(focused);

    let (again, _, _) = open_with(cx, &fixture, Probes::default());
    cx.run_until_parked();
    assert!(!exists(cx, again, "crash-record"));
}
