//! 명명된 인스턴스(`서버\이름`)의 포트를 SQL Server Browser에 묻는다(#181).
//!
//! 인스턴스는 대개 켤 때마다 다른 TCP 포트를 받는다. 서버의 UDP 1434에 이름을 보내면 지금 포트를 알려 준다. 답은 암호화되지 않고 누가
//! 보냈는지도 알 수 없으므로 포트만 읽는다. 서버가 맞는지는 연결한 뒤 TLS 인증서로 본다.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use dadb_core::{ConnectError, tr_format};
use tokio::net::{UdpSocket, lookup_host};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::error::unreachable;

/// SQL Server Browser의 UDP 포트.
pub(crate) const BROWSER_PORT: u16 = 1434;

/// 인스턴스 하나를 묻는 메시지(`CLNT_UCAST_INST`)와 그 답(`SVR_RESP`)의 첫 바이트.
const ASK_INSTANCE: u8 = 0x04;
const RESPONSE: u8 = 0x05;
/// UDP는 잃을 수 있어 여러 번 묻는다. 모두 더해도 연결 제한(10초)보다 짧아야 무엇이 막혔는지 알릴 수 있다.
const TRIES: usize = 3;
const WAIT: Duration = Duration::from_secs(1);
/// 답의 크기. 인스턴스 하나의 답은 1 KB를 넘지 않는다.
const MAX_RESPONSE: usize = 2048;

/// Browser가 알려 준 것.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Port(u16),
    /// 인스턴스는 있지만 TCP를 받지 않는다(공유 메모리나 명명된 파이프만 켰다).
    NoTcp,
}

/// `host`에 있는 인스턴스의 TCP 포트.
///
/// # Errors
///
/// 이름을 찾지 못하거나, 답이 없거나, 인스턴스가 TCP를 받지 않으면 [`ConnectError::Unreachable`].
pub(crate) async fn port_of(
    host: &str,
    instance: &str,
    browser_port: u16,
) -> Result<u16, ConnectError> {
    let addresses = lookup_host((host, browser_port))
        .await
        .map_err(unreachable)?;
    // `localhost`처럼 IPv6와 IPv4 주소가 다 있으면 Browser가 한쪽만 받을 수 있어 함께 묻는다.
    let mut asking = JoinSet::new();
    for address in addresses {
        let instance = instance.to_owned();
        asking.spawn(async move { ask(address, &instance).await });
    }
    while let Some(answer) = asking.join_next().await {
        match answer {
            Ok(Ok(Some(Found::Port(port)))) => return Ok(port),
            Ok(Ok(Some(Found::NoTcp))) => return Err(unreachable(no_tcp(instance))),
            Ok(Ok(None) | Err(_)) | Err(_) => {}
        }
    }
    Err(unreachable(no_answer(host, instance)))
}

/// 주소 하나에 묻는다. 끝내 답이 없으면 `None`.
async fn ask(address: SocketAddr, instance: &str) -> io::Result<Option<Found>> {
    let any: IpAddr = if address.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    };
    let socket = UdpSocket::bind((any, 0)).await?;
    // 묻지 않은 주소에서 온 것은 OS가 버린다.
    socket.connect(address).await?;
    let mut question = vec![ASK_INSTANCE];
    question.extend_from_slice(instance.as_bytes());
    question.push(0);
    let mut answer = [0; MAX_RESPONSE];
    for _ in 0..TRIES {
        socket.send(&question).await?;
        let Ok(read) = timeout(WAIT, socket.recv(&mut answer)).await else {
            continue;
        };
        if let Some(found) = parse(&answer[..read?], instance) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// 답에서 포트를 읽는다. 답은 `이름;값;`이 이어지고 인스턴스가 `;;`로 끝난다. 다른 인스턴스의 답이나 알 수 없는 답이면 `None`.
fn parse(answer: &[u8], instance: &str) -> Option<Found> {
    let (&[RESPONSE, low, high], text) = answer.split_first_chunk()? else {
        return None;
    };
    let text = text.get(..usize::from(u16::from_le_bytes([low, high])))?;
    let text = String::from_utf8_lossy(text);
    text.split(";;").find_map(|one| {
        let mut parts = one.split(';');
        let mut named = false;
        let mut found = Found::NoTcp;
        while let (Some(name), Some(value)) = (parts.next(), parts.next()) {
            match name {
                "InstanceName" => named = value.eq_ignore_ascii_case(instance),
                "tcp" => found = value.parse().map_or(Found::NoTcp, Found::Port),
                _ => {}
            }
        }
        named.then_some(found)
    })
}

fn no_answer(host: &str, instance: &str) -> String {
    tr_format!(
        "인스턴스 '{instance}'의 포트를 알 수 없습니다. 인스턴스 이름이 맞는지, {host}의 SQL Server Browser 서비스가 \
         켜져 있고 UDP 1434가 열려 있는지 확인하세요. 포트를 안다면 인스턴스 이름을 빼고 포트를 입력하세요",
        "Could not find the port of instance '{instance}'. Check the instance name, and check \
         that the SQL Server Browser service on {host} is running and UDP 1434 is open. If you \
         know the port, remove the instance name and enter the port"
    )
}

fn no_tcp(instance: &str) -> String {
    tr_format!(
        "인스턴스 '{instance}'가 TCP 연결을 받지 않습니다. SQL Server 구성 관리자에서 TCP/IP를 켜세요",
        "Instance '{instance}' does not accept TCP connections. Turn on TCP/IP in SQL Server \
         Configuration Manager"
    )
}

#[cfg(test)]
mod tests {
    use dadb_core::ConnectError;
    use tokio::net::UdpSocket;

    use super::{Found, parse, port_of};

    fn response(text: &str) -> Vec<u8> {
        let len = u16::try_from(text.len()).unwrap().to_le_bytes();
        let mut out = vec![5, len[0], len[1]];
        out.extend_from_slice(text.as_bytes());
        out
    }

    const SALES: &str = "ServerName;SRV;InstanceName;SALES;IsClustered;No;\
                         Version;16.0.1000.6;tcp;57137;np;\\\\SRV\\pipe\\MSSQL$SALES\\sql\\query;;";
    const LOCAL_ONLY: &str =
        "ServerName;SRV;InstanceName;LOCAL;IsClustered;No;Version;16.0.1000.6;;";

    #[test]
    fn answers_give_the_port_of_the_asked_instance() {
        let both = format!("{LOCAL_ONLY}{SALES}");
        for (text, instance, expected) in [
            (SALES, "SALES", Some(Found::Port(57_137))),
            (SALES, "sales", Some(Found::Port(57_137))),
            (SALES, "OTHER", None),
            (LOCAL_ONLY, "LOCAL", Some(Found::NoTcp)),
            (&both, "SALES", Some(Found::Port(57_137))),
            (&both, "LOCAL", Some(Found::NoTcp)),
            (
                "ServerName;SRV;InstanceName;SALES;tcp;x;;",
                "SALES",
                Some(Found::NoTcp),
            ),
            ("ServerName;SRV;InstanceName", "SALES", None),
            ("", "SALES", None),
        ] {
            assert_eq!(
                parse(&response(text), instance),
                expected,
                "{text} {instance}"
            );
        }
    }

    #[test]
    fn broken_answers_are_ignored() {
        let mut cut = response(SALES);
        cut.truncate(40);
        let mut other_kind = response(SALES);
        other_kind[0] = 4;
        for bytes in [&cut[..], &other_kind, &[5], &[]] {
            assert_eq!(parse(bytes, "SALES"), None);
        }
    }

    /// 받은 물음에 `answers`를 차례로 답하는 Browser. 빈 답은 보내지 않는다.
    async fn browser(answers: Vec<Vec<u8>>) -> (u16, tokio::task::JoinHandle<Vec<Vec<u8>>>) {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let asked = tokio::spawn(async move {
            let mut asked = Vec::new();
            for answer in answers {
                let mut question = [0; 64];
                let (len, from) = socket.recv_from(&mut question).await.unwrap();
                asked.push(question[..len].to_vec());
                if !answer.is_empty() {
                    socket.send_to(&answer, from).await.unwrap();
                }
            }
            asked
        });
        (port, asked)
    }

    /// 첫 물음을 잃어도 다시 묻는다.
    #[tokio::test]
    async fn a_lost_question_is_asked_again() {
        let (port, asked) = browser(vec![Vec::new(), response(SALES)]).await;

        assert_eq!(port_of("127.0.0.1", "SALES", port).await.unwrap(), 57_137);

        let question = b"\x04SALES\x00".to_vec();
        assert_eq!(asked.await.unwrap(), [question.clone(), question]);
    }

    async fn reason(instance: &str, port: u16) -> String {
        match port_of("127.0.0.1", instance, port).await {
            Err(ConnectError::Unreachable(source)) => source.to_string(),
            other => panic!("닿지 못해야 한다: {other:?}"),
        }
    }

    /// 답이 없거나 TCP를 받지 않으면 무엇을 할지 알린다.
    #[tokio::test]
    async fn failures_tell_what_to_check() {
        let (port, _asked) = browser(vec![Vec::new(); 3]).await;
        let silent = reason("SALES", port).await;
        assert!(silent.contains("SQL Server Browser"), "{silent}");
        assert!(silent.contains("'SALES'"), "{silent}");

        let (port, _asked) = browser(vec![response(LOCAL_ONLY)]).await;
        let no_tcp = reason("LOCAL", port).await;
        assert!(no_tcp.contains("TCP/IP"), "{no_tcp}");
    }
}
