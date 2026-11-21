use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use dadb_core::{ConnectError, ConnectionConfig, Driver, QueryError};
use gpui_kit::component::v_flex;
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Task, Window, div, relative,
};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::connection_bar::{
    ConnectRequested, ConnectionBar, ConnectionStatus, connect_error_text, connection_label,
};
use crate::result_panel::ResultPanel;
use crate::session::{self, Session, SessionEvent};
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

/// 창 하나의 루트 뷰. 위에서부터 연결 줄, SQL 에디터, 결과 표다.
pub struct MainView {
    connection: Entity<ConnectionBar>,
    editor: Entity<SqlEditor>,
    results: Entity<ResultPanel>,
    driver: Arc<dyn Driver>,
    /// 지금 연결. 버리면 실행 중인 쿼리를 취소하고 연결을 닫는다.
    session: Option<Session>,
    /// 진행 중인 연결 시도. 다시 연결하면 버려서 멈춘다.
    connecting: Option<Task<()>>,
    /// 지금 연결의 이벤트를 받는 작업.
    events: Option<Task<()>>,
    /// 콜드 스타트 측정 중이면 준비 시각을 쓸 파일. 첫 렌더에서 꺼내 한 번만 쓴다.
    startup_probe: Option<PathBuf>,
    _subscriptions: Vec<Subscription>,
}

impl MainView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        probes: Probes,
        driver: Arc<dyn Driver>,
    ) -> Self {
        let connection = cx.new(|cx| ConnectionBar::new(window, cx));
        let editor = cx.new(|cx| SqlEditor::new(window, cx));
        // 창이 뜨자마자 입력할 수 있어야 한다(콜드 스타트의 끝점이 "입력할 수 있을 때"다).
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        let results = cx.new(|cx| ResultPanel::new(window, cx));
        let connect = cx.subscribe(&connection, |this, _, event: &ConnectRequested, cx| {
            this.connect(event.0.clone(), cx);
        });
        let run = cx.subscribe(&editor, |this, _, _: &RunRequested, cx| {
            this.results.update(cx, ResultPanel::start_fake_load);
        });
        #[cfg(feature = "frame-probe")]
        if let Some((path, window_size)) = probes.scroll {
            crate::scroll_probe::start(path, window_size, results.clone(), window, cx);
        }
        Self {
            connection,
            editor,
            results,
            driver,
            session: None,
            connecting: None,
            events: None,
            startup_probe: probes.startup,
            _subscriptions: vec![connect, run],
        }
    }

    /// 새로 연결한다. 지금 연결은 버린다(실행 중이면 세션이 먼저 취소한다).
    fn connect(&mut self, config: ConnectionConfig, cx: &mut Context<Self>) {
        self.disconnect(ConnectionStatus::Connecting, cx);
        let label = connection_label(&config);
        let driver = Arc::clone(&self.driver);
        self.connecting = Some(cx.spawn(async move |this, cx| {
            let result = session::connect(driver, config).await;
            this.update(cx, |view, cx| view.on_connected(result, label, cx))
                .ok();
        }));
    }

    fn on_connected(
        &mut self,
        result: Result<(Session, UnboundedReceiver<SessionEvent>), ConnectError>,
        label: String,
        cx: &mut Context<Self>,
    ) {
        self.connecting = None;
        let status = match result {
            Ok((session, mut events)) => {
                self.session = Some(session);
                self.events = Some(cx.spawn(async move |this, cx| {
                    while let Some(event) = events.recv().await {
                        if this
                            .update(cx, |view, cx| view.on_session_event(&event, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                }));
                ConnectionStatus::Connected { label }
            }
            Err(err) => ConnectionStatus::Failed {
                message: connect_error_text(&err),
            },
        };
        self.connection
            .update(cx, |connection, cx| connection.set_status(status, cx));
    }

    fn on_session_event(&mut self, event: &SessionEvent, cx: &mut Context<Self>) {
        if let SessionEvent::Failed {
            error: QueryError::ConnectionLost(_),
            ..
        } = event
        {
            self.disconnect(ConnectionStatus::Disconnected, cx);
        }
    }

    /// 지금 연결을 버리고 연결 상태를 `status`로 바꾼다.
    fn disconnect(&mut self, status: ConnectionStatus, cx: &mut Context<Self>) {
        self.connecting = None;
        self.events = None;
        self.session = None;
        self.connection
            .update(cx, |connection, cx| connection.set_status(status, cx));
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(path) = self.startup_probe.take() {
            schedule_ready_record(window, self.editor.clone(), path);
        }
        v_flex()
            .size_full()
            .child(self.connection.clone())
            .child(div().h(relative(0.35)).child(self.editor.clone()))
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
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
        WindowOptions, px, size,
    };

    use super::{MainView, Probes};
    use crate::connection_bar::{ConnectionStatus, SAFETY_NOTICE, status_text};
    use crate::fake_driver::{FakeDriver, FakeState};
    use crate::fake_result::FAKE_ROWS;
    use crate::result_panel::LoadStatus;

    /// 실제 앱처럼 `gpui_kit::open_window`(Root 포함)로 1280×800 창을 연다. 드라이버는 가짜다.
    fn open_main_view(
        cx: &mut TestAppContext,
    ) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>) {
        // 세션 작업은 tokio 스레드에서 돈다. GPUI 테스트 실행기가 바깥 스레드의 깨우기를 기다리게 한다.
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let (handle, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1280.), px(800.)),
                })),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| MainView::new(window, cx, Probes::default(), Arc::new(driver)))
            })
            .unwrap()
        });
        (handle, view, state)
    }

    /// `done`이 참이 될 때까지 GPUI 작업을 돌린다. tokio 스레드의 일은 `run_until_parked`가 기다리지
    /// 않으므로 실제 시간으로 잠깐씩 쉬며 되풀이한다(최대 5초).
    fn settle(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "5초 안에 조건이 맞아야 한다"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn connection_status(cx: &mut TestAppContext, view: &Entity<MainView>) -> ConnectionStatus {
        cx.update(|cx| view.read(cx).connection.read(cx).status().clone())
    }

    /// 비밀번호를 치고 연결 버튼을 누른 뒤, 연결 시도가 끝날 때까지 돌린다.
    fn connect_with(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        password: &str,
    ) -> ConnectionStatus {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let connection = view.read(cx).connection.clone();
            connection.update(cx, |bar, cx| bar.focus_password(window, cx));
            window.input(password, cx);
            window.click("conn-connect", cx);
        })
        .unwrap();
        settle(cx, |cx| {
            !matches!(
                connection_status(cx, view),
                ConnectionStatus::Disconnected | ConnectionStatus::Connecting
            )
        });
        connection_status(cx, view)
    }

    #[gpui_kit::test]
    fn connect_button_connects_and_shows_label(cx: &mut TestAppContext) {
        let (handle, view, _) = open_main_view(cx);

        let status = connect_with(cx, handle, &view, "pw-1234");

        assert_eq!(
            status,
            ConnectionStatus::Connected {
                label: "postgres@localhost:5432/postgres".into()
            }
        );
        assert!(!status_text(&status).contains("pw-1234"));
        let shown = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.find("conn-status").value().map(str::to_owned)
            })
            .unwrap();
        assert_eq!(
            shown.as_deref(),
            Some("연결됨: postgres@localhost:5432/postgres")
        );
    }

    #[gpui_kit::test]
    fn wrong_password_shows_server_message_without_password(cx: &mut TestAppContext) {
        let (handle, view, _) = open_main_view(cx);

        let status = connect_with(cx, handle, &view, "wrong-9b1c");

        let ConnectionStatus::Failed { message } = &status else {
            panic!("연결이 실패해야 한다: {status:?}");
        };
        assert!(message.contains("28P01"), "{message}");
        assert!(!status_text(&status).contains("wrong-9b1c"));
    }

    #[gpui_kit::test]
    fn password_field_is_masked(cx: &mut TestAppContext) {
        let (_, view, _) = open_main_view(cx);

        let masked = cx.update(|cx| view.read(cx).connection.read(cx).password_masked(cx));

        assert!(masked);
    }

    #[gpui_kit::test]
    fn window_shows_safety_notice(cx: &mut TestAppContext) {
        let (handle, _, _) = open_main_view(cx);

        let shown = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.find("conn-notice").value().map(str::to_owned)
            })
            .unwrap();

        assert_eq!(shown.as_deref(), Some(SAFETY_NOTICE));
    }

    #[gpui_kit::test]
    fn opening_window_does_not_connect(cx: &mut TestAppContext) {
        let (handle, view, state) = open_main_view(cx);
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();

        assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
        assert_eq!(state.connects.load(Ordering::SeqCst), 0);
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
        let (handle, view, _) = open_main_view(cx);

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
        let (handle, view, _) = open_main_view(cx);

        cx.update_window(handle, |_, window, cx| window.input("SELECT 1", cx))
            .unwrap();

        let text = cx.update(|cx| view.read(cx).editor.read(cx).text(cx));
        assert_eq!(text.as_ref(), "SELECT 1");
    }

    #[gpui_kit::test]
    fn ctrl_enter_loads_fake_result(cx: &mut TestAppContext) {
        let (handle, view, _) = open_main_view(cx);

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
        let (handle, view, _) = open_main_view(cx);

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
        let (handle, view, _) = open_main_view(cx);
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
        let (handle, view, _) = open_main_view(cx);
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
        let (handle, view, _) = open_main_view(cx);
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
        let (handle, view, _) = open_main_view(cx);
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
