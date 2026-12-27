//! 다른 세션을 멈추기 전의 확인 창(#175).

use std::rc::Rc;

use dadb_config::ConnectionTag;
use dadb_core::{ServerSession, SessionState, SessionStop, Text, plural, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, ParentElement as _, SharedString, Styled as _, Window, px};

use crate::confirm_dialog::{FocusOnDialog, confirm_footer, production_tag};
use crate::dialog_style::{dialog_body, open_dialog};

/// 창에 보일 SQL의 최대 글자 수.
const SQL_CHARS: usize = 400;

/// 멈추려는 세션.
pub(super) struct StopRequest {
    pub connection: String,
    pub tag: ConnectionTag,
    pub session: ServerSession,
    /// 이 세션이 막고 있는 세션들.
    pub blocked: Vec<i64>,
    pub stop: SessionStop,
}

/// 무슨 일이 일어나는지.
fn effect_text(session: &ServerSession, stop: SessionStop) -> Text {
    match (stop, session.state) {
        (SessionStop::Cancel, _) => Text::new(
            "실행 중인 쿼리만 멈춥니다. 세션과 열린 트랜잭션은 남습니다",
            "Only the running query stops. The session and its open transaction stay",
        ),
        (SessionStop::End, SessionState::Idle) => Text::new(
            "연결이 끊깁니다. 그 프로그램은 다시 연결해야 합니다",
            "The connection is closed. That program has to connect again",
        ),
        (SessionStop::End, _) => Text::new(
            "연결이 끊기고, 커밋하지 않은 변경은 서버가 되돌립니다",
            "The connection is closed and the server undoes its uncommitted changes",
        ),
    }
}

/// 누구의 세션인지: `세션 1234 · app · 10.0.0.7 · psql`.
fn who_text(session: &ServerSession) -> String {
    let id = session.key.id;
    let id = tr_format!("세션 {id}", "Session {id}");
    let known = [&session.user, &session.client, &session.program];
    let known = known.into_iter().filter_map(|text| text.as_deref());
    std::iter::once(&*id)
        .chain(known)
        .collect::<Vec<_>>()
        .join(" · ")
}

fn shorten(sql: &str) -> String {
    match sql.char_indices().nth(SQL_CHARS) {
        Some((end, _)) => format!("{}…", &sql[..end]),
        None => sql.to_owned(),
    }
}

/// 확인 창을 연다. 단추를 누르면 창을 닫고 `on_stop`을 부른다. Enter로는 멈추지 않는다.
pub(super) fn open_stop_confirm(
    window: &mut Window,
    cx: &mut App,
    request: &StopRequest,
    on_stop: impl Fn(&mut Window, &mut App) + 'static,
) {
    let stop = request.stop;
    let (title, action) = match stop {
        SessionStop::Cancel => (
            tr!("다른 세션의 쿼리 취소", "Cancel another session's query"),
            tr!("쿼리 취소", "Cancel query"),
        ),
        SessionStop::End => (
            tr!("다른 세션 끊기", "Disconnect another session"),
            tr!("세션 끊기", "Disconnect session"),
        ),
    };
    let production = request.tag == ConnectionTag::Production;
    let connection = SharedString::from(request.connection.clone());
    let who = SharedString::from(who_text(&request.session));
    let effect = effect_text(&request.session, stop).get();
    let count = request.blocked.len();
    let blocked = (count > 0).then(|| {
        let sessions_en = plural(count, "session is", "sessions are");
        SharedString::from(tr_format!(
            "세션 {count}개가 이 세션을 기다리고 있습니다",
            "{count} {sessions_en} waiting for this one"
        ))
    });
    let sql = request.session.sql.as_deref().map(shorten);
    let sql = sql.map(SharedString::from);
    let on_stop = Rc::new(on_stop);
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let theme = cx.theme();
        let (muted, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
        let on_stop = Rc::clone(&on_stop);
        dialog
            .title(title)
            .w(px(520.))
            .child(
                dialog_body()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .when(production, |row| row.child(production_tag("stop-tag", cx)))
                            .child(Label::new(connection.clone()).id("stop-connection")),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(Label::new(who.clone()).id("stop-who"))
                            .children(sql.clone().map(|sql| {
                                Label::new(sql)
                                    .id("stop-sql")
                                    .font_family(mono)
                                    .text_color(muted)
                            })),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(Label::new(effect).id("stop-effect"))
                            .children(
                                blocked.clone().map(|text| {
                                    Label::new(text).id("stop-blocked").text_color(muted)
                                }),
                            ),
                    ),
            )
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        // `취소`라고 쓰면 쿼리 취소와 헷갈린다.
                        Button::new("stop-back")
                            .label(tr!("돌아가기", "Go back"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(Button::new("stop-run").danger().label(action).on_click(
                        move |_, window, cx| {
                            window.close_dialog(cx);
                            on_stop(window, cx);
                        },
                    )),
            ))
            .on_ok(|_, _, _| false)
    });
}
