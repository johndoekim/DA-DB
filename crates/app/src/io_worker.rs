//! 파일과 키체인 작업을 차례로 하는 스레드.
//!
//! 파일 쓰기와 키체인 호출은 막힐 수 있어 UI 스레드에서 하지 않는다. 한 스레드가 받은 순서대로 하므로
//! 연달아 저장해도 마지막 상태가 마지막에 쓰이고, 같은 키체인 항목을 두 스레드가 동시에 다루지 않는다
//! (Windows 저장소는 그때 순서를 지키지 않는다).
//!
//! 앱은 둘을 띄운다. `dadb-io`는 설정 폴더(연결 목록, 에디터 작업 공간)와 키체인을, `dadb-files`는 사용자가
//! 고른 SQL 파일을 맡는다(#50). 사용자 파일은 네트워크 드라이브처럼 오래 막힐 수 있어, 그동안 연결과
//! 보존이 기다리지 않게 나눈다.

use std::future::Future;
use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread;

/// 설정 폴더와 키체인을 맡는 스레드 이름.
pub const SETTINGS_THREAD: &str = "dadb-io";
/// 사용자가 고른 SQL 파일을 맡는 스레드 이름.
pub const FILES_THREAD: &str = "dadb-files";

type Job = Box<dyn FnOnce() + Send>;

/// 일을 받은 순서대로 하는 스레드 하나. 버리면 남은 일을 마치고 스레드가 끝난다.
pub struct IoWorker {
    jobs: Sender<Job>,
}

impl IoWorker {
    /// 설정 폴더와 키체인을 맡는 스레드를 띄운다.
    pub fn start() -> io::Result<Arc<Self>> {
        Self::start_named(SETTINGS_THREAD)
    }

    /// `name` 스레드를 띄운다.
    pub fn start_named(name: &str) -> io::Result<Arc<Self>> {
        let (jobs, queue) = channel::<Job>();
        thread::Builder::new().name(name.into()).spawn(move || {
            for job in queue {
                job();
            }
        })?;
        Ok(Arc::new(Self { jobs }))
    }

    /// 일을 줄 세운다. 기다리면 결과를, 스레드가 없어졌으면(일이 패닉한 뒤 등) `None`을 돌려준다.
    pub fn run<R, F>(&self, job: F) -> impl Future<Output = Option<R>> + Send + 'static + use<R, F>
    where
        R: Send + 'static,
        F: FnOnce() -> R + Send + 'static,
    {
        let (result, received) = tokio::sync::oneshot::channel();
        let queued = self
            .jobs
            .send(Box::new(move || {
                // 기다리는 쪽이 없어졌으면 결과를 버린다.
                let _ = result.send(job());
            }))
            .is_ok();
        async move { if queued { received.await.ok() } else { None } }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::IoWorker;

    #[tokio::test]
    async fn job_result_comes_back() {
        let worker = IoWorker::start().unwrap();

        assert_eq!(worker.run(|| 7).await, Some(7));
    }

    #[tokio::test]
    async fn jobs_run_in_submission_order() {
        let worker = IoWorker::start().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));

        let mut last = None;
        for i in 0..50 {
            let seen = Arc::clone(&seen);
            last = Some(worker.run(move || seen.lock().unwrap().push(i)));
        }
        last.unwrap().await;

        assert_eq!(*seen.lock().unwrap(), (0..50).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn queued_jobs_finish_after_worker_is_dropped() {
        let worker = IoWorker::start().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();

        let job = worker.run(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            tx.send(()).ok();
        });
        drop(worker);

        assert_eq!(job.await, Some(()));
        assert!(rx.await.is_ok());
    }
}
