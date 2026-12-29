//! 세션과 락(#175): 메뉴에서 열기, 거르기, 고른 세션, 다른 세션 멈추기, 보이는 동안만 새로고침, 권한과 실패, 연결 끊김.

use std::time::Duration;

use dadb_core::{
    AccessMode, Activity, CommitMode, HiddenSessions, LockView, LockWait, ServerSession,
    SessionKey, SessionState, SqlDialect, StopOutcome,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, WindowVisibility};

use super::alter::Screen;
use super::commit::save_with;
use super::copy::chosen;
use super::multi::click_tab;
use super::tree_gaps::menu_texts;
use super::{
    calls, click, clipboard, connect_item, connect_with, disabled, exists, let_settle, menu_named,
    open_main_view, press, set_catalog, settle, shown, wait_shown,
};
use crate::fake_driver::FakeCatalog;
use crate::test_window::cell_id;

const MENU: &str = "세션과 락";
const CONNECTION: (&str, usize) = ("conn-item", 0);
const SLOW_SQL: &str = "UPDATE orders\n   SET total = 0\n WHERE id = 7";

fn session(id: i64, state: SessionState, secs: u64, sql: Option<&str>) -> ServerSession {
    ServerSession {
        key: SessionKey {
            id,
            since: format!("start-{id}").into(),
        },
        state,
        elapsed: Some(Duration::from_secs(secs)),
        transaction: None,
        user: Some("app".into()),
        database: Some("shop".into()),
        client: Some("10.0.0.7".into()),
        program: Some("worker".into()),
        waiting: None,
        sql: sql.map(Into::into),
        is_self: false,
    }
}

/// 12가 트랜잭션을 연 채 11과 14를 막고, 13은 쉰다. 10은 이 화면의 세션이다.
fn activity() -> Activity {
    let mut waiting = session(11, SessionState::Running, 75, Some(SLOW_SQL));
    waiting.waiting = Some("Lock: transactionid".into());
    waiting.transaction = Some(Duration::from_secs(3700));
    let mut own = session(10, SessionState::Running, 0, Some("SELECT activity"));
    own.is_self = true;
    let wait = |waiter| LockWait {
        waiter,
        blocker: Some(12),
        object: Some("public.orders".into()),
        mode: Some("ShareLock".into()),
    };
    let mut activity = Activity {
        sessions: vec![
            own,
            waiting,
            session(12, SessionState::InTransaction, 90_000, Some("SELECT 12")),
            session(13, SessionState::Idle, 5, None),
            session(14, SessionState::Running, 8, Some("DELETE FROM orders")),
        ],
        waits: vec![wait(11), wait(14)],
        ..Activity::default()
    };
    activity.sort();
    activity
}

fn catalog(activity: Activity) -> FakeCatalog {
    FakeCatalog {
        activity,
        ..FakeCatalog::default()
    }
}

impl Screen {
    /// `dialect` 서버의 세션 화면.
    fn sessions(cx: &mut TestAppContext, dialect: SqlDialect) -> Self {
        let screen = Self::open(cx, dialect, CommitMode::Auto, catalog(activity()));
        menu_named(cx, screen.handle, CONNECTION, MENU);
        wait_shown(cx, screen.handle, "sessions-at");
        screen
    }

    /// 표의 줄: 번호, 상태, 시간, 락, 기다리는 것.
    fn session_rows(&self, cx: &mut TestAppContext) -> Vec<Vec<String>> {
        let (_, rows) = cx.update(|cx| {
            let view = self.view.read(cx).shown_sessions(cx).cloned();
            view.map_or_else(Default::default, |view| view.read(cx).dump(cx))
        });
        rows.into_iter().map(|row| row[..5].to_vec()).collect()
    }

    fn ids(&self, cx: &mut TestAppContext) -> Vec<String> {
        let rows = self.session_rows(cx);
        rows.into_iter().map(|mut row| row.remove(0)).collect()
    }

    fn filter(&self, cx: &mut TestAppContext, index: usize) {
        cx.update_window(self.handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("sessions-filter-bar").click(index, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// 서버의 세션이 `activity`가 되고, 새로고침해 그것을 읽는다.
    fn server_has(&self, cx: &mut TestAppContext, activity: Activity) {
        self.state.catalog.lock().unwrap().activity = activity;
        self.refresh(cx);
    }

    fn refresh(&self, cx: &mut TestAppContext) {
        let before = self.reads();
        click(cx, self.handle, "sessions-refresh");
        settle(cx, |_| self.reads() > before);
        cx.run_until_parked();
    }

    /// 새로고침 주기를 `steps`만큼 위의 것으로 바꾼다.
    fn choose_interval(&self, cx: &mut TestAppContext, steps: usize, name: &str) {
        let select = "sessions-interval";
        click(cx, self.handle, select);
        for _ in 0..steps {
            press(cx, self.handle, "up");
        }
        press(cx, self.handle, "enter");
        cx.run_until_parked();
        assert_eq!(chosen(cx, self.handle, select).as_deref(), Some(name));
    }

    fn reads(&self) -> usize {
        calls(&self.state, "activity")
    }
}

/// 하는 일이 있는 세션이 앞이고, 누가 누구를 막는지 표에 나온다. 거르면 그 세션만 남는다.
#[gpui_kit::test]
fn sessions_are_listed_and_filtered(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::Postgres);
    assert_eq!(
        screen.session_rows(cx),
        [
            [
                "11",
                "락 대기",
                "1분 15초",
                "12에 막힘",
                "Lock: transactionid"
            ],
            ["14", "락 대기", "8초", "12에 막힘", ""],
            ["10", "실행 중", "1초 미만", "", ""],
            ["12", "트랜잭션 열림", "1일 1시간", "2개를 막는 중", ""],
            ["13", "쉬는 중", "5초", "", ""],
        ]
    );
    screen.filter(cx, 1);
    assert_eq!(screen.ids(cx), ["11", "14", "10", "12"]);
    screen.filter(cx, 2);
    assert_eq!(screen.ids(cx), ["11", "14", "12"]);

    screen.server_has(
        cx,
        Activity {
            sessions: vec![session(13, SessionState::Idle, 5, None)],
            ..Activity::default()
        },
    );
    settle(cx, |cx| exists(cx, screen.handle, "sessions-empty"));
    assert_eq!(
        screen.shown(cx, "sessions-empty").as_deref(),
        Some("막힌 세션이 없습니다")
    );
}

/// 고른 세션의 SQL 전체와 기다리는 락을 보인다. 자리가 바뀌어도 그 세션이고, 끝나면 끝났다고 한다. 번호를 다시 쓴 다른 세션으로
/// 바뀌지 않는다.
#[gpui_kit::test]
fn chosen_session_is_followed(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::Postgres);
    let handle = screen.handle;
    assert!(exists(cx, handle, "sessions-detail-hint"));
    click(cx, handle, cell_id(0, 1));
    assert_eq!(
        screen.shown(cx, "sessions-detail").as_deref(),
        Some("세션 11 · 락 대기 · 1분 15초")
    );
    assert_eq!(
        screen.shown(cx, "sessions-facts").as_deref(),
        Some("app · shop · 10.0.0.7 · worker · Lock: transactionid · 트랜잭션 1시간 1분")
    );
    assert_eq!(
        screen.shown(cx, ("sessions-wait", 0usize)).as_deref(),
        Some("12번 세션에 막혀 public.orders (ShareLock) 락을 기다립니다")
    );
    menu_named(cx, handle, cell_id(0, 1), "SQL 복사");
    assert_eq!(clipboard(cx).as_deref(), Some(SLOW_SQL));

    // 12가 커밋해 11이 다시 돌고, 더 오래된 15가 앞에 나온다.
    let running = session(11, SessionState::Running, 80, Some(SLOW_SQL));
    let older = session(15, SessionState::Running, 300, Some("SELECT 15"));
    let mut moved = Activity {
        sessions: vec![running, older],
        ..Activity::default()
    };
    moved.sort();
    screen.server_has(cx, moved.clone());
    settle(cx, |cx| {
        shown(cx, handle, "sessions-detail").as_deref() == Some("세션 11 · 실행 중 · 1분 20초")
    });
    assert_eq!(screen.ids(cx), ["15", "11"]);
    assert!(!exists(cx, handle, ("sessions-wait", 0usize)));

    // 11이 끝나고 다른 연결이 그 번호를 받았다.
    moved.sessions[1].key.since = "later".into();
    screen.server_has(cx, moved);
    settle(cx, |cx| exists(cx, handle, "sessions-detail-hint"));
    assert_eq!(
        screen.shown(cx, "sessions-detail-hint").as_deref(),
        Some("11번 세션이 끝났습니다")
    );
}

/// 묻고 나서 멈추고, 멈춘 뒤에는 다시 읽는다. 돌아가면 서버에 아무것도 보내지 않는다.
#[gpui_kit::test]
fn sessions_are_stopped_after_asking(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::Postgres);
    let handle = screen.handle;
    click(cx, handle, cell_id(0, 1));
    click(cx, handle, "sessions-cancel");
    wait_shown(cx, handle, "stop-who");
    assert_eq!(
        screen.shown(cx, "stop-who").as_deref(),
        Some("세션 11 · app · 10.0.0.7 · worker")
    );
    assert_eq!(screen.shown(cx, "stop-sql").as_deref(), Some(SLOW_SQL));
    assert_eq!(
        screen.shown(cx, "stop-effect").as_deref(),
        Some("실행 중인 쿼리만 멈춥니다. 세션과 열린 트랜잭션은 남습니다")
    );
    // Enter로는 멈추지 않는다.
    press(cx, handle, "enter");
    let_settle(cx);
    assert_eq!(calls(&screen.state, "stop:Cancel:11"), 0);
    if exists(cx, handle, "stop-back") {
        click(cx, handle, "stop-back");
    }
    settle(cx, |cx| !exists(cx, handle, "stop-who"));
    assert_eq!(calls(&screen.state, "stop:Cancel:11"), 0);

    let reads = screen.reads();
    click(cx, handle, "sessions-cancel");
    wait_shown(cx, handle, "stop-run");
    click(cx, handle, "stop-run");
    wait_shown(cx, handle, "sessions-note");
    assert_eq!(
        screen.shown(cx, "sessions-note").as_deref(),
        Some("11번 세션에 쿼리 취소를 요청했습니다")
    );
    assert_eq!(calls(&screen.state, "stop:Cancel:11"), 1);
    settle(cx, |_| screen.reads() > reads);

    // 막고 있는 세션을 끊으려 하면 몇이 기다리는지 알린다. 그사이 끝났으면 그렇게 말한다.
    screen.state.catalog.lock().unwrap().stop_outcome = StopOutcome::Gone;
    menu_named(cx, handle, cell_id(3, 1), "세션 끊기…");
    wait_shown(cx, handle, "stop-blocked");
    assert_eq!(
        screen.shown(cx, "stop-blocked").as_deref(),
        Some("세션 2개가 이 세션을 기다리고 있습니다")
    );
    assert_eq!(
        screen.shown(cx, "stop-effect").as_deref(),
        Some("연결이 끊기고, 커밋하지 않은 변경은 서버가 되돌립니다")
    );
    click(cx, handle, "stop-run");
    settle(cx, |cx| {
        shown(cx, handle, "sessions-note").as_deref() == Some("12번 세션은 이미 끝났습니다")
    });
    assert_eq!(calls(&screen.state, "stop:End:12"), 1);

    // 서버가 거절하면 이유를 보인다.
    let refused = "stop:End:12".to_owned();
    screen
        .state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push(refused);
    menu_named(cx, handle, cell_id(3, 1), "세션 끊기…");
    wait_shown(cx, handle, "stop-run");
    click(cx, handle, "stop-run");
    settle(cx, |cx| {
        shown(cx, handle, "sessions-note")
            .is_some_and(|note| note.starts_with("12번 세션을 끊지 못했습니다: "))
    });
}

/// 확인 창을 오래 열어 두어도 창은 그대로이고, 물어본 그 세션을 멈춘다. 그사이 화면은 새로 읽어 순서가 바뀐다.
#[gpui_kit::test]
fn question_waits_while_the_list_changes(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::Postgres);
    let handle = screen.handle;
    let refresh = |cx: &mut TestAppContext| {
        let reads = screen.reads();
        cx.executor().advance_clock(Duration::from_secs(6));
        settle(cx, |_| screen.reads() > reads);
        let_settle(cx);
    };
    click(cx, handle, cell_id(0, 1));
    click(cx, handle, "sessions-cancel");
    wait_shown(cx, handle, "stop-who");
    refresh(cx);
    assert!(exists(cx, handle, "stop-who"));
    click(cx, handle, "stop-back");
    // 다 열린 창은 사라지는 움직임이 끝나야 없어진다.
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, |cx| !exists(cx, handle, "stop-who"));
    assert_eq!(calls(&screen.state, "stop:Cancel:11"), 0);

    click(cx, handle, "sessions-cancel");
    wait_shown(cx, handle, "stop-who");
    screen
        .state
        .catalog
        .lock()
        .unwrap()
        .activity
        .sessions
        .reverse();
    refresh(cx);
    click(cx, handle, "stop-run");
    settle(cx, |_| calls(&screen.state, "stop:Cancel:11") == 1);
}

/// 할 수 없는 것은 단추가 꺼져 있다: 쉬는 세션의 쿼리 취소, 이 화면의 세션, 쿼리만 멈출 수 없는 서버.
#[gpui_kit::test]
fn only_possible_stops_are_offered(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::Postgres);
    let handle = screen.handle;
    let stops = |cx: &mut TestAppContext, row: usize| {
        click(cx, handle, cell_id(row, 1));
        ["sessions-cancel", "sessions-end"].map(|id| !disabled(cx, handle, id))
    };
    assert_eq!(stops(cx, 0), [true, true]);
    assert_eq!(stops(cx, 2), [false, false]);
    assert_eq!(stops(cx, 3), [false, true]);
    assert_eq!(stops(cx, 4), [false, true]);
}

#[gpui_kit::test]
fn sql_server_only_disconnects(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::SqlServer);
    click(cx, screen.handle, cell_id(0, 1));
    assert!(!exists(cx, screen.handle, "sessions-cancel"));
    assert!(!disabled(cx, screen.handle, "sessions-end"));
    let labels = menu_texts(cx, screen.handle, cell_id(0, 1));
    assert_eq!(labels, ["세션 끊기…", "─", "SQL 복사"]);
}

/// `ClickHouse`에는 쿼리와 따로 있는 세션이 없다.
#[gpui_kit::test]
fn clickhouse_only_cancels(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::ClickHouse);
    click(cx, screen.handle, cell_id(0, 1));
    assert!(!exists(cx, screen.handle, "sessions-end"));
    assert!(!disabled(cx, screen.handle, "sessions-cancel"));
    let labels = menu_texts(cx, screen.handle, cell_id(0, 1));
    assert_eq!(labels, ["쿼리 취소…", "─", "SQL 복사"]);
}

/// 읽기 전용 연결에서는 보기만 한다.
#[gpui_kit::test]
fn read_only_connection_only_watches(cx: &mut TestAppContext) {
    let (handle, view, state, _fixture) = open_main_view(cx);
    set_catalog(&state, catalog(activity()));
    save_with(cx, &view, CommitMode::Auto, AccessMode::ReadOnly);
    connect_with(cx, handle, &view, &state, "pw");
    settle(cx, |cx| {
        let labels = menu_texts(cx, handle, CONNECTION);
        press(cx, handle, "escape");
        labels.iter().any(|label| label == MENU)
    });
    menu_named(cx, handle, CONNECTION, MENU);
    wait_shown(cx, handle, "sessions-at");
    click(cx, handle, cell_id(0, 1));
    assert!(disabled(cx, handle, "sessions-cancel"));
    assert!(disabled(cx, handle, "sessions-end"));
}

/// 탭과 창이 보이는 동안에만 다시 읽는다. 꺼 두면 다시 읽지 않는다.
#[gpui_kit::test]
fn refresh_runs_only_while_shown(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::Postgres);
    let handle = screen.handle;
    let wait = |cx: &mut TestAppContext, secs| {
        cx.executor().advance_clock(Duration::from_secs(secs));
        let_settle(cx);
    };
    assert_eq!(
        chosen(cx, handle, "sessions-interval").as_deref(),
        Some("5초마다")
    );
    assert_eq!(screen.reads(), 1);
    wait(cx, 6);
    settle(cx, |_| screen.reads() == 2);

    click_tab(cx, handle, 0);
    wait(cx, 60);
    assert_eq!(screen.reads(), 2);
    // 다시 보이면 바로 읽는다.
    press(cx, handle, "ctrl-shift-tab");
    settle(cx, |_| screen.reads() == 3);

    cx.simulate_window_visibility_change(handle, WindowVisibility::Hidden);
    wait(cx, 60);
    assert_eq!(screen.reads(), 3);
    cx.simulate_window_visibility_change(handle, WindowVisibility::Visible);
    settle(cx, |_| screen.reads() == 4);

    screen.choose_interval(cx, 1, "2초마다");
    wait(cx, 3);
    settle(cx, |_| screen.reads() == 5);
    screen.choose_interval(cx, 1, "자동 새로고침 끔");
    wait(cx, 60);
    assert_eq!(screen.reads(), 5);
    screen.refresh(cx);
    assert_eq!(screen.reads(), 6);
}

/// 탭을 닫으면 더 읽지 않는다.
#[gpui_kit::test]
fn closed_tab_stops_reading(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::Postgres);
    click(cx, screen.handle, "sessions-close");
    cx.executor().advance_clock(Duration::from_secs(60));
    let_settle(cx);
    assert_eq!(screen.reads(), 1);
}

/// 권한이 없어 보지 못한 것이 있으면 알린다. 읽지 못하면 앞의 것을 남기고 이유를 보인다.
#[gpui_kit::test]
fn missing_rights_and_failures_are_told(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::Postgres);
    let handle = screen.handle;
    assert!(!exists(cx, handle, "sessions-hidden"));
    let mut hidden = activity();
    hidden.hidden = HiddenSessions::Some(3);
    hidden.locks = LockView::Denied;
    screen.server_has(cx, hidden);
    wait_shown(cx, handle, "sessions-hidden");
    assert_eq!(
        screen.shown(cx, "sessions-hidden").as_deref(),
        Some(
            "세션 3개는 볼 권한이 없어 무엇을 하는지 알 수 없습니다. 락을 볼 권한이 없습니다. 막힌 세션이 있어도 \
             나오지 않습니다"
        )
    );

    let failing = "activity".to_owned();
    screen
        .state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push(failing);
    screen.refresh(cx);
    wait_shown(cx, handle, "sessions-failed");
    assert_eq!(screen.ids(cx).len(), 5);
    screen.state.fail_catalog_calls.lock().unwrap().clear();
    screen.refresh(cx);
    settle(cx, |cx| !exists(cx, handle, "sessions-failed"));
}

/// 연결을 끊으면 보던 것은 남고 멈출 수 없다. 다시 연결하면 다시 읽는다.
#[gpui_kit::test]
fn sessions_outlive_the_connection(cx: &mut TestAppContext) {
    let screen = Screen::sessions(cx, SqlDialect::Postgres);
    let handle = screen.handle;
    click(cx, handle, cell_id(0, 1));
    click(cx, handle, CONNECTION);
    click(cx, handle, "conn-disconnect");
    wait_shown(cx, handle, "sessions-failed");
    assert_eq!(
        screen.shown(cx, "sessions-failed").as_deref(),
        Some("연결이 끊겼습니다")
    );
    assert_eq!(screen.ids(cx).len(), 5);
    for id in ["sessions-refresh", "sessions-cancel", "sessions-end"] {
        assert!(disabled(cx, handle, id), "{id}");
    }

    // 다시 연결하면 새로 읽을 때까지 멈출 수 없다. 앞에 읽은 번호가 다른 세션일 수 있다.
    let hold = &screen.state.held_catalog_calls;
    hold.lock().unwrap().push("activity".into());
    connect_item(cx, handle, &screen.view, &screen.state, 0);
    settle(cx, |cx| !exists(cx, handle, "sessions-failed"));
    assert_eq!(screen.ids(cx).len(), 5);
    assert!(disabled(cx, handle, "sessions-end"));
    screen.state.release_catalog_calls();
    settle(cx, |cx| !disabled(cx, handle, "sessions-end"));
}

/// 세션이 없는 DB(SQLite)에는 메뉴가 없다.
#[gpui_kit::test]
fn menu_is_only_for_servers(cx: &mut TestAppContext) {
    let screen = Screen::open(
        cx,
        SqlDialect::Sqlite,
        CommitMode::Auto,
        catalog(activity()),
    );
    let labels = menu_texts(cx, screen.handle, CONNECTION);
    assert!(labels.iter().any(|label| label == "서버에서 찾기…"));
    assert!(!labels.iter().any(|label| label == MENU), "{labels:?}");
}
