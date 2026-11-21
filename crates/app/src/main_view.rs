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
use crate::query_state::line_col;
use crate::result_panel::{FetchMode, ResultPanel};
use crate::session::{self, RunId, Session, SessionEvent};
use crate::sql_editor::{RunRequested, SqlEditor};
use crate::startup_probe::record_ready;

/// 측정 모드 설정. 모두 결과 파일 경로이고, 측정이 아니면 `None`이다.
#[derive(Default)]
pub struct Probes {
    /// 콜드 스타트 측정(`DADB_STARTUP_PROBE`).
    pub startup: Option<PathBuf>,
    /// 측정 모드 연결(`DADB_PROBE_CONNECT`, `DADB_PROBE_PASSWORD`). 있으면 띄우자마자 연결한다.
    pub connect: Option<ConnectionConfig>,
    /// 쿼리 취소 측정(`DADB_CANCEL_PROBE`).
    pub cancel: Option<PathBuf>,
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
    /// 마지막 실행 번호와 그 SQL. 서버 에러 위치로 커서를 옮길 때 쓴다.
    last_run: Option<(RunId, String)>,
    /// 측정 모드에서 연결되면 실행할 쿼리.
    probe_query: Option<(String, FetchMode)>,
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
        let connect = cx.subscribe_in(
            &connection,
            window,
            |this, _, event: &ConnectRequested, window, cx| {
                this.connect(event.0.clone(), window, cx);
            },
        );
        let run = cx.subscribe(&editor, |this, editor, _: &RunRequested, cx| {
            let sql = editor.read(cx).text(cx).to_string();
            this.run(sql, FetchMode::OnScroll, cx);
        });
        let mut probe_query = None;
        if let Some(path) = probes.cancel {
            crate::cancel_probe::start(path, results.clone(), window);
            probe_query = Some((
                crate::cancel_probe::CANCEL_PROBE_SQL.to_owned(),
                FetchMode::OnScroll,
            ));
        }
        #[cfg(feature = "frame-probe")]
        if let Some((path, window_size)) = probes.scroll {
            crate::scroll_probe::start(path, window_size, results.clone(), window);
            probe_query = Some((crate::scroll_probe::SCROLL_SQL.to_owned(), FetchMode::All));
        }
        let mut view = Self {
            connection,
            editor,
            results,
            driver,
            session: None,
            connecting: None,
            events: None,
            last_run: None,
            probe_query,
            startup_probe: probes.startup,
            _subscriptions: vec![connect, run],
        };
        if let Some(config) = probes.connect {
            view.connection
                .update(cx, |connection, cx| connection.fill(&config, window, cx));
            view.connect(config, window, cx);
        }
        view
    }

    /// SQL을 실행한다. 연결이 없으면 먼저 연결하라고 보여 준다.
    pub fn run(&mut self, sql: String, mode: FetchMode, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_ref() else {
            self.results.update(cx, ResultPanel::show_not_connected);
            return;
        };
        let run = RunId(self.last_run.as_ref().map_or(1, |(run, _)| run.0 + 1));
        let handle = session.handle();
        self.last_run = Some((run, sql.clone()));
        self.results
            .update(cx, |results, cx| results.run(run, sql, handle, mode, cx));
    }

    /// 새로 연결한다. 지금 연결은 버린다(실행 중이면 세션이 먼저 취소한다).
    fn connect(&mut self, config: ConnectionConfig, window: &mut Window, cx: &mut Context<Self>) {
        self.disconnect(ConnectionStatus::Connecting, cx);
        let label = connection_label(&config);
        let driver = Arc::clone(&self.driver);
        self.connecting = Some(cx.spawn_in(window, async move |this, cx| {
            let result = session::connect(driver, config).await;
            this.update_in(cx, |view, window, cx| {
                view.on_connected(result, label, window, cx);
            })
            .ok();
        }));
    }

    fn on_connected(
        &mut self,
        result: Result<(Session, UnboundedReceiver<SessionEvent>), ConnectError>,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connecting = None;
        let status = match result {
            Ok((session, mut events)) => {
                self.session = Some(session);
                self.events = Some(cx.spawn_in(window, async move |this, cx| {
                    while let Some(event) = events.recv().await {
                        if this
                            .update_in(cx, |view, window, cx| {
                                view.on_session_event(event, window, cx);
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }));
                if let Some((sql, mode)) = self.probe_query.take() {
                    self.run(sql, mode, cx);
                }
                ConnectionStatus::Connected { label }
            }
            Err(err) => ConnectionStatus::Failed {
                message: connect_error_text(&err),
            },
        };
        self.connection
            .update(cx, |connection, cx| connection.set_status(status, cx));
    }

    fn on_session_event(
        &mut self,
        event: SessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lost = matches!(
            &event,
            SessionEvent::Failed {
                error: QueryError::ConnectionLost(_),
                ..
            }
        );
        if let SessionEvent::Failed {
            run,
            error: QueryError::Server(server),
        } = &event
        {
            self.move_cursor_to_error(*run, server.position, window, cx);
        }
        // 에러를 먼저 보이고 세션을 버린다. 반대로 하면 실행이 취소됨으로 끝나 에러가 묻힌다.
        self.results
            .update(cx, |results, cx| results.handle_event(event, cx));
        if lost {
            self.disconnect(ConnectionStatus::Disconnected, cx);
        }
    }

    /// 서버 에러 위치로 에디터 커서를 옮긴다. 그 실행의 SQL로 위치를 센다.
    fn move_cursor_to_error(
        &mut self,
        run: RunId,
        position: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((last, sql)) = self.last_run.as_ref() else {
            return;
        };
        if *last != run {
            return;
        }
        if let Some((line, column)) = position.and_then(|position| line_col(sql, position)) {
            self.editor.update(cx, |editor, cx| {
                editor.move_cursor_to(line, column, window, cx);
            });
        }
    }

    /// 지금 연결을 버리고 연결 상태를 `status`로 바꾼다.
    fn disconnect(&mut self, status: ConnectionStatus, cx: &mut Context<Self>) {
        self.connecting = None;
        self.events = None;
        self.session = None;
        // 버린 세션의 실행에는 이벤트가 더 오지 않는다. 결과 패널이 실행 중에 머물지 않게 끝낸다.
        self.results.update(cx, ResultPanel::detach_session);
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
    use crate::query_state::{CHUNK_ROWS, QueryState};
    use crate::result_panel::{FetchMode, ResultPanel};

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

    fn query_state(cx: &mut TestAppContext, view: &Entity<MainView>) -> QueryState {
        cx.update(|cx| view.read(cx).results.read(cx).state(cx))
    }

    fn row_count(cx: &mut TestAppContext, view: &Entity<MainView>) -> usize {
        cx.update(|cx| view.read(cx).results.read(cx).row_count(cx))
    }

    /// 창을 열고 가짜 드라이버에 연결한다.
    fn connected(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>) {
        let (handle, view, state) = open_main_view(cx);
        let status = connect_with(cx, handle, &view, "pw");
        assert!(
            matches!(status, ConnectionStatus::Connected { .. }),
            "{status:?}"
        );
        (handle, view, state)
    }

    /// 실행이 끝났거나 다음 요청을 기다리는 상태(받는 중이 아님)인지.
    fn settled(state: &QueryState) -> bool {
        match state {
            QueryState::Running { .. }
            | QueryState::Streaming { fetching: true, .. }
            | QueryState::Cancelling { .. } => false,
            QueryState::Idle
            | QueryState::NotConnected
            | QueryState::Streaming {
                fetching: false, ..
            }
            | QueryState::Done { .. }
            | QueryState::CommandDone { .. }
            | QueryState::Cancelled { .. }
            | QueryState::Failed { .. } => true,
        }
    }

    /// 에디터의 글을 `sql`로 바꾸고 Ctrl+Enter로 실행한 뒤, 첫 응답을 받을 때까지 돌린다.
    fn run_sql(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        sql: &str,
    ) {
        type_and_run(cx, handle, view, sql);
        settle(cx, |cx| {
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            settled(&query_state(cx, view))
        });
    }

    /// 에디터의 글을 `sql`로 바꾸고 Ctrl+Enter를 누른다. 기다리지 않는다.
    fn type_and_run(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        sql: &str,
    ) {
        cx.update_window(handle, |_, window, cx| {
            let editor = view.read(cx).editor.clone();
            editor.update(cx, |editor, cx| editor.focus(window, cx));
            window.press("ctrl-a", cx);
            window.input(sql, cx);
            window.press("ctrl-enter", cx);
        })
        .unwrap();
    }

    /// `sql`을 끝까지 받는다(측정 모드와 같은 방식).
    fn run_all(cx: &mut TestAppContext, view: &Entity<MainView>, sql: &str) {
        view.update(cx, |view, cx| view.run(sql.into(), FetchMode::All, cx));
        settle(cx, |cx| {
            matches!(query_state(cx, view), QueryState::Done { .. })
        });
    }

    fn status_line(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.find("query-status").value().map(str::to_owned)
        })
        .unwrap()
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
    fn ctrl_enter_without_connection_asks_to_connect(cx: &mut TestAppContext) {
        let (handle, view, _) = open_main_view(cx);

        run_sql(cx, handle, &view, "fake rows 10");

        assert_eq!(query_state(cx, &view), QueryState::NotConnected);
        assert_eq!(status_line(cx, handle).as_deref(), Some("먼저 연결한다"));
    }

    #[gpui_kit::test]
    fn ctrl_enter_runs_sql_and_shows_first_chunk(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);

        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

        assert_eq!(row_count(cx, &view), CHUNK_ROWS);
        assert!(matches!(
            query_state(cx, &view),
            QueryState::Streaming {
                received: CHUNK_ROWS,
                more: true,
                fetching: false,
                ..
            }
        ));
        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("1,000행 받음(더 있음)")
        );
    }

    #[gpui_kit::test]
    fn scrolling_near_end_requests_next_chunk_once(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);
        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));
        let table = cx.update(|cx| view.read(cx).results.read(cx).table().clone());

        cx.update_window(handle, |_, window, cx| {
            table.update(cx, |table, cx| table.scroll_to_row(600, cx));
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        settle(cx, |cx| {
            row_count(cx, &view) == 2 * CHUNK_ROWS && settled(&query_state(cx, &view))
        });
        for _ in 0..5 {
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
        }
        std::thread::sleep(Duration::from_millis(50));
        cx.run_until_parked();

        assert_eq!(row_count(cx, &view), 2 * CHUNK_ROWS);
    }

    #[gpui_kit::test]
    fn small_result_is_done_at_once(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);

        run_sql(cx, handle, &view, "fake rows 10");

        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
        assert_eq!(status_line(cx, handle).as_deref(), Some("10행 × 20열"));
    }

    #[gpui_kit::test]
    fn command_shows_rows_affected(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);

        run_sql(cx, handle, &view, "fake update");

        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("완료: 영향받은 행 3")
        );
    }

    #[gpui_kit::test]
    fn server_error_moves_cursor_to_position(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);

        run_sql(cx, handle, &view, "fake error");

        let status = status_line(cx, handle).unwrap_or_default();
        assert!(status.contains("42601"), "{status}");
        let cursor = cx.update(|cx| view.read(cx).editor.read(cx).cursor(cx));
        assert_eq!(cursor, (0, 5));
    }

    #[gpui_kit::test]
    fn rerun_cancels_previous_and_shows_new_result(cx: &mut TestAppContext) {
        let (handle, view, state) = connected(cx);
        type_and_run(cx, handle, &view, "fake sleep");
        cx.run_until_parked();
        assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));

        run_sql(cx, handle, &view, "fake rows 10");

        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
        assert_eq!(row_count(cx, &view), 10);
    }

    #[gpui_kit::test]
    fn lost_connection_returns_to_disconnected(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);

        run_sql(cx, handle, &view, "fake lost");
        settle(cx, |cx| {
            connection_status(cx, &view) == ConnectionStatus::Disconnected
        });
        run_sql(cx, handle, &view, "fake rows 10");

        assert_eq!(query_state(cx, &view), QueryState::NotConnected);
    }

    #[gpui_kit::test]
    fn only_visible_cells_are_converted(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);
        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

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
        let (handle, view, _) = connected(cx);
        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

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
        let (handle, view, _) = connected(cx);
        run_all(cx, &view, &format!("fake rows {FAKE_ROWS}"));
        let table = cx.update(|cx| view.read(cx).results.read(cx).table().clone());
        cx.update_window(handle, |_, window, cx| {
            table.update(cx, |table, cx| table.scroll_to_row(50_000, cx));
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(table.read(cx).visible_range().rows().contains(&50_000));
        })
        .unwrap();

        run_sql(cx, handle, &view, "fake rows 10");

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
        let (handle, view, _) = connected(cx);
        run_all(cx, &view, &format!("fake rows {FAKE_ROWS}"));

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

    fn cancel_button_shown(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("cancel-query").is_some()
        })
        .unwrap()
    }

    /// `fake sleep`을 실행하고 실행 중 상태가 될 때까지 돌린다.
    fn start_sleep(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
        type_and_run(cx, handle, view, "fake sleep");
        cx.run_until_parked();
        assert!(matches!(query_state(cx, view), QueryState::Running { .. }));
    }

    #[gpui_kit::test]
    fn cancel_button_appears_only_while_running(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);
        assert!(!cancel_button_shown(cx, handle));

        start_sleep(cx, handle, &view);
        assert!(cancel_button_shown(cx, handle));

        cx.update_window(handle, |_, window, cx| window.click("cancel-query", cx))
            .unwrap();
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::Cancelled { .. })
        });
        assert!(!cancel_button_shown(cx, handle));

        run_sql(cx, handle, &view, "fake rows 10");
        assert!(!cancel_button_shown(cx, handle));
    }

    #[gpui_kit::test]
    fn clicking_cancel_shows_cancelling_on_next_frame(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);
        start_sleep(cx, handle, &view);

        let (state, shown) = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("cancel-query", cx);
                // 세션 응답을 기다리지 않고 바로 다음 프레임을 그린다.
                let state = view.read(cx).results.read(cx).state(cx);
                window.render_frame(cx);
                let shown = window.find("query-status").value().map(str::to_owned);
                (state, shown)
            })
            .unwrap();

        assert!(matches!(state, QueryState::Cancelling { .. }), "{state:?}");
        assert_eq!(shown.as_deref(), Some("취소 중…"));
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::Cancelled { .. })
        });
    }

    #[gpui_kit::test]
    fn cancelled_query_keeps_received_rows(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);
        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("cancel-query", cx);
        })
        .unwrap();
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::Cancelled { .. })
        });

        assert_eq!(
            query_state(cx, &view),
            QueryState::Cancelled {
                received: CHUNK_ROWS
            }
        );
        assert_eq!(row_count(cx, &view), CHUNK_ROWS);
    }

    #[gpui_kit::test]
    fn cancel_can_be_pressed_again(cx: &mut TestAppContext) {
        let (handle, view, state) = connected(cx);
        start_sleep(cx, handle, &view);

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("cancel-query", cx);
            window.render_frame(cx);
            window.click("cancel-query", cx);
        })
        .unwrap();
        let start = Instant::now();
        while state.cancels.load(Ordering::SeqCst) < 2 {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "취소가 두 번 가야 한다"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::Cancelled { .. })
        });
    }

    #[gpui_kit::test]
    fn closing_window_cancels_running_query(cx: &mut TestAppContext) {
        let (handle, view, state) = connected(cx);
        start_sleep(cx, handle, &view);

        // 테스트가 쥔 핸들도 놓아야 뷰와 세션이 버려진다.
        drop(view);
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();

        let start = Instant::now();
        while state.cancels.load(Ordering::SeqCst) == 0 {
            assert!(start.elapsed() < Duration::from_secs(5), "취소가 가야 한다");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 취소를 눌렀는데 작은 결과가 그 사이 끝나면 "취소 중"에 머물지 않고 정상 결과로 끝난다.
    #[gpui_kit::test]
    fn cancel_when_small_result_ends_shows_result(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);
        type_and_run(cx, handle, &view, "fake rows 10");
        view.update(cx, |view, cx| view.results.update(cx, ResultPanel::cancel));
        assert!(matches!(
            query_state(cx, &view),
            QueryState::Cancelling { .. }
        ));

        settle(cx, |cx| {
            !matches!(query_state(cx, &view), QueryState::Cancelling { .. })
        });

        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
        assert_eq!(
            cx.update(|cx| view.read(cx).results.read(cx).row_count(cx)),
            10
        );
        assert!(!cancel_button_shown(cx, handle));
    }

    /// 실행 중에 다시 연결하면 이전 실행은 취소됨으로 끝나고 취소 버튼이 사라진다.
    #[gpui_kit::test]
    fn reconnect_while_running_ends_previous_run(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);
        start_sleep(cx, handle, &view);

        let status = connect_with(cx, handle, &view, "pw");

        assert!(matches!(status, ConnectionStatus::Connected { .. }));
        assert_eq!(
            query_state(cx, &view),
            QueryState::Cancelled { received: 0 }
        );
        assert!(!cancel_button_shown(cx, handle));
    }

    /// 연결이 끊기면 상태 줄에 그 사실이 남는다(세션을 버린 뒤에도 덮이지 않는다).
    #[gpui_kit::test]
    fn lost_connection_keeps_error_message(cx: &mut TestAppContext) {
        let (handle, view, _) = connected(cx);

        run_sql(cx, handle, &view, "fake lost");
        settle(cx, |cx| {
            connection_status(cx, &view) == ConnectionStatus::Disconnected
        });

        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("오류: 연결이 끊겼습니다. 다시 연결한다")
        );
    }
}
