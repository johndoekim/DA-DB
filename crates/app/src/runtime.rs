//! 드라이버가 쓰는 tokio 런타임과 GPUI 쪽 다리.
//!
//! GPUI는 자체 실행기를 쓰고, `tokio-postgres` 같은 드라이버는 tokio 위에서 돈다. 런타임은 첫 연결 때
//! 만든다. 앱을 띄울 때 만들면 연결하지 않는 사용자도 스레드와 메모리를 쓰고 콜드 스타트에 더해진다.
//!
//! [`spawn`]은 tokio에 작업을 띄우고, GPUI 작업에서 기다릴 수 있는 [`DbTask`]를 돌려준다.
//! `JoinHandle`은 어느 실행기에서나 기다릴 수 있다.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::task::{Context, Poll};

use tokio::runtime::{Builder, Runtime};
use tokio::task::JoinHandle;

/// 작업 스레드 수. 한 스레드가 결과 묶음을 바꾸는 동안에도 다른 스레드가 취소 요청을 바로 보낸다.
const WORKER_THREADS: usize = 2;
const THREAD_NAME: &str = "dadb-db";

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
/// 런타임을 둘 만들지 않게 막는다. 진 쪽 런타임을 비동기 문맥에서 버리면 tokio가 패닉하기 때문이다.
static START: Mutex<()> = Mutex::new(());

fn runtime() -> io::Result<&'static Runtime> {
    if let Some(runtime) = RUNTIME.get() {
        return Ok(runtime);
    }
    let _start = START.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(runtime) = RUNTIME.get() {
        return Ok(runtime);
    }
    let runtime = Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .thread_name(THREAD_NAME)
        .enable_all()
        .build()?;
    Ok(RUNTIME.get_or_init(move || runtime))
}

/// tokio에 작업을 띄운다. 런타임이 없으면 이때 만든다.
pub fn spawn<F>(future: F) -> io::Result<DbTask<F::Output>>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    Ok(DbTask {
        handle: runtime()?.spawn(future),
    })
}

/// tokio에 작업을 띄우고 기다리지 않는다. 취소 요청처럼 결과를 받을 필요가 없는 일에 쓴다.
pub fn spawn_detached<F>(future: F) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    // JoinHandle을 버리면 작업은 그대로 돈다(DbTask와 달리 중단하지 않는다).
    drop(runtime()?.spawn(future));
    Ok(())
}

/// tokio에서 도는 작업. 기다리면 결과를, 작업이 패닉하거나 중단됐으면 `None`을 돌려준다.
/// 버리면 tokio 작업도 중단한다. 화면이 더 기다리지 않는 일을 tokio에서 계속하지 않게 하려는 것이다.
pub struct DbTask<T> {
    handle: JoinHandle<T>,
}

impl<T> Future for DbTask<T> {
    type Output = Option<T>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.handle).poll(cx).map(Result::ok)
    }
}

impl<T> Drop for DbTask<T> {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::{spawn, spawn_detached};

    #[tokio::test]
    async fn spawned_future_runs_on_tokio() {
        let task = spawn(async { tokio::runtime::Handle::try_current().is_ok() }).unwrap();

        assert_eq!(task.await, Some(true));
    }

    #[tokio::test]
    async fn dropping_task_aborts_tokio_work() {
        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let task = spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            flag.store(true, Ordering::SeqCst);
        })
        .unwrap();

        drop(task);
        tokio::time::sleep(Duration::from_millis(400)).await;

        assert!(!done.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn detached_work_keeps_running() {
        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);

        spawn_detached(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            flag.store(true, Ordering::SeqCst);
        })
        .unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;

        assert!(done.load(Ordering::SeqCst));
    }
}
