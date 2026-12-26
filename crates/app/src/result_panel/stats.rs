//! 고른 범위나 열의 통계(#160)를 상태 글과 같은 줄에 보인다. 누르면 그 값을 복사한다.
//!
//! 그릴 때마다 고른 것이 바뀌었는지만 견준다([`ResultPanel::sync_stats`]). 셀이 적으면 그 자리에서, 많으면 백그라운드에서
//! 셈한다.

use std::future::poll_fn;
use std::ops::Range;
use std::task::Poll;

use dadb_core::{CellStats, StatsBuilder, UtcOffsetSource, Value, plural, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::table::TableSelection;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Div, EntityId, SharedString, Task};

use super::cell_block::CellBlock;
use super::{ResultPanel, ResultTableDelegate, plain_message};
use crate::cell_range::CellRange;
use crate::local_zone::pc_time_zone;
use crate::query_state::{group_number, with_commas};

/// 이보다 많은 셀은 백그라운드에서 셈한다. 셀 하나에 0.1 µs쯤이라 이만큼은 그리는 시간에 드러나지 않는다.
const INLINE_CELLS: usize = 2_000;
/// 백그라운드에서 이만큼 셈할 때마다 쉰다. 그동안 고른 것이 바뀌었으면 거기서 멈춘다.
const CELLS_PER_TURN: usize = 8_192;
/// 통계 값에 보일 글자 수. 넘으면 줄이고 툴팁에 모두 보인다.
const STAT_CHARS: usize = 40;

/// 고른 것의 통계.
#[derive(Default)]
pub(super) struct SelectionStats {
    /// 셈했거나 셈하는 중인 것. 고른 범위나 열이 없으면 `None`.
    key: Option<StatsKey>,
    ready: Option<CellStats>,
    /// 셈하는 작업. 버리면 멈춘다.
    task: Option<Task<()>>,
}

/// 어느 표의 어느 셀을 어떤 값으로 셈했는지.
#[derive(PartialEq)]
struct StatsKey {
    block: BlockKey,
    /// 받은 행 수. 열을 골랐으면 묶음이 올 때마다 셀이 는다.
    received: usize,
    /// 보이는 순서(정렬, 필터)와 그것을 만드는 중인지.
    view: (u64, bool),
    /// 셀 편집.
    edits: u64,
}

#[derive(PartialEq)]
struct BlockKey {
    table: EntityId,
    generation: u64,
    col_moves: u64,
    selected: Selected,
}

/// 통계를 보일 만한 고른 것(보이는 번호).
#[derive(Clone, Copy, PartialEq)]
enum Selected {
    Column(usize),
    Range(CellRange),
}

impl Selected {
    fn of(selection: TableSelection, delegate: &ResultTableDelegate) -> Option<Self> {
        match selection {
            TableSelection::Cell(..) => delegate.range.range().map(Self::Range),
            TableSelection::Column(col) => Some(Self::Column(col)),
            TableSelection::Row(_) | TableSelection::None => None,
        }
    }
}

impl CellBlock {
    /// 바로 셈한다.
    fn stats(&self) -> CellStats {
        let mut stats = StatsBuilder::default();
        self.add_rows(&mut stats, self.shown_rows());
        stats.finish()
    }

    /// 쉬어 가며 셈한다. 작업을 버리면 쉬는 자리에서 멈춘다.
    async fn stats_in_turns(self) -> CellStats {
        let mut stats = StatsBuilder::default();
        let rows = self.shown_rows();
        let step = (CELLS_PER_TURN / self.width().max(1)).max(1);
        for start in rows.clone().step_by(step) {
            self.add_rows(&mut stats, start..rows.end.min(start + step));
            next_turn().await;
        }
        stats.finish()
    }

    fn add_rows<'a>(&'a self, stats: &mut StatsBuilder<'a>, rows: Range<usize>) {
        for value in rows.flat_map(|row| self.row(row)) {
            stats.add(value);
        }
    }
}

/// 실행기에 한 번 차례를 넘긴다.
async fn next_turn() {
    let mut yielded = false;
    poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

impl ResultPanel {
    /// 통계를 보이는 탭에서 고른 것에 맞춘다. 그릴 때마다 부른다. 고른 것과 값이 그대로면 견주기만 한다.
    pub(super) fn sync_stats(&mut self, cx: &mut Context<Self>) {
        if self.showing_messages(cx) {
            self.stats = SelectionStats::default();
            return;
        }
        let shown = self.shown_table().clone();
        let table = shown.read(cx);
        let delegate = table.delegate();
        let Some(selected) = Selected::of(table.selection(), delegate) else {
            self.stats = SelectionStats::default();
            return;
        };
        let key = StatsKey {
            block: BlockKey {
                table: shown.entity_id(),
                generation: delegate.rows_generation,
                col_moves: delegate.col_moves,
                selected,
            },
            received: delegate.rows.row_count(),
            view: (delegate.view_generation, delegate.view_pending()),
            edits: delegate.edit_revision(),
        };
        if self.stats.key.as_ref() == Some(&key) {
            return;
        }
        let Some(block) = delegate.selected_block(table.selection()) else {
            self.stats = SelectionStats::default();
            return;
        };
        // 고른 것이 그대로이고 행만 더 왔으면 새 값이 나올 때까지 앞 값을 둔다. 셀 수가 함께 보여 틀린 말이 되지 않는다.
        if self.stats.key.as_ref().map(|old| &old.block) != Some(&key.block) {
            self.stats.ready = None;
        }
        self.stats.key = Some(key);
        if block.len() <= INLINE_CELLS {
            self.stats.ready = Some(block.stats());
            self.stats.task = None;
            return;
        }
        let stats = cx.background_executor().spawn(block.stats_in_turns());
        self.stats.task = Some(cx.spawn(async move |panel, cx| {
            let stats = stats.await;
            // 패널이 없어졌으면 할 일이 없다.
            let _ = panel.update(cx, |panel, cx| {
                panel.stats.ready = Some(stats);
                panel.stats.task = None;
                cx.notify();
            });
        }));
    }

    /// 상태 글 옆의 통계. 범위나 열을 고르지 않았으면 `None`.
    pub(super) fn render_stats(&self, cx: &mut Context<Self>) -> Option<Div> {
        let key = self.stats.key.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let line = h_flex().min_w_0().overflow_hidden().gap_1();
        let Some(stats) = &self.stats.ready else {
            let text = tr!("선택한 셀 계산 중…", "Calculating the selected cells…");
            return Some(line.child(plain_message("selection-stats", text, muted)));
        };
        let partial =
            matches!(key.block.selected, Selected::Column(_)) && self.shown_more_to_fetch(cx);
        let text = count_text(stats, partial);
        Some(
            line.child(plain_message("selection-stats", text, muted))
                .children(
                    stat_values(stats)
                        .into_iter()
                        .map(|(stat, value)| stat_button(stat, value, cx)),
                ),
        )
    }

    /// 보이는 표가 더 받을 행이 남은 결과인지.
    fn shown_more_to_fetch(&self, cx: &App) -> bool {
        self.shown_table().read(cx).delegate().more_to_fetch()
    }

    fn copy_stat(&mut self, stat: Stat, value: &SharedString, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
        let name = stat.name();
        let text = tr_format!("{name} 값을 복사했습니다", "Copied the value: {name}");
        self.set_notice(text, cx);
    }
}

/// 값을 보이는 통계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stat {
    Sum,
    Average,
    Min,
    Max,
}

impl Stat {
    fn id(self) -> &'static str {
        match self {
            Self::Sum => "stat-sum",
            Self::Average => "stat-average",
            Self::Min => "stat-min",
            Self::Max => "stat-max",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Sum => tr!("합계", "Sum"),
            Self::Average => tr!("평균", "Average"),
            Self::Min => tr!("최소", "Min"),
            Self::Max => tr!("최대", "Max"),
        }
    }
}

/// `셀 6개 · 숫자 4개`. 수가 아닌 셀이 없으면 셀 수만 쓴다. `partial`이면 더 받을 행이 남은 열이다.
fn count_text(stats: &CellStats, partial: bool) -> String {
    let cells_en = plural(stats.cells, "cell", "cells");
    let cells = with_commas(stats.cells);
    let fetched = if partial {
        tr!("(받은 행만)", " (fetched rows only)")
    } else {
        ""
    };
    let mut text = tr_format!("셀 {cells}개{fetched}", "{cells} {cells_en}{fetched}");
    if let Some(numbers) = &stats.numbers
        && numbers.count != stats.cells
    {
        let numbers_en = plural(numbers.count, "number", "numbers");
        let count = with_commas(numbers.count);
        text.push_str(&tr_format!(" · 숫자 {count}개", " · {count} {numbers_en}"));
    }
    text
}

/// 보일 통계와 그 값의 글(복사할 글이다).
fn stat_values(stats: &CellStats) -> Vec<(Stat, SharedString)> {
    let zone = pc_time_zone();
    let plain = |value: &Value| {
        let mut out = String::new();
        value.write_plain(&mut out, &zone as &dyn UtcOffsetSource);
        SharedString::from(out)
    };
    if let Some(numbers) = &stats.numbers {
        return vec![
            (Stat::Sum, numbers.sum.clone().into()),
            (Stat::Average, numbers.average.clone().into()),
            (Stat::Min, plain(&numbers.min)),
            (Stat::Max, plain(&numbers.max)),
        ];
    }
    stats.span.as_ref().map_or_else(Vec::new, |(min, max)| {
        vec![(Stat::Min, plain(min)), (Stat::Max, plain(max))]
    })
}

/// `합계 1,234` 단추. 누르면 값을 복사한다.
fn stat_button(stat: Stat, value: SharedString, cx: &mut Context<ResultPanel>) -> Button {
    let shown = group_number(&value);
    let label = match shown.char_indices().nth(STAT_CHARS) {
        Some((end, _)) => format!("{} {}…", stat.name(), &shown[..end]),
        None => format!("{} {shown}", stat.name()),
    };
    Button::new(stat.id())
        .ghost()
        .xsmall()
        .label(label)
        .tooltip(tr_format!(
            "{shown}(누르면 복사)",
            "{shown} (click to copy)"
        ))
        .on_click(cx.listener(move |panel, _, _, cx| panel.copy_stat(stat, &value, cx)))
}
