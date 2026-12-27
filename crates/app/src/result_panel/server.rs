//! 서버에서 정렬(#82)과 필터(#159): 받은 행에 건 정렬과 필터를, 원래 문장을 감싸 DB가 모든 행에 걸게 다시 실행해 달라고 한다.
//! 실행 전 확인은 화면이 에디터 실행과 같게 한다.

use std::sync::Arc;

use dadb_core::{
    ColumnInfo, ColumnKind, RowFilter, ServerMatching, ServerView, SortDirection, SqlDialect,
    UtcOffsetSource, can_query_on_server, server_view_sql, tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Stateful};

use super::{Notice, ResultPanel, ShownTab};
use crate::live::{ServerRun, ServerRunRequested};
use crate::local_zone::pc_time_zone;
use crate::result_filter::chip_text;

/// 마지막 결과를 낸 문장과, 그 결과에 서버가 건 것. 다시 정렬·필터하거나 내보낼 때와 고칠 대상을 알아낼 때 쓴다.
pub(super) struct ResultBase {
    pub run: ServerRun,
    pub dialect: SqlDialect,
}

impl ResultBase {
    /// 나중에 다시 실행할 글. 서버에 건 것이 있으면 감싼 글이다. 비밀번호 이름의 매개변수는 값 대신 이름을 둔다. 감쌀 수 없으면
    /// `None`이다.
    pub fn rerun_sql(&self) -> Option<String> {
        let ServerRun {
            statement,
            columns,
            view,
            recorded,
            ..
        } = &self.run;
        let statement = recorded.as_ref().unwrap_or(statement);
        if view.is_empty() {
            return Some(statement.clone());
        }
        let zone = pc_time_zone();
        server_view_sql(statement, self.dialect, columns, view, &zone)
            .ok()
            .map(|server| server.sql)
    }
}

impl ServerRun {
    /// 서버에 건 것의 안내: `서버에서 필터하고 정렬했습니다(id 내림차순)`. 받은 행을 다시 정렬했으면(`resorted`) 서버의
    /// 정렬은 말하지 않는다. 보일 것이 없으면 `None`.
    pub fn notice(&self, resorted: bool) -> Option<String> {
        let sorted = self
            .view
            .sort
            .filter(|_| !resorted)
            .map(|(col, direction)| {
                let column = self.columns.get(col).map_or("", |info| &*info.name);
                let order = match direction {
                    SortDirection::Ascending => tr!("오름차순", "ascending"),
                    SortDirection::Descending => tr!("내림차순", "descending"),
                };
                format!("{column} {order}")
            });
        let mut text = match (self.view.filters.is_empty(), sorted) {
            (true, None) => return None,
            (true, Some(sorted)) => tr_format!(
                "서버에서 정렬했습니다({sorted})",
                "Sorted on the server ({sorted})"
            ),
            (false, None) => tr!("서버에서 필터했습니다", "Filtered on the server").to_owned(),
            (false, Some(sorted)) => tr_format!(
                "서버에서 필터하고 정렬했습니다({sorted})",
                "Filtered and sorted on the server ({sorted})"
            ),
        };
        if self.matching == ServerMatching::DatabaseRules {
            text.push_str(tr!(
                " · 글자와 날짜는 DB 규칙으로 비교합니다",
                " · Text and dates follow the database's rules"
            ));
        }
        Some(text)
    }
}

impl ResultPanel {
    /// 보이는 마지막 결과의 문장을 감싸 서버에서 다시 정렬하고 필터할 수 있으면 `true`. 실행 중이면 `false`다. 문장은
    /// 결과마다 한 번만 읽는다.
    pub(super) fn can_query_on_server(&mut self, cx: &App) -> bool {
        if self.shown != ShownTab::Live || self.live_part > 0 {
            return false;
        }
        let delegate = self.live.read(cx).delegate();
        if delegate.state.is_busy() {
            return false;
        }
        let generation = delegate.rows_generation;
        if let Some((seen, wraps)) = self.wraps_on_server
            && seen == generation
        {
            return wraps;
        }
        let wraps = self.result_base.as_ref().is_some_and(|base| {
            can_query_on_server(&base.run.statement, base.dialect, delegate.rows.columns())
        });
        self.wraps_on_server = Some((generation, wraps));
        wraps
    }

    /// 화면에 건 정렬과 필터를 서버로 보내는 단추. 건 것이 있고 문장을 감쌀 수 있을 때만 있다.
    pub(super) fn server_button(&mut self, cx: &mut Context<Self>) -> Option<Button> {
        let delegate = self.live.read(cx).delegate();
        let label = match (delegate.sort.is_some(), delegate.filters().is_empty()) {
            (false, true) => return None,
            (true, true) => tr!("서버에서 정렬", "Sort on server"),
            (false, false) => tr!("서버에서 필터", "Filter on server"),
            (true, false) => tr!("서버에서 정렬·필터", "Sort and filter on server"),
        };
        self.can_query_on_server(cx).then(|| {
            Button::new("server-view")
                .label(label)
                .tooltip(tr!(
                    "문장을 감싸 DB가 모든 행에 이 정렬과 필터를 적용해 다시 보냅니다",
                    "Wraps the statement so the database applies this sort and filter to all rows"
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(view) = this.next_server_view(cx) {
                        this.run_on_server(view, cx);
                    }
                }))
        })
    }

    /// 서버에 이미 건 것에 화면에 건 정렬과 필터를 더한 것.
    fn next_server_view(&self, cx: &App) -> Option<ServerView> {
        let mut view = self.result_base.as_ref()?.run.view.clone();
        let delegate = self.live.read(cx).delegate();
        for filter in delegate.filters().iter() {
            if !view.filters.contains(filter) {
                view.filters.push(filter.clone());
            }
        }
        view.sort = delegate.sort.or(view.sort);
        Some(view)
    }

    /// 마지막 결과의 원래 문장을 `view`대로 감싸 다시 실행해 달라고 한다. 옮길 수 없는 조건이면 까닭을 알린다.
    fn run_on_server(&mut self, view: ServerView, cx: &mut Context<Self>) {
        let Some(base) = &self.result_base else {
            return;
        };
        let columns = self.server_columns(cx);
        let zone = pc_time_zone();
        let zone: &dyn UtcOffsetSource = &zone;
        match server_view_sql(&base.run.statement, base.dialect, &columns, &view, zone) {
            Ok(server) => cx.emit(ServerRunRequested {
                sql: server.sql,
                run: ServerRun {
                    statement: base.run.statement.clone(),
                    columns,
                    view,
                    matching: server.matching,
                    recorded: base.run.recorded.clone(),
                },
            }),
            Err(gap) => {
                self.notice = Some(Notice::problem(gap.to_string()));
                cx.notify();
            }
        }
    }

    /// 마지막 결과의 열. 서버에 건 것이 실패해 결과가 없으면 걸 때의 열이다(조건을 뺄 수 있게).
    pub(super) fn server_columns(&self, cx: &App) -> Arc<[ColumnInfo]> {
        let shown = self.live.read(cx).delegate().rows.shared_columns();
        match &self.result_base {
            Some(base) if shown.is_empty() => Arc::clone(&base.run.columns),
            _ => Arc::clone(shown),
        }
    }

    /// 보이는 결과에 서버가 건 조건.
    fn server_filters(&self) -> &[RowFilter] {
        match &self.result_base {
            Some(base) if self.shown == ShownTab::Live && self.live_part == 0 => {
                &base.run.view.filters
            }
            _ => &[],
        }
    }

    /// 서버에 건 조건의 칩. 빼면 그 조건 없이 다시 실행한다.
    pub(super) fn server_chips(&self, cx: &mut Context<Self>) -> Vec<Stateful<gpui_kit::Div>> {
        let filters = self.server_filters();
        if filters.is_empty() {
            return Vec::new();
        }
        let busy = self.live.read(cx).delegate().state.is_busy();
        let columns = self.server_columns(cx);
        filters
            .iter()
            .enumerate()
            .map(|(ix, filter)| {
                let text = match columns.get(filter.col()) {
                    Some(info) => chip_text(&info.name, filter, info.kind),
                    None => chip_text("", filter, ColumnKind::Other),
                };
                h_flex()
                    .id(("server-chip", ix))
                    .gap_1()
                    .pl_2()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        Label::new(tr_format!("서버 · {text}", "Server · {text}"))
                            .id(("server-chip-text", ix)),
                    )
                    .when(!busy, |chip| {
                        chip.child(
                            Button::new(("server-chip-remove", ix))
                                .label("×")
                                .ghost()
                                .xsmall()
                                .tooltip(tr!(
                                    "이 조건을 빼고 다시 실행합니다",
                                    "Removes this condition and runs the statement again"
                                ))
                                .on_click(cx.listener(move |panel, _, _, cx| {
                                    panel.remove_server_filter(ix, cx);
                                })),
                        )
                    })
            })
            .collect()
    }

    /// 서버에 건 `ix`번째 조건을 빼고 다시 실행해 달라고 한다. 화면에만 건 정렬과 필터는 새 결과와 함께 풀린다.
    fn remove_server_filter(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(base) = &self.result_base else {
            return;
        };
        let mut view = base.run.view.clone();
        if ix < view.filters.len() {
            view.filters.remove(ix);
            self.run_on_server(view, cx);
        }
    }
}
