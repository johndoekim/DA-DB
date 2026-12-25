//! 스크롤 프레임 측정(`frame-probe` 기능을 켠 빌드에만 들어간다).
//!
//! `DADB_SCROLL_PROBE`에 결과 파일 경로를 넣고 측정 모드 연결(`DADB_PROBE_CONNECT`)과 함께 띄우면
//! [`SCROLL_SQL`](또는 `DADB_SCROLL_PROBE_SQL`)의 결과를 실제로 다 받은 뒤 시나리오대로 스스로
//! 스크롤하며 GPUI 프로파일러의 프레임 기록을 모아 파일에 쓰고 종료한다. 결과 파일 형식은
//! `mydocs/manual/perf_measurement.md`의 스크롤 절에 있다.

use std::ffi::OsStr;
use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::component::table::TableState;
use gpui_kit::profiler::journal::{
    ForegroundEvent, ForegroundJournalCollector, ForegroundJournalEntry,
};
use gpui_kit::{
    App, Entity, FrameEvent, FrameTimingCollector, ScrollStrategy, ViewPhase, ViewTiming, Window,
    WindowId,
};

use crate::connection_panel::ConnectionPanel;
use crate::probe_file::create_new;
use crate::query_state::QueryState;
use crate::result_panel::{ResultPanel, ResultTableDelegate};
use crate::thread_usage::{self, MmcssGuard, PowerThrottling, UsageSample};
use crate::value_panel::{PanelTab, ValuePanelState};

/// 결과 파일 경로를 담는 환경변수 이름.
pub const SCROLL_PROBE_ENV: &str = "DADB_SCROLL_PROBE";

/// 측정 쿼리: 10만 행 × 20열. 드라이버 통합 테스트(`tests/streaming.rs`)의 `HUNDRED_K_SQL`과 같다.
/// 여러 타입, 한글, NULL, interval, 배열이 섞여 있다(#21부터 interval과 배열도 실제 값으로 그린다).
pub const SCROLL_SQL: &str = "\
SELECT g::int8, g::int4, (g % 32767)::int2, g % 2 = 0, g * 0.5::float8, g::float4 / 4, \
       g::numeric * 0.01, 'row ' || g, repeat('가', (g % 5)::int4), NULLIF(g % 3, 0)::int4, \
       DATE '2000-01-01' + (g % 10000)::int4, \
       TIME '00:00' + (g % 86400) * INTERVAL '1 second', \
       TIMESTAMP '2020-01-01' + g * INTERVAL '1 minute', \
       TIMESTAMPTZ '2020-01-01 00:00:00+00' + g * INTERVAL '1 second', \
       md5(g::text)::uuid, json_build_object('g', g), jsonb_build_object('g', g), \
       int4send(g::int4), g * INTERVAL '1 second', ARRAY[g, g + 1] \
FROM generate_series(1, 100000) AS g";
/// 측정 창 크기(`가로x세로`, 논리 픽셀)를 담는 환경변수 이름. 없으면 1280x800.
pub const SCROLL_PROBE_WINDOW_ENV: &str = "DADB_SCROLL_PROBE_WINDOW";
/// 돌릴 시나리오(쉼표로 나눈 이름)를 담는 환경변수 이름. 없으면 [`Scenario::DEFAULT`].
pub const SCROLL_PROBE_SCENARIOS_ENV: &str = "DADB_SCROLL_PROBE_SCENARIOS";
/// 측정 쿼리를 바꾸는 환경변수 이름(조사용). 없거나 비었으면 [`SCROLL_SQL`].
pub const SCROLL_PROBE_SQL_ENV: &str = "DADB_SCROLL_PROBE_SQL";
/// 실행 속도 전원 제한을 끄는 환경변수 이름(조사용). 값이 `off`일 때만 끈다.
pub const SCROLL_PROBE_THROTTLE_ENV: &str = "DADB_SCROLL_PROBE_THROTTLE";
/// 값 패널을 연 채 재는 환경변수 이름(조사용, #66). `value`는 `값` 탭, `record`는 `행` 탭이다. 결과를 다 받은 뒤 첫
/// 셀을 고르고 연다.
pub const SCROLL_PROBE_PANEL_ENV: &str = "DADB_SCROLL_PROBE_PANEL";
/// 빨리 넘기는 동안 자리만 그리기(`skim.rs`)를 끄는 환경변수 이름(조사용, #30). 값이 `off`일 때만 끈다. 끄면 S1이 글자
/// 그리는 비용을 잰다.
pub const SCROLL_PROBE_SKIM_ENV: &str = "DADB_SCROLL_PROBE_SKIM";

/// UI 스레드를 멀티미디어 작업(MMCSS)에 넣고 재는 환경변수 이름(조사용, #30). 값이 `on`일 때만 넣는다.
pub const SCROLL_PROBE_MMCSS_ENV: &str = "DADB_SCROLL_PROBE_MMCSS";

/// UI 스레드를 넣을 멀티미디어 작업. Windows가 게임의 그리기 스레드에 쓰라고 둔 것이다.
const MMCSS_TASK: &str = "Games";
const DEFAULT_WINDOW: (f32, f32) = (1280., 800.);
const WHEEL_ROWS_PER_FRAME: usize = 3;
/// 트리 휠(`T2`)이 한 프레임에 내리는 행 수.
const TREE_ROWS_PER_FRAME: usize = 1;
const WHEEL_DURATION: Duration = Duration::from_secs(10);
/// 맨 끝과 맨 앞을 20번 오간다.
const JUMP_COUNT: usize = 40;
/// S0에서 같은 화면을 다시 그리는 프레임 수(2560×1440 S1 한 회와 비슷하다).
const REDRAW_FRAMES: usize = 4_000;
/// 적재가 끝난 뒤 스크립트가 메모리를 읽을 시간.
const SETTLE: Duration = Duration::from_secs(2);
/// 시나리오 시작 위치로 옮긴 뒤 기록 전에 흘려보내는 프레임 수.
const PREPARE_FRAMES: u32 = 30;
/// 시나리오가 끝난 뒤 마지막 프레임의 기록을 모으려고 기다리는 프레임 수.
const DRAIN_FRAMES: u32 = 3;

/// 측정 시나리오.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    /// S0(조사용): 스크롤하지 않고 같은 화면을 매 프레임 다시 그린다.
    Redraw,
    /// S1: 맨 위에서 맨 아래까지 한 프레임에 한 화면씩.
    EndToEnd,
    /// S1b(조사용): 같은 프로세스에서 S1을 한 번 더 돈다.
    EndToEndAgain,
    /// S2: 한 프레임에 3행씩 10초.
    Wheel,
    /// S3: 맨 끝과 맨 앞을 20번 왕복.
    Jump,
    /// T2(조사용, #68): 연결 패널 목록을 한 프레임에 한 행씩 10초. 결과 표 대신 트리를 스크롤한다.
    TreeWheel,
}

/// 시나리오가 스크롤하는 목록.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollTarget {
    /// 결과 표
    Table,
    /// 연결 패널의 트리 목록
    Tree,
}

/// 측정하는 동안 한 프레임에 그리는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repaint {
    /// 창 전체를 새로 그린다.
    Everything,
    /// 스크롤한 목록이 알린 것만 그린다. 사용자가 스크롤할 때와 같고, 바뀌지 않은 패널은 지난 프레임을 다시 쓴다.
    Changed,
}

impl Scenario {
    /// 시나리오를 정하지 않았을 때 도는 순서. 판정 측정과 같다.
    pub const DEFAULT: [Self; 3] = [Self::EndToEnd, Self::Wheel, Self::Jump];

    /// 결과 파일에 쓰는 이름.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Redraw => "S0",
            Self::EndToEnd => "S1",
            Self::EndToEndAgain => "S1b",
            Self::Wheel => "S2",
            Self::Jump => "S3",
            Self::TreeWheel => "T2",
        }
    }

    /// 스크롤하는 목록.
    pub const fn target(self) -> ScrollTarget {
        match self {
            Self::TreeWheel => ScrollTarget::Tree,
            Self::Redraw | Self::EndToEnd | Self::EndToEndAgain | Self::Wheel | Self::Jump => {
                ScrollTarget::Table
            }
        }
    }

    /// 한 프레임에 그리는 것.
    pub const fn repaint(self) -> Repaint {
        match self {
            Self::Redraw => Repaint::Everything,
            Self::EndToEnd | Self::EndToEndAgain | Self::Wheel | Self::Jump | Self::TreeWheel => {
                Repaint::Changed
            }
        }
    }

    fn from_label(label: &str) -> Option<Self> {
        match label {
            "S0" => Some(Self::Redraw),
            "S1" => Some(Self::EndToEnd),
            "S1b" => Some(Self::EndToEndAgain),
            "S2" => Some(Self::Wheel),
            "S3" => Some(Self::Jump),
            "T2" => Some(Self::TreeWheel),
            _ => None,
        }
    }
}

/// 돌릴 시나리오. 값이 없거나, 비었거나, 모르는 이름이나 같은 이름이 있으면 [`Scenario::DEFAULT`]. 결과 파일은 줄마다
/// 시나리오 이름만 적어, 두 번 돌리면 어느 쪽의 프레임인지 알 수 없다.
pub fn scenarios(value: Option<&OsStr>) -> Vec<Scenario> {
    value
        .and_then(OsStr::to_str)
        .filter(|value| !value.is_empty())
        .and_then(|value| {
            value
                .split(',')
                .map(Scenario::from_label)
                .collect::<Option<Vec<_>>>()
        })
        .filter(|chosen| {
            chosen
                .iter()
                .enumerate()
                .all(|(ix, scenario)| !chosen[..ix].contains(scenario))
        })
        .unwrap_or_else(|| Scenario::DEFAULT.to_vec())
}

/// 측정 쿼리. 값이 없거나 비었으면 [`SCROLL_SQL`].
pub fn probe_sql(value: Option<&OsStr>) -> String {
    value
        .and_then(OsStr::to_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(SCROLL_SQL)
        .to_owned()
}

/// 측정 프로세스의 실행 속도 전원 제한을 어떻게 할지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThrottlingRequest {
    /// 운영체제에 맡긴다.
    Default,
    /// 프로세스와 UI 스레드의 제한을 끈다.
    Off,
}

/// 전원 제한 요청. 값이 정확히 `off`일 때만 끈다.
pub fn throttling_request(value: Option<&OsStr>) -> ThrottlingRequest {
    if value == Some(OsStr::new("off")) {
        ThrottlingRequest::Off
    } else {
        ThrottlingRequest::Default
    }
}

/// 빨리 넘기는 동안 무엇을 그리며 잴지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkimRequest {
    /// 앱 그대로. 빨리 넘기면 자리만 그린다.
    Default,
    /// 늘 글자를 그린다.
    Off,
}

impl SkimRequest {
    /// 결과 파일 머리 줄의 `skim=` 값.
    const fn label(self) -> &'static str {
        match self {
            Self::Default => "on",
            Self::Off => "off",
        }
    }
}

/// 자리만 그리기 요청. 값이 정확히 `off`일 때만 끈다.
pub fn skim_request(value: Option<&OsStr>) -> SkimRequest {
    if value == Some(OsStr::new("off")) {
        SkimRequest::Off
    } else {
        SkimRequest::Default
    }
}

/// UI 스레드를 멀티미디어 작업에 넣을지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MmcssRequest {
    /// 앱 그대로.
    Off,
    /// 넣고 잰다.
    On,
}

/// 멀티미디어 작업 요청. 값이 정확히 `on`일 때만 넣는다.
pub fn mmcss_request(value: Option<&OsStr>) -> MmcssRequest {
    if value == Some(OsStr::new("on")) {
        MmcssRequest::On
    } else {
        MmcssRequest::Off
    }
}

/// UI 스레드가 멀티미디어 작업에 들어 있는지.
enum Mmcss {
    NotAsked,
    /// 측정이 끝날 때까지 들어 있는다.
    Joined {
        _guard: MmcssGuard,
    },
    Failed,
}

impl Mmcss {
    /// UI 스레드에서 부른다.
    fn start(request: MmcssRequest) -> Self {
        match request {
            MmcssRequest::Off => Self::NotAsked,
            MmcssRequest::On => MmcssGuard::join(MMCSS_TASK)
                .map_or(Self::Failed, |guard| Self::Joined { _guard: guard }),
        }
    }

    /// 결과 파일 머리 줄의 `mmcss=` 값. 넣지 못했으면 `-`라 스크립트가 무효로 한다.
    const fn label(&self) -> &'static str {
        match self {
            Self::NotAsked => "off",
            Self::Joined { .. } => "on",
            Self::Failed => "-",
        }
    }
}

/// 값 패널을 열 탭. 값이 정확히 `value`나 `record`일 때만 연다.
pub fn probe_panel(value: Option<&OsStr>) -> Option<PanelTab> {
    match value.and_then(OsStr::to_str) {
        Some("value") => Some(PanelTab::Value),
        Some("record") => Some(PanelTab::Record),
        _ => None,
    }
}

/// 결과 파일 머리 줄의 `panel=` 값.
fn panel_label(panel: Option<PanelTab>) -> &'static str {
    match panel {
        Some(PanelTab::Value) => "value",
        Some(PanelTab::Record) => "record",
        None => "-",
    }
}

/// 스크롤 측정 설정. `main.rs`가 환경변수로 만든다.
pub struct ScrollProbe {
    /// 결과 파일 경로.
    pub path: PathBuf,
    /// 요청한 창 크기(논리 픽셀).
    pub window_size: (f32, f32),
    /// 차례로 돌 시나리오.
    pub scenarios: Vec<Scenario>,
    /// 측정 쿼리.
    pub sql: String,
    /// 전원 제한 요청.
    pub throttling: ThrottlingRequest,
    /// 결과를 다 받은 뒤 값 패널을 열 탭. `None`이면 열지 않는다.
    pub panel: Option<PanelTab>,
    /// 빨리 넘기는 동안 자리만 그릴지.
    pub skim: SkimRequest,
    /// UI 스레드를 멀티미디어 작업에 넣을지.
    pub mmcss: MmcssRequest,
}

/// 시나리오대로 다음 프레임에 맨 위에 둘 행을 정한다.
pub struct ScrollPlan {
    scenario: Scenario,
    /// S0와 S3에서 지금까지 낸 프레임 수.
    steps: usize,
}

impl ScrollPlan {
    pub fn new(scenario: Scenario) -> Self {
        Self { scenario, steps: 0 }
    }

    /// 다음 프레임에 맨 위에 둘 행. `None`이면 시나리오가 끝났다.
    ///
    /// `elapsed`는 시나리오를 시작한 뒤 지난 시간, `current`는 지금 맨 위 행, `page_rows`는 한 화면의 행 수다.
    pub fn next_row(
        &mut self,
        elapsed: Duration,
        current: usize,
        page_rows: usize,
        total_rows: usize,
    ) -> Option<usize> {
        let last_row = total_rows.checked_sub(1)?;
        match self.scenario {
            Scenario::Redraw => {
                if self.steps >= REDRAW_FRAMES {
                    return None;
                }
                self.steps += 1;
                Some(current)
            }
            Scenario::EndToEnd | Scenario::EndToEndAgain => {
                let last_top = total_rows.saturating_sub(page_rows);
                (current < last_top).then(|| (current + page_rows).min(last_top))
            }
            Scenario::Wheel => {
                (elapsed < WHEEL_DURATION).then(|| (current + WHEEL_ROWS_PER_FRAME).min(last_row))
            }
            Scenario::TreeWheel => {
                (elapsed < WHEEL_DURATION).then(|| (current + TREE_ROWS_PER_FRAME).min(last_row))
            }
            Scenario::Jump => {
                if self.steps >= JUMP_COUNT {
                    return None;
                }
                let row = if self.steps.is_multiple_of(2) {
                    last_row
                } else {
                    0
                };
                self.steps += 1;
                Some(row)
            }
        }
    }
}

/// 프레임 하나의 기록. 시간은 마이크로초.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRecord {
    pub scenario: Scenario,
    /// 프레임 작업 시간(화면 갱신 신호 → 화면에 넘기기 시작). 신호가 없으면 `None`(못 잰 프레임).
    pub work_us: Option<u64>,
    /// `Window::draw` 시간.
    pub draw_us: u64,
    /// 놓친 화면 갱신 수. 못 잰 프레임이면 `None`.
    pub missed: Option<u64>,
    pub layout_us: u64,
    pub prepaint_us: u64,
    pub paint_us: u64,
    /// draw 직전 표본부터 다음 표본까지 UI 스레드가 쓴 CPU 시간. 표본이나 보정이 없으면 `None`.
    pub cpu_us: Option<u64>,
    /// 같은 구간의 프로세스 페이지 폴트 수. 표본이 없으면 `None`.
    pub faults: Option<u64>,
    /// 기준 시각부터 draw 시작까지.
    pub at_us: u64,
    /// draw 직전 표본 때 UI 스레드가 돌던 논리 프로세서 번호. 표본이 없으면 `None`.
    pub processor: Option<u32>,
    /// draw 시작과 끝. 뷰 기록을 프레임에 붙일 때 쓰고 파일에는 쓰지 않는다.
    pub draw_start: Instant,
    pub draw_end: Instant,
}

/// 한 프레임 동안의 UI 스레드 사용량.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameUsage {
    pub cpu_us: Option<u64>,
    pub faults: Option<u64>,
    /// draw 직전 표본 때의 논리 프로세서 번호.
    pub processor: Option<u32>,
}

/// 매 프레임 draw 직전에 찍은 표본. 시각 순으로 쌓인다.
pub struct UsageLog {
    cycles_per_us: Option<f64>,
    samples: Vec<UsageSample>,
}

impl UsageLog {
    pub fn new(cycles_per_us: Option<f64>) -> Self {
        Self {
            cycles_per_us,
            samples: Vec::new(),
        }
    }

    pub fn push(&mut self, sample: UsageSample) {
        self.samples.push(sample);
    }

    /// `draw_start`에 시작한 draw의 사용량: 그 앞의 마지막 표본과 그다음 표본의 차이.
    /// 둘 가운데 하나라도 없으면 모르는 값이다. `draws`(모든 draw의 시작, 시각 순) 가운데 둘 이상이 그 사이에 들어도 누가
    /// 쓴 것인지 나눌 수 없어 모르는 값이다.
    pub fn for_draw(&self, draw_start: Instant, draws: &[Instant]) -> FrameUsage {
        let after = self
            .samples
            .partition_point(|sample| sample.at <= draw_start);
        let before = after.checked_sub(1).and_then(|ix| self.samples.get(ix));
        let (Some(before), Some(next)) = (before, self.samples.get(after)) else {
            return FrameUsage::default();
        };
        let until = |at: Instant| draws.partition_point(|start| *start < at);
        if until(next.at) - until(before.at) > 1 {
            return FrameUsage::default();
        }
        let cycles = next.cycles.checked_sub(before.cycles);
        FrameUsage {
            cpu_us: cycles
                .zip(self.cycles_per_us)
                .map(|(cycles, rate)| cycles_to_us(cycles, rate)),
            faults: next.faults.checked_sub(before.faults),
            processor: Some(before.processor),
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "프레임 하나의 사이클 수와 마이크로초는 f64와 u64로 충분히 나타낼 수 있고, 보정값은 \
        양수다"
)]
fn cycles_to_us(cycles: u64, cycles_per_us: f64) -> u64 {
    (cycles as f64 / cycles_per_us).round() as u64
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// 같은 창의 `Draw` 다음에 오는 `Present`와 짝지어 프레임 기록을 만든다(GPUI 프로파일러와 같은 방식).
/// `anchor`는 `at_us`의 기준 시각이다.
pub fn records_from_events(
    events: &[FrameEvent],
    window: WindowId,
    scenario: Scenario,
    usage: &UsageLog,
    anchor: Instant,
) -> Vec<FrameRecord> {
    // 다른 창의 draw도 같은 UI 스레드가 그린다.
    let draws: Vec<Instant> = events
        .iter()
        .filter_map(|event| match event {
            FrameEvent::Draw(timing) => Some(timing.draw_start),
            FrameEvent::Present(_) => None,
        })
        .collect();
    let mut records = Vec::new();
    let mut last_draw = None;
    for event in events {
        match event {
            FrameEvent::Draw(timing) if timing.window_id == window => last_draw = Some(*timing),
            FrameEvent::Present(present) if present.window_id == window => {
                if let Some(timing) = last_draw.take() {
                    let submitted_at = present.present_start;
                    let frame_usage = usage.for_draw(timing.draw_start, &draws);
                    records.push(FrameRecord {
                        scenario,
                        work_us: timing.work(submitted_at).map(micros),
                        draw_us: micros(timing.draw_duration()),
                        missed: timing.missed_refreshes(submitted_at),
                        layout_us: micros(timing.phases.request_layout),
                        prepaint_us: micros(timing.phases.prepaint),
                        paint_us: micros(timing.phases.paint),
                        cpu_us: frame_usage.cpu_us,
                        faults: frame_usage.faults,
                        at_us: micros(timing.draw_start.saturating_duration_since(anchor)),
                        processor: frame_usage.processor,
                        draw_start: timing.draw_start,
                        draw_end: timing.draw_end,
                    });
                }
            }
            _ => {}
        }
    }
    records
}

/// 결과 파일의 한 줄. 탭으로 나누고 비어 있는 값은 `-`.
pub fn format_record(record: &FrameRecord) -> String {
    let optional = |value: Option<u64>| value.map_or_else(|| "-".to_owned(), |v| v.to_string());
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        record.scenario.label(),
        optional(record.work_us),
        record.draw_us,
        optional(record.missed),
        record.layout_us,
        record.prepaint_us,
        record.paint_us,
        optional(record.cpu_us),
        optional(record.faults),
        record.at_us,
        optional(record.processor.map(u64::from))
    )
}

/// 0.5 ms 넘게 걸린 뷰 한 단계의 기록. `frame`은 그 시나리오 안의 프레임 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewRecord {
    pub scenario: Scenario,
    pub frame: usize,
    pub phase: ViewPhase,
    pub self_us: u64,
    pub name: &'static str,
}

/// 뷰 기록을 그 뷰를 담은 draw의 프레임에 붙인다. 어느 draw에도 온전히 들지 않는 뷰는 버린다.
/// `records`는 draw 시작 순서여야 한다.
pub fn views_of_frames(records: &[FrameRecord], views: &[ViewTiming]) -> Vec<ViewRecord> {
    views
        .iter()
        .filter_map(|view| {
            let frame = records
                .partition_point(|record| record.draw_start <= view.start)
                .checked_sub(1)?;
            let record = records.get(frame)?;
            (view.end <= record.draw_end).then(|| ViewRecord {
                scenario: record.scenario,
                frame,
                phase: view.phase,
                self_us: micros(view.self_duration),
                name: view.name,
            })
        })
        .collect()
}

/// 뷰 기록 줄. 뷰 이름은 처음 나올 때 `# view <id> <이름>`으로 한 번 쓰고, 그 뒤로는 id로 가리킨다.
pub fn format_views(views: &[ViewRecord]) -> Vec<String> {
    let mut names: Vec<&'static str> = Vec::new();
    let mut lines = Vec::new();
    for view in views {
        let id = if let Some(id) = names.iter().position(|&name| name == view.name) {
            id
        } else {
            names.push(view.name);
            lines.push(format!("# view {} {}", names.len() - 1, view.name));
            names.len() - 1
        };
        lines.push(format!(
            "V\t{}\t{}\t{}\t{}\t{id}",
            view.scenario.label(),
            view.frame,
            view.phase.as_str(),
            view.self_us
        ));
    }
    lines
}

/// 측정 창 크기. 값이 없거나 `가로x세로`가 아니면 1280×800.
pub fn window_size(value: Option<&OsStr>) -> (f32, f32) {
    value
        .and_then(OsStr::to_str)
        .and_then(|value| value.split_once('x'))
        .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)))
        .filter(|&(width, height): &(f32, f32)| width > 0. && height > 0.)
        .unwrap_or(DEFAULT_WINDOW)
}

/// 측정을 시작한다: 창을 앞으로 가져오고 매 프레임 진행한다. 연결과 실행은 `MainView`가 측정 모드
/// 연결로 한다. 트리 시나리오(`T2`)는 `connections`의 목록을 스크롤한다.
pub fn start(
    probe: ScrollProbe,
    results: Entity<ResultPanel>,
    connections: Entity<ConnectionPanel>,
    window: &mut Window,
) {
    window.activate_window();
    let started = Instant::now();
    // UI 스레드에서 부른다. 끄기에 실패해도 다시 읽은 값이 결과 파일에 남아 스크립트가 알아챈다.
    if probe.throttling == ThrottlingRequest::Off {
        thread_usage::disable_power_throttling();
    }
    let throttle = thread_usage::power_throttling().map_or_else(
        || "-".to_owned(),
        |(process, thread): (PowerThrottling, PowerThrottling)| {
            format!("{}/{}", process.label(), thread.label())
        },
    );
    let runner = Runner {
        path: probe.path,
        file: None,
        window_size: probe.window_size,
        scenarios: probe.scenarios,
        sql: if probe.sql == SCROLL_SQL {
            "default"
        } else {
            "custom"
        },
        throttle,
        panel: probe.panel,
        skim: probe.skim,
        mmcss: Mmcss::start(probe.mmcss),
        anchor_unix_ms: None,
        results,
        connections,
        window_id: window.window_handle().window_id(),
        started,
        active: true,
        phase: Phase::Loading,
        lines: Vec::new(),
        refresh_interval: None,
        actual_window: String::new(),
        usage: UsageLog::new(None),
        cycles_per_us_end: None,
        anchor: started,
        qpc_anchor: None,
        journal: None,
        journal_lost: 0,
        scenario_views: Vec::new(),
        views: Vec::new(),
    };
    runner.schedule(window);
}

/// 결과 표의 맨 위에 `row`번 행을 둔다. 표의 `scroll_to_row`는 이미 보이는 행이면 움직이지 않아, 몇 행씩 내리는
/// 휠을 흉내 낼 수 없다.
pub fn scroll_table_to(table: &Entity<TableState<ResultTableDelegate>>, row: usize, cx: &mut App) {
    table.update(cx, |table, cx| {
        table
            .vertical_scroll_handle
            .scroll_to_item_strict(row, ScrollStrategy::Top);
        cx.notify();
    });
}

enum Phase {
    Loading,
    Settle {
        until: Instant,
    },
    Prepare {
        scenario_ix: usize,
        frames_left: u32,
    },
    Run {
        scenario_ix: usize,
        plan: ScrollPlan,
        collector: FrameTimingCollector,
        events: Vec<FrameEvent>,
        started: Instant,
        current: usize,
    },
    Drain {
        scenario_ix: usize,
        collector: FrameTimingCollector,
        events: Vec<FrameEvent>,
        frames_left: u32,
    },
}

struct Runner {
    path: PathBuf,
    /// 결과 파일. "loaded" 줄을 쓸 때 새로 만든다. 만들지 못했으면 `None`이고 끝날 때도 쓰지 않는다.
    file: Option<File>,
    window_size: (f32, f32),
    scenarios: Vec<Scenario>,
    /// 측정 쿼리가 기본(`default`)인지 바꾼 것(`custom`)인지.
    sql: &'static str,
    /// 다시 읽은 전원 제한 상태(`프로세스/UI 스레드`). 읽지 못하면 `-`.
    throttle: String,
    /// 결과를 다 받은 뒤 값 패널을 열 탭.
    panel: Option<PanelTab>,
    /// 빨리 넘기는 동안 자리만 그릴지.
    skim: SkimRequest,
    /// UI 스레드가 멀티미디어 작업에 들어 있는지.
    mmcss: Mmcss,
    /// 기준 시각의 벽시계 시각(유닉스 ms). 1초 간격 시스템 기록과 맞출 때 쓴다.
    anchor_unix_ms: Option<u128>,
    results: Entity<ResultPanel>,
    /// 연결 패널. 트리 시나리오가 그 목록을 스크롤한다.
    connections: Entity<ConnectionPanel>,
    window_id: WindowId,
    started: Instant,
    /// 시나리오를 시작하고 끝낼 때마다 창이 활성인지 본다. 한 번이라도 비활성이면 `false`.
    active: bool,
    phase: Phase,
    lines: Vec<String>,
    refresh_interval: Option<Duration>,
    /// 결과를 다 받았을 때의 실제 창 크기(논리·물리 픽셀, 배율). 요청한 크기와 다를 수 있다.
    actual_window: String,
    /// 매 프레임 draw 직전의 UI 스레드 표본과 시작 보정값.
    usage: UsageLog,
    /// 모든 시나리오가 끝난 뒤 다시 잰 보정값. 시작 값과 크게 다르면 CPU 시간을 믿을 수 없다.
    cycles_per_us_end: Option<f64>,
    /// `at_us`의 기준 시각과 같은 순간의 QPC 값과 주파수.
    anchor: Instant,
    qpc_anchor: Option<(i64, i64)>,
    /// GPUI 저널 수집기. 보정 뒤에 만든다.
    journal: Option<ForegroundJournalCollector>,
    /// 수집기가 읽기 전에 덮어써진 저널 항목 수.
    journal_lost: u64,
    /// 지금 시나리오에서 모은 뷰 기록(프레임에 붙이기 전).
    scenario_views: Vec<ViewTiming>,
    /// 프레임에 붙인 뷰 기록.
    views: Vec<ViewRecord>,
}

impl Runner {
    fn schedule(self, window: &mut Window) {
        // 바뀐 것이 없어도 다음 프레임을 그리게 해 매 프레임 진행한다. 스크롤하는 동안에는 부르지 않는다. 다음
        // 프레임 앞에서 목록을 움직이면 목록이 알려 그린다.
        if self.repaint() == Repaint::Everything {
            window.refresh();
        }
        window.on_next_frame(move |window, cx| self.step(window, cx));
    }

    fn repaint(&self) -> Repaint {
        match self.phase {
            Phase::Run { scenario_ix, .. } => self.scenarios[scenario_ix].repaint(),
            Phase::Loading | Phase::Settle { .. } | Phase::Prepare { .. } | Phase::Drain { .. } => {
                Repaint::Everything
            }
        }
    }

    fn step(mut self, window: &mut Window, cx: &mut App) {
        let phase = std::mem::replace(&mut self.phase, Phase::Loading);
        if matches!(
            phase,
            Phase::Prepare { .. } | Phase::Run { .. } | Phase::Drain { .. }
        ) {
            self.sample_frame();
        }
        // 다음 단계. `None`이면 모든 시나리오가 끝났다.
        let next = match phase {
            Phase::Loading => Some(self.loading(window, cx)),
            Phase::Settle { until } if Instant::now() < until => Some(Phase::Settle { until }),
            Phase::Settle { .. } => Some(self.start_recording(cx)),
            Phase::Prepare {
                scenario_ix,
                frames_left: 0,
            } => {
                self.active &= window.is_window_active();
                Some(Phase::Run {
                    scenario_ix,
                    plan: ScrollPlan::new(self.scenarios[scenario_ix]),
                    collector: FrameTimingCollector::new(),
                    events: Vec::new(),
                    started: Instant::now(),
                    current: 0,
                })
            }
            Phase::Prepare {
                scenario_ix,
                frames_left,
            } => Some(Phase::Prepare {
                scenario_ix,
                frames_left: frames_left - 1,
            }),
            Phase::Run {
                scenario_ix,
                mut plan,
                mut collector,
                mut events,
                started,
                current,
            } => {
                // 측정하는 동안 매 프레임 창이 활성인지 본다. 한 프레임이라도 비활성이면 그 회는 무효다.
                self.active &= window.is_window_active();
                events.extend(collector.collect_unseen());
                let target = self.scenarios[scenario_ix].target();
                let (page_rows, total_rows) = self.rows(target, cx);
                match plan.next_row(started.elapsed(), current, page_rows, total_rows) {
                    Some(row) => {
                        self.scroll_to(target, row, cx);
                        Some(Phase::Run {
                            scenario_ix,
                            plan,
                            collector,
                            events,
                            started,
                            current: row,
                        })
                    }
                    None => Some(Phase::Drain {
                        scenario_ix,
                        collector,
                        events,
                        frames_left: DRAIN_FRAMES,
                    }),
                }
            }
            Phase::Drain {
                scenario_ix,
                mut collector,
                mut events,
                frames_left,
            } => {
                events.extend(collector.collect_unseen());
                if frames_left > 0 {
                    Some(Phase::Drain {
                        scenario_ix,
                        collector,
                        events,
                        frames_left: frames_left - 1,
                    })
                } else {
                    self.active &= window.is_window_active();
                    self.finish_scenario(scenario_ix, &events);
                    (scenario_ix + 1 < self.scenarios.len())
                        .then(|| self.prepare(scenario_ix + 1, cx))
                }
            }
        };
        match next {
            Some(phase) => {
                self.phase = phase;
                self.schedule(window);
            }
            None => self.finish(cx),
        }
    }

    /// 결과를 다 받았으면 "loaded" 줄을 쓰고 잠깐 기다린다(이때 스크립트가 메모리를 읽는다). 값 패널을 열라고
    /// 했으면 첫 셀을 고르고 연다. 기다리는 동안 패널이 값을 채운다.
    fn loading(&mut self, window: &Window, cx: &mut App) -> Phase {
        if !matches!(self.results.read(cx).state(cx), QueryState::Done { .. }) {
            return Phase::Loading;
        }
        // 트리를 재면 펼친 스키마(`-Expand`)를 다 불러온 뒤에 시작한다.
        let tree = self
            .scenarios
            .iter()
            .any(|scenario| scenario.target() == ScrollTarget::Tree);
        if tree && !self.connections.read(cx).probe_tree_settled() {
            return Phase::Loading;
        }
        if self.skim == SkimRequest::Off {
            let table = self.results.read(cx).table().clone();
            table.update(cx, |table, _| table.delegate_mut().never_skim());
        }
        if let Some(tab) = self.panel {
            let table = self.results.read(cx).table().clone();
            table.update(cx, |table, cx| table.set_selected_cell(0, 0, cx));
            ValuePanelState::show(tab, cx);
        }
        self.record_window(window);
        let loaded_ms = self.started.elapsed().as_millis();
        // 결과 파일은 새로만 만든다. 만들지 못하면(이미 있는 파일 등) 끝날 때도 쓰지 않는다. 스크립트는 "loaded"
        // 줄이 없는 것으로 알아챈다.
        self.file = create_new(&self.path)
            .and_then(|mut file| {
                writeln!(file, "loaded {loaded_ms}")?;
                Ok(file)
            })
            .ok();
        Phase::Settle {
            until: Instant::now() + SETTLE,
        }
    }

    /// 실제 창 크기(논리·물리 픽셀, 배율)를 남긴다. 요청한 크기와 다를 수 있다.
    fn record_window(&mut self, window: &Window) {
        let size = window.bounds().size;
        let scale = window.scale_factor();
        let (width, height) = (f32::from(size.width), f32::from(size.height));
        self.actual_window = format!(
            "actual={width}x{height} physical={}x{} scale={scale}",
            (width * scale).round(),
            (height * scale).round()
        );
    }

    /// 시나리오 시작 위치(맨 위)로 옮기고, 기록 전에 몇 프레임을 흘려보낸다.
    fn prepare(&self, scenario_ix: usize, cx: &mut App) -> Phase {
        self.scroll_to(self.scenarios[scenario_ix].target(), 0, cx);
        Phase::Prepare {
            scenario_ix,
            frames_left: PREPARE_FRAMES,
        }
    }

    /// `target`의 한 화면 행 수와 전체 행 수. 트리는 한 화면 행 수를 쓰지 않아 1이다.
    fn rows(&self, target: ScrollTarget, cx: &App) -> (usize, usize) {
        match target {
            ScrollTarget::Table => {
                let results = self.results.read(cx);
                let page_rows = results.table().read(cx).visible_range().rows().len();
                (page_rows.max(1), results.row_count(cx))
            }
            ScrollTarget::Tree => (1, self.connections.read(cx).probe_row_count()),
        }
    }

    /// `target`의 맨 위에 `row`번 행을 둔다.
    fn scroll_to(&self, target: ScrollTarget, row: usize, cx: &mut App) {
        match target {
            ScrollTarget::Table => {
                let table = self.results.read(cx).table().clone();
                scroll_table_to(&table, row, cx);
            }
            ScrollTarget::Tree => self
                .connections
                .update(cx, |panel, cx| panel.probe_scroll_to_row(row, cx)),
        }
    }

    /// 사이클을 보정하고 기준 시각과 저널 수집기를 만든 뒤 기록을 켠다. 바쁜 반복(약 100 ms)이
    /// 기록에 들어가지 않게 기록을 켜기 전에 보정한다.
    fn start_recording(&mut self, cx: &mut App) -> Phase {
        self.usage = UsageLog::new(thread_usage::cycles_per_us());
        self.anchor = Instant::now();
        self.qpc_anchor = thread_usage::qpc_now();
        self.anchor_unix_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .map(|since| since.as_millis());
        self.journal = Some(cx.foreground_journal().collector());
        gpui_kit::set_trace_enabled(true);
        self.prepare(0, cx)
    }

    /// UI 스레드 표본을 찍고 저널을 비운다. 이 표본은 이번 프레임 draw 직전에 찍힌다(GPUI는 콜백을
    /// 부른 뒤 그린다).
    fn sample_frame(&mut self) {
        if let Some(sample) = thread_usage::sample() {
            self.usage.push(sample);
        }
        self.drain_journal();
    }

    /// 저널을 비우며 뷰 기록만 모은다.
    fn drain_journal(&mut self) {
        let Some(journal) = self.journal.as_mut() else {
            return;
        };
        let drained = journal.collect_unseen();
        self.journal_lost += drained.lost;
        self.scenario_views
            .extend(drained.entries.iter().filter_map(|entry| match entry {
                ForegroundJournalEntry::Event(ForegroundEvent::View(view)) => Some(*view),
                _ => None,
            }));
    }

    fn finish_scenario(&mut self, scenario_ix: usize, events: &[FrameEvent]) {
        if self.refresh_interval.is_none() {
            self.refresh_interval = events.iter().find_map(|event| match event {
                FrameEvent::Draw(timing) => timing.refresh_interval,
                FrameEvent::Present(_) => None,
            });
        }
        let records = records_from_events(
            events,
            self.window_id,
            self.scenarios[scenario_ix],
            &self.usage,
            self.anchor,
        );
        self.lines.extend(records.iter().map(format_record));
        // 준비 프레임의 뷰처럼 이 시나리오의 기록에 들지 않는 뷰는 여기서 버린다.
        let views = std::mem::take(&mut self.scenario_views);
        self.views.extend(views_of_frames(&records, &views));
    }

    fn finish(mut self, cx: &mut App) {
        gpui_kit::set_trace_enabled(false);
        self.cycles_per_us_end = thread_usage::cycles_per_us();
        let refresh_hz = self.refresh_interval.map_or_else(
            || "-".to_owned(),
            |interval| format!("{:.1}", 1.0 / interval.as_secs_f64()),
        );
        let rate = |rate: Option<f64>| rate.map_or_else(|| "-".to_owned(), |r| format!("{r:.3}"));
        let (qpc_anchor, qpc_freq) = self.qpc_anchor.map_or_else(
            || ("-".to_owned(), "-".to_owned()),
            |(ticks, freq)| (ticks.to_string(), freq.to_string()),
        );
        let scenarios = self
            .scenarios
            .iter()
            .map(|scenario| scenario.label())
            .collect::<Vec<_>>()
            .join(",");
        let (width, height) = self.window_size;
        let anchor_unix_ms = self
            .anchor_unix_ms
            .map_or_else(|| "-".to_owned(), |ms| ms.to_string());
        let header = format!(
            "# frame-probe v5 window={width}x{height} {} refresh_hz={refresh_hz} active={} rows={} \
             scenarios={scenarios} cycles_per_us={} cycles_per_us_end={} qpc_anchor={qpc_anchor} \
             qpc_freq={qpc_freq} journal_lost={} throttle={} sql={} panel={} skim={} mmcss={} \
             anchor_unix_ms={anchor_unix_ms} tree_rows={} tree_top={}",
            self.actual_window,
            self.active,
            self.results.read(cx).row_count(cx),
            rate(self.usage.cycles_per_us),
            rate(self.cycles_per_us_end),
            self.journal_lost,
            self.throttle,
            self.sql,
            panel_label(self.panel),
            self.skim.label(),
            self.mmcss.label(),
            self.connections.read(cx).probe_row_count(),
            self.connections.read(cx).probe_scroll_top()
        );
        // 처음 만든 결과 파일에 이어 쓴다. 쓰기에 실패하면 스크립트가 "done" 줄이 없는 것으로 알아챈다.
        if let Some(file) = self.file.as_mut() {
            let _ = writeln!(file, "{header}");
            for line in self.lines.iter().chain(&format_views(&self.views)) {
                let _ = writeln!(file, "{line}");
            }
            let _ = writeln!(file, "done");
        }
        cx.quit();
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use gpui_kit::{
        DrawPhases, FrameEvent, FrameTiming, PresentTiming, ViewPhase, ViewTiming, WindowId,
    };

    use std::ffi::OsStr;

    use super::{
        FrameRecord, FrameUsage, MmcssRequest, REDRAW_FRAMES, Repaint, SCROLL_SQL, Scenario,
        ScrollPlan, ScrollTarget, SkimRequest, ThrottlingRequest, UsageLog, ViewRecord,
        format_record, format_views, mmcss_request, panel_label, probe_panel, probe_sql,
        records_from_events, scenarios, skim_request, throttling_request, views_of_frames,
        window_size,
    };
    use crate::thread_usage::UsageSample;
    use crate::value_panel::PanelTab;

    const WINDOW: u64 = 7;

    fn draw(window: u64, base: Instant, signal_ms: Option<u64>) -> FrameEvent {
        let ms = Duration::from_millis;
        FrameEvent::Draw(FrameTiming {
            window_id: WindowId::from(window),
            dirty_at: None,
            invalidations: 1,
            draw_start: base + ms(2),
            draw_end: base + ms(9),
            refresh_interval: Some(Duration::from_micros(16_667)),
            signal_at: signal_ms.map(|signal| base + ms(signal)),
            phases: DrawPhases {
                request_layout: ms(1),
                prepaint: ms(2),
                paint: ms(3),
            },
        })
    }

    fn present(window: u64, base: Instant, at_ms: u64) -> FrameEvent {
        FrameEvent::Present(PresentTiming {
            window_id: WindowId::from(window),
            present_start: base + Duration::from_millis(at_ms),
            present_end: base + Duration::from_millis(at_ms + 1),
            animation_interval: None,
        })
    }

    /// 표본. 프로세서 번호는 시각(ms)을 16으로 나눈 나머지로 정해 표본마다 다르게 한다.
    fn usage_sample(base: Instant, at_ms: u64, cycles: u64, faults: u64) -> UsageSample {
        UsageSample {
            at: base + Duration::from_millis(at_ms),
            cycles,
            faults,
            processor: u32::try_from(at_ms % 16).expect("small"),
        }
    }

    fn usage_log(cycles_per_us: Option<f64>, samples: &[UsageSample]) -> UsageLog {
        let mut log = UsageLog::new(cycles_per_us);
        for sample in samples {
            log.push(*sample);
        }
        log
    }

    /// 사용량, 시각, 뷰 검사에 쓰는 프레임 기록. draw가 `start_ms`부터 `end_ms`까지다.
    fn record_at(base: Instant, start_ms: u64, end_ms: u64) -> FrameRecord {
        let ms = Duration::from_millis;
        FrameRecord {
            scenario: Scenario::EndToEnd,
            work_us: Some(12_000),
            draw_us: (end_ms - start_ms) * 1_000,
            missed: Some(0),
            layout_us: 1_000,
            prepaint_us: 2_000,
            paint_us: 3_000,
            cpu_us: None,
            faults: None,
            at_us: 0,
            processor: None,
            draw_start: base + ms(start_ms),
            draw_end: base + ms(end_ms),
        }
    }

    fn view_at(base: Instant, name: &'static str, start_ms: u64, end_ms: u64) -> ViewTiming {
        let ms = Duration::from_millis;
        ViewTiming {
            name,
            phase: ViewPhase::Prepaint,
            start: base + ms(start_ms),
            end: base + ms(end_ms),
            self_duration: ms(end_ms - start_ms),
        }
    }

    fn targets(scenario: Scenario, total: usize, page: usize) -> Vec<usize> {
        let mut plan = ScrollPlan::new(scenario);
        let mut current = 0;
        let mut out = Vec::new();
        while let Some(next) = plan.next_row(Duration::ZERO, current, page, total) {
            out.push(next);
            current = next;
            assert!(out.len() <= 10_000, "plan does not end");
        }
        out
    }

    #[test]
    fn end_to_end_moves_one_page_per_frame_and_stops_at_last_page() {
        assert_eq!(targets(Scenario::EndToEnd, 100, 30), vec![30, 60, 70]);
    }

    #[test]
    fn wheel_moves_three_rows_until_ten_seconds() {
        let mut plan = ScrollPlan::new(Scenario::Wheel);

        assert_eq!(
            plan.next_row(Duration::from_millis(9_900), 10, 30, 100_000),
            Some(13)
        );
        assert_eq!(
            plan.next_row(Duration::from_secs(10), 13, 30, 100_000),
            None
        );
    }

    #[test]
    fn tree_wheel_moves_one_tree_row_until_ten_seconds() {
        let mut plan = ScrollPlan::new(Scenario::TreeWheel);

        assert_eq!(
            plan.next_row(Duration::from_millis(9_900), 10, 1, 10_000),
            Some(11)
        );
        assert_eq!(
            plan.next_row(Duration::from_millis(100), 9_999, 1, 10_000),
            Some(9_999)
        );
        assert_eq!(plan.next_row(Duration::from_secs(10), 11, 1, 10_000), None);
        assert_eq!(Scenario::TreeWheel.target(), ScrollTarget::Tree);
        assert_eq!(Scenario::Wheel.target(), ScrollTarget::Table);
    }

    #[test]
    fn jump_alternates_last_and_first_row_twenty_times() {
        let rows = targets(Scenario::Jump, 100, 30);

        assert_eq!(rows.len(), 40);
        assert!(rows.chunks(2).all(|pair| pair == [99, 0]), "{rows:?}");
    }

    #[test]
    fn redraw_keeps_the_same_row_for_redraw_frames() {
        let rows = targets(Scenario::Redraw, 100_000, 30);

        assert_eq!(rows.len(), REDRAW_FRAMES);
        assert!(rows.iter().all(|&row| row == 0));
    }

    /// 스크롤 시나리오가 창 전체를 새로 그리면 사용자가 스크롤할 때보다 무거운 일을 잰다. S0은 창 전체를 잰다.
    #[test]
    fn only_redraw_repaints_everything() {
        let everything: Vec<_> = ["S0", "S1", "S1b", "S2", "S3", "T2"]
            .into_iter()
            .filter(|label| {
                Scenario::from_label(label).map(Scenario::repaint) == Some(Repaint::Everything)
            })
            .collect();
        assert_eq!(everything, ["S0"]);
    }

    #[test]
    fn second_pass_moves_like_first_pass() {
        assert_eq!(targets(Scenario::EndToEndAgain, 100, 30), vec![30, 60, 70]);
    }

    #[test]
    fn scenarios_parse_names_or_default() {
        let default = vec![Scenario::EndToEnd, Scenario::Wheel, Scenario::Jump];

        assert_eq!(
            scenarios(Some(OsStr::new("S1,S1b,S0"))),
            vec![
                Scenario::EndToEnd,
                Scenario::EndToEndAgain,
                Scenario::Redraw
            ]
        );
        assert_eq!(scenarios(Some(OsStr::new("T2"))), vec![Scenario::TreeWheel]);
        assert_eq!(Scenario::TreeWheel.label(), "T2");
        assert_eq!(scenarios(None), default);
        assert_eq!(scenarios(Some(OsStr::new(""))), default);
        assert_eq!(scenarios(Some(OsStr::new("S1,S9"))), default);
        assert_eq!(scenarios(Some(OsStr::new("S0,S2,S0"))), default);
    }

    #[test]
    fn records_pair_draw_with_next_present() {
        let base = Instant::now();
        let events = [draw(WINDOW, base, Some(1)), present(WINDOW, base, 13)];

        let records = records_from_events(
            &events,
            WindowId::from(WINDOW),
            Scenario::EndToEnd,
            &UsageLog::new(None),
            base,
        );

        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record.work_us, Some(12_000));
        assert_eq!(record.draw_us, 7_000);
        assert_eq!(record.missed, Some(0));
        assert_eq!(
            (record.layout_us, record.prepaint_us, record.paint_us),
            (1_000, 2_000, 3_000)
        );
    }

    #[test]
    fn draw_without_signal_is_unmeasured() {
        let base = Instant::now();
        let events = [draw(WINDOW, base, None), present(WINDOW, base, 13)];

        let records = records_from_events(
            &events,
            WindowId::from(WINDOW),
            Scenario::Wheel,
            &UsageLog::new(None),
            base,
        );

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].work_us, None);
        assert_eq!(records[0].missed, None);
    }

    #[test]
    fn events_of_other_windows_are_ignored() {
        let base = Instant::now();
        let events = [
            draw(WINDOW + 1, base, Some(1)),
            present(WINDOW + 1, base, 13),
            present(WINDOW, base, 20),
        ];

        let records = records_from_events(
            &events,
            WindowId::from(WINDOW),
            Scenario::Jump,
            &UsageLog::new(None),
            base,
        );

        assert_eq!(records, [] as [FrameRecord; 0]);
    }

    #[test]
    fn usage_is_delta_between_sample_before_draw_and_next() {
        let base = Instant::now();
        let log = usage_log(
            Some(2.0),
            &[
                usage_sample(base, 0, 0, 10),
                usage_sample(base, 16, 20_000, 12),
                usage_sample(base, 33, 50_000, 20),
            ],
        );

        assert_eq!(
            log.for_draw(base + Duration::from_millis(17), &[]),
            FrameUsage {
                cpu_us: Some(15_000),
                faults: Some(8),
                processor: Some(0),
            }
        );
    }

    #[test]
    fn usage_is_unknown_without_surrounding_samples() {
        let base = Instant::now();
        let log = usage_log(
            Some(2.0),
            &[
                usage_sample(base, 5, 0, 10),
                usage_sample(base, 20, 20_000, 12),
            ],
        );
        let unknown = FrameUsage {
            cpu_us: None,
            faults: None,
            processor: None,
        };

        assert_eq!(log.for_draw(base + Duration::from_millis(1), &[]), unknown);
        assert_eq!(log.for_draw(base + Duration::from_millis(30), &[]), unknown);
    }

    #[test]
    fn cpu_is_unknown_without_cycle_rate() {
        let base = Instant::now();
        let log = usage_log(
            None,
            &[
                usage_sample(base, 0, 0, 10),
                usage_sample(base, 16, 20_000, 12),
            ],
        );

        assert_eq!(
            log.for_draw(base + Duration::from_millis(1), &[]),
            FrameUsage {
                cpu_us: None,
                faults: Some(2),
                processor: Some(0),
            }
        );
    }

    #[test]
    fn records_carry_usage_and_offset() {
        let base = Instant::now();
        let events = [draw(WINDOW, base, Some(1)), present(WINDOW, base, 13)];
        let log = usage_log(
            Some(2.0),
            &[
                usage_sample(base, 1, 1_000, 3),
                usage_sample(base, 20, 25_000, 7),
            ],
        );

        let records = records_from_events(
            &events,
            WindowId::from(WINDOW),
            Scenario::EndToEnd,
            &log,
            base,
        );

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].at_us, 2_000);
        assert_eq!(records[0].cpu_us, Some(12_000));
        assert_eq!(records[0].faults, Some(4));
        assert_eq!(records[0].processor, Some(1));
    }

    /// 표본은 0, 20, 40 ms이고 draw는 2, 7(둘이 한 구간), 25 ms에 시작한다.
    #[test]
    fn draws_between_the_same_samples_have_unknown_usage() {
        let base = Instant::now();
        let ms = Duration::from_millis;
        let log = usage_log(
            Some(2.0),
            &[
                usage_sample(base, 0, 0, 3),
                usage_sample(base, 20, 25_000, 7),
                usage_sample(base, 40, 45_000, 9),
            ],
        );
        let second_draw = |window| {
            [
                draw(WINDOW, base, Some(1)),
                present(WINDOW, base, 4),
                draw(window, base + ms(5), Some(1)),
                present(window, base + ms(5), 13),
                draw(WINDOW, base + ms(23), Some(1)),
                present(WINDOW, base + ms(23), 13),
            ]
        };
        let cpu = |events: &[FrameEvent]| -> Vec<Option<u64>> {
            let window = WindowId::from(WINDOW);
            records_from_events(events, window, Scenario::EndToEnd, &log, base)
                .iter()
                .map(|record| record.cpu_us)
                .collect()
        };

        assert_eq!(cpu(&second_draw(WINDOW)), [None, None, Some(10_000)]);
        assert_eq!(cpu(&second_draw(WINDOW + 1)), [None, Some(10_000)]);
    }

    #[test]
    fn views_are_matched_to_the_draw_that_contains_them() {
        let base = Instant::now();
        let records = [record_at(base, 0, 10), record_at(base, 20, 30)];
        let views = [
            view_at(base, "A", 1, 3),
            view_at(base, "B", 4, 9),
            view_at(base, "C", 12, 14),
            view_at(base, "A", 21, 25),
        ];

        let matched = views_of_frames(&records, &views);

        let frames: Vec<usize> = matched.iter().map(|view| view.frame).collect();
        assert_eq!(frames, vec![0, 0, 1]);
        let names: Vec<&str> = matched.iter().map(|view| view.name).collect();
        assert_eq!(names, vec!["A", "B", "A"]);
    }

    #[test]
    fn view_lines_name_each_view_once() {
        let view = |frame, phase, self_us, name| ViewRecord {
            scenario: Scenario::EndToEnd,
            frame,
            phase,
            self_us,
            name,
        };
        let views = [
            view(0, ViewPhase::Prepaint, 6_000, "A"),
            view(1, ViewPhase::Prepaint, 7_000, "A"),
            view(1, ViewPhase::Paint, 1_500, "B"),
        ];

        assert_eq!(
            format_views(&views),
            vec![
                "# view 0 A",
                "V\tS1\t0\tprepaint\t6000\t0",
                "V\tS1\t1\tprepaint\t7000\t0",
                "# view 1 B",
                "V\tS1\t1\tpaint\t1500\t1",
            ]
        );
    }

    #[test]
    fn window_size_parses_or_defaults() {
        assert_eq!(window_size(Some(OsStr::new("2560x1440"))), (2560., 1440.));
        assert_eq!(window_size(None), (1280., 800.));
        assert_eq!(window_size(Some(OsStr::new("big"))), (1280., 800.));
        assert_eq!(window_size(Some(OsStr::new("0x800"))), (1280., 800.));
    }

    #[test]
    fn format_record_writes_tab_separated_fields() {
        let base = Instant::now();
        let measured = FrameRecord {
            draw_us: 9_000,
            cpu_us: Some(11_500),
            faults: Some(4),
            at_us: 250_000,
            processor: Some(3),
            ..record_at(base, 0, 9)
        };
        let unmeasured = FrameRecord {
            scenario: Scenario::Jump,
            work_us: None,
            missed: None,
            cpu_us: None,
            faults: None,
            processor: None,
            ..measured
        };

        assert_eq!(
            format_record(&measured),
            "S1\t12000\t9000\t0\t1000\t2000\t3000\t11500\t4\t250000\t3"
        );
        assert_eq!(
            format_record(&unmeasured),
            "S3\t-\t9000\t-\t1000\t2000\t3000\t-\t-\t250000\t-"
        );
    }

    #[test]
    fn probe_sql_uses_value_or_default() {
        assert_eq!(probe_sql(None), SCROLL_SQL);
        assert_eq!(probe_sql(Some(OsStr::new(""))), SCROLL_SQL);
        assert_eq!(probe_sql(Some(OsStr::new("SELECT 1"))), "SELECT 1");
    }

    #[test]
    fn skim_request_is_off_only_for_off() {
        assert_eq!(skim_request(Some(OsStr::new("off"))), SkimRequest::Off);
        for value in [None, Some(""), Some("OFF"), Some("on")] {
            assert_eq!(
                skim_request(value.map(OsStr::new)),
                SkimRequest::Default,
                "{value:?}"
            );
        }
    }

    #[test]
    fn mmcss_request_is_on_only_for_on() {
        assert_eq!(mmcss_request(Some(OsStr::new("on"))), MmcssRequest::On);
        for value in [None, Some(""), Some("ON"), Some("off")] {
            assert_eq!(
                mmcss_request(value.map(OsStr::new)),
                MmcssRequest::Off,
                "{value:?}"
            );
        }
    }

    #[test]
    fn throttling_request_is_off_only_for_off() {
        assert_eq!(
            throttling_request(Some(OsStr::new("off"))),
            ThrottlingRequest::Off
        );
        for value in [None, Some(""), Some("on"), Some("OFF ")] {
            assert_eq!(
                throttling_request(value.map(OsStr::new)),
                ThrottlingRequest::Default,
                "{value:?}"
            );
        }
    }

    #[test]
    fn probe_panel_opens_only_known_tab() {
        assert_eq!(
            probe_panel(Some(OsStr::new("value"))),
            Some(PanelTab::Value)
        );
        assert_eq!(
            probe_panel(Some(OsStr::new("record"))),
            Some(PanelTab::Record)
        );
        for value in [None, Some(""), Some("Value"), Some("x")] {
            assert_eq!(probe_panel(value.map(OsStr::new)), None, "{value:?}");
        }
        assert_eq!(panel_label(None), "-");
        assert_eq!(panel_label(Some(PanelTab::Value)), "value");
        assert_eq!(panel_label(Some(PanelTab::Record)), "record");
    }
}
