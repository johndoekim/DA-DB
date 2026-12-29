//! 프로세스가 끝날 때 엔진 안에 스레드를 남기지 않는다(#234).
//!
//! 프로세스가 끝나면 C 런타임이 라이브러리의 정적 객체를 부순다. 그때 연결 스레드가 엔진 안에 있으면 부서진 것을 읽어 죽는다. 그래서
//! 엔진을 부르는 스레드는 [`Inside`]를 들고, 요청을 기다리는 동안만 내려놓는다. 끝날 때는 도는 문장을 멈추고 모두 나오기를
//! 기다린다.
//!
//! Windows에서는 기다리지 않는다. 다른 스레드를 먼저 멈춘 뒤에 정적 객체를 부순다.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use crate::engine::Interrupter;

/// 스레드가 엔진에서 나오기를 기다리는 한도. 앱을 끝내는 일이 늦어지지 않게 짧게 둔다. 멈추지 않는 일은 닫을 때 파일을 정리하는
/// 것뿐이고, 도중에 끝나도 다음에 열 때 기록에서 되살린다.
const LEAVE_WAIT: Duration = Duration::from_secs(2);
/// 멈추기를 다시 부르는 간격. 시작하기 직전의 문장에는 멈추기가 걸리지 않는다.
const STOP_AGAIN: Duration = Duration::from_millis(20);

/// 엔진을 드나드는 스레드를 센다.
struct Gate {
    threads: Mutex<Threads>,
    changed: Condvar,
}

struct Threads {
    /// 엔진 안에 있는 스레드의 수.
    inside: usize,
    /// 프로세스가 끝나는 중이다.
    leaving: bool,
    /// 열린 연결의 멈추기.
    open: Vec<Weak<Interrupter>>,
}

static GATE: Gate = Gate {
    threads: Mutex::new(Threads {
        inside: 0,
        leaving: false,
        open: Vec::new(),
    }),
    changed: Condvar::new(),
};

impl Gate {
    fn threads(&self) -> MutexGuard<'_, Threads> {
        self.threads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn come_in(&self) {
        let mut threads = self
            .changed
            .wait_while(self.threads(), |threads| threads.leaving)
            .unwrap_or_else(PoisonError::into_inner);
        threads.inside += 1;
    }

    fn go_out(&self) {
        self.threads().inside -= 1;
        self.changed.notify_all();
    }
}

/// 지금 스레드가 엔진 안에 있다는 표시. 한 스레드에 하나만 만든다.
pub(crate) struct Inside(&'static Gate);

impl Inside {
    /// 엔진에 들어간다. 프로세스가 끝나는 중이면 돌아오지 않는다.
    pub(crate) fn enter() -> Self {
        GATE.come_in();
        Self(&GATE)
    }

    /// `wait`를 하는 동안만 엔진에서 나와 있는다.
    pub(crate) fn outside<T>(&self, wait: impl FnOnce() -> T) -> T {
        self.0.go_out();
        let done = wait();
        self.0.come_in();
        done
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        self.0.go_out();
    }
}

/// 끝날 때 멈출 연결을 적어 둔다.
pub(crate) fn watch(connection: &Arc<Interrupter>) {
    let mut threads = GATE.threads();
    threads.open.retain(|open| open.strong_count() > 0);
    threads.open.push(Arc::downgrade(connection));
}

/// 새로 들어오는 스레드를 막고, 도는 문장을 멈추고, 모두 나오기를 기다린다.
#[cfg_attr(
    not(all(target_os = "linux", target_env = "gnu")),
    expect(dead_code, reason = "Linux에서만 프로세스가 끝날 때 부른다")
)]
fn wait_for_threads() {
    let started = Instant::now();
    let mut threads = GATE.threads();
    threads.leaving = true;
    while threads.inside > 0 && started.elapsed() < LEAVE_WAIT {
        threads
            .open
            .iter()
            .filter_map(Weak::upgrade)
            .for_each(|connection| connection.interrupt());
        threads = GATE
            .changed
            .wait_timeout(threads, STOP_AGAIN)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

/// 프로세스가 끝날 때 [`wait_for_threads`]를 부르게 건다.
///
/// `atexit`으로는 늦다. 엔진은 정적 객체의 일부를 문장을 처음 실행할 때 만들고, 늦게 만든 것이 먼저 부서진다. glibc의 `exit`은 그보다
/// 먼저 부른 스레드의 지역 객체를 부수므로 본 스레드의 지역 객체로 건다. 앱도 시험도 본 스레드에서 끝난다. 본 스레드에서 도는
/// 코드가 드라이버에는 없어 프로그램이 시작할 때(`.init_array`) 건다.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod hook {
    use std::ffi::{c_int, c_void};
    use std::ptr;

    type Destructor = extern "C" fn(*mut c_void);

    unsafe extern "C" {
        /// 지금 스레드가 끝날 때 `destructor(object)`를 부르게 한다. `library`는 그때까지 내리지 않을 라이브러리 안의 주소다.
        fn __cxa_thread_atexit_impl(
            destructor: Destructor,
            object: *mut c_void,
            library: *mut c_void,
        ) -> c_int;
    }

    // SAFETY: `.init_array`에는 인자 없는 C 함수의 주소를 둔다. 그 함수는 Rust 런타임이 준비되기 전에 돌아도 되는 일만 한다.
    #[used]
    #[unsafe(link_section = ".init_array")]
    static AT_START: extern "C" fn() = at_start;

    extern "C" fn at_start() {
        let library = (&raw const AT_START).cast_mut().cast();
        // SAFETY: `at_exit`은 인자를 읽지 않고, `library`는 이 코드가 든 실행 파일의 주소다. 걸지 못하면 기다리지 않을 뿐이다.
        let _ = unsafe { __cxa_thread_atexit_impl(at_exit, ptr::null_mut(), library) };
    }

    extern "C" fn at_exit(_: *mut c_void) {
        super::wait_for_threads();
    }
}
