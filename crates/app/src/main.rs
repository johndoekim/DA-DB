#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod main_view;
mod sql_editor;
mod startup_probe;

use gpui_kit::{App, AppContext as _, TitlebarOptions, WindowOptions};

use crate::main_view::MainView;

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
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(WINDOW_TITLE.into()),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    };
    gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| MainView::new(window, cx))
    })?;
    Ok(())
}

#[expect(
    clippy::print_stderr,
    reason = "로깅 크레이트를 정하기 전까지 시작 실패를 알릴 곳이 표준 에러뿐이다"
)]
fn report_startup_failure(err: &anyhow::Error) {
    eprintln!("창을 열지 못했습니다: {err:#}");
}
