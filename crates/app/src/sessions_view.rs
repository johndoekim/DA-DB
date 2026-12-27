//! 세션과 락 화면(#175): 서버의 세션, 실행 중인 SQL, 막고 막힌 락. 다른 세션의 쿼리를 취소하거나 세션을 끊는다. 작업 영역의 도구
//! 탭에 보인다.
//!
//! 트리 연결에 묻는다([`LoadTarget::Activity`]). 자동 새로고침은 탭이 보이는 동안에만 하고(창을 최소화하면 쉰다), 앞의 답이 온 뒤에 다음 시간을 센다. 느린
//! 서버에 조회가 쌓이지 않는다. 새로고침이 실패해도 앞에 읽은 것은 남기고 실패를 함께 보인다.
//!
//! 화면에는 다른 사용자가 실행한 SQL이 나온다. 로그와 파일에 남기지 않는다.
//!
//! 단추와 고른 세션은 `view`, 표는 `table`, 멈추기 전의 확인은 `stop`에 있다.

use std::time::Duration;

use dadb_config::ConnectionTag;
use dadb_core::{
    AccessMode, Activity, ServerSession, SessionFilter, SessionKey, SessionState, SessionStop,
    SessionTools, StopOutcome, Text, tr, tr_format,
};
use gpui_kit::component::input::EditorState;
use gpui_kit::component::table::{TableEvent, TableState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    SharedString, Subscription, Task, Window,
};

use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::choice::{LabelSelect, choice_select};
use crate::inquiry::{Answer, InquiryError};
use crate::live::LiveKey;
use crate::transfer::Asked;

mod stop;
mod table;
mod view;

use stop::{StopRequest, open_stop_confirm};
use table::SessionsDelegate;

const CLOSED_TEXT: Text = Text::new("연결이 끊겼습니다", "The connection was closed");
const REREAD_TEXT: Text = Text::new(
    "다시 연결해 세션을 새로 읽고 있습니다",
    "Reading the sessions again after reconnecting",
);

/// 자동 새로고침의 주기.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interval {
    Off,
    Seconds(u8),
}

pub(crate) const INTERVALS: [Interval; 5] = [
    Interval::Off,
    Interval::Seconds(2),
    Interval::Seconds(5),
    Interval::Seconds(10),
    Interval::Seconds(30),
];

impl Interval {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Off => tr!("자동 새로고침 끔", "Auto-refresh off"),
            Self::Seconds(2) => tr!("2초마다", "Every 2 s"),
            Self::Seconds(5) => tr!("5초마다", "Every 5 s"),
            Self::Seconds(10) => tr!("10초마다", "Every 10 s"),
            Self::Seconds(_) => tr!("30초마다", "Every 30 s"),
        }
    }

    fn duration(self) -> Option<Duration> {
        match self {
            Self::Off => None,
            Self::Seconds(seconds) => Some(Duration::from_secs(seconds.into())),
        }
    }
}

pub(crate) const FILTERS: [SessionFilter; 3] = [
    SessionFilter::All,
    SessionFilter::Active,
    SessionFilter::Blocked,
];

/// 세션을 볼 연결.
#[derive(Clone)]
pub struct SessionsPlace {
    pub live: LiveKey,
    pub connection: String,
    pub tag: ConnectionTag,
    pub access: AccessMode,
    pub tools: SessionTools,
    pub catalog: Entity<CatalogModel>,
}

/// 세션 화면이 `MainView`에 바라는 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionsEvent {
    /// 탭에 보일 이름이나 쓰는 연결이 바뀌었다.
    Changed,
}

/// 탭이 보이는지. 보이지 않으면 저절로 새로고치지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Shown,
    Hidden,
}

/// 마지막으로 읽은 것.
struct Seen {
    activity: Activity,
    /// 읽은 시각(`14:03:05`).
    at: String,
    /// 읽은 트리 연결.
    from: EntityId,
}

/// 화면 위쪽의 한 줄 알림.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Note {
    Done(SharedString),
    Failed(SharedString),
}

pub struct SessionsView {
    live: LiveKey,
    connection: String,
    /// 이 서버에서 할 수 있는 일. 연결이 끊겨도 단추의 자리를 지킨다.
    tools: SessionTools,
    /// 연결이 끊기면 없다. 다시 연결하면 채운다.
    place: Option<SessionsPlace>,
    visibility: Visibility,
    interval: Interval,
    interval_select: Entity<LabelSelect>,
    filter: SessionFilter,
    seen: Option<Seen>,
    reading: Asked<()>,
    /// 읽지 못한 이유. 다시 읽으면 지운다.
    failed: Option<SharedString>,
    /// 다음 새로고침을 기다리는 일.
    timer: Option<Task<()>>,
    stopping: Asked<()>,
    /// 멈추라고 한 세션과 방법. 답이 오면 알림에 쓴다.
    asked_stop: Option<(i64, SessionStop)>,
    note: Option<Note>,
    selected: Option<SessionKey>,
    table: Entity<TableState<SessionsDelegate>>,
    sql: Entity<EditorState>,
    focus: FocusHandle,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<SessionsEvent> for SessionsView {}

impl Focusable for SessionsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SessionsView {
    pub fn new(place: SessionsPlace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let interval = Interval::Seconds(5);
        let (interval_select, on_interval) = choice_select(
            &INTERVALS,
            Some(interval),
            Interval::label,
            Self::choose_interval,
            window,
            cx,
        );
        let weak = cx.weak_entity();
        let table = cx.new(|cx| {
            TableState::new(SessionsDelegate::new(weak), window, cx)
                .col_movable(false)
                .col_selectable(false)
                .sortable(false)
        });
        let on_row = cx.subscribe_in(&table, window, |view, _, event, window, cx| {
            if let TableEvent::SelectRow(row) = event {
                view.select_row(*row, window, cx);
            }
        });
        let sql = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .line_number(false)
                .soft_wrap(true)
        });
        let on_window =
            cx.observe_window_visibility(window, |view, _, window, cx| view.watch(window, cx));
        let mut view = Self {
            live: place.live,
            connection: place.connection.clone(),
            tools: place.tools,
            place: Some(place),
            visibility: Visibility::Hidden,
            interval,
            interval_select,
            filter: SessionFilter::All,
            seen: None,
            reading: Asked::Idle,
            failed: None,
            timer: None,
            stopping: Asked::Idle,
            asked_stop: None,
            note: None,
            selected: None,
            table,
            sql,
            focus: cx.focus_handle(),
            _subscriptions: [on_interval, on_row, on_window],
        };
        view.refresh(window, cx);
        view
    }

    /// 다른 연결의 세션을 본다. 같은 연결이면 보던 것을 그대로 두고 다시 읽는다.
    pub fn open(&mut self, place: SessionsPlace, window: &mut Window, cx: &mut Context<Self>) {
        if self.live != place.live {
            self.forget(window, cx);
            self.live = place.live;
            self.filter = SessionFilter::All;
        }
        self.connection.clone_from(&place.connection);
        self.tools = place.tools;
        self.place = Some(place);
        self.refresh(window, cx);
        cx.emit(SessionsEvent::Changed);
        cx.notify();
    }

    /// 읽은 것을 모두 버린다.
    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.withdraw(cx);
        self.seen = None;
        self.failed = None;
        self.note = None;
        self.selected = None;
        self.show_rows(window, cx);
    }

    /// 탭에 보일 이름.
    pub fn label(&self) -> String {
        tr_format!("세션: {}", "Sessions: {}", self.connection)
    }

    pub fn live(&self) -> LiveKey {
        self.live
    }

    /// 나가 있는 조회와 새로고침을 거둔다. 화면을 버리기 전에 부른다.
    pub fn withdraw(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        self.reading.withdraw(cx);
        self.stopping.withdraw(cx);
        self.asked_stop = None;
    }

    /// 연결이 달라졌다. 끊기면 보던 것을 남기고, 다시 연결하면 다시 읽는다.
    pub fn set_place(
        &mut self,
        place: Option<SessionsPlace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let catalog =
            |place: &Option<SessionsPlace>| place.as_ref().map(|place| place.catalog.entity_id());
        if catalog(&self.place) == catalog(&place) {
            return;
        }
        self.withdraw(cx);
        self.place = place;
        if self.place.is_some() {
            self.failed = None;
            self.refresh(window, cx);
        } else {
            self.failed = Some(CLOSED_TEXT.get().into());
        }
        cx.notify();
    }

    /// 탭이 보이거나 가려졌다. 다시 보이면 바로 읽는다.
    pub fn set_visibility(
        &mut self,
        visibility: Visibility,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.visibility != visibility {
            self.visibility = visibility;
            self.watch(window, cx);
        }
    }

    /// 탭과 창이 모두 보이는지.
    fn is_watched(&self, window: &Window) -> bool {
        self.visibility == Visibility::Shown && window.is_visible()
    }

    /// 보이면 바로 읽어 새로고침을 잇고, 보이지 않으면 쉰다.
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_watched(window) {
            self.timer = None;
        } else if self.interval != Interval::Off {
            self.refresh(window, cx);
        }
    }

    fn choose_interval(&mut self, interval: Interval, window: &mut Window, cx: &mut Context<Self>) {
        self.interval = interval;
        self.wait_next(window, cx);
    }

    /// 다시 읽는다. 읽는 중이면 그 답을 기다린다.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = &self.place else {
            return;
        };
        if matches!(self.reading, Asked::Loading(_)) {
            return;
        }
        self.timer = None;
        let load = LoadTarget::Activity;
        let catalog = place.catalog.clone();
        let answered = Self::activity_arrived;
        self.reading = Asked::ask(Some(&catalog), load, CLOSED_TEXT, answered, window, cx);
        if let Asked::Failed(reason) = &self.reading {
            self.failed = Some(reason.clone());
        }
        cx.notify();
    }

    fn activity_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.reading.waits_for(id) {
            return;
        }
        self.reading = Asked::Idle;
        let Some(from) = self.asks() else {
            return;
        };
        match answer {
            Ok(Loaded::Activity(activity)) => {
                self.failed = None;
                self.seen = Some(Seen {
                    activity: *activity,
                    at: chrono::Local::now().format("%H:%M:%S").to_string(),
                    from,
                });
                self.show_rows(window, cx);
            }
            Ok(_) => {}
            Err(error) => {
                self.failed = Some(error.text(str::to_owned, CLOSED_TEXT).into());
            }
        }
        self.wait_next(window, cx);
        cx.notify();
    }

    /// 다음 새로고침을 잡는다. 탭이 가려졌거나 꺼 두었거나 연결이 없으면 잡지 않는다.
    fn wait_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.timer = None;
        let (Some(wait), Some(_)) = (self.interval.duration(), &self.place) else {
            return;
        };
        if !self.is_watched(window) || matches!(self.reading, Asked::Loading(_)) {
            return;
        }
        self.timer = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(wait).await;
            view.update_in(cx, |view, window, cx| {
                view.timer = None;
                view.refresh(window, cx);
            })
            .ok();
        }));
    }

    fn choose_filter(
        &mut self,
        filter: SessionFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.filter = filter;
        self.show_rows(window, cx);
        cx.notify();
    }

    /// 거른 세션을 표에 넣는다. 고른 세션은 자리가 바뀌어도 그대로 고른다.
    fn show_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self.activity();
        let rows = seen.map_or_else(Vec::new, |seen| table::rows(seen, self.filter));
        let at = rows
            .iter()
            .position(|row| Some(&row.key) == self.selected.as_ref());
        self.table.update(cx, |table, cx| {
            table.delegate_mut().set(rows);
            match at {
                Some(row) if table.selected_row() != Some(row) => {
                    table.set_selected_row(row, cx);
                }
                None => table.clear_selection(cx),
                Some(_) => {}
            }
            table.refresh(cx);
        });
        self.show_sql(window, cx);
    }

    fn select_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.table.read(cx).delegate().key(row).cloned();
        if key != self.selected {
            self.selected = key;
            self.show_sql(window, cx);
            cx.notify();
        }
    }

    /// 고른 세션의 SQL을 아래에 보인다. 같은 글이면 두어, 읽던 자리와 고른 글을 지킨다.
    fn show_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sql = self.chosen().and_then(|session| session.sql.clone());
        let sql = SharedString::from(sql.map_or_else(String::new, String::from));
        self.sql.update(cx, |editor, cx| {
            if editor.value() != sql {
                editor.set_value(sql, window, cx);
            }
        });
    }

    fn activity(&self) -> Option<&Activity> {
        self.seen.as_ref().map(|seen| &seen.activity)
    }

    fn session(&self, key: &SessionKey) -> Option<&ServerSession> {
        let sessions = &self.activity()?.sessions;
        sessions.iter().find(|session| session.key == *key)
    }

    /// 고른 세션. 끝났으면 `None`이다.
    fn chosen(&self) -> Option<&ServerSession> {
        self.session(self.selected.as_ref()?)
    }

    /// 지금 묻는 트리 연결.
    fn asks(&self) -> Option<EntityId> {
        Some(self.place.as_ref()?.catalog.entity_id())
    }

    /// 이 서버에서 할 수 있는 멈추기.
    fn stops(&self) -> &'static [SessionStop] {
        match self.tools {
            SessionTools::None => &[],
            SessionTools::End => &[SessionStop::End],
            SessionTools::CancelAndEnd => &[SessionStop::Cancel, SessionStop::End],
        }
    }

    /// 이 세션에 `stop`을 할 수 없는 이유. 할 수 있으면 `None`이다.
    fn refusal(&self, session: &ServerSession, stop: SessionStop) -> Option<Text> {
        let Some(place) = &self.place else {
            return Some(CLOSED_TEXT);
        };
        // 다시 연결하면 같은 번호가 다른 세션일 수 있다. 서버가 다시 켜졌거나 다른 서버로 이어졌을 때다.
        if self.seen.as_ref().map(|seen| seen.from) != self.asks() {
            return Some(REREAD_TEXT);
        }
        if place.access == AccessMode::ReadOnly {
            return Some(Text::new(
                "읽기 전용 연결에서는 다른 세션을 멈출 수 없습니다",
                "A read-only connection cannot stop other sessions",
            ));
        }
        if session.is_self {
            return Some(Text::new(
                "이 화면이 쓰는 세션입니다",
                "This view uses this session",
            ));
        }
        match (session.state, stop) {
            (SessionState::Hidden, _) => Some(Text::new(
                "볼 권한이 없는 세션은 멈출 수 없습니다",
                "A session you are not allowed to see cannot be stopped",
            )),
            (SessionState::Idle | SessionState::InTransaction, SessionStop::Cancel) => {
                Some(Text::new(
                    "실행 중인 쿼리가 없습니다",
                    "This session is not running a query",
                ))
            }
            _ => None,
        }
    }

    /// 멈춰도 되는지 묻는다.
    fn ask_stop(
        &mut self,
        key: &SessionKey,
        stop: SessionStop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(session), Some(place)) = (self.session(key), &self.place) else {
            return;
        };
        if self.refusal(session, stop).is_some() {
            return;
        }
        let request = StopRequest {
            connection: place.connection.clone(),
            tag: place.tag,
            session: session.clone(),
            blocked: self
                .activity()
                .map_or_else(Vec::new, |activity| activity.blocked(key.id)),
            stop,
        };
        let (view, key, asked) = (cx.weak_entity(), key.clone(), self.asks());
        open_stop_confirm(window, cx, &request, move |window, cx| {
            view.update(cx, |view, cx| {
                // 묻는 동안 연결이 바뀌었으면 그 번호는 물어본 세션이 아닐 수 있다.
                if view.asks() == asked {
                    view.stop(&key, stop, window, cx);
                } else {
                    let text = tr!(
                        "그사이 연결이 바뀌어 요청을 보내지 않았습니다",
                        "Nothing was sent because the connection changed in the meantime"
                    );
                    view.note = Some(Note::Failed(text.into()));
                    cx.notify();
                }
            })
            .ok();
        });
    }

    fn stop(
        &mut self,
        key: &SessionKey,
        stop: SessionStop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = &self.place else {
            return;
        };
        let load = LoadTarget::StopSession {
            key: key.clone(),
            stop,
        };
        let catalog = place.catalog.clone();
        self.stopping.withdraw(cx);
        self.note = None;
        self.asked_stop = Some((key.id, stop));
        let answered = Self::stop_arrived;
        self.stopping = Asked::ask(Some(&catalog), load, CLOSED_TEXT, answered, window, cx);
        if let Asked::Failed(reason) = &self.stopping {
            self.note = Some(Note::Failed(reason.clone()));
        }
        cx.notify();
    }

    fn stop_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.stopping.waits_for(id) {
            return;
        }
        self.stopping = Asked::Idle;
        let Some((session, stop)) = self.asked_stop.take() else {
            return;
        };
        self.note = Some(match answer {
            Ok(Loaded::Stopped(outcome)) => Note::Done(stopped_text(session, stop, outcome).into()),
            Ok(_) => return,
            Err(error) => Note::Failed(stop_failed_text(session, stop, &error).into()),
        });
        // 읽던 것은 멈추기 전의 것이다.
        self.reading.withdraw(cx);
        self.refresh(window, cx);
        cx.notify();
    }

    /// 표의 머리글과 행.
    #[cfg(test)]
    pub fn dump(&self, cx: &App) -> (Vec<String>, Vec<Vec<String>>) {
        self.table.read(cx).dump(cx)
    }
}

/// 세션이 한 일의 시간. 며칠 된 세션도 있어 큰 단위 둘까지만 보인다.
fn span_text(span: Duration) -> String {
    let secs = span.as_secs();
    let (minutes, hours, days) = (secs / 60, secs / 3600, secs / 86400);
    if secs == 0 {
        tr!("1초 미만", "< 1 s").to_owned()
    } else if minutes == 0 {
        tr_format!("{secs}초", "{secs} s")
    } else if hours == 0 {
        tr_format!("{minutes}분 {}초", "{minutes} min {} s", secs % 60)
    } else if days == 0 {
        tr_format!("{hours}시간 {}분", "{hours} h {} min", minutes % 60)
    } else {
        tr_format!("{days}일 {}시간", "{days} d {} h", hours % 24)
    }
}

fn stopped_text(session: i64, stop: SessionStop, outcome: StopOutcome) -> String {
    match (outcome, stop) {
        (StopOutcome::Sent, SessionStop::Cancel) => tr_format!(
            "{session}번 세션에 쿼리 취소를 요청했습니다",
            "Asked session {session} to cancel its query"
        ),
        (StopOutcome::Sent, SessionStop::End) => tr_format!(
            "{session}번 세션에 끊기를 요청했습니다. 되돌릴 변경이 많으면 사라질 때까지 시간이 걸립니다",
            "Asked the server to disconnect session {session}. It can take a while to disappear if \
             there are many changes to undo"
        ),
        (StopOutcome::Gone, _) => tr_format!(
            "{session}번 세션은 이미 끝났습니다",
            "Session {session} has already ended"
        ),
    }
}

fn stop_failed_text(session: i64, stop: SessionStop, error: &InquiryError) -> String {
    let failed = |reason: &str| match stop {
        SessionStop::Cancel => tr_format!(
            "{session}번 세션의 쿼리를 취소하지 못했습니다: {reason}",
            "Could not cancel the query of session {session}: {reason}"
        ),
        SessionStop::End => tr_format!(
            "{session}번 세션을 끊지 못했습니다: {reason}",
            "Could not disconnect session {session}: {reason}"
        ),
    };
    error.text(failed, CLOSED_TEXT)
}
