//! Windows 로그인을 가짜 SQL Server와 끝까지 주고받는다. 서버 쪽의 토큰 확인은 이 PC의 Windows가 한다. IP 주소로 붙으면
//! Windows가 토큰을 감싸지 않아 실제 서버와 순서가 달라지므로 이름으로 붙는다.

use dadb_core::{
    AuthFailure, ConnectError, LoginMethod, NetworkTarget, Password, Route, TlsMode, Transport,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use crate::cursor::push_utf16;
use crate::handshake::establish;
use crate::sspi::server::{Acceptor, Answer, this_account};

const HEADER: usize = 8;
const LOGIN7: u8 = 0x10;
const SSPI: u8 = 0x11;

/// 가짜 서버가 로그인에 답하는 방법.
#[derive(Clone, Copy)]
enum Reply {
    /// 토큰을 Windows로 확인한다.
    Check,
    /// 토큰이 아닌 것을 보낸다.
    Garbage,
    /// 토큰을 보지 않고 거절한다.
    Refuse,
    /// 토큰은 맞지만 그 계정의 로그인이 없어 거절한다.
    RefuseLate,
}

/// 가짜 서버가 본 것.
struct Seen {
    login: Vec<u8>,
    account: Option<String>,
    /// 로그인 메시지 뒤에 온 토큰 메시지의 수.
    answers: usize,
    /// 답을 바라지 않는 마지막 토큰을 보냈는지.
    last_token: bool,
}

/// 클라이언트의 메시지 하나: 종류와 내용. 클라이언트가 끊었으면 `None`이다.
async fn message(client: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut body = Vec::new();
    loop {
        let mut header = [0; HEADER];
        client.read_exact(&mut header).await.ok()?;
        let len = usize::from(u16::from_be_bytes([header[2], header[3]])) - HEADER;
        let at = body.len();
        body.resize(at + len, 0);
        client.read_exact(&mut body[at..]).await.ok()?;
        if header[1] & 1 != 0 {
            return Some((header[0], body));
        }
    }
}

async fn respond(client: &mut TcpStream, body: &[u8]) {
    let len = u16::try_from(body.len() + HEADER).unwrap().to_be_bytes();
    let mut packet = vec![4, 1, len[0], len[1], 0, 0, 1, 0];
    packet.extend_from_slice(body);
    client.write_all(&packet).await.unwrap();
}

/// 암호화를 지원하지 않는 서버의 PRELOGIN 응답.
fn no_encryption() -> Vec<u8> {
    let mut body = vec![0, 0, 11, 0, 6, 1, 0, 17, 0, 1, 0xFF];
    body.extend([16, 0, 0, 0, 0, 0, 2]);
    body
}

fn sspi(token: &[u8]) -> Vec<u8> {
    let mut body = vec![0xED];
    body.extend(u16::try_from(token.len()).unwrap().to_le_bytes());
    body.extend_from_slice(token);
    body
}

fn done() -> [u8; 13] {
    let mut done = [0; 13];
    done[0] = 0xFD;
    done
}

fn accepted() -> Vec<u8> {
    let mut body = vec![0xAD, 10, 0, 1, 0x74, 0, 0, 4, 0, 16, 0, 0, 0];
    body.extend(done());
    body
}

fn refused(text: &str) -> Vec<u8> {
    let mut error = 18_452_i32.to_le_bytes().to_vec();
    error.extend([1, 14]);
    error.extend(
        u16::try_from(text.encode_utf16().count())
            .unwrap()
            .to_le_bytes(),
    );
    push_utf16(&mut error, text);
    error.extend([0, 0, 1, 0, 0, 0]);
    let mut body = vec![0xAA];
    body.extend(u16::try_from(error.len()).unwrap().to_le_bytes());
    body.extend(error);
    body.extend(done());
    body
}

/// 로그인 메시지에서 `at`에 적힌 자리의 내용. `unit`은 길이 하나의 바이트 수다.
fn part(login: &[u8], at: usize, unit: usize) -> &[u8] {
    let number = |at: usize| usize::from(u16::from_le_bytes([login[at], login[at + 1]]));
    &login[number(at)..][..number(at + 2) * unit]
}

async fn serve(listener: TcpListener, reply: Reply) -> Seen {
    let (mut client, _) = listener.accept().await.unwrap();
    message(&mut client).await.unwrap();
    respond(&mut client, &no_encryption()).await;
    let (kind, login) = message(&mut client).await.unwrap();
    assert_eq!(kind, LOGIN7);
    let mut seen = Seen {
        account: None,
        answers: 0,
        last_token: false,
        login,
    };
    match reply {
        Reply::Refuse => {
            respond(&mut client, &refused("Login failed.")).await;
            return seen;
        }
        Reply::Garbage => {
            respond(&mut client, &sspi(b"not a token")).await;
            assert!(message(&mut client).await.is_none());
            return seen;
        }
        Reply::Check | Reply::RefuseLate => {}
    }
    let mut acceptor = Acceptor::new();
    let mut token = part(&seen.login, 78, 1).to_vec();
    loop {
        match acceptor.answer(token) {
            Answer::Continue(answer) => respond(&mut client, &sspi(&answer)).await,
            Answer::Accepted { account, last } => {
                seen.account = Some(account);
                // 실제 서버처럼 마지막 토큰과 로그인의 결과를 따로 보낸다.
                seen.last_token = !last.is_empty();
                if seen.last_token {
                    respond(&mut client, &sspi(&last)).await;
                }
                let end = match reply {
                    Reply::RefuseLate => refused("Login failed."),
                    _ => accepted(),
                };
                respond(&mut client, &end).await;
                return seen;
            }
            Answer::Refused => {
                respond(&mut client, &refused("Login failed.")).await;
                return seen;
            }
        }
        let (kind, next) = message(&mut client).await.unwrap();
        assert_eq!(kind, SSPI);
        seen.answers += 1;
        token = next;
    }
}

async fn log_in_to(reply: Reply) -> (Result<Transport, ConnectError>, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = NetworkTarget {
        host: "localhost".into(),
        port: listener.local_addr().unwrap().port(),
        login: LoginMethod::WindowsAccount,
        user: "쓰지 않는 이름".into(),
        password: Password::new("쓰지 않는 비밀번호"),
        database: "shop".into(),
        tls: TlsMode::Disable,
        route: Route::Direct,
        client_cert: None,
    };
    let server = tokio::spawn(serve(listener, reply));
    let result = establish(&target, "DA-DB").await;
    let result = result.map(|established| established.transport);
    (result, server.await.unwrap())
}

/// 앱을 켠 계정으로 로그인된다. 사용자와 비밀번호 칸의 글은 보내지 않는다.
#[tokio::test]
async fn current_account_logs_in() {
    let (result, seen) = log_in_to(Reply::Check).await;

    assert_eq!(result.unwrap(), Transport::Plain);
    assert_eq!(
        seen.account.unwrap().to_lowercase(),
        this_account().to_lowercase()
    );
    assert_ne!(seen.answers, 0);
    assert!(
        seen.last_token,
        "마지막 토큰 뒤에 결과가 오는 길을 지나야 한다"
    );
    assert_eq!(part(&seen.login, 40, 2), b"");
    assert_eq!(part(&seen.login, 44, 2), b"");
}

/// 서버가 계정을 받지 않으면 서버의 글이 보인다. 토큰을 다 주고받은 뒤에 거절해도 같다.
#[tokio::test]
async fn refusal_shows_the_server_message() {
    for reply in [Reply::Refuse, Reply::RefuseLate] {
        let (result, _) = log_in_to(reply).await;

        match result {
            Err(ConnectError::Rejected(error)) => {
                assert!(error.to_string().contains("Login failed."), "{error}");
            }
            other => panic!("서버가 거절해야 한다: {other:?}"),
        }
    }
}

/// 서버의 토큰이 맞지 않으면 로그인 실패이고, 토큰은 에러에 나오지 않는다.
#[tokio::test]
async fn bad_server_token_fails_the_login() {
    let (result, _) = log_in_to(Reply::Garbage).await;

    match result {
        Err(ConnectError::Auth(AuthFailure::Other(error))) => {
            assert!(!error.to_string().contains("not a token"), "{error}");
        }
        other => panic!("로그인이 실패해야 한다: {other:?}"),
    }
}
