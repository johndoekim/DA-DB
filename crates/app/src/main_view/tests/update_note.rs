//! 새 버전 알림과 설정 창의 `정보`(#116). 실제 서버에는 붙지 않는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::bail;
use dadb_config::{SETTINGS_FILE, read_settings};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::confirm_keys::tab_to;
use super::{Fixture, Probes, click, exists, let_settle, open_with, press, settle, shown};
use crate::main_view::MainView;
use crate::main_view::update_note::{CHECK_DELAY, check_with};
use crate::settings::{AppSettings, SettingsFile};
use crate::update::{Source, Version};

const SOURCE: Source = Source::for_test("owner/app");
/// 알림이 나타나는 움직임(0.4초)보다 길다.
const SLIDE_IN: Duration = Duration::from_millis(500);

/// 설정 파일을 `settings`로 두고(없으면 파일 없이) 창을 연 뒤, 설정을 읽을 때까지 기다린다.
fn open(
    cx: &mut TestAppContext,
    settings: Option<&str>,
) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fixture = Fixture::new();
    if let Some(text) = settings {
        std::fs::write(fixture.dir.path().join(SETTINGS_FILE), text).unwrap();
    }
    let (handle, view, _) = open_with(cx, &fixture, Probes::default());
    settle(cx, |cx| {
        cx.update(|cx| AppSettings::get(cx).file != SettingsFile::Unread)
    });
    (handle, view, fixture)
}

/// `answer`를 돌려주는 확인을 시작하고 확인할 때가 지나게 한다. 물었는지를 돌려준다.
fn check(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    answer: anyhow::Result<Option<Version>>,
) -> Arc<AtomicBool> {
    let asked = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&asked);
    cx.update_window(handle, |_, window, cx| {
        let find = move || {
            seen.store(true, Ordering::Relaxed);
            answer
        };
        check_with(SOURCE, find, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!asked.load(Ordering::Relaxed), "창이 뜨자마자 묻지 않는다");
    cx.executor().advance_clock(CHECK_DELAY);
    asked
}

fn newer() -> Option<Version> {
    Version::parse("9.0.0-beta.2")
}

/// 새 버전이 있으면 알리고, 단추는 배포 위치를 연다. 에디터의 포커스는 그대로다.
#[gpui_kit::test]
fn new_version_is_announced(cx: &mut TestAppContext) {
    let (handle, view, _fx) = open(cx, None);
    let asked = check(cx, handle, Ok(newer()));
    settle(cx, |cx| exists(cx, handle, "new-version"));
    assert!(asked.load(Ordering::Relaxed));
    assert_eq!(
        shown(cx, handle, "new-version").as_deref(),
        Some("9.0.0-beta.2")
    );
    let focused = cx
        .update_window(handle, |_, window, cx| {
            view.read(cx).editor(cx).read(cx).is_focused(window, cx)
        })
        .unwrap();
    assert!(focused);

    // 알림이 미끄러져 들어온 뒤에 누른다.
    cx.executor().advance_clock(SLIDE_IN);
    assert!(exists(cx, handle, "new-version-open"));
    click(cx, handle, "new-version-open");
    cx.run_until_parked();
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/owner/app/releases")
    );
}

/// 새 버전이 없거나 확인하지 못하면 아무것도 보이지 않는다.
#[gpui_kit::test]
fn nothing_is_shown_without_new_version(cx: &mut TestAppContext) {
    let (handle, _, _fx) = open(cx, None);
    for answer in [Ok(None), Err(anyhow::anyhow!("끊김"))] {
        let asked = check(cx, handle, answer);
        settle(cx, |_| asked.load(Ordering::Relaxed));
        let_settle(cx);
        assert!(!exists(cx, handle, "new-version"));
    }
}

/// 껐으면 묻지 않는다.
#[gpui_kit::test]
fn check_can_be_turned_off(cx: &mut TestAppContext) {
    let (handle, _, _fx) = open(cx, Some("version = 3\n[update]\ncheck = false\n"));
    cx.update(|cx| assert_eq!(AppSettings::get(cx).file, SettingsFile::Writable));
    let asked = check(cx, handle, bail_if_asked());
    let_settle(cx);
    assert!(!asked.load(Ordering::Relaxed));
}

/// 껐는지 알 수 없으면(설정 파일이 깨짐, 아직 읽지 못함, 설정 폴더가 없음) 묻지 않는다. 그때 화면의 값은 기본값(켬)이다.
#[gpui_kit::test]
fn unknown_choice_is_not_asked(cx: &mut TestAppContext) {
    let (handle, _, _fx) = open(cx, Some("깨진 파일"));
    let broken = cx.update(|cx| AppSettings::get(cx).file);
    assert!(matches!(broken, SettingsFile::Kept(_)), "{broken:?}");
    for file in [broken, SettingsFile::Unread, SettingsFile::Unavailable] {
        cx.update(|cx| {
            cx.global_mut::<AppSettings>().file = file;
            assert!(AppSettings::get(cx).settings.update.check);
        });
        let asked = check(cx, handle, bail_if_asked());
        let_settle(cx);
        assert!(!asked.load(Ordering::Relaxed), "{file:?}");
    }
}

fn bail_if_asked() -> anyhow::Result<Option<Version>> {
    bail!("묻지 않아야 한다")
}

/// `정보`에서 버전을 보고 복사한다. 배포 위치가 없는 빌드에는 새 버전 확인과 링크가 없다.
#[gpui_kit::test]
fn about_shows_and_copies_version(cx: &mut TestAppContext) {
    let (handle, _, _fx) = open(cx, None);
    click(cx, handle, "settings-open");
    click(cx, handle, "settings-section-about");
    cx.run_until_parked();
    let version = shown(cx, handle, "settings-about-version").unwrap();
    assert_eq!(version, env!("CARGO_PKG_VERSION"));
    for hidden in [
        "settings-update-check",
        "settings-feedback",
        "settings-new-version",
    ] {
        assert!(!exists(cx, handle, hidden), "{hidden}");
    }

    click(cx, handle, "settings-about-copy");
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap();
    assert!(
        copied.starts_with(&format!("DA-DB {version}\n")),
        "{copied}"
    );
    assert!(copied.contains("OS: "), "{copied}");
}

/// 배포 위치가 있는 빌드에서는 새 버전과 링크가 보이고, 확인을 끄고 저장하면 파일에 남는다.
#[gpui_kit::test]
fn about_links_and_turns_check_off(cx: &mut TestAppContext) {
    let (handle, view, fx) = open(cx, None);
    check(cx, handle, Ok(newer()));
    settle(cx, |cx| exists(cx, handle, "new-version"));
    click(cx, handle, "settings-open");
    let form = cx
        .update(|cx| view.read(cx).settings_form.as_ref().unwrap().upgrade())
        .unwrap();
    form.update(cx, |form, cx| form.set_source(SOURCE, cx));
    click(cx, handle, "settings-section-about");
    cx.run_until_parked();
    let text = shown(cx, handle, "settings-new-version").unwrap();
    assert!(text.contains("9.0.0-beta.2"), "{text}");

    // 링크는 키보드로도 연다. 복사 단추 다음이 링크다.
    tab_to(cx, handle, "settings-about-copy");
    press(cx, handle, "tab");
    press(cx, handle, "enter");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/owner/app/issues")
    );

    click(cx, handle, "settings-update-check");
    click(cx, handle, "settings-save");
    settle(cx, |cx| !exists(cx, handle, "settings-save"));
    assert!(!read_settings(fx.dir.path()).settings.update.check);
}
