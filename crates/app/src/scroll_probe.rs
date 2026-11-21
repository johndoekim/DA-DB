//! 스크롤 프레임 측정(`frame-probe` 기능을 켠 빌드에만 들어간다).
//!
//! `DADB_SCROLL_PROBE`에 결과 파일 경로를 넣고 측정 모드 연결(`DADB_PROBE_CONNECT`)과 함께 띄우면
//! [`SCROLL_SQL`]의 결과 10만 행 × 20열을 실제로 다 받은 뒤 시나리오대로 스스로
//! 스크롤하며 GPUI 프로파일러의 프레임 기록을 모아 파일에 쓰고 종료한다. 결과 파일 형식은
//! `mydocs/manual/perf_measurement.md`의 스크롤 절에 있다.

use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::{App, Entity, FrameEvent, FrameTimingCollector, Window, WindowId};

use crate::query_state::QueryState;
use crate::result_panel::ResultPanel;

/// 결과 파일 경로를 담는 환경변수 이름.
pub const SCROLL_PROBE_ENV: &str = "DADB_SCROLL_PROBE";

/// 측정 쿼리: 10만 행 × 20열. 드라이버 통합 테스트(`tests/streaming.rs`)의 `HUNDRED_K_SQL`과 같다.
/// 여러 타입, 한글, NULL, 해석하지 않는 타입(interval, 배열)이 섞여 있다.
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

const DEFAULT_WINDOW: (f32, f32) = (1280., 800.);
const WHEEL_ROWS_PER_FRAME: usize = 3;
const WHEEL_DURATION: Duration = Duration::from_secs(10);
/// 맨 끝과 맨 앞을 20번 오간다.
const JUMP_COUNT: usize = 40;
/// 적재가 끝난 뒤 스크립트가 메모리를 읽을 시간.
const SETTLE: Duration = Duration::from_secs(2);
/// 시나리오 시작 위치로 옮긴 뒤 기록 전에 흘려보내는 프레임 수.
const PREPARE_FRAMES: u32 = 30;
/// 시나리오가 끝난 뒤 마지막 프레임의 기록을 모으려고 기다리는 프레임 수.
const DRAIN_FRAMES: u32 = 3;

/// 측정 시나리오.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    /// S1: 맨 위에서 맨 아래까지 한 프레임에 한 화면씩.
    EndToEnd,
    /// S2: 한 프레임에 3행씩 10초.
    Wheel,
    /// S3: 맨 끝과 맨 앞을 20번 왕복.
    Jump,
}

impl Scenario {
    const ALL: [Self; 3] = [Self::EndToEnd, Self::Wheel, Self::Jump];

    /// 결과 파일에 쓰는 이름.
    pub const fn label(self) -> &'static str {
        match self {
            Self::EndToEnd => "S1",
            Self::Wheel => "S2",
            Self::Jump => "S3",
        }
    }
}

/// 시나리오대로 다음 프레임에 맨 위에 둘 행을 정한다.
pub struct ScrollPlan {
    scenario: Scenario,
    jumps: usize,
}

impl ScrollPlan {
    pub fn new(scenario: Scenario) -> Self {
        Self { scenario, jumps: 0 }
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
            Scenario::EndToEnd => {
                let last_top = total_rows.saturating_sub(page_rows);
                (current < last_top).then(|| (current + page_rows).min(last_top))
            }
            Scenario::Wheel => {
                (elapsed < WHEEL_DURATION).then(|| (current + WHEEL_ROWS_PER_FRAME).min(last_row))
            }
            Scenario::Jump => {
                if self.jumps >= JUMP_COUNT {
                    return None;
                }
                let row = if self.jumps.is_multiple_of(2) {
                    last_row
                } else {
                    0
                };
                self.jumps += 1;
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
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// 같은 창의 `Draw` 다음에 오는 `Present`와 짝지어 프레임 기록을 만든다(GPUI 프로파일러와 같은 방식).
pub fn records_from_events(
    events: &[FrameEvent],
    window: WindowId,
    scenario: Scenario,
) -> Vec<FrameRecord> {
    let mut records = Vec::new();
    let mut last_draw = None;
    for event in events {
        match event {
            FrameEvent::Draw(timing) if timing.window_id == window => last_draw = Some(*timing),
            FrameEvent::Present(present) if present.window_id == window => {
                if let Some(timing) = last_draw.take() {
                    let submitted_at = present.present_start;
                    records.push(FrameRecord {
                        scenario,
                        work_us: timing.work(submitted_at).map(micros),
                        draw_us: micros(timing.draw_duration()),
                        missed: timing.missed_refreshes(submitted_at),
                        layout_us: micros(timing.phases.request_layout),
                        prepaint_us: micros(timing.phases.prepaint),
                        paint_us: micros(timing.phases.paint),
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
        "{}\t{}\t{}\t{}\t{}\t{}\t{}",
        record.scenario.label(),
        optional(record.work_us),
        record.draw_us,
        optional(record.missed),
        record.layout_us,
        record.prepaint_us,
        record.paint_us
    )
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
/// 연결로 한다.
pub fn start(
    path: PathBuf,
    window_size: (f32, f32),
    results: Entity<ResultPanel>,
    window: &mut Window,
) {
    window.activate_window();
    let runner = Runner {
        path,
        window_size,
        results,
        window_id: window.window_handle().window_id(),
        started: Instant::now(),
        active: true,
        phase: Phase::Loading,
        lines: Vec::new(),
        refresh_interval: None,
        actual_window: String::new(),
    };
    runner.schedule(window);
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
    window_size: (f32, f32),
    results: Entity<ResultPanel>,
    window_id: WindowId,
    started: Instant,
    /// 시나리오를 시작하고 끝낼 때마다 창이 활성인지 본다. 한 번이라도 비활성이면 `false`.
    active: bool,
    phase: Phase,
    lines: Vec<String>,
    refresh_interval: Option<Duration>,
    /// 결과를 다 받았을 때의 실제 창 크기(논리·물리 픽셀, 배율). 요청한 크기와 다를 수 있다.
    actual_window: String,
}

impl Runner {
    fn schedule(self, window: &mut Window) {
        // 바뀐 것이 없어도 다음 프레임을 그리게 해 매 프레임 진행한다.
        window.refresh();
        window.on_next_frame(move |window, cx| self.step(window, cx));
    }

    fn step(mut self, window: &mut Window, cx: &mut App) {
        let phase = std::mem::replace(&mut self.phase, Phase::Loading);
        // 다음 단계. `None`이면 모든 시나리오가 끝났다.
        let next = match phase {
            Phase::Loading => Some(self.loading(window, cx)),
            Phase::Settle { until } if Instant::now() < until => Some(Phase::Settle { until }),
            Phase::Settle { .. } => {
                gpui_kit::set_trace_enabled(true);
                Some(self.prepare(0, cx))
            }
            Phase::Prepare {
                scenario_ix,
                frames_left: 0,
            } => {
                self.active &= window.is_window_active();
                Some(Phase::Run {
                    scenario_ix,
                    plan: ScrollPlan::new(Scenario::ALL[scenario_ix]),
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
                let table = self.results.read(cx).table().clone();
                let page_rows = table.read(cx).visible_range().rows().len().max(1);
                let total_rows = self.results.read(cx).row_count(cx);
                match plan.next_row(started.elapsed(), current, page_rows, total_rows) {
                    Some(row) => {
                        table.update(cx, |table, cx| table.scroll_to_row(row, cx));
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
                    (scenario_ix + 1 < Scenario::ALL.len())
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

    /// 결과를 다 받았으면 "loaded" 줄을 쓰고 잠깐 기다린다(이때 스크립트가 메모리를 읽는다).
    fn loading(&mut self, window: &Window, cx: &App) -> Phase {
        if !matches!(self.results.read(cx).state(cx), QueryState::Done { .. }) {
            return Phase::Loading;
        }
        self.record_window(window);
        let loaded_ms = self.started.elapsed().as_millis();
        // 쓰기에 실패하면 스크립트가 "loaded" 줄이 없는 것으로 알아챈다.
        let _ = std::fs::write(&self.path, format!("loaded {loaded_ms}\n"));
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
        let table = self.results.read(cx).table().clone();
        table.update(cx, |table, cx| table.scroll_to_row(0, cx));
        Phase::Prepare {
            scenario_ix,
            frames_left: PREPARE_FRAMES,
        }
    }

    fn finish_scenario(&mut self, scenario_ix: usize, events: &[FrameEvent]) {
        if self.refresh_interval.is_none() {
            self.refresh_interval = events.iter().find_map(|event| match event {
                FrameEvent::Draw(timing) => timing.refresh_interval,
                FrameEvent::Present(_) => None,
            });
        }
        let records = records_from_events(events, self.window_id, Scenario::ALL[scenario_ix]);
        self.lines.extend(records.iter().map(format_record));
    }

    fn finish(self, cx: &mut App) {
        gpui_kit::set_trace_enabled(false);
        let refresh_hz = self.refresh_interval.map_or_else(
            || "-".to_owned(),
            |interval| format!("{:.1}", 1.0 / interval.as_secs_f64()),
        );
        let (width, height) = self.window_size;
        let header = format!(
            "# frame-probe v2 window={width}x{height} {} refresh_hz={refresh_hz} active={} rows={}",
            self.actual_window,
            self.active,
            self.results.read(cx).row_count(cx)
        );
        // 쓰기에 실패하면 스크립트가 "done" 줄이 없는 것으로 알아챈다.
        if let Ok(mut file) = OpenOptions::new().append(true).open(&self.path) {
            let _ = writeln!(file, "{header}");
            for line in &self.lines {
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

    use gpui_kit::{DrawPhases, FrameEvent, FrameTiming, PresentTiming, WindowId};

    use std::ffi::OsStr;

    use super::{
        FrameRecord, Scenario, ScrollPlan, format_record, records_from_events, window_size,
    };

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

    fn targets(scenario: Scenario, total: usize, page: usize) -> Vec<usize> {
        let mut plan = ScrollPlan::new(scenario);
        let mut current = 0;
        let mut out = Vec::new();
        while let Some(next) = plan.next_row(Duration::ZERO, current, page, total) {
            out.push(next);
            current = next;
            assert!(out.len() <= 1_000, "plan does not end");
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
    fn jump_alternates_last_and_first_row_twenty_times() {
        let rows = targets(Scenario::Jump, 100, 30);

        assert_eq!(rows.len(), 40);
        assert!(rows.chunks(2).all(|pair| pair == [99, 0]), "{rows:?}");
    }

    #[test]
    fn records_pair_draw_with_next_present() {
        let base = Instant::now();
        let events = [draw(WINDOW, base, Some(1)), present(WINDOW, base, 13)];

        let records = records_from_events(&events, WindowId::from(WINDOW), Scenario::EndToEnd);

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

        let records = records_from_events(&events, WindowId::from(WINDOW), Scenario::Wheel);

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

        let records = records_from_events(&events, WindowId::from(WINDOW), Scenario::Jump);

        assert!(records.is_empty());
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
        let measured = FrameRecord {
            scenario: Scenario::EndToEnd,
            work_us: Some(12_000),
            draw_us: 9_000,
            missed: Some(0),
            layout_us: 1_000,
            prepaint_us: 2_000,
            paint_us: 3_000,
        };
        let unmeasured = FrameRecord {
            scenario: Scenario::Jump,
            work_us: None,
            missed: None,
            ..measured
        };

        assert_eq!(
            format_record(&measured),
            "S1\t12000\t9000\t0\t1000\t2000\t3000"
        );
        assert_eq!(
            format_record(&unmeasured),
            "S3\t-\t9000\t-\t1000\t2000\t3000"
        );
    }
}
