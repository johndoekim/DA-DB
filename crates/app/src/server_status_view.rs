//! 서버 상태 화면(#176): 세션 수, 초당 트랜잭션이나 쿼리, 입출력의 시간 그래프. 작업 영역의 도구 탭에 보인다.
//!
//! 무엇을 그릴지는 드라이버가 정한다([`StatusGraph`]). 여기서는 받은 대로 그린다.
//!
//! 트리 연결에 묻는다([`LoadTarget::ServerStatus`]). 탭이 열려 있는 동안 읽는다. 쿼리를 실행하러 다른 탭에 가 있는 동안에도 읽어야
//! 그사이가 그래프에 남는다. 창을 최소화하면 쉬고, 탭을 닫으면 그만둔다. 앞의 답이 온 뒤에 다음 시간을 센다.
//!
//! 표본은 최근 10분만 둔다. 그래프는 `chart`, 화면은 `view`에 있다.

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, TimeDelta};
use dadb_core::{StatusGraph, StatusSample, Text, status_values, tr_format};
use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, SharedString, Subscription, Task,
    Window,
};

use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::choice::{LabelSelect, choice_select};
use crate::inquiry::Answer;
use crate::live::LiveKey;
use crate::refresh_interval::{INTERVALS, Interval};
use crate::transfer::Asked;

mod chart;
mod view;

use chart::{Joint, LONGEST_SPAN, Moment, TimeAxis, span_for};

const CLOSED_TEXT: Text = Text::new("연결이 끊겼습니다", "The connection was closed");

/// 초당 값은 표본 둘이 있어야 나온다. 처음 것 다음은 주기를 기다리지 않고 바로 읽는다.
const SECOND_SAMPLE: Duration = Duration::from_secs(1);

/// 상태를 볼 연결.
#[derive(Clone)]
pub struct StatusPlace {
    pub live: LiveKey,
    pub connection: String,
    pub graphs: Arc<[StatusGraph]>,
    pub catalog: Entity<CatalogModel>,
}

/// 상태 화면이 `MainView`에 바라는 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusEvent {
    /// 탭에 보일 이름이나 쓰는 연결이 바뀌었다.
    Changed,
}

/// 그릴 수 있게 바꾼 표본.
struct Seen {
    taken: Instant,
    clock: DateTime<Local>,
    joint: Joint,
    /// 그래프와 선의 순서다.
    values: Vec<Option<f64>>,
}

pub struct ServerStatusView {
    live: LiveKey,
    connection: String,
    graphs: Arc<[StatusGraph]>,
    /// 연결이 끊기면 없다. 다시 연결하면 채운다.
    place: Option<StatusPlace>,
    interval: Interval,
    interval_select: Entity<LabelSelect>,
    /// 오래된 것부터.
    seen: VecDeque<Seen>,
    /// 다음 표본과 견줄 것. 쉬면 버린다.
    previous: Option<StatusSample>,
    reading: Asked<()>,
    /// 읽지 못한 이유. 다시 읽으면 지운다.
    failed: Option<SharedString>,
    /// 다음에 읽기를 기다리는 일.
    timer: Option<Task<()>>,
    focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<StatusEvent> for ServerStatusView {}

impl Focusable for ServerStatusView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ServerStatusView {
    pub fn new(place: StatusPlace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let interval = Interval::Seconds(5);
        let (interval_select, on_interval) = choice_select(
            &INTERVALS,
            Some(interval),
            Interval::label,
            Self::choose_interval,
            window,
            cx,
        );
        let on_window =
            cx.observe_window_visibility(window, |view, _, window, cx| view.watch(window, cx));
        let mut view = Self {
            live: place.live,
            connection: place.connection.clone(),
            graphs: Arc::clone(&place.graphs),
            place: Some(place),
            interval,
            interval_select,
            seen: VecDeque::new(),
            previous: None,
            reading: Asked::Idle,
            failed: None,
            timer: None,
            focus: cx.focus_handle(),
            _subscriptions: [on_interval, on_window],
        };
        view.read(window, cx);
        view
    }

    /// 다른 연결의 상태를 본다. 같은 연결이면 보던 것을 잇는다.
    pub fn open(&mut self, place: StatusPlace, window: &mut Window, cx: &mut Context<Self>) {
        self.connection.clone_from(&place.connection);
        if self.live == place.live {
            self.set_place(Some(place), window, cx);
        } else {
            self.withdraw(cx);
            self.seen.clear();
            self.failed = None;
            self.live = place.live;
            self.graphs = Arc::clone(&place.graphs);
            self.place = Some(place);
            self.read(window, cx);
        }
        cx.emit(StatusEvent::Changed);
        cx.notify();
    }

    /// 탭에 보일 이름.
    pub fn label(&self) -> String {
        tr_format!("상태: {}", "Status: {}", self.connection)
    }

    pub fn live(&self) -> LiveKey {
        self.live
    }

    /// 나가 있는 조회와 새로고침을 거둔다. 화면을 버리기 전에 부른다.
    pub fn withdraw(&mut self, cx: &mut Context<Self>) {
        self.rest();
        self.reading.withdraw(cx);
    }

    /// 연결이 달라졌다. 끊기면 보던 것을 남기고, 다시 연결하면 이어서 읽는다.
    pub fn set_place(
        &mut self,
        place: Option<StatusPlace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let catalog =
            |place: &Option<StatusPlace>| place.as_ref().map(|place| place.catalog.entity_id());
        if catalog(&self.place) == catalog(&place) {
            return;
        }
        self.withdraw(cx);
        self.place = place;
        if let Some(place) = &self.place {
            // 다시 연결한 서버의 버전이 달라 그래프가 바뀌었으면 앞의 값과 자리가 맞지 않는다.
            if self.graphs != place.graphs {
                self.graphs = Arc::clone(&place.graphs);
                self.seen.clear();
            }
            self.failed = None;
            self.read(window, cx);
        } else {
            self.failed = Some(CLOSED_TEXT.get().into());
        }
        cx.notify();
    }

    /// 읽기를 쉰다. 쉰 동안은 알 수 없으므로 다음 표본은 앞의 것과 견주지도 잇지도 않는다.
    fn rest(&mut self) {
        self.timer = None;
        self.previous = None;
    }

    /// 창이 보이고 주기가 있으면 읽고, 아니면 쉰다.
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_watched(window) {
            self.read(window, cx);
        } else {
            self.rest();
        }
    }

    fn is_watched(&self, window: &Window) -> bool {
        self.interval != Interval::Off && window.is_visible()
    }

    fn choose_interval(&mut self, interval: Interval, window: &mut Window, cx: &mut Context<Self>) {
        let resting = self.interval == Interval::Off;
        self.interval = interval;
        if resting || interval == Interval::Off {
            self.watch(window, cx);
        } else {
            self.wait_next(window, cx);
        }
    }

    /// 표본을 읽는다. 읽는 중이면 그 답을 기다린다.
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = &self.place else {
            return;
        };
        if matches!(self.reading, Asked::Loading(_)) {
            return;
        }
        self.timer = None;
        let load = LoadTarget::ServerStatus;
        let catalog = place.catalog.clone();
        let answered = Self::sample_arrived;
        self.reading = Asked::ask(Some(&catalog), load, CLOSED_TEXT, answered, window, cx);
        if let Asked::Failed(reason) = &self.reading {
            self.failed = Some(reason.clone());
        }
        cx.notify();
    }

    fn sample_arrived(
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
        match answer {
            Ok(Loaded::ServerStatus(sample)) => {
                self.failed = None;
                self.push(sample);
            }
            Ok(_) => {}
            Err(error) => {
                self.failed = Some(error.text(str::to_owned, CLOSED_TEXT).into());
            }
        }
        if self.is_watched(window) {
            self.wait_next(window, cx);
        } else {
            self.rest();
        }
        cx.notify();
    }

    fn push(&mut self, sample: StatusSample) {
        let previous = self.previous.as_ref();
        self.seen.push_back(Seen {
            taken: sample.taken,
            clock: Local::now(),
            joint: match previous {
                Some(_) => Joint::Joined,
                None => Joint::Apart,
            },
            values: status_values(&self.graphs, previous, &sample),
        });
        let longest = Duration::from_secs(LONGEST_SPAN.into());
        let old = |seen: &Seen| sample.taken.saturating_duration_since(seen.taken) > longest;
        while self.seen.front().is_some_and(old) {
            self.seen.pop_front();
        }
        self.previous = Some(sample);
    }

    /// 다음에 읽을 때를 잡는다.
    fn wait_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.timer = None;
        let (Some(wait), Some(_)) = (self.interval.duration(), &self.place) else {
            return;
        };
        if !window.is_visible() || matches!(self.reading, Asked::Loading(_)) {
            return;
        }
        let wait = match self.seen.back() {
            Some(last) if last.joint == Joint::Apart => wait.min(SECOND_SAMPLE),
            _ => wait,
        };
        self.timer = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(wait).await;
            view.update_in(cx, |view, window, cx| {
                view.timer = None;
                view.read(window, cx);
            })
            .ok();
        }));
    }

    /// 그래프들이 함께 쓰는 가로축. 표본이 없으면 `None`이다.
    fn axis(&self) -> Option<TimeAxis> {
        let last = self.seen.back()?;
        let ago = |seen: &Seen| {
            last.taken
                .saturating_duration_since(seen.taken)
                .as_secs_f32()
        };
        let moments = self.seen.iter().map(|seen| Moment {
            ago: ago(seen),
            clock: clock_text(seen.clock),
            joint: seen.joint,
        });
        let moments = Vec::from_iter(moments);
        let span = span_for(moments.first().map_or(0., |first| first.ago));
        let tick = |ago: u16| clock_text(last.clock - TimeDelta::seconds(ago.into()));
        Some(TimeAxis {
            moments,
            span,
            ticks: [tick(span), tick(span / 2), tick(0)],
        })
    }

    /// 아직 그릴 값이 없는 선이 있는지: 서버에 없거나 볼 권한이 없다.
    fn has_unknown(&self) -> bool {
        let last = self.previous.as_ref();
        last.is_some_and(|sample| sample.values.iter().any(Option::is_none))
    }
}

fn clock_text(clock: DateTime<Local>) -> SharedString {
    clock.format("%H:%M:%S").to_string().into()
}

/// 가로축을 그래프마다 복사하지 않는다.
type SharedAxis = Rc<TimeAxis>;
