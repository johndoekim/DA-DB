//! 세션의 표.

use dadb_core::{
    Activity, ServerSession, SessionFilter, SessionKey, SessionState, SessionStop, plural, tr,
    tr_format,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClipboardItem, Context, IntoElement, ParentElement as _, Pixels, SharedString,
    Styled as _, WeakEntity, Window, div, px,
};

use super::{SessionsView, span_text};

/// 표에 보일 SQL의 최대 글자 수. 전체는 아래 칸에 있다.
const SQL_CHARS: usize = 200;

/// 표의 열.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Id,
    State,
    Elapsed,
    Locks,
    /// 기다리는 것을 서버가 적은 글. 막는 세션을 알려 주지 않는 서버에서도 기다린다는 것이 보인다.
    Waiting,
    User,
    Database,
    Client,
    Program,
    Sql,
}

const COLUMNS: [Shown; 10] = [
    Shown::Id,
    Shown::State,
    Shown::Elapsed,
    Shown::Locks,
    Shown::Waiting,
    Shown::User,
    Shown::Database,
    Shown::Client,
    Shown::Program,
    Shown::Sql,
];

impl Shown {
    fn title(self) -> &'static str {
        match self {
            Self::Id => tr!("세션", "Session"),
            Self::State => tr!("상태", "State"),
            Self::Elapsed => tr!("시간", "Time"),
            Self::Locks => tr!("락", "Locks"),
            Self::Waiting => tr!("기다리는 것", "Waiting for"),
            Self::User => tr!("사용자", "User"),
            Self::Database => "DB",
            Self::Client => tr!("클라이언트", "Client"),
            Self::Program => tr!("프로그램", "Program"),
            Self::Sql => "SQL",
        }
    }

    fn width(self) -> Pixels {
        match self {
            Self::Id => px(80.),
            Self::State => px(120.),
            Self::Elapsed => px(100.),
            Self::Locks | Self::Waiting => px(180.),
            Self::User | Self::Database | Self::Client => px(130.),
            Self::Program => px(150.),
            Self::Sql => px(520.),
        }
    }
}

/// 세션이 락에 어떻게 걸려 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grip {
    Free,
    /// 남을 막고 있다.
    Blocking,
    /// 막혀 있다. 남을 막고 있어도 이것이 먼저다.
    Blocked,
}

/// 표의 한 줄.
pub(super) struct Row {
    pub key: SessionKey,
    grip: Grip,
    is_self: bool,
    cells: [SharedString; COLUMNS.len()],
}

/// `filter`에 맞는 세션의 줄들.
pub(super) fn rows(activity: &Activity, filter: SessionFilter) -> Vec<Row> {
    let shown = activity.filtered(filter).into_iter();
    shown
        .map(|at| row(activity, &activity.sessions[at]))
        .collect()
}

fn row(activity: &Activity, session: &ServerSession) -> Row {
    let id = session.key.id;
    let waits = activity.waits.iter().any(|wait| wait.waiter == id);
    let grip = if waits {
        Grip::Blocked
    } else if activity.blocked(id).is_empty() {
        Grip::Free
    } else {
        Grip::Blocking
    };
    let text = |text: &Option<Box<str>>| text.as_deref().unwrap_or_default().to_owned();
    Row {
        key: session.key.clone(),
        grip,
        is_self: session.is_self,
        cells: COLUMNS.map(|column| {
            match column {
                Shown::Id => id.to_string(),
                Shown::State => state_text(activity, session).to_owned(),
                Shown::Elapsed => session.elapsed.map_or_else(String::new, span_text),
                Shown::Locks => locks_text(activity, id),
                Shown::Waiting => text(&session.waiting),
                Shown::User => text(&session.user),
                Shown::Database => text(&session.database),
                Shown::Client => text(&session.client),
                Shown::Program => text(&session.program),
                Shown::Sql => sql_line(session.sql.as_deref().unwrap_or_default()),
            }
            .into()
        }),
    }
}

/// 하는 일. 락을 기다리면 실행 중이라고 하지 않는다.
pub(super) fn state_text(activity: &Activity, session: &ServerSession) -> &'static str {
    let id = session.key.id;
    match session.state {
        SessionState::Running if activity.waits.iter().any(|wait| wait.waiter == id) => {
            tr!("락 대기", "Waiting for lock")
        }
        SessionState::Running => tr!("실행 중", "Running"),
        SessionState::InTransaction => tr!("트랜잭션 열림", "In transaction"),
        SessionState::Idle => tr!("쉬는 중", "Idle"),
        SessionState::Hidden => tr!("볼 수 없음", "Not visible"),
    }
}

/// 누구에게 막혔고 몇을 막고 있는지.
fn locks_text(activity: &Activity, id: i64) -> String {
    let blockers = activity.blockers(id);
    let waits = activity.waits.iter().any(|wait| wait.waiter == id);
    let blocked = match (&blockers[..], waits) {
        ([], false) => None,
        ([], true) => Some(
            tr!(
                "세션 없는 트랜잭션에 막힘",
                "Blocked by a sessionless transaction"
            )
            .to_owned(),
        ),
        (ids, _) => {
            let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
            let ids = ids.join(", ");
            Some(tr_format!("{ids}에 막힘", "Blocked by {ids}"))
        }
    };
    let count = activity.blocked(id).len();
    let blocking = (count > 0).then(|| {
        let sessions_en = plural(count, "session", "sessions");
        tr_format!("{count}개를 막는 중", "Blocking {count} {sessions_en}")
    });
    let parts: Vec<String> = blocked.into_iter().chain(blocking).collect();
    parts.join(" · ")
}

/// 줄바꿈과 이어진 공백을 하나로 줄인 앞부분.
fn sql_line(sql: &str) -> String {
    let mut line = String::new();
    // 긴 글을 다 훑지 않는다. 공백을 줄이면 짧아지므로 넉넉히 읽는다.
    let head = sql.chars().take(SQL_CHARS * 4).collect::<String>();
    for word in head.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    match line.char_indices().nth(SQL_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

pub(super) struct SessionsDelegate {
    rows: Vec<Row>,
    view: WeakEntity<SessionsView>,
}

impl SessionsDelegate {
    pub fn new(view: WeakEntity<SessionsView>) -> Self {
        Self {
            rows: Vec::new(),
            view,
        }
    }

    pub fn set(&mut self, rows: Vec<Row>) {
        self.rows = rows;
    }

    pub fn key(&self, row: usize) -> Option<&SessionKey> {
        self.rows.get(row).map(|row| &row.key)
    }

    fn text(&self, row: usize, col: usize) -> Option<&SharedString> {
        self.rows.get(row)?.cells.get(col)
    }
}

impl TableDelegate for SessionsDelegate {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let shown = COLUMNS[col_ix];
        let column = Column::new(format!("sessions-{col_ix}"), shown.title()).width(shown.width());
        match shown {
            // 옆으로 넘겨도 어느 세션인지 보인다.
            Shown::Id => column.fixed_left(),
            _ => column,
        }
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let row = self.rows.get(row_ix);
        let is_locks = matches!(COLUMNS[col_ix], Shown::State | Shown::Locks);
        let color = match row {
            Some(row) if is_locks && row.grip == Grip::Blocked => Some(theme.danger),
            Some(row) if is_locks && row.grip == Grip::Blocking => Some(theme.warning),
            Some(row) if row.is_self => Some(theme.muted_foreground),
            _ => None,
        };
        div()
            .overflow_hidden()
            .text_ellipsis()
            .when_some(color, gpui_kit::Styled::text_color)
            .child(self.text(row_ix, col_ix).cloned().unwrap_or_default())
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        self.text(row_ix, col_ix).cloned()
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.text(row_ix, col_ix)
            .map_or_else(String::new, ToString::to_string)
    }

    /// 쿼리 취소, 세션 끊기, SQL 복사.
    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let (Some(row), Some(view)) = (self.rows.get(row_ix), self.view.upgrade()) else {
            return menu;
        };
        let view = view.read(cx);
        let Some(session) = view.session(&row.key) else {
            return menu;
        };
        let menu = view.stops().iter().fold(menu, |menu, stop| {
            let (handle, key, stop) = (self.view.clone(), row.key.clone(), *stop);
            menu.item(
                PopupMenuItem::new(stop_label(stop))
                    .disabled(view.refusal(session, stop).is_some())
                    .on_click(move |_, window, cx| {
                        handle
                            .update(cx, |view, cx| view.ask_stop(&key, stop, window, cx))
                            .ok();
                    }),
            )
        });
        let sql = session.sql.clone();
        menu.separator().item(
            PopupMenuItem::new(tr!("SQL 복사", "Copy SQL"))
                .disabled(sql.is_none())
                .on_click(move |_, _, cx| {
                    if let Some(sql) = &sql {
                        cx.write_to_clipboard(ClipboardItem::new_string(sql.to_string()));
                    }
                }),
        )
    }
}

/// 멈추는 메뉴와 단추의 글. 확인을 받으므로 `…`를 붙인다.
pub(super) fn stop_label(stop: SessionStop) -> &'static str {
    match stop {
        SessionStop::Cancel => tr!("쿼리 취소…", "Cancel query…"),
        SessionStop::End => tr!("세션 끊기…", "Disconnect session…"),
    }
}
