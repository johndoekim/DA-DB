#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alter_dialog;
mod backup;
mod backup_dialog;
mod build_info;
mod cancel_gate;
mod cancel_probe;
mod catalog_model;
mod catalog_session;
mod catalog_tree;
mod cell_edit;
mod cell_range;
mod choice;
mod column_layout;
mod compare_view;
mod completion;
mod completion_items;
mod confirm_dialog;
mod conflict_dialog;
mod connection_dialog;
mod connection_panel;
mod connection_store;
mod copy_dialog;
mod csv_file;
mod csv_import;
mod definition;
mod diagnostics;
mod diagram_view;
mod dialog_style;
mod driver_choice;
mod export;
mod export_dialog;
#[cfg(test)]
mod fake_driver;
#[cfg(test)]
mod fake_result;
#[cfg(test)]
mod fake_tunnel;
mod folder_dialog;
mod fonts;
mod history_recorder;
mod history_view;
mod history_writer;
mod host_key_dialog;
mod import_dialog;
mod import_feed;
mod inquiry;
mod io_worker;
mod kit;
mod language;
mod linked_rows;
mod live;
mod local_zone;
mod main_view;
mod maintenance_dialog;
mod note;
mod object_dialog;
mod object_panel;
mod output_file;
mod panel_layout;
mod panel_rows;
mod parameter_dialog;
mod pick_list;
mod plan_view;
mod probe_connect;
mod probe_file;
mod query_state;
mod refresh_interval;
mod result_budget;
mod result_filter;
mod result_panel;
mod row_view;
mod run_guard;
mod run_text;
mod runtime;
#[cfg(feature = "frame-probe")]
mod scroll_probe;
mod server_names;
mod server_search;
mod server_status_view;
mod session;
mod sessions_view;
mod settings;
mod settings_dialog;
mod shortcuts;
mod single_line;
mod skim;
mod snippet_fill;
mod sql_editor;
mod sql_file;
mod sql_tab;
mod sql_workspace;
mod startup_probe;
mod tab_item;
mod table_dialog;
mod task_dialog;
mod task_list;
#[cfg(test)]
mod test_window;
mod theme;
#[cfg(feature = "frame-probe")]
mod thread_usage;
mod transfer;
mod tunnel;
mod update;
mod value_panel;
mod view_reuse;
mod window_place;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use dadb_config::{
    Keychain, LanguageSetting, LoadedLayout, SettingsProblem, ThemeSetting, WindowLayout,
    read_layout, read_settings,
};
use dadb_core::{tr, tr_format};
use gpui_kit::{App, AppContext as _, AsyncApp, TitlebarOptions, WindowOptions};

use crate::cancel_probe::{CANCEL_PROBE_ENV, CANCEL_PROBE_SQL_ENV, CancelProbe, cancel_sql};
use crate::connection_store::{CONFIG_DIR_ENV, DbeaverDir};
use crate::diagnostics::Event;
use crate::language::{PROBE_LANGUAGE_ENV, parse_probe_language, startup_language};
use crate::main_view::{MainView, Probes, Storage};
use crate::probe_connect::{
    PROBE_CONNECT_ENV, PROBE_DRIVER_ENV, PROBE_EXPAND_ENV, PROBE_PASSWORD_ENV, PROBE_TLS_ENV,
    parse_probe_expand, parse_probe_targets, parse_probe_tls,
};
use crate::startup_probe::{STARTUP_PROBE_ENV, probe_path};
use crate::theme::{PROBE_THEME_ENV, parse_probe_theme};
use crate::tunnel::SshOpener;
use crate::window_place::{first_place, place, screens};

const WINDOW_TITLE: &str = "DA-DB";

/// 창을 열지 못했을 때의 종료 코드.
const STARTUP_FAILURE_EXIT_CODE: i32 = 1;

/// DBeaver 가져오기(#74)가 처음 읽을 폴더를 바꾸는 환경변수. 화면 캡처가 테스트용 DBeaver 폴더를 넘긴다.
const DBEAVER_DIR_ENV: &str = "DADB_DBEAVER_DIR";

/// 크래시 기록(#115)을 실제 앱에서 확인하려고 일부러 패닉하는 환경변수. `ui`면 화면을 그리는 스레드에서, `other`면 다른
/// 스레드에서 낸다. 그 밖의 값이면 아무 일도 하지 않는다.
const PROBE_PANIC_ENV: &str = "DADB_PROBE_PANIC";

/// 창이 뜬 뒤 일부러 패닉하기까지의 시간.
const PROBE_PANIC_DELAY: Duration = Duration::from_secs(2);

/// 앱을 끝낼 때 로그를 다 쓰기를 기다리는 한도. 앱을 끝내는 일이 늦어지지 않게 짧게 둔다.
const LOG_FLUSH_WAIT: Duration = Duration::from_millis(100);

fn main() {
    #[cfg(windows)]
    mark_running();
    diagnostics::install(find_config_dir);
    diagnostics::record(Event::started());
    let config_dir = ConfigDirLookup::start();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            kit::init(cx);
            cx.on_app_quit(|_| {
                diagnostics::record(Event::Stopped);
                diagnostics::flush(LOG_FLUSH_WAIT);
                std::future::ready(())
            })
            .detach();
            if let Err(err) = open_main_window(config_dir, cx) {
                fail_startup(&err);
            }
        });
}

/// 시작 실패를 알리고 앱을 끝낸다. 창이 열리기 전이라 정리할 것이 없다. `cx.quit()`으로 끝내면 종료 코드가 0이고,
/// `run`이 돌아오지 않는 OS(macOS)도 있어 여기서 끝낸다(#6 최종 검토 M-4).
fn fail_startup(err: &anyhow::Error) -> ! {
    diagnostics::record(Event::WindowFailed);
    diagnostics::flush(LOG_FLUSH_WAIT);
    report_startup_failure(err);
    std::process::exit(STARTUP_FAILURE_EXIT_CODE);
}

/// 설정 폴더 찾기와 첫 화면에 쓸 파일(화면 배치, 언어) 읽기. OS 설정 폴더는 처음 찾을 때 몇 ms가 걸려(Windows 셸
/// API) GPUI를 띄우는 동안 다른 스레드에서 찾는다(#72). 같은 스레드가 화면 배치 파일과 언어 설정도 읽어 첫 화면부터
/// 남긴 패널 너비(#85)와 고른 언어(#152)로 그린다.
enum ConfigDirLookup {
    /// 스레드를 띄우지 못해 바로 찾고 읽은 것.
    Ready(StartupConfig),
    Finding {
        /// 찾은 설정 폴더. 찾자마자 보낸다.
        dir: Receiver<Option<PathBuf>>,
        /// 그 폴더의 화면 배치와 언어 설정. 폴더를 찾은 뒤에 읽어 보낸다.
        first: Receiver<FirstScreen>,
        /// 환경변수로 받은 폴더. 스레드가 멈췄으면(패닉) 이것으로 다시 찾는다.
        given: Option<PathBuf>,
    },
}

/// 첫 화면에 쓸 파일을 기다리는 한도. 작은 파일 둘이라 보통 1 ms 안에 읽는다. 설정 폴더가 느리거나 끊긴 네트워크 폴더(로밍
/// 프로필)여도 창을 늦게 열지 않으려는 것이다(#85 최종 검토).
const FIRST_SCREEN_WAIT: Duration = Duration::from_millis(200);

/// 시작할 때 설정 폴더에서 얻은 것.
struct StartupConfig {
    dir: Option<PathBuf>,
    first: FirstScreen,
}

/// 첫 화면을 그리기 전에 읽는 것.
#[derive(Debug, Clone, Default, PartialEq)]
struct FirstScreen {
    layout: LoadedLayout,
    language: LanguageSetting,
    theme: ThemeSetting,
}

impl FirstScreen {
    /// `dir`의 화면 배치와 언어, 테마 설정을 읽는다. 설정 파일의 나머지는 창이 뜬 뒤에 읽는다(`settings::load_settings`).
    fn read(dir: &Path) -> Self {
        let settings = read_settings(dir).settings;
        Self {
            layout: read_layout(dir),
            language: settings.language,
            theme: settings.display.theme,
        }
    }
}

impl ConfigDirLookup {
    fn start() -> Self {
        let given = given_config_dir();
        let for_thread = given.clone();
        let (dir_sender, dir) = mpsc::channel();
        let (first_sender, first) = mpsc::channel();
        match std::thread::Builder::new()
            .name("dadb-config-dir".into())
            .spawn(move || {
                let dir = config_dir(for_thread);
                let _ = dir_sender.send(dir.clone());
                if let Some(dir) = dir {
                    let _ = first_sender.send(FirstScreen::read(&dir));
                }
            }) {
            Ok(_) => Self::Finding { dir, first, given },
            Err(_) => Self::Ready(startup_config(given)),
        }
    }

    fn finish(self) -> StartupConfig {
        match self {
            Self::Ready(config) => config,
            Self::Finding { dir, first, given } => match dir.recv() {
                Ok(dir) => {
                    let first = wait_first_screen(dir.is_some(), &first, FIRST_SCREEN_WAIT);
                    StartupConfig { dir, first }
                }
                // 찾다가 멈췄으면(패닉) 여기서 다시 찾는다.
                Err(_) => startup_config(given),
            },
        }
    }
}

/// 환경변수로 받은 설정 폴더.
fn given_config_dir() -> Option<PathBuf> {
    std::env::var_os(CONFIG_DIR_ENV)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// 크래시 기록을 쓸 설정 폴더. 창을 열기 전에 난 패닉도 남기려고, 앱이 찾아 둔 폴더를 쓰지 않고 다시 찾는다.
fn find_config_dir() -> Option<PathBuf> {
    config_dir(given_config_dir())
}

/// 설정 폴더: 받은 폴더, 없으면 OS 폴더.
fn config_dir(given: Option<PathBuf>) -> Option<PathBuf> {
    given.or_else(dadb_config::default_config_dir)
}

/// 설정 폴더를 찾고 그 안의 화면 배치와 언어 설정을 읽는다(시작 스레드를 쓰지 못할 때).
fn startup_config(given: Option<PathBuf>) -> StartupConfig {
    let dir = config_dir(given);
    let first = dir
        .as_deref()
        .map_or_else(FirstScreen::default, FirstScreen::read);
    StartupConfig { dir, first }
}

/// 시작 스레드가 읽는 화면 배치와 언어 설정을 `limit`까지 기다린다. 늦거나 읽다 멈췄으면 처음 값(언어는 OS를 따름)으로
/// 그리고, 화면 배치는 읽지 못한 파일로 보아 그 실행에서는 쓰지 않는다. 설정 폴더가 없으면 읽을 파일도 없다.
fn wait_first_screen(has_dir: bool, first: &Receiver<FirstScreen>, limit: Duration) -> FirstScreen {
    if !has_dir {
        return FirstScreen::default();
    }
    first.recv_timeout(limit).unwrap_or(FirstScreen {
        layout: LoadedLayout {
            layout: dadb_config::UiLayout::default(),
            problem: Some(SettingsProblem::Unreadable),
        },
        language: LanguageSetting::System,
        theme: ThemeSetting::System,
    })
}

/// 화면 글의 언어를 정한다. 글을 만들기 전에 부른다.
fn choose_language(setting: LanguageSetting) {
    let fixed = parse_probe_language(std::env::var(PROBE_LANGUAGE_ENV).ok().as_deref());
    dadb_core::set_language(startup_language(fixed, setting, sys_locale::get_locale));
    kit::follow_language();
}

/// DBeaver 가져오기가 처음 읽을 폴더. 환경변수로 받지 않았으면 OS 폴더이고, 대화상자를 열 때 찾는다(시작할 때는
/// 찾지 않는다).
fn dbeaver_dir() -> DbeaverDir {
    std::env::var_os(DBEAVER_DIR_ENV)
        .filter(|dir| !dir.is_empty())
        .map_or(DbeaverDir::Os, |dir| DbeaverDir::Given(PathBuf::from(dir)))
}

/// 앱 창을 연다. 창을 열기 전에 난 오류는 돌려주고, 여는 동안 난 오류는 [`fail_startup`]으로 끝낸다.
fn open_main_window(config_dir: ConfigDirLookup, cx: &mut App) -> anyhow::Result<()> {
    // 측정용 환경변수는 여기서만 읽는다. 뷰는 설정을 인자로 받아 테스트에서 환경에 휘둘리지 않는다.
    let probes = Probes {
        startup: probe_path(std::env::var_os(STARTUP_PROBE_ENV)),
        connect: std::env::var(PROBE_CONNECT_ENV)
            .ok()
            .and_then(|targets| {
                let password = std::env::var(PROBE_PASSWORD_ENV).unwrap_or_default();
                let tls = parse_probe_tls(std::env::var(PROBE_TLS_ENV).ok().as_deref())?;
                let mut configs = parse_probe_targets(&targets, &password)?;
                for config in &mut configs {
                    if let dadb_core::Target::Network(network) = &mut config.target {
                        network.tls = tls.clone();
                    }
                }
                Some(configs)
            })
            .unwrap_or_default(),
        driver: std::env::var(PROBE_DRIVER_ENV)
            .ok()
            .filter(|id| !id.is_empty()),
        expand: parse_probe_expand(std::env::var(PROBE_EXPAND_ENV).ok().as_deref()),
        cancel: probe_path(std::env::var_os(CANCEL_PROBE_ENV)).map(|path| CancelProbe {
            path,
            sql: cancel_sql(std::env::var(CANCEL_PROBE_SQL_ENV).ok()),
        }),
        theme: parse_probe_theme(std::env::var(PROBE_THEME_ENV).ok().as_deref()),
        #[cfg(feature = "frame-probe")]
        scroll: probe_path(std::env::var_os(scroll_probe::SCROLL_PROBE_ENV)).map(|path| {
            scroll_probe::ScrollProbe {
                path,
                window_size: scroll_probe::window_size(
                    std::env::var_os(scroll_probe::SCROLL_PROBE_WINDOW_ENV).as_deref(),
                ),
                scenarios: scroll_probe::scenarios(
                    std::env::var_os(scroll_probe::SCROLL_PROBE_SCENARIOS_ENV).as_deref(),
                ),
                sql: scroll_probe::probe_sql(
                    std::env::var_os(scroll_probe::SCROLL_PROBE_SQL_ENV).as_deref(),
                ),
                throttling: scroll_probe::throttling_request(
                    std::env::var_os(scroll_probe::SCROLL_PROBE_THROTTLE_ENV).as_deref(),
                ),
                panel: scroll_probe::probe_panel(
                    std::env::var_os(scroll_probe::SCROLL_PROBE_PANEL_ENV).as_deref(),
                ),
                skim: scroll_probe::skim_request(
                    std::env::var_os(scroll_probe::SCROLL_PROBE_SKIM_ENV).as_deref(),
                ),
                mmcss: scroll_probe::mmcss_request(
                    std::env::var_os(scroll_probe::SCROLL_PROBE_MMCSS_ENV).as_deref(),
                ),
            }
        }),
    };
    // 저장된 연결은 드라이버 id로 드라이버를 찾는다. 새 연결은 목록의 첫 드라이버(PostgreSQL)로 만든다.
    let drivers: Vec<Arc<dyn dadb_core::Driver>> =
        dadb_drivers::drivers().into_iter().map(Arc::from).collect();
    let StartupConfig {
        dir: config_dir,
        first: FirstScreen {
            layout,
            language,
            theme,
        },
    } = config_dir.finish();
    choose_language(language);
    anyhow::ensure!(
        !drivers.is_empty(),
        "{}",
        tr!("켜진 드라이버가 없습니다", "No drivers are enabled")
    );
    let options = window_options(&probes, layout.layout.window, cx);
    let log_dir = config_dir.clone();
    let storage = Storage {
        config_dir: config_dir.clone(),
        keychain: Arc::new(Keychain::platform()),
        tunnels: Arc::new(SshOpener { config_dir }),
        // Windows는 보통 환경 변수 `USERPROFILE`만 읽고, 없을 때만 Win32 API를 부른다(셸 API는 부르지 않는다).
        home: std::env::home_dir(),
        dbeaver: dbeaver_dir(),
        layout,
        theme,
    };
    // 창은 이벤트 루프의 다음 차례에 열린다. 작업을 버리면 창이 열리지 않으므로 끝까지 기다린다(#129).
    let opening = gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| MainView::new(window, cx, probes, drivers, storage))
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        // 창이 뜬 뒤에 로그 파일을 연다. 시작 시간에 더하지 않으려는 것이다. 그때까지의 사건은 줄에 있다.
        diagnostics::open(log_dir);
        if let Err(err) = opened {
            fail_startup(&err);
        }
        panic_if_asked(cx).await;
    })
    .detach();
    Ok(())
}

/// [`PROBE_PANIC_ENV`]를 받았으면 잠시 뒤 패닉한다.
async fn panic_if_asked(cx: &AsyncApp) {
    match std::env::var(PROBE_PANIC_ENV).as_deref() {
        Ok("ui") => {
            cx.background_executor().timer(PROBE_PANIC_DELAY).await;
            probe_panic();
        }
        Ok("other") => {
            std::thread::spawn(|| {
                std::thread::sleep(PROBE_PANIC_DELAY);
                probe_panic();
            });
        }
        _ => {}
    }
}

/// 글자를 잘못 자른 패닉을 낸다. 메시지에 그 글자가 들어 있어, 기록에서 빠지는지 볼 수 있다.
fn probe_panic() {
    let value = String::from('값');
    std::hint::black_box(&value[std::hint::black_box(1)..]);
}

/// 창을 열 자리와 제목. 앞 실행이 남긴 자리(`saved`, #147)가 있으면 지금 모니터에 맞춰 쓰고, 없으면 주 모니터의 가운데에
/// 연다. 스크롤 측정은 늘 정해진 크기로 연다.
fn window_options(probes: &Probes, saved: Option<WindowLayout>, cx: &App) -> WindowOptions {
    let probe = probe_window_bounds(probes, cx);
    let place = if probe.is_none() {
        let screens = screens(cx);
        saved
            .and_then(|saved| place(&saved, &screens))
            .or_else(|| first_place(&screens))
    } else {
        None
    };
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(WINDOW_TITLE.into()),
            ..TitlebarOptions::default()
        }),
        window_bounds: probe.or(place.map(|place| place.bounds)),
        display_id: place.map(|place| place.display),
        ..WindowOptions::default()
    }
}

/// 스크롤 측정이면 창을 정해진 크기로 화면 가운데에 연다. 아니면 기본 크기다.
#[cfg(feature = "frame-probe")]
fn probe_window_bounds(probes: &Probes, cx: &App) -> Option<gpui_kit::WindowBounds> {
    let (width, height) = probes.scroll.as_ref()?.window_size;
    let size = gpui_kit::size(gpui_kit::px(width), gpui_kit::px(height));
    Some(gpui_kit::WindowBounds::Windowed(
        gpui_kit::Bounds::centered(None, size, cx),
    ))
}

#[cfg(not(feature = "frame-probe"))]
fn probe_window_bounds(_: &Probes, _: &App) -> Option<gpui_kit::WindowBounds> {
    None
}

/// 시작 실패를 알리는 문구. 원인을 모두 잇는다. 창 열기와 드라이버 목록의 오류만 오므로 비밀값이 없다.
fn startup_failure_text(err: &anyhow::Error) -> String {
    tr_format!(
        "창을 열지 못했습니다: {err:#}",
        "Could not open the window: {err:#}"
    )
}

/// 시작 실패를 알린다. release 빌드에는 콘솔이 없어 표준 에러가 보이지 않으므로 Windows에서는 메시지 상자를
/// 띄운다. 로그에는 원인 글을 넣지 않고 실패했다는 것만 남긴다(#115).
#[expect(
    clippy::print_stderr,
    reason = "콘솔에서 띄운 경우에는 표준 에러로 알린다. 로그에는 원인 글을 남기지 않는다"
)]
fn report_startup_failure(err: &anyhow::Error) {
    let text = startup_failure_text(err);
    eprintln!("{text}");
    #[cfg(windows)]
    if error_box(std::env::var_os(NO_ERROR_BOX_ENV)) == ErrorBox::Show {
        show_error_box(WINDOW_TITLE, &text);
    }
}

/// 값이 있으면 시작 실패를 메시지 상자 없이 알린다. 측정 스크립트가 넘긴다. 상자는 확인을 누를 때까지 앱을
/// 붙잡아서, 스크립트가 종료 코드로 실패를 바로 알지 못하고 상자만 띄운 프로세스를 재게 된다(#26 최종 검토).
#[cfg(windows)]
const NO_ERROR_BOX_ENV: &str = "DADB_NO_ERROR_BOX";

/// 시작 실패를 메시지 상자로도 알릴지.
#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
enum ErrorBox {
    Show,
    Skip,
}

/// [`NO_ERROR_BOX_ENV`]의 값으로 정한다. 값이 없거나 비어 있으면 띄운다.
#[cfg(windows)]
fn error_box(value: Option<std::ffi::OsString>) -> ErrorBox {
    if value.is_some_and(|value| !value.is_empty()) {
        ErrorBox::Skip
    } else {
        ErrorBox::Show
    }
}

/// 앱이 떠 있는 동안 두는 뮤텍스의 이름. 설치·제거 프로그램이 이것을 보면 멈추고 앱을 닫아 달라고 한다
/// (`packaging/windows/dadb.iss`의 `AppMutex`, #113).
///
/// 설치 프로그램이 앱을 대신 닫게 하지 않는다. Windows를 거쳐 닫으면 저장이나 커밋을 묻는 창 없이 끝나
/// 커밋하지 않은 트랜잭션을 잃는다.
#[cfg(windows)]
const RUNNING_MUTEX: &str = "DA-DB-running";

/// [`RUNNING_MUTEX`]를 만든다. 핸들은 닫지 않는다. 프로세스가 끝나면 Windows가 닫고, 마지막 핸들이 닫히면 이름도 없어진다.
/// 여러 개를 띄우면 같은 뮤텍스를 함께 연다. 만들지 못해도 앱은 그대로 뜬다.
#[cfg(windows)]
fn mark_running() {
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::HSTRING;

    // SAFETY: 이름은 이 호출 동안 살아 있는 NUL로 끝나는 UTF-16(`HSTRING`)이고, 보안 속성은 기본값이다.
    let _ = unsafe { CreateMutexW(None, false, &HSTRING::from(RUNNING_MUTEX)) };
}

/// 오류 메시지 상자를 띄우고 확인을 누를 때까지 기다린다.
///
/// 다른 스레드에서 띄우고 기다린다. 메인 스레드에서 띄우면 상자의 모달 루프가 메인 스레드로 온 GPUI 작업을
/// 돌리는데, 그때 `run` 콜백이 App을 빌리고 있어 그 작업이 App을 다시 빌리면 패닉한다(#26 최종 검토).
#[cfg(windows)]
fn show_error_box(title: &str, text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    use windows::core::HSTRING;

    let (title, text) = (HSTRING::from(title), HSTRING::from(text));
    let shown = std::thread::Builder::new()
        .name("dadb-error-box".into())
        .spawn(move || {
            // SAFETY: 두 문자열은 이 호출 동안 살아 있는 NUL로 끝나는 UTF-16(`HSTRING`)이고, 부모 창은 없다.
            unsafe {
                MessageBoxW(None, &text, &title, MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
            }
        });
    // 스레드를 만들지 못하면 상자 없이 끝낸다. 표준 에러에는 이미 썼다.
    if let Ok(shown) = shown {
        let _ = shown.join();
    }
}

#[cfg(test)]
mod tests {
    use dadb_config::{LAYOUT_FILE, LanguageSetting, PanelFold, SETTINGS_FILE, ThemeSetting};

    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use dadb_config::SettingsProblem;

    use super::{FirstScreen, startup_config, startup_failure_text, wait_first_screen};

    /// 이름이 어긋나면 앱이 떠 있어도 설치 프로그램이 모르고 파일을 바꾸려 한다.
    #[cfg(windows)]
    #[test]
    fn installer_looks_for_running_mutex() {
        let installer = include_str!("../../../packaging/windows/dadb.iss");
        let names: Vec<_> = installer
            .lines()
            .filter_map(|line| line.strip_prefix("AppMutex="))
            .collect();
        assert_eq!(names, [super::RUNNING_MUTEX]);
    }

    /// 받은 설정 폴더의 화면 배치 파일과 언어 설정을 시작 스레드에서 읽는다.
    #[test]
    fn startup_config_reads_layout_and_language() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(LAYOUT_FILE),
            "version = 1\n[connection_panel]\nwidth = 410\ncollapsed = true\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join(SETTINGS_FILE),
            "version = 8\n[ui]\nlanguage = \"en\"\n[display]\ntheme = \"dark\"\n",
        )
        .unwrap();
        let config = startup_config(Some(dir.path().to_owned()));
        let layout = config.first.layout;
        assert_eq!(config.first.language, LanguageSetting::English);
        assert_eq!(config.first.theme, ThemeSetting::Dark);
        assert_eq!(config.dir.as_deref(), Some(dir.path()));
        assert_eq!(layout.problem, None);
        assert_eq!(layout.layout.connection_panel.width, Some(410));
        assert_eq!(layout.layout.connection_panel.fold, PanelFold::Collapsed);
    }

    /// 첫 화면에 쓸 파일이 한도 안에 오면 그것을 쓴다. 늦으면 한도에서 멈추고 처음 값을 쓰며, 화면 배치는 그 실행에서
    /// 쓰지 않는다(읽지 못한 파일). 설정 폴더가 없으면 기다리지 않는다.
    #[test]
    fn first_screen_wait_is_bounded() {
        let (sender, first) = mpsc::channel();
        let mut read = FirstScreen {
            language: LanguageSetting::Korean,
            ..FirstScreen::default()
        };
        read.layout.layout.connection_panel.width = Some(410);
        sender.send(read.clone()).unwrap();
        assert_eq!(
            wait_first_screen(true, &first, Duration::from_secs(5)),
            read
        );

        let start = Instant::now();
        let late = wait_first_screen(true, &first, Duration::from_millis(50));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(late.layout.problem, Some(SettingsProblem::Unreadable));
        assert_eq!(late.layout.layout, dadb_config::UiLayout::default());
        assert_eq!(late.language, LanguageSetting::System);

        let start = Instant::now();
        assert_eq!(
            wait_first_screen(false, &first, Duration::from_secs(5)),
            FirstScreen::default()
        );
        assert!(start.elapsed() < Duration::from_secs(1));
        drop(sender);
    }

    #[cfg(windows)]
    #[test]
    fn error_box_is_skipped_only_with_value() {
        use super::{ErrorBox, error_box};

        assert_eq!(error_box(None), ErrorBox::Show);
        assert_eq!(error_box(Some("".into())), ErrorBox::Show);
        assert_eq!(error_box(Some("1".into())), ErrorBox::Skip);
    }

    #[test]
    fn startup_failure_text_shows_causes() {
        let err = anyhow::anyhow!("디스플레이 없음").context("창 만들기 실패");

        assert_eq!(
            startup_failure_text(&err),
            "창을 열지 못했습니다: 창 만들기 실패: 디스플레이 없음"
        );
    }
}
