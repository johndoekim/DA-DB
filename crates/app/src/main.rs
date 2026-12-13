#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cancel_gate;
mod cancel_probe;
mod catalog_model;
mod catalog_session;
mod catalog_tree;
mod cell_edit;
mod cell_range;
mod completion;
mod completion_items;
mod confirm_dialog;
mod connection_dialog;
mod connection_panel;
mod connection_store;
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
mod history_recorder;
mod history_view;
mod history_writer;
mod host_key_dialog;
mod import_dialog;
mod io_worker;
mod live;
mod local_zone;
mod main_view;
mod object_panel;
mod panel_rows;
mod probe_connect;
mod probe_file;
mod query_state;
mod result_budget;
mod result_filter;
mod result_panel;
mod row_view;
mod run_guard;
mod runtime;
#[cfg(feature = "frame-probe")]
mod scroll_probe;
mod session;
mod settings;
mod settings_dialog;
mod sql_editor;
mod sql_file;
mod sql_tab;
mod sql_workspace;
mod startup_probe;
mod theme;
#[cfg(feature = "frame-probe")]
mod thread_usage;
mod tunnel;
mod value_panel;

use std::path::PathBuf;
use std::sync::Arc;

use dadb_config::Keychain;
use gpui_kit::{App, AppContext as _, TitlebarOptions, WindowOptions};

use crate::cancel_probe::CANCEL_PROBE_ENV;
use crate::connection_store::CONFIG_DIR_ENV;
use crate::main_view::{MainView, Probes, Storage};
use crate::probe_connect::{
    PROBE_CONNECT_ENV, PROBE_EXPAND_ENV, PROBE_PASSWORD_ENV, PROBE_TLS_ENV, parse_probe_expand,
    parse_probe_targets, parse_probe_tls,
};
use crate::startup_probe::{STARTUP_PROBE_ENV, probe_path};
use crate::theme::{PROBE_THEME_ENV, parse_probe_theme};
use crate::tunnel::SshOpener;

const WINDOW_TITLE: &str = "DA-DB";

/// 창을 열지 못했을 때의 종료 코드.
const STARTUP_FAILURE_EXIT_CODE: i32 = 1;

/// DBeaver 가져오기(#74)가 처음 읽을 폴더를 바꾸는 환경변수. 화면 캡처가 테스트용 DBeaver 폴더를 넘긴다.
const DBEAVER_DIR_ENV: &str = "DADB_DBEAVER_DIR";

fn main() {
    let dirs = DirLookup::start();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            if let Err(err) = open_main_window(dirs, cx) {
                report_startup_failure(&err);
                // 창이 열리기 전이라 정리할 것이 없다. `cx.quit()`으로 끝내면 종료 코드가 0이고, `run`이
                // 돌아오지 않는 OS(macOS)도 있어 여기서 끝낸다(#6 최종 검토 M-4).
                std::process::exit(STARTUP_FAILURE_EXIT_CODE);
            }
        });
}

/// 시작할 때 찾는 OS 폴더.
#[derive(Clone)]
struct FoundDirs {
    /// 설정 폴더.
    config: Option<PathBuf>,
    /// DBeaver 데이터 폴더(#74).
    dbeaver: Option<PathBuf>,
}

/// 환경변수로 받은 폴더(없거나 비었으면 `None`).
fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// 환경변수로 받지 않은 폴더를 OS에서 찾는다.
fn find_dirs(config: Option<PathBuf>, dbeaver: Option<PathBuf>) -> FoundDirs {
    FoundDirs {
        config: config.or_else(dadb_config::default_config_dir),
        dbeaver: dbeaver.or_else(dadb_config::default_dbeaver_dir),
    }
}

/// 설정 폴더와 DBeaver 폴더 찾기. OS 폴더는 처음 찾을 때 몇 ms가 걸려(Windows 셸 API) GPUI를 띄우는 동안 다른
/// 스레드에서 찾는다(#72).
enum DirLookup {
    /// 환경변수로 모두 받았거나, 스레드를 띄우지 못해 바로 찾은 폴더.
    Ready(FoundDirs),
    Finding {
        handle: std::thread::JoinHandle<FoundDirs>,
        /// 스레드가 멈췄을 때 다시 찾을 환경변수 값.
        given: FoundDirs,
    },
}

impl DirLookup {
    fn start() -> Self {
        let given = FoundDirs {
            config: env_dir(CONFIG_DIR_ENV),
            dbeaver: env_dir(DBEAVER_DIR_ENV),
        };
        if given.config.is_some() && given.dbeaver.is_some() {
            return Self::Ready(given);
        }
        let (config, dbeaver) = (given.config.clone(), given.dbeaver.clone());
        match std::thread::Builder::new()
            .name("dadb-config-dir".into())
            .spawn(move || find_dirs(config, dbeaver))
        {
            Ok(handle) => Self::Finding { handle, given },
            Err(_) => Self::Ready(find_dirs(given.config, given.dbeaver)),
        }
    }

    fn finish(self) -> FoundDirs {
        match self {
            Self::Ready(dirs) => dirs,
            // 찾다가 멈췄으면(패닉) 여기서 다시 찾는다.
            Self::Finding { handle, given } => handle
                .join()
                .unwrap_or_else(|_| find_dirs(given.config, given.dbeaver)),
        }
    }
}

fn open_main_window(dirs: DirLookup, cx: &mut App) -> anyhow::Result<()> {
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
        expand: parse_probe_expand(std::env::var(PROBE_EXPAND_ENV).ok().as_deref()),
        cancel: probe_path(std::env::var_os(CANCEL_PROBE_ENV)),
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
            }
        }),
    };
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(WINDOW_TITLE.into()),
            ..TitlebarOptions::default()
        }),
        window_bounds: probe_window_bounds(&probes, cx),
        ..WindowOptions::default()
    };
    // 저장된 연결은 드라이버 id로 드라이버를 찾는다. 새 연결은 목록의 첫 드라이버(PostgreSQL)로 만든다.
    let drivers: Vec<Arc<dyn dadb_core::Driver>> =
        dadb_drivers::drivers().into_iter().map(Arc::from).collect();
    anyhow::ensure!(!drivers.is_empty(), "켜진 드라이버가 없다");
    let FoundDirs {
        config: config_dir,
        dbeaver,
    } = dirs.finish();
    let storage = Storage {
        config_dir: config_dir.clone(),
        keychain: Arc::new(Keychain::platform()),
        tunnels: Arc::new(SshOpener { config_dir }),
        // Windows는 보통 환경 변수 `USERPROFILE`만 읽고, 없을 때만 Win32 API를 부른다(셸 API는 부르지 않는다).
        home: std::env::home_dir(),
        dbeaver,
    };
    gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| MainView::new(window, cx, probes, drivers, storage))
    })?;
    Ok(())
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
    format!("창을 열지 못했습니다: {err:#}")
}

/// 시작 실패를 알린다. release 빌드에는 콘솔이 없어 표준 에러가 보이지 않으므로 Windows에서는 메시지 상자를
/// 띄운다. 로그 파일은 로깅 크레이트를 정할 때 다시 본다.
#[expect(
    clippy::print_stderr,
    reason = "로깅 크레이트를 정하기 전까지 콘솔에서 띄운 경우에는 표준 에러로 알린다"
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
    use super::startup_failure_text;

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
