//! 네트워크 주소(`inet`, `cidr`).

use std::fmt::{self, Write as _};
use std::net::{IpAddr, Ipv6Addr};

/// `inet`(호스트 주소, 접두사는 서브넷 표시)인지 `cidr`(네트워크 주소)인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InetKind {
    /// 호스트 주소. 접두사가 주소 길이(32·128)면 `/n`을 쓰지 않는다.
    Inet,
    /// 네트워크 주소. 늘 `/n`을 쓴다.
    Cidr,
}

/// IPv4·IPv6 주소와 접두사 길이.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inet {
    addr: IpAddr,
    prefix: u8,
    kind: InetKind,
}

impl Inet {
    /// 주소, 접두사 길이, 종류로 만든다. 접두사가 주소 길이(IPv4 32, IPv6 128)보다 길면 `None`.
    #[must_use]
    pub const fn new(addr: IpAddr, prefix: u8, kind: InetKind) -> Option<Self> {
        if prefix > max_prefix(addr) {
            return None;
        }
        Some(Self { addr, prefix, kind })
    }

    /// 주소.
    #[must_use]
    pub const fn addr(self) -> IpAddr {
        self.addr
    }

    /// 접두사 길이.
    #[must_use]
    pub const fn prefix(self) -> u8 {
        self.prefix
    }

    /// 종류.
    #[must_use]
    pub const fn kind(self) -> InetKind {
        self.kind
    }
}

const fn max_prefix(addr: IpAddr) -> u8 {
    match addr {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

/// PostgreSQL 출력과 같게 쓴다. IPv6 주소는 PostgreSQL 함수 `inet_net_ntop_ipv6`(BIND에서 온 코드)의 규칙을 따른다.
/// Rust의 `Ipv6Addr` 표시는 IPv4 호환 주소(`::1.2.3.4`)를 다르게 써서 쓰지 않는다.
impl fmt::Display for Inet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.addr {
            IpAddr::V4(v4) => write!(f, "{v4}")?,
            IpAddr::V6(v6) => write_ipv6(f, v6)?,
        }
        if self.kind == InetKind::Cidr || self.prefix != max_prefix(self.addr) {
            write!(f, "/{}", self.prefix)?;
        }
        Ok(())
    }
}

/// 가장 긴 0 단어 구간(시작, 길이). 길이가 같으면 앞의 것이고, 2개 미만이면 `None`이다.
fn longest_zero_run(words: &[u16; 8]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    let mut run: Option<(usize, usize)> = None;
    for (ix, &word) in words.iter().enumerate() {
        run = if word == 0 {
            Some(run.map_or((ix, 1), |(base, len)| (base, len + 1)))
        } else {
            None
        };
        if let Some((_, len)) = run
            && best.is_none_or(|(_, best_len)| len > best_len)
        {
            best = run;
        }
    }
    best.filter(|&(_, len)| len >= 2)
}

fn write_ipv6(f: &mut fmt::Formatter<'_>, addr: Ipv6Addr) -> fmt::Result {
    let words = addr.segments();
    let best = longest_zero_run(&words);
    for (ix, &word) in words.iter().enumerate() {
        if let Some((base, len)) = best
            && (base..base + len).contains(&ix)
        {
            if ix == base {
                f.write_char(':')?;
            }
            continue;
        }
        if ix != 0 {
            f.write_char(':')?;
        }
        // 앞 6단어가 0이거나 앞 5단어가 0이고 6번째가 ffff면 IPv4를 담은 주소라 점 표기로 쓴다.
        if ix == 6
            && let Some((0, len)) = best
            && (len == 6 || (len == 5 && words[5] == 0xffff))
        {
            let [.., first, second, third, fourth] = addr.octets();
            return write!(f, "{first}.{second}.{third}.{fourth}");
        }
        write!(f, "{word:x}")?;
    }
    if best.is_some_and(|(base, len)| base + len == words.len()) {
        f.write_char(':')?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::{Inet, InetKind};

    fn v4(text: &str, prefix: u8, kind: InetKind) -> String {
        let addr: Ipv4Addr = text.parse().unwrap();
        Inet::new(IpAddr::V4(addr), prefix, kind)
            .unwrap()
            .to_string()
    }

    fn v6(text: &str, prefix: u8, kind: InetKind) -> String {
        let addr: Ipv6Addr = text.parse().unwrap();
        Inet::new(IpAddr::V6(addr), prefix, kind)
            .unwrap()
            .to_string()
    }

    #[test]
    fn inet_displays_like_postgres() {
        assert_eq!(v4("127.0.0.1", 32, InetKind::Inet), "127.0.0.1");
        assert_eq!(v4("192.168.1.5", 24, InetKind::Inet), "192.168.1.5/24");
        assert_eq!(v4("10.0.0.0", 8, InetKind::Cidr), "10.0.0.0/8");
        assert_eq!(v4("10.0.0.1", 32, InetKind::Cidr), "10.0.0.1/32");
        assert_eq!(v6("::1", 128, InetKind::Inet), "::1");
        assert_eq!(v6("::", 128, InetKind::Inet), "::");
        assert_eq!(v6("::ffff:1.2.3.4", 128, InetKind::Inet), "::ffff:1.2.3.4");
        assert_eq!(v6("::1.2.3.4", 128, InetKind::Inet), "::1.2.3.4");
        assert_eq!(
            v6("2001:db8:0:1:1:1:1:1", 128, InetKind::Inet),
            "2001:db8:0:1:1:1:1:1"
        );
        assert_eq!(v6("1:0:0:1:0:0:0:1", 128, InetKind::Inet), "1:0:0:1::1");
        assert_eq!(v6("2001:db8::", 32, InetKind::Cidr), "2001:db8::/32");
        assert_eq!(v6("fe80::", 64, InetKind::Inet), "fe80::/64");
    }

    #[test]
    fn prefix_must_fit_the_address() {
        let v4 = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let v6 = IpAddr::V6(Ipv6Addr::LOCALHOST);

        assert!(Inet::new(v4, 33, InetKind::Inet).is_none());
        assert!(Inet::new(v6, 129, InetKind::Cidr).is_none());
        let inet = Inet::new(v6, 128, InetKind::Cidr).unwrap();
        assert_eq!(
            (inet.addr(), inet.prefix(), inet.kind()),
            (v6, 128, InetKind::Cidr)
        );
    }
}
