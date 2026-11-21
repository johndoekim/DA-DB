use std::path::PathBuf;
use std::time::SystemTime;

use gpui_kit::component::v_flex;
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div, relative,
};

use crate::result_panel::ResultPanel;
use crate::sql_editor::{RunRequested, SqlEditor};
use crate::startup_probe::record_ready;

/// 측정 모드 설정. 모두 결과 파일 경로이고, 측정이 아니면 `None`이다.
#[derive(Default)]
pub struct Probes {
    /// 콜드 스타트 측정(`DADB_STARTUP_PROBE`).
    pub startup: Option<PathBuf>,
    /// 스크롤 프레임 측정(`DADB_SCROLL_PROBE`)의 결과 파일과 창 크기.
    #[cfg(feature = "frame-probe")]
    pub scroll: Option<(PathBuf, (f32, f32))>,
}

/// 창 하나의 루트 뷰. 위는 SQL 에디터, 아래는 결과 표다.
pub struct MainView {
    editor: Entity<SqlEditor>,
    results: Entity<ResultPanel>,
    /// 콜드 스타트 측정 중이면 준비 시각을 쓸 파일. 첫 렌더에서 꺼내 한 번만 쓴다.
    startup_probe: Option<PathBuf>,
    _subscriptions: Vec<Subscription>,
}

impl MainView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, probes: Probes) -> Self {
        let editor = cx.new(|cx| SqlEditor::new(window, cx));
        // 창이 뜨자마자 입력할 수 있어야 한다(콜드 스타트의 끝점이 "입력할 수 있을 때"다).
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        let results = cx.new(|cx| ResultPanel::new(window, cx));
        let run = cx.subscribe(&editor, |this, _, _: &RunRequested, cx| {
            this.results.update(cx, ResultPanel::start_fake_load);
        });
        #[cfg(feature = "frame-probe")]
        if let Some((path, window_size)) = probes.scroll {
            crate::scroll_probe::start(path, window_size, results.clone(), window, cx);
        }
        Self {
            editor,
            results,
            startup_probe: probes.startup,
            _subscriptions: vec![run],
        }
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(path) = self.startup_probe.take() {
            schedule_ready_record(window, self.editor.clone(), path);
        }
        v_flex()
            .size_full()
            .child(div().h(relative(0.4)).child(self.editor.clone()))
            .child(div().flex_1().min_h_0().child(self.results.clone()))
    }
}

/// 이번 프레임을 그린 직후 에디터에 포커스가 있으면 준비 시각을 쓰고 앱을 끝낸다.
/// 포커스가 아직 없으면 다음 프레임으로 미룬다. 포커스 전 프레임을 준비 시각으로 잡으면 실제보다 짧게 나온다.
fn schedule_ready_record(window: &Window, editor: Entity<SqlEditor>, path: PathBuf) {
    window.on_next_frame(move |window, cx| {
        if editor.read(cx).is_focused(window, cx) {
            // 쓰기에 실패해도 끝낸다. 스크립트가 결과 파일이 없는 것으로 실패를 알아챈다.
            let _ = record_ready(&path, SystemTime::now());
            cx.quit();
        } else {
            schedule_ready_record(window, editor, path);
        }
    });
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
        WindowOptions, px, size,
    };

    use super::{MainView, Probes};
    use crate::fake_result::FAKE_ROWS;
    use crate::result_panel::LoadStatus;

    /// 실제 앱처럼 `gpui_kit::open_window`(Root 포함)로 1280×800 창을 연다.
    fn open_main_view(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1280.), px(800.)),
                })),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| MainView::new(window, cx, Probes::default()))
            })
            .unwrap()
        })
    }

    /// 에디터에 SQL을 치고 Ctrl+Enter로 실행한 뒤 적재가 끝날 때까지 돌린다.
    fn run_query(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        cx.update_window(handle, |_, window, cx| {
            window.input("SELECT 1", cx);
            window.press("ctrl-enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn editor_is_focused_on_start(cx: &mut TestAppContext) {
        let (handle, view) = open_main_view(cx);

        let focused = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                view.read(cx).editor.read(cx).is_focused(window, cx)
            })
            .unwrap();

        assert!(focused);
    }

    #[gpui_kit::test]
    fn typed_text_goes_into_editor(cx: &mut TestAppContext) {
        let (handle, view) = open_main_view(cx);

        cx.update_window(handle, |_, window, cx| window.input("SELECT 1", cx))
            .unwrap();

        let text = cx.update(|cx| view.read(cx).editor.read(cx).text(cx));
        assert_eq!(text.as_ref(), "SELECT 1");
    }

    #[gpui_kit::test]
    fn ctrl_enter_loads_fake_result(cx: &mut TestAppContext) {
        let (handle, view) = open_main_view(cx);

        run_query(cx, handle);

        cx.update(|cx| {
            let view = view.read(cx);
            let results = view.results.read(cx);
            assert_eq!(results.row_count(cx), FAKE_ROWS);
            assert_eq!(results.status(), &LoadStatus::Done { rows: FAKE_ROWS });
            assert_eq!(view.editor.read(cx).text(cx).as_ref(), "SELECT 1");
        });
    }

    #[gpui_kit::test]
    fn rerun_replaces_previous_result(cx: &mut TestAppContext) {
        let (handle, view) = open_main_view(cx);

        cx.update_window(handle, |_, window, cx| {
            window.press("ctrl-enter", cx);
            window.press("ctrl-enter", cx);
        })
        .unwrap();
        cx.run_until_parked();

        let rows = cx.update(|cx| view.read(cx).results.read(cx).row_count(cx));
        assert_eq!(rows, FAKE_ROWS);
    }

    #[gpui_kit::test]
    fn only_visible_cells_are_converted(cx: &mut TestAppContext) {
        let (handle, view) = open_main_view(cx);
        run_query(cx, handle);

        cx.update_window(handle, |_, window, cx| {
            let table = view.read(cx).results.read(cx).table().clone();
            window.render_frame(cx);
            table.update(cx, |table, _| table.delegate_mut().reset_converted_cells());

            window.render_frame(cx);

            let table = table.read(cx);
            let converted = table.delegate().converted_cells();
            let visible = table.visible_range();
            let limit = (visible.rows().len() + 1) * (visible.cols().len() + 1);
            assert!(converted > 0);
            assert!(
                converted <= u64::try_from(limit).unwrap(),
                "{converted} cells converted for {} rows x {} cols visible",
                visible.rows().len(),
                visible.cols().len()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn dragging_a_column_header_keeps_headers_with_their_data(cx: &mut TestAppContext) {
        let (handle, view) = open_main_view(cx);
        run_query(cx, handle);

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.drag_to(("col-header", 0usize), ("col-header", 2usize), cx);
            window.render_frame(cx);

            // 열 옮기기를 허용하면 머리글만 옮겨지고 셀은 원래 순서로 그려진다.
            let first_header = window.find(("col-header", 0usize));
            assert_eq!(first_header.label(), Some("id"));
            let table = view.read(cx).results.read(cx).table().clone();
            assert_eq!(
                table.read(cx).delegate().cell_text(0, 0).as_deref(),
                Some("1")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rerun_scrolls_back_to_top(cx: &mut TestAppContext) {
        let (handle, view) = open_main_view(cx);
        run_query(cx, handle);
        let table = cx.update(|cx| view.read(cx).results.read(cx).table().clone());
        cx.update_window(handle, |_, window, cx| {
            table.update(cx, |table, cx| table.scroll_to_row(50_000, cx));
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(table.read(cx).visible_range().rows().contains(&50_000));
        })
        .unwrap();

        cx.update_window(handle, |_, window, cx| window.press("ctrl-enter", cx))
            .unwrap();
        cx.run_until_parked();

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            let visible = table.read(cx).visible_range().rows().clone();
            assert_eq!(visible.start, 0, "visible rows after rerun: {visible:?}");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn far_rows_show_their_own_values(cx: &mut TestAppContext) {
        let (handle, view) = open_main_view(cx);
        run_query(cx, handle);

        cx.update_window(handle, |_, window, cx| {
            let table = view.read(cx).results.read(cx).table().clone();
            table.update(cx, |table, cx| table.scroll_to_row(99_990, cx));
            window.render_frame(cx);
            window.render_frame(cx);

            let table = table.read(cx);
            assert!(
                table.visible_range().rows().contains(&99_990),
                "visible rows: {:?}",
                table.visible_range().rows()
            );
            assert_eq!(
                table.delegate().cell_text(99_990, 0).as_deref(),
                Some("99991")
            );
        })
        .unwrap();
    }
}
