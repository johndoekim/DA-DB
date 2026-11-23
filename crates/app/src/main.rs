#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cancel_probe;
mod connection_bar;
#[cfg(test)]
mod fake_driver;
#[cfg(test)]
mod fake_result;
mod main_view;
mod probe_connect;
mod query_state;
mod result_panel;
mod runtime;
#[cfg(feature = "frame-probe")]
mod scroll_probe;
mod session;
mod sql_editor;
mod startup_probe;
#[cfg(feature = "frame-probe")]
mod thread_usage;

use std::sync::Arc;

use anyhow::Context as _;
use gpui_kit::{App, AppContext as _, TitlebarOptions, WindowOptions};

use crate::cancel_probe::CANCEL_PROBE_ENV;
use crate::main_view::{MainView, Probes};
use crate::probe_connect::{PROBE_CONNECT_ENV, PROBE_PASSWORD_ENV, parse_probe_target};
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
            parse_probe_target(&target, &password)
        }),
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
    // 이번 연결 화면은 드라이버를 고르는 칸이 없어 목록의 첫 드라이버(PostgreSQL)를 쓴다.
    let driver: Arc<dyn dadb_core::Driver> = dadb_drivers::drivers()
        .into_iter()
        .next()
        .map(Arc::from)
        .context("켜진 드라이버가 없다")?;
    gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| MainView::new(window, cx, probes, driver))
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
