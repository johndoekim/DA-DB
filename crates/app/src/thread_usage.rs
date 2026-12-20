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
    /// 표본을 찍을 때 이 스레드가 돌던 논리 프로세서 번호(프로세서 그룹 안).
    pub processor: u32,
}

/// 지금 스레드의 표본. Windows가 아니거나 API 호출이 실패하면 `None`.
#[cfg(windows)]
pub fn sample() -> Option<UsageSample> {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessorNumber, GetCurrentThread,
    };
    use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;

    let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?;
    let at = Instant::now();
    let mut cycles = 0u64;
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: 현재 스레드·프로세스 의사 핸들은 항상 유효하고 닫지 않아도 된다. 출력 포인터는 이 함수의
    // 지역 변수를 가리키고, `cb`에는 그 구조체의 크기를 넘긴다. `GetCurrentProcessorNumber`는 인자가 없다.
    let (ok, processor) = unsafe {
        let ok = QueryThreadCycleTime(GetCurrentThread(), &raw mut cycles).is_ok()
            && GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, size).is_ok();
        (ok, GetCurrentProcessorNumber())
    };
    ok.then(|| UsageSample {
        at,
        cycles,
        faults: u64::from(counters.PageFaultCount),
        processor,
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

/// 실행 속도 전원 제한(Windows의 `EcoQoS`) 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerThrottling {
    /// 따로 정하지 않았다. 운영체제가 알아서 제한할 수 있다.
    Default,
    /// 제한하지 않게 했다.
    Off,
    /// 제한하게 했다.
    On,
}

impl PowerThrottling {
    /// 결과 파일에 쓰는 이름.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Off => "off",
            Self::On => "on",
        }
    }

    /// `PROCESS_POWER_THROTTLING_STATE`(스레드도 같은 꼴)의 실행 속도 비트를 읽는다.
    #[cfg_attr(not(windows), expect(dead_code, reason = "Windows에서만 읽는다"))]
    const fn from_masks(control: u32, state: u32, execution_speed: u32) -> Self {
        if control & execution_speed == 0 {
            Self::Default
        } else if state & execution_speed == 0 {
            Self::Off
        } else {
            Self::On
        }
    }
}

/// 이 프로세스와 지금 스레드의 실행 속도 전원 제한을 끈다. 둘 다 성공하면 `true`.
#[cfg(windows)]
pub fn disable_power_throttling() -> bool {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
        ProcessPowerThrottling, SetProcessInformation, SetThreadInformation,
        THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        THREAD_POWER_THROTTLING_STATE, ThreadPowerThrottling,
    };

    let process = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    let thread = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    let (Some(process_size), Some(thread_size)) = (size_u32(&process), size_u32(&thread)) else {
        return false;
    };
    // SAFETY: 현재 프로세스·스레드 의사 핸들은 항상 유효하다. 입력 포인터는 이 함수의 지역 변수를
    // 가리키고, 크기는 그 구조체의 크기다.
    unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const process).cast(),
            process_size,
        )
        .is_ok()
            && SetThreadInformation(
                GetCurrentThread(),
                ThreadPowerThrottling,
                (&raw const thread).cast(),
                thread_size,
            )
            .is_ok()
    }
}

#[cfg(not(windows))]
pub fn disable_power_throttling() -> bool {
    false
}

/// 이 프로세스와 지금 스레드의 실행 속도 전원 제한 상태를 다시 읽는다. 읽지 못하면 `None`.
#[cfg(windows)]
pub fn power_throttling() -> Option<(PowerThrottling, PowerThrottling)> {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, GetProcessInformation, GetThreadInformation,
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
        THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        THREAD_POWER_THROTTLING_STATE, ThreadPowerThrottling,
    };

    let mut process = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..PROCESS_POWER_THROTTLING_STATE::default()
    };
    let mut thread = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ..THREAD_POWER_THROTTLING_STATE::default()
    };
    let process_size = size_u32(&process)?;
    let thread_size = size_u32(&thread)?;
    // SAFETY: 현재 프로세스·스레드 의사 핸들은 항상 유효하다. 출력 포인터는 이 함수의 지역 변수를
    // 가리키고, 크기는 그 구조체의 크기다.
    let ok = unsafe {
        GetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw mut process).cast(),
            process_size,
        )
        .is_ok()
            && GetThreadInformation(
                GetCurrentThread(),
                ThreadPowerThrottling,
                (&raw mut thread).cast(),
                thread_size,
            )
            .is_ok()
    };
    ok.then(|| {
        (
            PowerThrottling::from_masks(
                process.ControlMask,
                process.StateMask,
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            ),
            PowerThrottling::from_masks(
                thread.ControlMask,
                thread.StateMask,
                THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            ),
        )
    })
}

#[cfg(not(windows))]
pub fn power_throttling() -> Option<(PowerThrottling, PowerThrottling)> {
    None
}

/// 이 스레드가 멀티미디어 작업(MMCSS)에 들어 있는 동안 든다. 운영체제가 그 작업의 설정대로 스레드의 우선순위를 높인다.
///
/// 들어간 스레드에서 되돌려야 하므로 다른 스레드로 보낼 수 없다(`HANDLE`이 `Send`가 아니다).
#[cfg(windows)]
pub struct MmcssGuard(Option<windows::Win32::Foundation::HANDLE>);

#[cfg(windows)]
impl MmcssGuard {
    /// 이 스레드를 `task` 작업(레지스트리에 있는 이름, 예: `Games`)에 넣는다. 그런 작업이 없으면 `None`.
    pub fn join(task: &str) -> Option<Self> {
        use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
        use windows::core::HSTRING;

        let mut index = 0u32;
        // SAFETY: 이름은 부르는 동안 살아 있는 문자열이고, 출력 포인터는 이 함수의 지역 변수를 가리킨다. 0은 새 작업
        // 묶음을 뜻한다.
        unsafe { AvSetMmThreadCharacteristicsW(&HSTRING::from(task), &raw mut index) }
            .ok()
            .map(|handle| Self(Some(handle)))
    }

    /// 작업에서 나온다. 나왔으면 `true`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "측정은 앱이 끝날 때까지 들고 있는다")
    )]
    pub fn leave(mut self) -> bool {
        self.revert()
    }

    fn revert(&mut self) -> bool {
        use windows::Win32::System::Threading::AvRevertMmThreadCharacteristics;

        self.0.take().is_some_and(|handle| {
            // SAFETY: `join`이 이 스레드에서 받은 손잡이다. `take`가 한 번만 되돌리게 한다.
            unsafe { AvRevertMmThreadCharacteristics(handle) }.is_ok()
        })
    }
}

#[cfg(windows)]
impl Drop for MmcssGuard {
    fn drop(&mut self) {
        self.revert();
    }
}

/// Windows가 아니면 들어갈 작업이 없다.
#[cfg(not(windows))]
pub struct MmcssGuard;

#[cfg(not(windows))]
impl MmcssGuard {
    pub fn join(_: &str) -> Option<Self> {
        None
    }
}

#[cfg(windows)]
fn size_u32<T>(_: &T) -> Option<u32> {
    u32::try_from(std::mem::size_of::<T>()).ok()
}

#[cfg(all(test, windows))]
mod tests {
    use std::hint::black_box;
    use std::time::{Duration, Instant};

    use super::{
        MmcssGuard, PowerThrottling, cycles_per_us, disable_power_throttling, power_throttling,
        qpc_now, sample,
    };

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

    #[test]
    fn sample_names_a_logical_processor_of_this_machine() {
        let processors = std::thread::available_parallelism().expect("parallelism");
        let sample = sample().expect("sample");

        assert!(
            usize::try_from(sample.processor).expect("u32 fits usize") < processors.get(),
            "{sample:?}"
        );
    }

    /// 앞은 정했는지(control), 뒤는 켰는지(state)의 비트다. 다른 비트는 다른 설정이다.
    #[test]
    fn power_throttling_reads_only_the_execution_speed_bit() {
        let read = |control, state| PowerThrottling::from_masks(control, state, 0b01);

        assert_eq!(read(0b00, 0b00), PowerThrottling::Default);
        assert_eq!(read(0b10, 0b11), PowerThrottling::Default);
        assert_eq!(read(0b01, 0b00), PowerThrottling::Off);
        assert_eq!(read(0b11, 0b10), PowerThrottling::Off);
        assert_eq!(read(0b01, 0b01), PowerThrottling::On);
    }

    /// 되돌리기는 들어간 스레드에서 부르고 손잡이가 맞아야 성공한다.
    #[test]
    fn mmcss_task_can_be_joined_and_left() {
        let guard = MmcssGuard::join("Games").expect("Windows ships the Games task");

        assert!(guard.leave());
    }

    #[test]
    fn unknown_mmcss_task_is_not_joined() {
        assert!(MmcssGuard::join("DA-DB no such task").is_none());
    }

    #[test]
    fn power_throttling_reads_back_off_after_disabling() {
        assert!(disable_power_throttling());

        assert_eq!(
            power_throttling(),
            Some((PowerThrottling::Off, PowerThrottling::Off))
        );
    }
}
