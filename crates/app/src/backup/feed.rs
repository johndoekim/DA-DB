//! 복원할 파일을 도구에 주는 길([`ToolInput`]).
//!
//! 표준 입력으로 준다. 표준 입력을 글로 읽는 도구에는 Windows에서 파이프를 만들어 그 이름을 인자로 준다. 도구는 이름으로 연
//! 것을 바이트 그대로 읽는다.

use std::fs::File;
use std::io::{self, Seek as _};

use dadb_core::ToolInput;
use tokio::process::Command;

/// 도구가 읽는 중인 파일.
pub struct Feed(Way);

enum Way {
    /// 도구가 직접 읽는다. 손잡이의 자리를 함께 써서 어디까지 읽었는지 보인다.
    Shared(File),
    #[cfg(windows)]
    Pipe(pipe::Pump),
}

impl Feed {
    /// `process`가 `file`을 읽게 한다. 프로세스를 띄우기 전에 부른다.
    pub fn attach(process: &mut Command, input: ToolInput, file: File) -> io::Result<Self> {
        match input {
            ToolInput::Stdin => Self::share(process, file),
            #[cfg(windows)]
            ToolInput::Named { flag } => {
                let (name, pump) = pipe::Pump::start(file)?;
                process.arg(format!("{flag}{name}"));
                process.stdin(std::process::Stdio::null());
                Ok(Self(Way::Pipe(pump)))
            }
            #[cfg(not(windows))]
            ToolInput::Named { flag } => {
                process.arg(format!("{flag}-"));
                Self::share(process, file)
            }
        }
    }

    fn share(process: &mut Command, file: File) -> io::Result<Self> {
        process.stdin(file.try_clone()?);
        Ok(Self(Way::Shared(file)))
    }

    /// 도구가 읽은 자리.
    pub fn position(&mut self) -> u64 {
        match &mut self.0 {
            Way::Shared(file) => file.stream_position().unwrap_or_default(),
            #[cfg(windows)]
            Way::Pipe(pump) => pump.sent(),
        }
    }

    /// 파일을 끝까지 읽지 못한 까닭. 도구는 파일이 거기서 끝났다고 본다.
    pub fn failure(&self) -> Option<io::Error> {
        match &self.0 {
            Way::Shared(_) => None,
            #[cfg(windows)]
            Way::Pipe(pump) => pump.failure(),
        }
    }
}

#[cfg(windows)]
mod pipe {
    use std::fs::File;
    use std::hash::{BuildHasher as _, Hasher as _, RandomState};
    use std::io;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    use tokio::task::JoinHandle;
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::core::w;

    /// 한 번에 읽어 보내는 크기.
    const CHUNK: usize = 64 * 1024;

    /// 파일을 파이프로 보내는 작업. 버리면 멈추고 파이프를 닫는다.
    pub struct Pump {
        sent: Arc<AtomicU64>,
        failure: Arc<Mutex<Option<io::Error>>>,
        task: JoinHandle<()>,
    }

    impl Pump {
        /// 파이프를 만들고 도구가 붙기를 기다리기 시작한다. 파이프의 이름을 함께 준다.
        pub fn start(file: File) -> io::Result<(String, Self)> {
            let unique = RandomState::new().build_hasher().finish();
            let name = format!(r"\\.\pipe\dadb-restore-{unique:016x}");
            let server = create(&name)?;
            let sent = Arc::new(AtomicU64::new(0));
            let failure = Arc::new(Mutex::new(None));
            let task = tokio::spawn({
                let (sent, failure) = (Arc::clone(&sent), Arc::clone(&failure));
                async move {
                    if let Err(error) = send(server, file, &sent).await {
                        *failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                    }
                }
            });
            Ok((
                name,
                Self {
                    sent,
                    failure,
                    task,
                },
            ))
        }

        pub fn sent(&self) -> u64 {
            self.sent.load(Ordering::Relaxed)
        }

        pub fn failure(&self) -> Option<io::Error> {
            self.failure
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
        }
    }

    impl Drop for Pump {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    /// 읽지 못한 것만 실패다. 도구가 먼저 닫은 것은 도구가 까닭을 알린다.
    async fn send(mut server: NamedPipeServer, file: File, sent: &AtomicU64) -> io::Result<()> {
        if server.connect().await.is_err() {
            return Ok(());
        }
        let mut file = tokio::fs::File::from_std(file);
        let mut chunk = vec![0; CHUNK];
        loop {
            let count = file.read(&mut chunk).await?;
            if count == 0 || server.write_all(&chunk[..count]).await.is_err() {
                return Ok(());
            }
            sent.fetch_add(count as u64, Ordering::Relaxed);
        }
    }

    /// 만든 사용자만 열 수 있는 파이프. 기본값은 이 PC의 다른 사용자도 읽을 수 있다.
    fn create(name: &str) -> io::Result<NamedPipeServer> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: 글은 널로 끝나는 상수이고, `descriptor`는 이 함수가 살아 있는 동안 유효한 자리다. 받은 메모리는 아래에서
        // 한 번 돌려준다.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("D:P(A;;GA;;;OW)"),
                SDDL_REVISION_1,
                &raw mut descriptor,
                None,
            )
        }
        .map_err(io::Error::from)?;
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or_default(),
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        // SAFETY: `attributes`와 그것이 가리키는 `descriptor`는 이 호출이 끝날 때까지 살아 있다.
        let server = unsafe {
            ServerOptions::new()
                .access_inbound(false)
                .first_pipe_instance(true)
                .max_instances(1)
                .create_with_security_attributes_raw(name, (&raw mut attributes).cast())
        };
        // SAFETY: 위에서 받은 메모리이고 더 쓰지 않는다.
        unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
        server
    }
}
