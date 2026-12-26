//! 다 받지 않은 결과의 전체 행 수(#160). 결과를 낸 문장을 감싼 `SELECT COUNT(*)`를 트리 연결에 묻는다. 보던 결과는 열린 채라
//! 이어서 받을 수 있다.
//!
//! 결과 패널은 연결을 모르므로 화면(`MainView`)이 물을 곳을 정해 준다([`ResultPanel::total_access`]). 셀 편집의 대상 묻기와
//! 같은 길이다.

use dadb_core::{CountScope, Text, UtcOffsetSource, plural, server_count_sql, tr, tr_format};
use gpui_kit::component::button::Button;
use gpui_kit::{Context, Entity, Subscription, WeakEntity};

use super::{ResultPanel, ShownTab};
use crate::catalog_model::{CatalogModel, CatalogStatus, Inspected};
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::local_zone::pc_time_zone;
use crate::query_state::{query_error_text, with_commas_u64};

/// 연결한 뒤 `SET`, `USE`, 임시 테이블 만들기 등을 실행했다.
pub const COUNT_SESSION_CHANGED_TEXT: Text = Text::new(
    "이 연결에서 세션 설정이나 임시 테이블을 바꿔 전체 행 수를 셀 수 없습니다. 트리 연결에서 세므로 수가 다를 수 있습니다",
    "All rows cannot be counted because session settings or temporary tables were changed on this \
     connection. The count runs on the tree connection and could differ",
);
pub const COUNT_NOT_CONNECTED_TEXT: Text = Text::new(
    "연결되어 있지 않아 전체 행 수를 셀 수 없습니다",
    "Not connected, so all rows cannot be counted",
);
/// 트리 연결이 없거나 답을 기다리던 중 사라졌다.
pub const COUNT_NO_CATALOG_TEXT: Text = Text::new(
    "트리 연결이 없어 전체 행 수를 셀 수 없습니다",
    "All rows cannot be counted because there is no tree connection",
);

/// 전체 행 수를 세어 달라고 했다. 화면이 물을 곳을 정해 준다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TotalNeeded;

/// 전체 행 수를 물을 곳.
pub enum TotalAccess {
    /// 그 연결의 트리 연결과, 거기서 세는 범위.
    Catalog {
        model: Entity<CatalogModel>,
        scope: CountScope,
    },
    /// 셀 수 없다. 화면에 보일 까닭이다.
    Refused(&'static str),
}

/// 지금 결과의 전체 행 수.
#[derive(Default)]
pub(super) enum Total {
    #[default]
    Unknown,
    /// 물을 곳을 기다린다.
    Asking,
    Counting {
        id: LoadId,
        model: WeakEntity<CatalogModel>,
        scope: CountScope,
        _watch: [Subscription; 3],
    },
    Known {
        rows: u64,
        scope: CountScope,
    },
}

/// 버려질 때 세던 것을 거둔다. 탭을 닫으면 오래 걸리는 조회가 서버에 남지 않게 한다.
pub(super) fn withdraw_on_release(cx: &mut Context<ResultPanel>) {
    cx.on_release(|panel, cx| {
        if let Total::Counting { id, model, .. } = std::mem::take(&mut panel.total)
            && let Some(model) = model.upgrade()
        {
            model.update(cx, |model, _| model.withdraw_inspect(id));
        }
    })
    .detach();
}

impl ResultPanel {
    /// `전체 행 수` 단추. 다 받지 않은 결과이고 문장을 감쌀 수 있을 때만 있다. 세는 동안에는 취소 단추다.
    pub(super) fn total_button(&mut self, cx: &mut Context<Self>) -> Option<Button> {
        if self.shown != ShownTab::Live {
            return None;
        }
        match self.total {
            Total::Known { .. } => return None,
            Total::Asking | Total::Counting { .. } => {
                return Some(
                    Button::new("total-cancel")
                        .label(tr!("세기 취소", "Cancel count"))
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.drop_total(cx);
                            cx.notify();
                        })),
                );
            }
            Total::Unknown => {}
        }
        let open = self.live.read(cx).delegate().state.has_unread_rows();
        (open && self.can_query_on_server(cx)).then(|| {
            Button::new("total-count")
                .label(tr!("전체 행 수", "Count all rows"))
                .tooltip(tr!(
                    "이 결과가 모두 몇 행인지 DB에서 셉니다. 받은 결과는 그대로 둡니다",
                    "Counts all rows of this result in the database. The fetched rows stay as they are"
                ))
                .on_click(cx.listener(|panel, _, _, cx| {
                    panel.total = Total::Asking;
                    cx.emit(TotalNeeded);
                    cx.notify();
                }))
        })
    }

    /// 탭 안내에 붙일 글: 세는 중이거나 센 행 수.
    pub(super) fn total_status(&self) -> Option<String> {
        match self.total {
            Total::Unknown => None,
            Total::Asking | Total::Counting { .. } => {
                Some(tr!("전체 행 수를 세는 중…", "Counting all rows…").to_owned())
            }
            Total::Known { rows, scope } => Some(total_text(rows, scope)),
        }
    }

    /// 화면이 물을 곳을 정했다.
    pub fn total_access(&mut self, access: TotalAccess, cx: &mut Context<Self>) {
        if !matches!(self.total, Total::Asking) {
            return;
        }
        self.total = Total::Unknown;
        let (model, scope) = match access {
            TotalAccess::Refused(text) => return self.set_problem(text, cx),
            TotalAccess::Catalog { model, scope } => (model, scope),
        };
        let Some(base) = &self.result_base else {
            return;
        };
        let columns = self.server_columns(cx);
        let zone = pc_time_zone();
        let zone: &dyn UtcOffsetSource = &zone;
        let filters = &base.run.view.filters;
        let sql = match server_count_sql(&base.run.statement, base.dialect, &columns, filters, zone)
        {
            Ok(sql) => sql,
            Err(gap) => {
                return self.set_problem(gap.to_string(), cx);
            }
        };
        let load = LoadTarget::RowCount { sql: sql.into() };
        let Some(id) = model.update(cx, |model, cx| model.inspect(load, cx)) else {
            let text = failure(model.read(cx).status());
            return self.set_problem(text, cx);
        };
        let watch = [
            cx.subscribe(&model, |panel, model, event: &Inspected, cx| {
                panel.total_arrived(&model, event.0, cx);
            }),
            cx.observe(&model, |panel, model, cx| {
                let status = model.read(cx).status();
                if !matches!(status, CatalogStatus::Connecting | CatalogStatus::Open) {
                    let text = failure(status);
                    panel.total_failed(text, cx);
                }
            }),
            // 연결을 끊거나 지우면 모델이 사라진다. 기다리던 답은 오지 않는다.
            cx.observe_release(&model, |panel, _, cx| {
                panel.total_failed(COUNT_NO_CATALOG_TEXT.get().to_owned(), cx);
            }),
        ];
        self.total = Total::Counting {
            id,
            model: model.downgrade(),
            scope,
            _watch: watch,
        };
        cx.notify();
    }

    fn total_arrived(
        &mut self,
        model: &Entity<CatalogModel>,
        arrived: LoadId,
        cx: &mut Context<Self>,
    ) {
        let Total::Counting { id, scope, .. } = self.total else {
            return;
        };
        if id != arrived {
            return;
        }
        let Some(result) = model.update(cx, |model, _| model.take_inspected(id)) else {
            return;
        };
        match result {
            Ok(Loaded::RowCount(rows)) => {
                self.total = Total::Known { rows, scope };
                cx.notify();
            }
            Ok(_) => self.total = Total::Unknown,
            Err(error) => {
                let text = count_failed_text(&query_error_text(&error));
                self.total_failed(text, cx);
            }
        }
    }

    /// 세지 못했다. 세는 중이 아니면 아무것도 하지 않는다(다 센 뒤에 연결을 끊었다).
    fn total_failed(&mut self, text: String, cx: &mut Context<Self>) {
        if matches!(self.total, Total::Counting { .. }) {
            self.total = Total::Unknown;
            self.set_problem(text, cx);
        }
    }

    /// 세던 것을 거두고 센 것을 잊는다(취소, 새 실행, 연결 바꿈).
    pub(super) fn drop_total(&mut self, cx: &mut Context<Self>) {
        if let Total::Counting { id, model, .. } = std::mem::take(&mut self.total)
            && let Some(model) = model.upgrade()
        {
            model.update(cx, |model, _| model.withdraw_inspect(id));
        }
    }
}

/// 센 행 수: `전체 123,456행`. 다시 실행한 결과와 다를 수 있으면 무엇을 셌는지 붙인다.
fn total_text(rows: u64, scope: CountScope) -> String {
    let rows_en = plural(rows, "row", "rows");
    let rows = with_commas_u64(rows);
    let scope = match scope {
        CountScope::Committed => "",
        CountScope::WithoutOpenChanges => tr!(
            "(커밋하지 않은 변경 제외)",
            " (uncommitted changes excluded)"
        ),
        CountScope::WithUncommitted => {
            tr!("(커밋하지 않은 행 포함)", " (uncommitted rows included)")
        }
    };
    tr_format!("전체 {rows}행{scope}", "{rows} {rows_en} in total{scope}")
}

fn count_failed_text(message: &str) -> String {
    tr_format!(
        "전체 행 수를 세지 못했습니다: {message}",
        "Could not count all rows: {message}"
    )
}

/// 트리 연결을 쓸 수 없는 까닭.
fn failure(status: CatalogStatus<'_>) -> String {
    match status {
        CatalogStatus::Unavailable(message) | CatalogStatus::Lost(message) => {
            count_failed_text(message)
        }
        CatalogStatus::Connecting | CatalogStatus::Open => COUNT_NO_CATALOG_TEXT.get().to_owned(),
    }
}
