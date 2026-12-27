//! 세션과 락 화면 그리기: 거르기와 새로고침, 알림, 표, 고른 세션.

use dadb_core::{
    Activity, HiddenSessions, LockView, LockWait, ServerSession, SessionFilter, SessionStop,
    plural, tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Editor;
use gpui_kit::component::label::Label;
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::select::Select;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::table::DataTable;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, TestSupportExt as _, Window,
    div, px,
};

use super::table::{state_text, stop_label};
use super::{FILTERS, Note, SessionsView, span_text};
use crate::tab_item::tab_item;
use crate::transfer::Asked;

/// 고른 세션을 보이는 칸의 높이.
const DETAIL_HEIGHT: Pixels = px(240.);
const DETAIL_MIN_HEIGHT: Pixels = px(120.);
const DETAIL_MAX_HEIGHT: Pixels = px(700.);
const INTERVAL_WIDTH: Pixels = px(180.);

fn filter_label(filter: SessionFilter, count: usize) -> String {
    match filter {
        SessionFilter::All => tr_format!("모두 {count}", "All {count}"),
        SessionFilter::Active => tr_format!("활동 중 {count}", "Active {count}"),
        SessionFilter::Blocked => tr_format!("락 {count}", "Locks {count}"),
    }
}

/// 거른 결과가 없을 때의 말.
fn empty_text(filter: SessionFilter) -> &'static str {
    match filter {
        SessionFilter::All => tr!("세션이 없습니다", "No sessions"),
        SessionFilter::Active => tr!("활동 중인 세션이 없습니다", "No active sessions"),
        SessionFilter::Blocked => tr!("막힌 세션이 없습니다", "No blocked sessions"),
    }
}

/// 권한이 없어 보지 못한 것.
fn hidden_text(activity: &Activity) -> Option<String> {
    let sessions = match activity.hidden {
        HiddenSessions::None => None,
        HiddenSessions::Some(count) => {
            let sessions_en = plural(count, "session", "sessions");
            Some(tr_format!(
                "세션 {count}개는 볼 권한이 없어 무엇을 하는지 알 수 없습니다",
                "You are not allowed to see what {count} {sessions_en} are doing"
            ))
        }
        HiddenSessions::Unknown => Some(
            tr!(
                "권한이 없어 자기 사용자의 세션만 보입니다",
                "You are only allowed to see the sessions of your own user"
            )
            .to_owned(),
        ),
    };
    let locks = (activity.locks == LockView::Denied).then(|| {
        tr!(
            "락을 볼 권한이 없습니다. 막힌 세션이 있어도 나오지 않습니다",
            "You are not allowed to see locks. Blocked sessions are not marked"
        )
        .to_owned()
    });
    let parts: Vec<String> = sessions.into_iter().chain(locks).collect();
    (!parts.is_empty()).then(|| parts.join(". "))
}

/// 기다리는 락 하나: 무엇을 누구 때문에 기다리는지.
fn wait_text(wait: &LockWait) -> String {
    let what = match (&wait.object, &wait.mode) {
        (Some(object), Some(mode)) => format!("{object} ({mode})"),
        (Some(text), None) | (None, Some(text)) => text.to_string(),
        (None, None) => tr!("락", "a lock").to_owned(),
    };
    match wait.blocker {
        Some(blocker) => tr_format!(
            "{blocker}번 세션에 막혀 {what} 락을 기다립니다",
            "Waiting for {what}, held by session {blocker}"
        ),
        None => tr_format!(
            "세션 없는 트랜잭션에 막혀 {what} 락을 기다립니다",
            "Waiting for {what}, held by a transaction without a session"
        ),
    }
}

impl SessionsView {
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let selected = FILTERS.iter().position(|filter| *filter == self.filter);
        let count = |filter| {
            self.activity()
                .map_or(0, |seen| seen.filtered(filter).len())
        };
        let filters = FILTERS
            .iter()
            .fold(
                TabBar::new("sessions-filter").selected_index(selected.unwrap_or(0)),
                |bar, filter| bar.child(tab_item().label(filter_label(*filter, count(*filter)))),
            )
            .on_click(cx.listener(|view, at: &usize, window, cx| {
                if let Some(filter) = FILTERS.get(*at) {
                    view.choose_filter(*filter, window, cx);
                }
            }));
        let reading = matches!(self.reading, Asked::Loading(_));
        let at = self.seen.as_ref().map(|seen| {
            let at = &seen.at;
            tr_format!("{at}에 읽음", "Read at {at}")
        });
        h_flex()
            .flex_none()
            .flex_wrap()
            .w_full()
            .px_2()
            .py_1()
            .gap_2()
            .items_center()
            .child(
                div()
                    .id("sessions-filter-bar")
                    .test_support()
                    .child(filters),
            )
            .child(div().flex_1())
            .children(at.map(|at| Label::new(at).id("sessions-at").text_xs().text_color(muted)))
            .child(
                div().w(INTERVAL_WIDTH).flex_none().child(
                    Select::new(&self.interval_select)
                        .id("sessions-interval")
                        .accessibility_label(tr!("새로고침 주기", "Refresh interval")),
                ),
            )
            .child(
                Button::new("sessions-refresh")
                    .label(tr!("새로고침", "Refresh"))
                    .loading(reading && self.seen.is_none())
                    .disabled(self.place.is_none())
                    .on_click(cx.listener(|view, _, window, cx| view.refresh(window, cx))),
            )
    }

    /// 실패, 멈춘 결과, 보지 못한 것.
    fn render_notes(&self, cx: &Context<Self>) -> Vec<Label> {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let failed = self.failed.clone().filter(|_| self.seen.is_some());
        let note = self.note.as_ref().map(|note| match note {
            Note::Done(text) => (text.clone(), theme.foreground),
            Note::Failed(text) => (text.clone(), danger),
        });
        let hidden = self.activity().and_then(hidden_text);
        let line = |id: &'static str, text: SharedString, color: Hsla| {
            Label::new(text).id(id).px_3().pb_1().text_color(color)
        };
        [
            failed.map(|text| line("sessions-failed", text, danger)),
            note.map(|(text, color)| line("sessions-note", text, color)),
            hidden.map(|text| line("sessions-hidden", text.into(), muted)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let Some(activity) = self.activity() else {
            return match &self.failed {
                Some(reason) => message("sessions-failed", reason.clone(), danger),
                None => message(
                    "sessions-reading",
                    tr!("세션을 읽는 중…", "Reading sessions…"),
                    muted,
                ),
            };
        };
        if activity.filtered(self.filter).is_empty() {
            return message("sessions-empty", empty_text(self.filter), muted);
        }
        let table = DataTable::new(&self.table)
            .bordered(false)
            .accessibility_label(tr!("세션", "Sessions"));
        v_resizable("sessions-split")
            .child(resizable_panel().child(table))
            .child(
                resizable_panel()
                    .size(DETAIL_HEIGHT)
                    .size_range(DETAIL_MIN_HEIGHT..DETAIL_MAX_HEIGHT)
                    .child(self.render_details(activity, cx)),
            )
            .into_any_element()
    }

    /// 고른 세션: 하는 일, 기다리는 락, 멈추는 단추, SQL.
    fn render_details(&self, activity: &Activity, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let Some(session) = self.chosen() else {
            let hint = match &self.selected {
                Some(key) => {
                    let id = key.id;
                    tr_format!("{id}번 세션이 끝났습니다", "Session {id} has ended")
                }
                None => tr!(
                    "세션을 선택하면 SQL 전체와 기다리는 락이 여기에 나옵니다",
                    "Select a session to see its full SQL and the locks it waits for"
                )
                .to_owned(),
            };
            return message("sessions-detail-hint", hint, muted);
        };
        let id = session.key.id;
        let state = state_text(activity, session);
        let mut title = tr_format!("세션 {id} · {state}", "Session {id} · {state}");
        if let Some(elapsed) = session.elapsed {
            title = format!("{title} · {}", span_text(elapsed));
        }
        let waits = activity.waits.iter().filter(|wait| wait.waiter == id);
        let waits = waits.enumerate().map(|(at, wait)| {
            Label::new(wait_text(wait))
                .id(("sessions-wait", at))
                .text_color(cx.theme().danger)
        });
        let waits: Vec<Label> = waits.collect();
        let stops = self.stops().iter().map(|stop| {
            let (key, stop) = (session.key.clone(), *stop);
            let refusal = self.refusal(session, stop);
            let id = match stop {
                SessionStop::Cancel => "sessions-cancel",
                SessionStop::End => "sessions-end",
            };
            let button = Button::new(id).label(stop_label(stop));
            let button = match stop {
                SessionStop::Cancel => button,
                SessionStop::End => button.danger(),
            };
            let button = match refusal {
                Some(reason) => button.disabled(true).tooltip(reason.get()),
                None => button,
            };
            button.on_click(cx.listener(move |view, _, window, cx| {
                view.ask_stop(&key, stop, window, cx);
            }))
        });
        let stops: Vec<Button> = stops.collect();
        v_flex()
            .size_full()
            .p_3()
            .gap_2()
            .child(
                h_flex()
                    .flex_none()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(title)
                                .id("sessions-detail")
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        ),
                    )
                    .children(stops),
            )
            .child(
                Label::new(facts_text(session))
                    .id("sessions-facts")
                    .flex_none()
                    .text_color(muted)
                    .truncate(),
            )
            .children(waits)
            .child(
                div().flex_1().min_h_0().w_full().child(
                    Editor::new(&self.sql)
                        .readonly(true)
                        .h_full()
                        .aria_label(tr!("세션의 SQL", "SQL of the session")),
                ),
            )
            .into_any_element()
    }
}

/// 세션을 알아볼 것들: 사용자, DB, 클라이언트, 프로그램, 트랜잭션의 시간, 서버가 적은 대기 이유.
fn facts_text(session: &ServerSession) -> String {
    let known = [
        &session.user,
        &session.database,
        &session.client,
        &session.program,
        &session.waiting,
    ];
    let known = known.into_iter().filter_map(|text| text.as_deref());
    let transaction = session.transaction.map(|open| {
        let open = span_text(open);
        tr_format!("트랜잭션 {open}", "Transaction open {open}")
    });
    let known = known.map(str::to_owned).chain(transaction);
    known.collect::<Vec<_>>().join(" · ")
}

/// 가운데에 두는 한 문장.
fn message(id: &'static str, text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            Label::new(text)
                .id(id)
                .max_w(px(640.))
                .text_center()
                .text_color(color),
        )
        .into_any_element()
}

impl Render for SessionsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("sessions")
            .size_full()
            .track_focus(&self.focus)
            .test_support()
            .child(self.render_toolbar(cx))
            .children(self.render_notes(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(self.render_body(cx)),
            )
    }
}
