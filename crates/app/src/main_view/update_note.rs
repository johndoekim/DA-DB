//! 새 버전이 나왔다는 알림(#116).

use std::sync::Arc;
use std::time::Duration;

use dadb_core::{Text, tr};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{Anchor, App, Window};

use super::note;
use crate::diagnostics::{self, Event};
use crate::io_worker::IoWorker;
use crate::settings::{AppSettings, SettingsFile};
use crate::update::{NewVersion, Source, Version};

/// 창이 뜬 뒤 확인하기까지. 시작과 첫 연결이 바쁜 때를 비킨다.
pub(super) const CHECK_DELAY: Duration = Duration::from_secs(10);
/// 확인하는 스레드. 네트워크가 막혀도 설정과 파일을 맡은 스레드가 기다리지 않게 따로 띄우고, 확인이 끝나면 없앤다.
const UPDATE_THREAD: &str = "dadb-update";

const NEW_VERSION_TITLE: Text = Text::new("새 버전이 나왔습니다", "A new version is available");

/// 창이 뜨고 [`CHECK_DELAY`] 뒤에 한 번, `source`에 새 버전이 있는지 확인해 알린다. 확인하지 못하면 로그에만 남긴다.
pub fn check_later(source: Source, window: &Window, cx: &App) {
    check_with(source, move || source.find_newer(), window, cx);
}

/// `find`로 찾은 새 버전을 알린다.
pub(super) fn check_with(
    source: Source,
    find: impl FnOnce() -> anyhow::Result<Option<Version>> + Send + 'static,
    window: &Window,
    cx: &App,
) {
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(CHECK_DELAY).await;
            if !cx.update(|_, cx| wants_check(cx)).unwrap_or(false) {
                return;
            }
            let Ok(worker) = IoWorker::start_named(UPDATE_THREAD) else {
                return;
            };
            let found = worker.run(find).await;
            let (outcome, version) = match found {
                Some(Ok(Some(version))) => ("newer", Some(version)),
                Some(Ok(None)) => ("latest", None),
                Some(Err(_)) | None => ("failed", None),
            };
            diagnostics::record(Event::UpdateChecked { outcome });
            if let Some(version) = version {
                cx.update(|window, cx| announce(source, version, window, cx))
                    .ok();
            }
        })
        .detach();
}

/// 사용자가 확인을 끄지 않았는지. 설정 파일을 읽지 못했으면 껐는지 알 수 없으므로 확인하지 않는다.
fn wants_check(cx: &App) -> bool {
    let current = AppSettings::get(cx);
    match current.file {
        SettingsFile::Writable => current.settings.update.check,
        SettingsFile::Unread | SettingsFile::Kept(_) | SettingsFile::Unavailable => false,
    }
}

/// 설정 창의 `정보`에도 보이게 두고, 크래시 기록의 알림과 같은 자리에 알린다.
fn announce(source: Source, version: Version, window: &mut Window, cx: &mut App) {
    let text = version.to_string();
    cx.set_global(NewVersion(Arc::new(version)));
    let notification = note(NotificationType::Info, "new-version", text.into())
        .title(NEW_VERSION_TITLE.get())
        .placement(Anchor::BottomRight)
        .action(move |_, _, cx| {
            Button::new("new-version-open")
                .label(tr!("내려받는 곳 열기", "Open download page"))
                .on_click(cx.listener(move |note, _, window, cx| {
                    cx.open_url(&source.download_url());
                    note.dismiss(window, cx);
                }))
        });
    window.push_notification(notification, cx);
}
