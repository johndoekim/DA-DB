#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cancel_gate;
mod cancel_probe;
#[allow(
    dead_code,
    reason = "Task #24 3단계: 트리 화면(4단계)과 새로고침 메뉴(5단계)가 쓸 것을 먼저 만들었다. 그 단계에서 지운다"
)]
mod catalog_model;
mod catalog_session;
mod catalog_tree;
mod confirm_dialog;
mod connection_dialog;
mod connection_panel;
mod connection_store;
mod csv_export;
#[cfg(test)]
mod fake_driver;
#[cfg(test)]
mod fake_result;
mod io_worker;
mod local_zone;
mod main_view;
mod panel_rows;
mod probe_connect;
mod query_state;
mod result_panel;
mod run_guard;
mod runtime;
#[cfg(feature = "frame-probe")]
mod scroll_probe;
mod session;
mod sql_editor;
mod startup_probe;
#[cfg(feature = "frame-probe")]
mod thread_usage;

use std::path::PathBuf;
use std::sync::Arc;

use dadb_config::Keychain;
use gpui_kit::{App, AppContext as _, TitlebarOptions, WindowOptions};

use crate::cancel_probe::CANCEL_PROBE_ENV;
use crate::connection_store::CONFIG_DIR_ENV;
use crate::main_view::{MainView, Probes, Storage};
use crate::probe_connect::{
    PROBE_CONNECT_ENV, PROBE_EXPAND_ENV, PROBE_PASSWORD_ENV, PROBE_TLS_ENV, parse_probe_expand,
    parse_probe_target, parse_probe_tls,
};
use crate::startup_probe::{STARTUP_PROBE_ENV, probe_path};

const WINDOW_TITLE: &str = "DA-DB";

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            if let Err(err) = open_main_window(cx) {
                report_startup_failure(&err);
                cx.quit();
            }
        });
}

fn open_main_window(cx: &mut App) -> anyhow::Result<()> {
    // 측정용 환경변수는 여기서만 읽는다. 뷰는 설정을 인자로 받아 테스트에서 환경에 휘둘리지 않는다.
    let probes = Probes {
        startup: probe_path(std::env::var_os(STARTUP_PROBE_ENV)),
        connect: std::env::var(PROBE_CONNECT_ENV).ok().and_then(|target| {
            let password = std::env::var(PROBE_PASSWORD_ENV).unwrap_or_default();
            let tls = parse_probe_tls(std::env::var(PROBE_TLS_ENV).ok().as_deref())?;
            let mut config = parse_probe_target(&target, &password)?;
            config.tls = tls;
            Some(config)
        }),
        expand: parse_probe_expand(std::env::var(PROBE_EXPAND_ENV).ok().as_deref()),
        cancel: probe_path(std::env::var_os(CANCEL_PROBE_ENV)),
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
    let storage = Storage {
        config_dir: std::env::var_os(CONFIG_DIR_ENV)
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(dadb_config::default_config_dir),
        keychain: Arc::new(Keychain::platform()),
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

#[expect(
    clippy::print_stderr,
    reason = "로깅 크레이트를 정하기 전까지 시작 실패를 알릴 곳이 표준 에러뿐이다"
)]
fn report_startup_failure(err: &anyhow::Error) {
    eprintln!("창을 열지 못했습니다: {err:#}");
}
