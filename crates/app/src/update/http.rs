//! 작은 응답 하나를 받는 HTTP GET. Windows에 든 `WinHTTP`를 쓴다. 시스템의 프록시와 인증서를 그대로 쓰고, 새 크레이트가 없다.

use std::time::Duration;

use anyhow::{Context as _, bail};
use dadb_core::tr;

/// 받을 응답의 크기 한도.
const BODY_LIMIT: usize = 4 * 1024 * 1024;
/// 본문을 다 받을 때까지의 한도. 조금씩 끝없이 보내는 서버에 붙잡히지 않게 한다.
const BODY_TIMEOUT: Duration = Duration::from_secs(20);

/// 주소를 나눈 것.
#[derive(Debug, PartialEq, Eq)]
struct Target<'a> {
    secure: bool,
    host: &'a str,
    port: u16,
    path: &'a str,
}

impl<'a> Target<'a> {
    fn parse(url: &'a str) -> anyhow::Result<Self> {
        let (scheme, rest) = url
            .split_once("://")
            .context(tr!("주소가 아닙니다", "Not an address"))?;
        let secure = match scheme {
            "https" => true,
            "http" => false,
            _ => bail!(tr!("모르는 주소 형식입니다", "Unknown address format")),
        };
        let start = rest.find('/').unwrap_or(rest.len());
        let (server, path) = rest.split_at(start);
        let (host, port) = match server.split_once(':') {
            Some((host, port)) => (
                host,
                port.parse().context(tr!("포트가 아닙니다", "Not a port"))?,
            ),
            None => (server, if secure { 443 } else { 80 }),
        };
        Ok(Self {
            secure,
            host,
            port,
            path: if path.is_empty() { "/" } else { path },
        })
    }
}

/// `url`의 내용을 받는다. 상태가 200이 아니거나, 응답이 크거나, 제때 오지 않으면 에러다. 네트워크를 기다리므로 UI
/// 스레드에서 부르지 않는다.
pub fn get(url: &str, user_agent: &str) -> anyhow::Result<Vec<u8>> {
    platform::get(&Target::parse(url)?, user_agent, BODY_TIMEOUT)
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::time::{Duration, Instant};

    use anyhow::{Context as _, bail};
    use dadb_core::{tr, tr_format};
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::{Error, HSTRING, PCWSTR, w};

    use super::{BODY_LIMIT, Target};

    /// 이름 찾기, 연결, 보내기, 받기 한 번마다의 한도(밀리초).
    const STEP_TIMEOUT_MS: i32 = 10_000;

    /// `WinHTTP` 핸들. 버리면 닫는다.
    struct Handle(*mut c_void);

    impl Handle {
        /// 함수가 돌려준 핸들. 비어 있으면 그 함수가 남긴 에러다.
        fn new(raw: *mut c_void) -> windows::core::Result<Self> {
            if raw.is_null() {
                Err(Error::from_thread())
            } else {
                Ok(Self(raw))
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: WinHTTP가 준 핸들이고, 이 값이 혼자 들고 있어 한 번만 닫는다.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    pub(super) fn get(
        target: &Target<'_>,
        user_agent: &str,
        body_timeout: Duration,
    ) -> anyhow::Result<Vec<u8>> {
        let (agent, host, path) = (
            HSTRING::from(user_agent),
            HSTRING::from(target.host),
            HSTRING::from(target.path),
        );
        let flags = if target.secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        // SAFETY: 글은 모두 이 함수가 끝날 때까지 살아 있는 NUL로 끝나는 UTF-16이다. 핸들은 `Handle`이 들고 있어 아래에서
        // 쓰는 동안 닫히지 않고, 선언한 것과 거꾸로(요청, 연결, 세션) 닫힌다. 콜백과 비동기 방식은 쓰지 않는다.
        let (_session, _connection, request) = unsafe {
            let session = Handle::new(WinHttpOpen(
                &agent,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))?;
            WinHttpSetTimeouts(
                session.0,
                STEP_TIMEOUT_MS,
                STEP_TIMEOUT_MS,
                STEP_TIMEOUT_MS,
                STEP_TIMEOUT_MS,
            )?;
            let connection = Handle::new(WinHttpConnect(session.0, &host, target.port, 0))?;
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                &path,
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            ))?;
            WinHttpSendRequest(request.0, None, None, 0, 0, 0)
                .context(tr!("서버에 닿지 못했습니다", "Could not reach the server"))?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut())
                .context(tr!("응답이 없습니다", "No response"))?;
            (session, connection, request)
        };
        let status = status(&request)?;
        if status != 200 {
            bail!(tr_format!(
                "서버가 {status}로 답했습니다",
                "The server answered with {status}"
            ));
        }
        read_body(&request, body_timeout)
    }

    /// 응답의 상태 번호.
    fn status(request: &Handle) -> windows::core::Result<u32> {
        let mut status = 0_u32;
        let mut size = 4_u32;
        // SAFETY: 숫자로 달라고 했으므로 4바이트를 쓴다. 받을 칸과 그 크기가 맞고, 둘 다 이 호출 동안 살아 있다.
        unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut status).cast()),
                &raw mut size,
                std::ptr::null_mut(),
            )?;
        }
        Ok(status)
    }

    fn read_body(request: &Handle, timeout: Duration) -> anyhow::Result<Vec<u8>> {
        let started = Instant::now();
        let mut body = Vec::new();
        let mut chunk = vec![0_u8; 16 * 1024];
        loop {
            // 읽기는 달라고 한 만큼 찰 때까지 기다린다. 온 만큼만 달라고 해야 조금씩 보내는 서버에서도 한도를 볼 수 있다.
            let (mut ready, mut read) = (0_u32, 0_u32);
            // SAFETY: 숫자를 받을 칸은 이 호출 동안 살아 있다.
            unsafe { WinHttpQueryDataAvailable(request.0, &raw mut ready) }
                .context(tr!("응답을 받다가 끊겼습니다", "The response was cut off"))?;
            if ready == 0 {
                return Ok(body);
            }
            let wanted = ready.min(u32::try_from(chunk.len())?);
            // SAFETY: 버퍼는 `wanted`보다 작지 않고, 동기 방식이라 돌아온 뒤에는 WinHTTP가 버퍼를 쓰지 않는다.
            unsafe { WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), wanted, &raw mut read) }
                .context(tr!("응답을 받다가 끊겼습니다", "The response was cut off"))?;
            if read == 0 {
                return Ok(body);
            }
            body.extend_from_slice(&chunk[..usize::try_from(read)?]);
            if body.len() > BODY_LIMIT {
                bail!(tr!("응답이 너무 큽니다", "The response is too large"));
            }
            if started.elapsed() > timeout {
                bail!(tr!(
                    "응답이 너무 오래 걸립니다",
                    "The response is taking too long"
                ));
            }
        }
    }
}

/// 배포 대상이 Windows뿐이라 다른 OS에서는 확인하지 않는다.
#[cfg(not(windows))]
mod platform {
    use std::time::Duration;

    use anyhow::bail;
    use dadb_core::tr_format;

    use super::Target;

    pub(super) fn get(
        target: &Target<'_>,
        _user_agent: &str,
        body_timeout: Duration,
    ) -> anyhow::Result<Vec<u8>> {
        bail!(tr_format!(
            "이 OS에서는 {}에 묻지 않습니다(한도 {}, {body_timeout:?})",
            "{} is not contacted on this OS (limit {}, {body_timeout:?})",
            target.host,
            super::BODY_LIMIT
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::Target;

    #[test]
    fn urls_are_split() {
        let target = |secure, host, port, path| Target {
            secure,
            host,
            port,
            path,
        };
        let cases = [
            (
                "https://api.example.com/a/b?c=1",
                target(true, "api.example.com", 443, "/a/b?c=1"),
            ),
            (
                "http://127.0.0.1:8080/",
                target(false, "127.0.0.1", 8080, "/"),
            ),
            ("http://host", target(false, "host", 80, "/")),
        ];
        for (url, expected) in cases {
            assert_eq!(Target::parse(url).unwrap(), expected);
        }
        for url in ["example.com", "ftp://host/", "http://host:x/"] {
            assert!(Target::parse(url).is_err(), "{url}");
        }
    }

    #[cfg(windows)]
    mod local_server {
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::net::TcpListener;
        use std::thread::{self, JoinHandle};
        use std::time::Duration;

        use super::super::{BODY_LIMIT, Target, get, platform};

        /// 요청 하나를 받아 `response`를 돌려주는 서버. 주소와, 받은 요청의 줄들을 돌려준다.
        fn serve(response: Vec<u8>) -> (String, JoinHandle<Vec<String>>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/list?n=1", listener.local_addr().unwrap());
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let lines = BufReader::new(stream.try_clone().unwrap())
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .collect();
                // 응답이 커서 받는 쪽이 먼저 끊으면 쓰기가 실패한다.
                let _ = stream.write_all(&response);
                lines
            });
            (url, server)
        }

        fn response(status: &str, body: &[u8]) -> Vec<u8> {
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            [head.as_bytes(), body].concat()
        }

        /// 본문을 그대로 받고, 요청에는 앱 이름과 버전 말고 사용자를 알 수 있는 것이 없다.
        #[test]
        fn body_arrives_and_request_names_only_the_app() {
            let body = "글".repeat(20_000);
            let (url, server) = serve(response("200 OK", body.as_bytes()));
            assert_eq!(get(&url, "DA-DB/0.0.0").unwrap(), body.as_bytes());

            let request = server.join().unwrap();
            assert_eq!(request[0], "GET /list?n=1 HTTP/1.1");
            let mut names: Vec<_> = request[1..]
                .iter()
                .map(|line| line.split(':').next().unwrap().to_ascii_lowercase())
                .collect();
            names.sort();
            assert_eq!(names, ["connection", "host", "user-agent"], "{request:?}");
            assert!(request.contains(&"User-Agent: DA-DB/0.0.0".to_owned()));
        }

        #[test]
        fn refusal_and_huge_body_are_errors() {
            for status in ["404 Not Found", "403 Forbidden", "500 Error"] {
                let (url, server) = serve(response(status, b"[]"));
                assert!(get(&url, "test").is_err(), "{status}");
                server.join().unwrap();
            }
            let (url, server) = serve(response("200 OK", &vec![b' '; BODY_LIMIT + 1]));
            assert!(get(&url, "test").is_err());
            server.join().unwrap();
        }

        /// 한 글자씩 쉬지 않고 보내는 서버도 한도가 지나면 끊는다. 서버는 다 보내기 전에 끊긴 것을 본다.
        #[test]
        fn dripping_body_is_cut_at_the_limit() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n")
                    .unwrap();
                (0..1000).all(|_| {
                    thread::sleep(Duration::from_millis(10));
                    stream.write_all(b" ").is_ok()
                })
            });
            let target = Target::parse(&url).unwrap();
            assert!(platform::get(&target, "test", Duration::from_millis(200)).is_err());
            assert!(!server.join().unwrap(), "끝까지 받았다");
        }

        /// 받는 서버가 없으면 에러다.
        #[test]
        fn missing_server_is_an_error() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            drop(listener);
            assert!(get(&url, "test").is_err());
        }

        /// 바깥의 HTTPS 서버에 실제로 붙는다. 손으로만 돌린다.
        #[test]
        #[ignore = "바깥 네트워크가 필요하다"]
        fn https_server_answers() {
            let body = get("https://www.rust-lang.org/", "Mozilla/5.0").unwrap();
            assert!(String::from_utf8_lossy(&body).contains("<html"));
        }
    }
}
