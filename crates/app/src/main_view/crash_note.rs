//! 앞 실행이 남긴 크래시 기록의 알림(#115).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use dadb_core::{Text, tr};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{Anchor, App, Window};

use super::note;
use crate::diagnostics::take_new_records;
use crate::io_worker::IoWorker;

const CRASH_TITLE: Text = Text::new(
    "앞서 앱에서 오류가 났습니다",
    "The app ran into an error earlier",
);
/// 무엇이 들어 있지 않은지. 사용자가 파일을 전달해도 되는지 정할 수 있게 한다.
const CRASH_TEXT: Text = Text::new(
    "남긴 기록에는 비밀번호, SQL, 결과 값이 없습니다",
    "The saved record has no passwords, SQL or result values",
);

/// 설정 폴더(`config_dir`)에 앞 실행이 남긴 새 기록이 있으면 알린다. 찾는 일은 `io` 스레드가 앞의 일(연결 목록 읽기 등)을
/// 마친 뒤에 해서 시작을 늦추지 않는다. 포커스는 옮기지 않는다.
pub fn show_new_records(io: &Arc<IoWorker>, config_dir: PathBuf, window: &Window, cx: &App) {
    let found = io.run(move || take_new_records(&config_dir, SystemTime::now()));
    window
        .spawn(cx, async move |cx| {
            if let Some(record) = found.await.flatten() {
                cx.update(|window, cx| push(record, window, cx)).ok();
            }
        })
        .detach();
}

/// 단추가 있는 알림은 닫을 때까지 떠 있다. 오른쪽 위에 두면 에디터의 단추(저장, 설정 등)를 가려, 시작할 때 비어 있는 결과 표
/// 쪽에 둔다.
fn push(record: PathBuf, window: &mut Window, cx: &mut App) {
    let notification = note(
        NotificationType::Warning,
        "crash-record",
        CRASH_TEXT.get().into(),
    )
    .title(CRASH_TITLE.get())
    .placement(Anchor::BottomRight)
    .action(move |_, _, cx| {
        let record = record.clone();
        Button::new("crash-record-open")
            .label(tr!("폴더 열기", "Open folder"))
            .on_click(cx.listener(move |note, _, window, cx| {
                cx.reveal_path(&record);
                note.dismiss(window, cx);
            }))
    });
    window.push_notification(notification, cx);
}
