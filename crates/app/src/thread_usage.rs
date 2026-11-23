//! UI 스레드 사용량 표본(`frame-probe` 기능을 켠 빌드에만 들어간다).
//!
//! 스크롤 측정이 매 프레임 draw 직전에 표본을 찍고, 이웃한 두 표본의 차이로 그 프레임 동안 UI 스레드가
//! 실제로 CPU를 쓴 시간과 프로세스 페이지 폴트 수를 구한다. Windows가 아니면 표본이 없다(`None`).

use std::hint::black_box;
use std::time::{Duration, Instant};

/// 사이클 보정에서 한 번 바쁘게 도는 시간.
const CALIBRATION_SPIN: Duration = Duration::from_millis(20);
/// 사이클 보정 횟수. 가장 큰 값을 쓴다(선점당한 회는 값이 작게 나온다).
const CALIBRATION_ROUNDS: usize = 5;

/// 한 순간의 표본.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageSample {
    /// 표본을 찍은 시각.
    pub at: Instant,
    /// 이 스레드가 지금까지 쓴 CPU 사이클(`QueryThreadCycleTime`).
    pub cycles: u64,
    /// 프로세스가 지금까지 낸 페이지 폴트 수(다른 스레드 포함).
    pub faults: u64,
}

/// 지금 스레드의 표본. Windows가 아니거나 API 호출이 실패하면 `None`.
#[cfg(windows)]
pub fn sample() -> Option<UsageSample> {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread};
    use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;

    let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?;
    let at = Instant::now();
    let mut cycles = 0u64;
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: 현재 스레드·프로세스 의사 핸들은 항상 유효하고 닫지 않아도 된다. 출력 포인터는 이 함수의
    // 지역 변수를 가리키고, `cb`에는 그 구조체의 크기를 넘긴다.
    let ok = unsafe {
        QueryThreadCycleTime(GetCurrentThread(), &raw mut cycles).is_ok()
            && GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, size).is_ok()
    };
    ok.then(|| UsageSample {
        at,
        cycles,
        faults: u64::from(counters.PageFaultCount),
    })
}

#[cfg(not(windows))]
pub fn sample() -> Option<UsageSample> {
    None
}

/// 이 스레드에서 마이크로초당 사이클 수. 바쁘게 돌며 잰 값 가운데 가장 큰 값이다. 표본이 없으면 `None`.
#[expect(
    clippy::cast_precision_loss,
    reason = "20 ms 동안의 사이클 수와 마이크로초는 f64로 정확히 나타낼 수 있다"
)]
pub fn cycles_per_us() -> Option<f64> {
    let mut best: Option<f64> = None;
    for _ in 0..CALIBRATION_ROUNDS {
        let start = sample()?;
        while start.at.elapsed() < CALIBRATION_SPIN {
            black_box(());
        }
        let end = sample()?;
        let micros = end.at.duration_since(start.at).as_micros();
        let cycles = end.cycles.checked_sub(start.cycles)?;
        if micros > 0 {
            let rate = cycles as f64 / micros as f64;
            best = Some(best.map_or(rate, |best| best.max(rate)));
        }
    }
    best.filter(|rate| rate.is_finite() && *rate > 0.0)
}

/// 지금의 `QueryPerformanceCounter` 값과 주파수(Hz). ETW 시각과 맞출 때 쓴다.
#[cfg(windows)]
pub fn qpc_now() -> Option<(i64, i64)> {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

    let mut ticks = 0i64;
    let mut frequency = 0i64;
    // SAFETY: 출력 포인터는 이 함수의 지역 변수를 가리킨다.
    let ok = unsafe {
        QueryPerformanceCounter(&raw mut ticks).is_ok()
            && QueryPerformanceFrequency(&raw mut frequency).is_ok()
    };
    ok.then_some((ticks, frequency))
}

#[cfg(not(windows))]
pub fn qpc_now() -> Option<(i64, i64)> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use std::hint::black_box;
    use std::time::{Duration, Instant};

    use super::{cycles_per_us, qpc_now, sample};

    fn spin(duration: Duration) {
        let start = Instant::now();
        while start.elapsed() < duration {
            black_box(());
        }
    }

    #[test]
    #[expect(
        clippy::cast_precision_loss,
        reason = "사이클 차이는 f64로 정확히 나타낼 수 있는 범위다"
    )]
    fn busy_loop_adds_cpu_cycles() {
        let rate = cycles_per_us().expect("cycle rate");
        let a = sample().expect("first sample");
        spin(Duration::from_millis(20));
        let b = sample().expect("second sample");

        assert!(b.cycles > a.cycles);
        let busy_us = (b.cycles - a.cycles) as f64 / rate;
        assert!(busy_us >= 10_000.0, "{busy_us}");
    }

    #[test]
    fn cycle_rate_is_plausible() {
        let rate = cycles_per_us().expect("cycle rate");

        assert!(100.0 < rate && rate < 10_000.0, "{rate}");
    }

    #[test]
    fn touching_new_memory_adds_page_faults() {
        let a = sample().expect("first sample");
        let memory = vec![1u8; 16 << 20];
        black_box(&memory);
        let b = sample().expect("second sample");

        assert!(b.faults >= a.faults + 1_000, "{a:?} {b:?}");
    }

    #[test]
    fn qpc_anchor_is_available() {
        let (_, frequency) = qpc_now().expect("qpc");

        assert!(frequency > 0);
    }
}
