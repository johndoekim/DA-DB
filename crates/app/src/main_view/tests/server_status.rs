//! 서버 상태(#176): 메뉴에서 열기, 범례의 값, 읽는 주기, 다른 탭과 최소화, 권한과 실패, 연결 끊김.

use std::time::{Duration, Instant};

use dadb_core::{
    CommitMode, SqlDialect, StatusGraph, StatusLine, StatusSample, StatusSource, StatusUnit, Text,
};
use gpui_kit::{TestAppContext, WindowVisibility};

use super::alter::Screen;
use super::multi::click_tab;
use super::tree_gaps::menu_texts;
use super::{
    calls, click, connect_item, exists, let_settle, menu_named, settle, shown, wait_shown,
};
use crate::fake_driver::FakeCatalog;

const MENU: &str = "서버 상태";
const CONNECTION: (&str, usize) = ("conn-item", 0);

fn graph(title: Text, unit: StatusUnit, lines: &[(Text, StatusSource)]) -> StatusGraph {
    let lines = lines.iter().map(|(label, source)| StatusLine {
        label: *label,
        source: *source,
    });
    StatusGraph {
        title,
        unit,
        lines: lines.collect(),
    }
}

/// 세션 둘, 커밋과 롤백, 읽은 바이트. 표본은 서버에서 5초 간격으로 읽은 것이다: 세션 `n`, 커밋 10씩, 1 MB씩.
fn catalog() -> FakeCatalog {
    use StatusSource::{Now, Total};
    let start = Instant::now();
    let sample = |at: u64| StatusSample {
        taken: start + Duration::from_secs(5 * at),
        values: vec![
            Some(at + 1),
            Some(100 + at * 10),
            Some(7),
            Some(at * 1024 * 1024 * 5),
        ],
    };
    FakeCatalog {
        status_graphs: vec![
            graph(
                Text::new("세션", "Sessions"),
                StatusUnit::Count,
                &[(Text::new("전체", "All"), Now)],
            ),
            graph(
                Text::new("트랜잭션", "Transactions"),
                StatusUnit::PerSecond,
                &[
                    (Text::new("커밋", "Commits"), Total),
                    (Text::new("롤백", "Rollbacks"), Total),
                ],
            ),
            graph(
                Text::new("디스크", "Disk"),
                StatusUnit::BytesPerSecond,
                &[(Text::new("읽기", "Read"), Total)],
            ),
        ],
        status_samples: (0..300).map(sample).collect(),
        ..FakeCatalog::default()
    }
}

impl Screen {
    fn status(cx: &mut TestAppContext, catalog: FakeCatalog) -> Self {
        let screen = Self::open(cx, SqlDialect::Postgres, CommitMode::Auto, catalog);
        menu_named(cx, screen.handle, CONNECTION, MENU);
        wait_shown(cx, screen.handle, "status-at");
        screen
    }

    /// 범례의 값들.
    fn legend(&self, cx: &mut TestAppContext) -> Vec<String> {
        (0..4_usize)
            .filter_map(|at| shown(cx, self.handle, ("status-value", at)))
            .collect()
    }

    fn samples(&self) -> usize {
        calls(&self.state, "status")
    }

    /// `secs`초를 보내고 표본이 하나 더 오기를 기다린다.
    fn pass(&self, cx: &mut TestAppContext, secs: u64) {
        let samples = self.samples();
        cx.executor().advance_clock(Duration::from_secs(secs));
        settle(cx, |_| self.samples() > samples);
        let_settle(cx);
    }

    /// `secs`초를 보내도 표본을 읽지 않는다.
    fn rests(&self, cx: &mut TestAppContext, secs: u64) {
        let_settle(cx);
        let samples = self.samples();
        cx.executor().advance_clock(Duration::from_secs(secs));
        let_settle(cx);
        assert_eq!(self.samples(), samples);
    }
}

/// 처음에는 그때의 값만 나온다. 초당 값은 1초 뒤의 두 번째 표본부터다.
#[gpui_kit::test]
fn legend_shows_the_latest_values(cx: &mut TestAppContext) {
    let screen = Screen::status(cx, catalog());
    let handle = screen.handle;
    let titles = (0..3_usize).map(|at| shown(cx, handle, ("status-title", at)));
    assert_eq!(
        Vec::from_iter(titles.flatten()),
        ["세션", "초당 트랜잭션", "디스크"]
    );
    assert_eq!(screen.legend(cx), ["1", "—", "—", "—"]);
    assert!(!exists(cx, handle, "status-unknown"));
    screen.pass(cx, 1);
    assert_eq!(screen.legend(cx), ["2", "2", "0", "1 MB/s"]);
    screen.pass(cx, 5);
    assert_eq!(screen.legend(cx), ["3", "2", "0", "1 MB/s"]);
    assert_eq!(
        shown(cx, handle, ("status-line", 2_usize)).as_deref(),
        Some("롤백")
    );
}

/// 다른 탭을 보는 동안에도 읽는다. 창을 최소화하면 쉬고, 다시 보이면 바로 읽는다. 쉰 동안의 초당 값은 알 수 없다.
#[gpui_kit::test]
fn sampling_goes_on_behind_other_tabs(cx: &mut TestAppContext) {
    let screen = Screen::status(cx, catalog());
    let handle = screen.handle;
    screen.pass(cx, 1);
    click_tab(cx, handle, 0);
    settle(cx, |cx| !exists(cx, handle, "server-status"));
    screen.pass(cx, 5);
    screen.pass(cx, 5);
    click_tab(cx, handle, 1);
    wait_shown(cx, handle, "status-at");
    assert_eq!(screen.legend(cx), ["4", "2", "0", "1 MB/s"]);

    cx.simulate_window_visibility_change(handle, WindowVisibility::Hidden);
    screen.rests(cx, 60);
    let samples = screen.samples();
    cx.simulate_window_visibility_change(handle, WindowVisibility::Visible);
    settle(cx, |_| screen.samples() > samples);
    let_settle(cx);
    assert_eq!(screen.legend(cx), ["5", "—", "—", "—"]);
}

#[gpui_kit::test]
fn closed_tab_stops_sampling(cx: &mut TestAppContext) {
    let screen = Screen::status(cx, catalog());
    screen.pass(cx, 1);
    click(cx, screen.handle, "status-close");
    settle(cx, |cx| !exists(cx, screen.handle, "server-status"));
    screen.rests(cx, 60);
}

/// 권한이 없어 모르는 값은 0이 아니라 비워 두고 그렇다고 알린다.
#[gpui_kit::test]
fn unknown_values_are_told(cx: &mut TestAppContext) {
    let mut limited = catalog();
    for sample in &mut limited.status_samples {
        sample.values[2] = None;
    }
    let screen = Screen::status(cx, limited);
    screen.pass(cx, 1);
    assert_eq!(screen.legend(cx), ["2", "2", "—", "1 MB/s"]);
    assert_eq!(
        shown(cx, screen.handle, "status-unknown").as_deref(),
        Some("—는 서버가 알려 주지 않는 값입니다. 볼 권한이 없을 수 있습니다")
    );
}

/// 한 번 읽지 못해도 앞의 그래프를 남기고 이유를 보인다. 다음에 읽으면 지운다.
#[gpui_kit::test]
fn failures_keep_the_graphs(cx: &mut TestAppContext) {
    let screen = Screen::status(cx, catalog());
    let handle = screen.handle;
    screen.pass(cx, 1);
    let fail = &screen.state.fail_catalog_calls;
    fail.lock().unwrap().push("status".into());
    screen.pass(cx, 5);
    wait_shown(cx, handle, "status-failed");
    assert_eq!(screen.legend(cx), ["2", "2", "0", "1 MB/s"]);
    fail.lock().unwrap().clear();
    screen.pass(cx, 5);
    assert!(!exists(cx, handle, "status-failed"));
    assert_eq!(screen.legend(cx), ["3", "2", "0", "1 MB/s"]);
}

/// 연결이 끊기면 그래프를 남기고 쉰다. 다시 연결하면 이어서 읽는다.
#[gpui_kit::test]
fn graphs_outlive_the_connection(cx: &mut TestAppContext) {
    let screen = Screen::status(cx, catalog());
    let handle = screen.handle;
    screen.pass(cx, 1);
    click(cx, handle, CONNECTION);
    click(cx, handle, "conn-disconnect");
    wait_shown(cx, handle, "status-failed");
    assert_eq!(
        shown(cx, handle, "status-failed").as_deref(),
        Some("연결이 끊겼습니다")
    );
    assert_eq!(screen.legend(cx), ["2", "2", "0", "1 MB/s"]);
    screen.rests(cx, 60);

    let samples = screen.samples();
    connect_item(cx, handle, &screen.view, &screen.state, 0);
    settle(cx, |cx| {
        screen.samples() > samples && !exists(cx, handle, "status-failed")
    });
    assert_eq!(screen.legend(cx), ["3", "—", "—", "—"]);
}

/// 드라이버가 그래프를 주지 않으면 메뉴가 없다.
#[gpui_kit::test]
fn menu_is_only_for_known_servers(cx: &mut TestAppContext) {
    let screen = Screen::open(
        cx,
        SqlDialect::SqlServer,
        CommitMode::Auto,
        FakeCatalog::default(),
    );
    let labels = menu_texts(cx, screen.handle, CONNECTION);
    assert!(labels.iter().any(|label| label == "세션과 락"));
    assert!(!labels.iter().any(|label| label == MENU), "{labels:?}");
}
