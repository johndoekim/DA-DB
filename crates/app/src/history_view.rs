//! 실행 기록 창(#64). 열 때 `dadb-io` 스레드에서 기록을 읽고, 닫으면 버린다(대기 메모리에 기록을 들지 않는다).
//!
//! 글 검색, 연결, 기간으로 걸러 최근 것부터 보인다. 고른 기록을 에디터에 넣는 일과 기록 켜고 끄기, 지우기는
//! [`HistoryEvent`]로 `MainView`에 넘긴다. 걸러내기와 화면 문구는 순수 함수다.

use std::ops::Range;

use chrono::{Local, LocalResult, TimeZone as _};
use dadb_config::{HistoryEntry, HistoryResult};
use dadb_core::{MASKED_VALUE, Text, plural, tr, tr_format};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, ClickEvent, Context, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, UniformListScrollHandle, Window, div, px,
    uniform_list,
};

use crate::query_state::with_commas;
use crate::single_line::single_line_input;

/// 연결 고르기의 "모든 연결".
const ALL_CONNECTIONS: Text = Text::new("모든 연결", "All connections");
/// 목록 한 줄의 높이.
const ROW_HEIGHT: f32 = 26.;
/// 목록에 보이는 SQL 첫 줄의 최대 글자 수.
const PREVIEW_CHARS: usize = 200;
/// 비밀값 안내.
pub const MASK_NOTE: Text = Text::new(
    "비밀번호 단어가 있는 문장은 값을 가려서 남깁니다",
    "Statements that contain password keywords are saved with the values masked",
);
/// 가린 값이 든 문장을 고르거나 넣었을 때의 안내. `'***'`는 그대로 실행되는 값이라 뜻이 달라진다(최종 검토).
pub const MASKED_SQL_NOTE: Text = Text::new(
    "가린 값('***')이 든 문장입니다. 원래 값으로 바꾼 뒤 실행하세요",
    "This statement has masked values ('***'). Replace them with the original values before you \
     run it",
);

/// `sql`에 가린 값이 드는지(사용자가 직접 쓴 `'***'`도 같이 본다).
#[must_use]
pub fn has_masked_value(sql: &str) -> bool {
    sql.contains(MASKED_VALUE)
}

/// 기간 고르기.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    All,
    Today,
    Week,
    Month,
}

impl Period {
    const ALL: [Self; 4] = [Self::All, Self::Today, Self::Week, Self::Month];

    fn label(self) -> &'static str {
        match self {
            Self::All => tr!("전체", "All"),
            Self::Today => tr!("오늘", "Today"),
            Self::Week => tr!("7일", "7 days"),
            Self::Month => tr!("30일", "30 days"),
        }
    }

    /// 이 기간의 시작(유닉스 밀리초). 전체면 없다. 오늘은 PC 시간대의 0시다.
    #[must_use]
    pub fn since_ms(self, now_ms: i64) -> Option<i64> {
        const DAY_MS: i64 = 24 * 60 * 60 * 1000;
        match self {
            Self::All => None,
            Self::Today => Some(local_midnight_ms(now_ms)),
            Self::Week => Some(now_ms - 7 * DAY_MS),
            Self::Month => Some(now_ms - 30 * DAY_MS),
        }
    }
}

/// `at_ms`가 속한 날의 PC 시간대 0시(유닉스 밀리초).
fn local_midnight_ms(at_ms: i64) -> i64 {
    let LocalResult::Single(at) = Local.timestamp_millis_opt(at_ms) else {
        return at_ms;
    };
    let midnight = at.date_naive().and_hms_opt(0, 0, 0).map(|naive| {
        Local
            .from_local_datetime(&naive)
            .earliest()
            .map_or(at_ms, |time| time.timestamp_millis())
    });
    midnight.unwrap_or(at_ms)
}

/// 걸러낼 조건.
#[derive(Debug, Clone, Copy, Default)]
pub struct HistoryFilter<'a> {
    /// SQL에 든 글(ASCII 대소문자는 가리지 않는다). 비었으면 모두다.
    pub text: &'a str,
    /// 연결 이름. 없으면 모두다.
    pub connection: Option<&'a str>,
    /// 이 시각(유닉스 밀리초) 뒤의 기록만. 없으면 모두다.
    pub since_ms: Option<i64>,
}

/// `entries`(파일 순서, 오래된 것부터)에서 조건에 맞는 기록의 번호를 보낸 시각이 최근인 것부터 돌려준다. 파일
/// 순서는 결과가 정해진 순서라 오래 열어 둔 결과는 뒤에 있다(최종 검토). 시각이 같으면 파일의 뒤쪽이 먼저다.
#[must_use]
pub fn filter_history(entries: &[HistoryEntry], filter: &HistoryFilter) -> Vec<usize> {
    let text = filter.text.trim();
    let mut shown: Vec<usize> = entries
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, entry)| {
            filter
                .connection
                .is_none_or(|connection| entry.connection == connection)
                && filter.since_ms.is_none_or(|since| entry.at_ms >= since)
                && contains_ignore_ascii_case(&entry.sql, text)
        })
        .map(|(index, _)| index)
        .collect();
    shown.sort_by_key(|index| std::cmp::Reverse(entries[*index].at_ms));
    shown
}

/// `haystack`에 `needle`이 드는지. ASCII 대소문자는 가리지 않는다(SQL 키워드). 글마다 소문자 사본을 만들지 않는다.
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let (haystack, needle) = (haystack.as_bytes(), needle.as_bytes());
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

/// 결과 칸 문구.
#[must_use]
pub fn result_text(result: &HistoryResult) -> String {
    let count = |rows: u64| with_commas(usize::try_from(rows).unwrap_or(usize::MAX));
    match result {
        HistoryResult::Command { rows: Some(rows) } => {
            tr_format!("영향받은 행 {}", "Rows affected: {}", count(*rows))
        }
        HistoryResult::Command { rows: None } => tr!("완료", "Done").to_owned(),
        HistoryResult::CommitRolledBack => {
            tr!("커밋하지 못하고 롤백됨", "Could not commit, rolled back").to_owned()
        }
        HistoryResult::Rows { rows, more: false } => {
            let rows_en = plural(*rows, "row", "rows");
            tr_format!("{}행", "{} {rows_en}", count(*rows))
        }
        HistoryResult::Rows { rows, more: true } => {
            let rows_en = plural(*rows, "row", "rows");
            tr_format!(
                "{}행(더 있음)",
                "{} {rows_en} (more available)",
                count(*rows)
            )
        }
        HistoryResult::Failed { message } => tr_format!("실패: {message}", "Failed: {message}"),
        HistoryResult::Cancelled { rows: 0 } => tr!("취소됨", "Canceled").to_owned(),
        HistoryResult::Cancelled { rows } => {
            let rows_en = plural(*rows, "row", "rows");
            tr_format!(
                "취소됨({}행 받음)",
                "Canceled ({} {rows_en} fetched)",
                count(*rows)
            )
        }
    }
}

/// 시각 칸 문구(PC 시간대).
#[must_use]
pub fn time_text(at_ms: i64) -> String {
    match Local.timestamp_millis_opt(at_ms) {
        LocalResult::Single(at) | LocalResult::Ambiguous(at, _) => {
            at.format("%Y-%m-%d %H:%M:%S").to_string()
        }
        LocalResult::None => String::new(),
    }
}

/// 목록에 보이는 SQL: 비지 않은 첫 줄, 앞 [`PREVIEW_CHARS`]자. 줄이 더 있으면 `…`를 붙인다.
#[must_use]
pub fn first_line(sql: &str) -> String {
    let mut lines = sql.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next().unwrap_or_default();
    let mut text: String = first.chars().take(PREVIEW_CHARS).collect();
    if text.len() < first.len() || lines.next().is_some() {
        text.push('…');
    }
    text
}

/// 기록 창이 `MainView`에 넘기는 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryEvent {
    /// 이 SQL을 고른 탭의 에디터에 넣는다.
    Insert(String),
    /// 기록을 켜거나 끈다.
    SetEnabled(bool),
    /// 기록을 모두 지운다.
    Clear,
}

/// 읽은 상태.
enum Loaded {
    Loading,
    Ready {
        entries: Vec<HistoryEntry>,
        enabled: bool,
    },
    Failed(String),
}

/// 기록 창의 본문.
pub struct HistoryView {
    loaded: Loaded,
    search: Entity<InputState>,
    connection: Entity<SelectState<SearchableVec<SharedString>>>,
    period: Entity<SelectState<SearchableVec<&'static str>>>,
    connection_filter: Option<SharedString>,
    period_filter: Period,
    /// 기간을 셀 때의 지금. 읽었을 때 정한다.
    now_ms: i64,
    /// 보이는 기록의 번호(최근 것부터).
    shown: Vec<usize>,
    /// 고른 줄(`shown` 안의 자리).
    selected: Option<usize>,
    /// "모두 지우기"를 눌러 확인을 기다린다.
    confirm_clear: bool,
    /// 켜고 끄기·지우기 실패 문구.
    notice: Option<String>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<HistoryEvent> for HistoryView {}

impl HistoryView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx
            .new(|cx| InputState::new(window, cx).placeholder(tr!("SQL 내용 찾기", "Find in SQL")));
        let connection = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec![SharedString::from(ALL_CONNECTIONS.get())]),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let period = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(Period::ALL.map(Period::label).to_vec()),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let subscriptions = vec![
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refilter(cx);
                }
            }),
            cx.subscribe(
                &connection,
                |this, _, event: &SelectEvent<SearchableVec<SharedString>>, cx| {
                    if let SelectEvent::Confirm(Some(name)) = event {
                        this.connection_filter =
                            (name.as_ref() != ALL_CONNECTIONS.get()).then(|| name.clone());
                        this.refilter(cx);
                    }
                },
            ),
            cx.subscribe(
                &period,
                |this, _, event: &SelectEvent<SearchableVec<&'static str>>, cx| {
                    if let SelectEvent::Confirm(Some(label)) = event
                        && let Some(period) = Period::ALL
                            .into_iter()
                            .find(|period| period.label() == *label)
                    {
                        this.period_filter = period;
                        this.refilter(cx);
                    }
                },
            ),
        ];
        Self {
            loaded: Loaded::Loading,
            search,
            connection,
            period,
            connection_filter: None,
            period_filter: Period::All,
            now_ms: 0,
            shown: Vec::new(),
            selected: None,
            confirm_clear: false,
            notice: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// 읽은 기록을 받는다. `now_ms`는 기간을 셀 때의 지금이다.
    pub fn set_loaded(
        &mut self,
        loaded: Result<(Vec<HistoryEntry>, bool), String>,
        now_ms: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.now_ms = now_ms;
        match loaded {
            Ok((entries, enabled)) => {
                let mut names: Vec<SharedString> = entries
                    .iter()
                    .map(|entry| SharedString::from(entry.connection.clone()))
                    .collect();
                names.sort();
                names.dedup();
                names.insert(0, SharedString::from(ALL_CONNECTIONS.get()));
                self.connection.update(cx, |select, cx| {
                    select.set_items(SearchableVec::new(names), window, cx);
                    select.set_selected_index(Some(IndexPath::new(0)), window, cx);
                });
                self.connection_filter = None;
                self.loaded = Loaded::Ready { entries, enabled };
            }
            Err(message) => self.loaded = Loaded::Failed(message),
        }
        self.refilter(cx);
    }

    /// 켜고 끄기의 결과를 받는다.
    pub fn enabled_changed(&mut self, result: Result<bool, String>, cx: &mut Context<Self>) {
        match (result, &mut self.loaded) {
            (Ok(on), Loaded::Ready { enabled, .. }) => {
                *enabled = on;
                self.notice = None;
            }
            (Ok(_), _) => {}
            (Err(message), _) => self.notice = Some(message),
        }
        cx.notify();
    }

    /// 지우기의 결과를 받는다.
    pub fn cleared(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.confirm_clear = false;
        match result {
            Ok(()) => {
                if let Loaded::Ready { entries, .. } = &mut self.loaded {
                    entries.clear();
                }
                self.notice = None;
                self.refilter(cx);
            }
            Err(message) => {
                self.notice = Some(message);
                cx.notify();
            }
        }
    }

    /// 고른 기록의 SQL.
    pub fn selected_sql(&self) -> Option<String> {
        let Loaded::Ready { entries, .. } = &self.loaded else {
            return None;
        };
        let index = *self.shown.get(self.selected?)?;
        entries.get(index).map(|entry| entry.sql.clone())
    }

    /// 기록을 켰는지. 아직 읽지 않았으면 `None`이다.
    pub fn enabled(&self) -> Option<bool> {
        match self.loaded {
            Loaded::Ready { enabled, .. } => Some(enabled),
            Loaded::Loading | Loaded::Failed(_) => None,
        }
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.shown = match &self.loaded {
            Loaded::Ready { entries, .. } => {
                let text = self.search.read(cx).value();
                let filter = HistoryFilter {
                    text: &text,
                    connection: self.connection_filter.as_deref(),
                    since_ms: self.period_filter.since_ms(self.now_ms),
                };
                filter_history(entries, &filter)
            }
            Loaded::Loading | Loaded::Failed(_) => Vec::new(),
        };
        self.selected = (!self.shown.is_empty()).then_some(0);
        self.scroll.scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    }

    fn select_row(&mut self, row: usize, event: &ClickEvent, cx: &mut Context<Self>) {
        self.selected = Some(row);
        if event.click_count() >= 2
            && let Some(sql) = self.selected_sql()
        {
            cx.emit(HistoryEvent::Insert(sql));
        }
        cx.notify();
    }

    /// "기록 끄기"·"기록 켜기"를 눌렀다.
    pub fn toggle_enabled(&mut self, cx: &mut Context<Self>) {
        if let Some(enabled) = self.enabled() {
            cx.emit(HistoryEvent::SetEnabled(!enabled));
        }
    }

    /// "모두 지우기"를 눌렀다. 한 번 더 확인한다.
    pub fn ask_clear(&mut self, cx: &mut Context<Self>) {
        self.confirm_clear = true;
        cx.notify();
    }

    /// 지우기 확인을 기다리는지.
    pub fn confirming_clear(&self) -> bool {
        self.confirm_clear
    }

    /// 지우기를 확인했다.
    pub fn confirm_clear(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.emit(HistoryEvent::Clear);
    }

    /// 지우기를 그만뒀다.
    pub fn cancel_clear(&mut self, cx: &mut Context<Self>) {
        self.confirm_clear = false;
        cx.notify();
    }

    /// 검색칸에 글을 넣는다(화면 테스트).
    #[cfg(test)]
    pub fn search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
        self.refilter(cx);
    }

    /// 연결을 고른다(화면 테스트). 펼친 목록은 테스트에서 누를 수 없어 고른 값을 바로 넣는다.
    #[cfg(test)]
    pub fn choose_connection(&mut self, name: Option<&str>, cx: &mut Context<Self>) {
        self.connection_filter = name.map(|name| SharedString::from(name.to_owned()));
        self.refilter(cx);
    }

    /// 보이는 줄의 SQL들(화면 테스트).
    #[cfg(test)]
    pub fn shown_sql(&self) -> Vec<String> {
        let Loaded::Ready { entries, .. } = &self.loaded else {
            return Vec::new();
        };
        self.shown
            .iter()
            .filter_map(|index| entries.get(*index).map(|entry| entry.sql.clone()))
            .collect()
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::AnyElement> {
        let Loaded::Ready { entries, .. } = &self.loaded else {
            return Vec::new();
        };
        let theme = cx.theme();
        let (selected_bg, muted, danger) = (theme.accent, theme.muted_foreground, theme.danger);
        range
            .filter_map(|row| {
                let entry = entries.get(*self.shown.get(row)?)?;
                let failed = matches!(
                    entry.result,
                    HistoryResult::Failed { .. } | HistoryResult::CommitRolledBack
                );
                Some(
                    h_flex()
                        .id(("history-row", row))
                        .test_support()
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .px_2()
                        .gap_3()
                        .items_center()
                        .when(self.selected == Some(row), |line| line.bg(selected_bg))
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            this.select_row(row, event, cx);
                        }))
                        .child(
                            Label::new(time_text(entry.at_ms))
                                .text_xs()
                                .text_color(muted)
                                .flex_none()
                                .w(px(130.)),
                        )
                        .child(
                            Label::new(entry.connection.clone())
                                .text_xs()
                                .flex_none()
                                .w(px(120.))
                                .truncate(),
                        )
                        .child(
                            Label::new(result_text(&entry.result))
                                .text_xs()
                                .flex_none()
                                .w(px(150.))
                                .truncate()
                                .when(failed, |label| label.text_color(danger)),
                        )
                        .child(
                            Label::new(first_line(&entry.sql))
                                .id(("history-sql", row))
                                .text_xs()
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// 목록 위의 상태 줄: 불러오는 중, 읽지 못한 까닭, 보이는 개수.
    fn status_text(&self) -> String {
        match &self.loaded {
            Loaded::Loading => tr!("불러오는 중…", "Loading…").to_owned(),
            Loaded::Failed(message) => tr_format!(
                "기록을 읽지 못했습니다: {message}",
                "Could not read the history: {message}"
            ),
            Loaded::Ready { entries, enabled } => {
                let off = if *enabled {
                    ""
                } else {
                    tr!(" · 기록 꺼짐", " · History is off")
                };
                let (all, shown) = (with_commas(entries.len()), with_commas(self.shown.len()));
                tr_format!(
                    "{all}개 중 {shown}개{off} · {MASK_NOTE}",
                    "{shown} of {all}{off} · {MASK_NOTE}"
                )
            }
        }
    }
}

impl Render for HistoryView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border, danger) = (theme.muted_foreground, theme.border, theme.danger);
        let status = self.status_text();
        let selected = self.selected_sql();
        let masked = selected.as_deref().is_some_and(has_masked_value);
        let truncated = match &self.loaded {
            Loaded::Ready { entries, .. } => self
                .selected
                .and_then(|row| self.shown.get(row))
                .and_then(|index| entries.get(*index))
                .is_some_and(|entry| entry.truncated),
            Loaded::Loading | Loaded::Failed(_) => false,
        };
        let count = self.shown.len();
        let list = uniform_list(
            "history-list",
            count,
            cx.processor(|this, range: Range<usize>, _window, cx| this.render_rows(range, cx)),
        )
        .track_scroll(&self.scroll)
        .h(px(300.));
        v_flex()
            .gap_2()
            .w_full()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().flex_1().child(
                            single_line_input(&self.search)
                                .aria_label(tr!("기록 검색", "Search history")),
                        ),
                    )
                    .child(div().w(px(160.)).child(Select::new(&self.connection)))
                    .child(div().w(px(100.)).child(Select::new(&self.period))),
            )
            .child(
                Label::new(status)
                    .id("history-status")
                    .text_xs()
                    .text_color(muted),
            )
            .when_some(self.notice.clone(), |column, notice| {
                column.child(Label::new(notice).id("history-notice").text_color(danger))
            })
            .child(
                div()
                    .border_1()
                    .border_color(border)
                    .rounded_sm()
                    .child(list),
            )
            .child(
                // 긴 SQL도 끝까지 볼 수 있게 스크롤한다.
                div()
                    .id("history-preview-box")
                    .h(px(110.))
                    .p_2()
                    .border_1()
                    .border_color(border)
                    .rounded_sm()
                    .overflow_y_scroll()
                    .child(
                        Label::new(selected.unwrap_or_default())
                            .id("history-preview")
                            .text_xs(),
                    ),
            )
            .when(masked, |column| {
                column.child(
                    Label::new(MASKED_SQL_NOTE.get())
                        .id("history-masked")
                        .text_xs()
                        .text_color(danger),
                )
            })
            .when(truncated, |column| {
                column.child(
                    Label::new(tr!(
                        "길어서 앞부분만 남긴 기록입니다",
                        "This entry was too long, so only the beginning was kept"
                    ))
                    .id("history-truncated")
                    .text_xs()
                    .text_color(muted),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use dadb_config::{HistoryEntry, HistoryResult};

    use super::{HistoryFilter, Period, filter_history, first_line, has_masked_value, result_text};

    fn entry(at_ms: i64, connection: &str, sql: &str) -> HistoryEntry {
        HistoryEntry {
            at_ms,
            connection: connection.into(),
            connection_id: None,
            sql: sql.into(),
            truncated: false,
            result: HistoryResult::Command { rows: None },
            elapsed_ms: None,
        }
    }

    #[test]
    fn filter_returns_recent_first_and_matches_all_conditions() {
        let entries = [
            entry(1_000, "로컬 PG", "SELECT 1"),
            entry(2_000, "운영 PG", "select * FROM users"),
            entry(3_000, "로컬 PG", "UPDATE users SET a = 1"),
            entry(4_000, "로컬 PG", "DELETE FROM 주문"),
        ];
        let all = HistoryFilter::default();
        assert_eq!(filter_history(&entries, &all), [3, 2, 1, 0]);
        let users = HistoryFilter {
            text: " Users ",
            ..all
        };
        assert_eq!(filter_history(&entries, &users), [2, 1]);
        let local_users = HistoryFilter {
            connection: Some("로컬 PG"),
            ..users
        };
        assert_eq!(filter_history(&entries, &local_users), [2]);
        let recent = HistoryFilter {
            since_ms: Some(2_500),
            ..all
        };
        assert_eq!(filter_history(&entries, &recent), [3, 2]);
        let korean = HistoryFilter {
            text: "주문",
            ..all
        };
        assert_eq!(filter_history(&entries, &korean), [3]);
    }

    /// 목록은 보낸 시각 순서다. 오래 열어 둔 결과가 나중에 덧붙여져도 제자리에 보인다(최종 검토).
    #[test]
    fn list_is_ordered_by_sent_time() {
        let entries = [
            entry(1_000, "로컬 PG", "SELECT 1"),
            entry(3_000, "로컬 PG", "SELECT 3"),
            // 2초에 보내고 오래 열어 둔 결과.
            entry(2_000, "로컬 PG", "SELECT * FROM big"),
            entry(3_000, "로컬 PG", "SELECT 4"),
        ];
        assert_eq!(
            filter_history(&entries, &HistoryFilter::default()),
            [3, 1, 2, 0]
        );
    }

    #[test]
    fn masked_values_are_noticed() {
        assert!(has_masked_value("ALTER ROLE r PASSWORD '***'"));
        assert!(!has_masked_value("SELECT '*'"));
    }

    #[test]
    fn periods() {
        let now = 1_765_000_000_000;
        assert_eq!(Period::All.since_ms(now), None);
        assert_eq!(Period::Week.since_ms(now), Some(now - 7 * 86_400_000));
        assert_eq!(Period::Month.since_ms(now), Some(now - 30 * 86_400_000));
        let today = Period::Today.since_ms(now).unwrap();
        assert!(today <= now && now - today < 86_400_000, "{today}");
    }

    #[test]
    fn result_texts() {
        assert_eq!(
            result_text(&HistoryResult::Command { rows: Some(1_234) }),
            "영향받은 행 1,234"
        );
        assert_eq!(result_text(&HistoryResult::Command { rows: None }), "완료");
        assert_eq!(
            result_text(&HistoryResult::CommitRolledBack),
            "커밋하지 못하고 롤백됨"
        );
        assert_eq!(
            result_text(&HistoryResult::Rows {
                rows: 1_000,
                more: true
            }),
            "1,000행(더 있음)"
        );
        assert_eq!(
            result_text(&HistoryResult::Rows {
                rows: 3,
                more: false
            }),
            "3행"
        );
        assert_eq!(
            result_text(&HistoryResult::Failed {
                message: "구문 오류".into()
            }),
            "실패: 구문 오류"
        );
        assert_eq!(result_text(&HistoryResult::Cancelled { rows: 0 }), "취소됨");
        assert_eq!(
            result_text(&HistoryResult::Cancelled { rows: 10 }),
            "취소됨(10행 받음)"
        );
    }

    #[test]
    fn first_line_shows_first_nonempty_line() {
        assert_eq!(first_line("SELECT 1"), "SELECT 1");
        assert_eq!(first_line("\n  -- 주석\nSELECT 1"), "-- 주석…");
        assert_eq!(first_line(""), "");
        assert_eq!(first_line(&"가".repeat(300)).chars().count(), 201);
    }
}
