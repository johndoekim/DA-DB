//! 버전 번호. [유의적 버전](https://semver.org/lang/ko/)의 순서로 견준다. 빌드 정보(`+` 뒤)는 쓰지 않아 받지 않는다.

use std::cmp::Ordering;
use std::fmt;

/// 버전 번호(`0.1.0`, `0.1.0-beta.2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    numbers: [u64; 3],
    /// `-` 뒤를 점으로 나눈 것. 정식 판은 비어 있다.
    pre: Vec<Part>,
}

/// `-` 뒤의 한 토막. 숫자는 글자보다 앞이고, 숫자끼리는 수로 견준다(칸의 순서가 곧 그 순서다).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Text(String),
}

impl Version {
    /// 버전 글을 읽는다. 버전이 아니면 없다.
    pub fn parse(text: &str) -> Option<Self> {
        let (numbers, pre) = match text.split_once('-') {
            Some((numbers, pre)) => (numbers, Some(pre)),
            None => (text, None),
        };
        let mut parts = numbers.split('.').map(number);
        let numbers = [parts.next()??, parts.next()??, parts.next()??];
        if parts.next().is_some() {
            return None;
        }
        let pre = match pre {
            Some(pre) => pre.split('.').map(part).collect::<Option<_>>()?,
            None => Vec::new(),
        };
        Some(Self { numbers, pre })
    }

    /// 시험판(`-`가 있는 버전)인지.
    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

/// 숫자만 있고 앞에 0을 덧붙이지 않은 수.
fn number(text: &str) -> Option<u64> {
    let digits = text.bytes().all(|byte| byte.is_ascii_digit());
    let padded = text.len() > 1 && text.starts_with('0');
    (digits && !padded).then(|| text.parse().ok()).flatten()
}

fn part(text: &str) -> Option<Part> {
    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        return number(text).map(Part::Number);
    }
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    (!text.is_empty() && text.bytes().all(allowed)).then(|| Part::Text(text.to_owned()))
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        // 같은 번호에서는 정식 판이 시험판보다 높다.
        self.numbers
            .cmp(&other.numbers)
            .then_with(|| other.is_prerelease().cmp(&self.is_prerelease()))
            .then_with(|| self.pre.cmp(&other.pre))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(number) => number.fmt(f),
            Self::Text(text) => f.write_str(text),
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        for (index, part) in self.pre.iter().enumerate() {
            write!(f, "{}{part}", if index == 0 { '-' } else { '.' })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Version;

    /// 유의적 버전 문서 11절의 순서와 우리가 쓸 번호의 순서.
    #[test]
    fn versions_are_ordered() {
        let ordered = [
            "0.1.0-beta.1",
            "0.1.0-beta.2",
            "0.1.0-beta.10",
            "0.1.0",
            "0.1.1",
            "0.2.0-beta.1",
            "0.10.0",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
        ];
        let parsed: Vec<_> = ordered.map(|text| Version::parse(text).unwrap()).to_vec();
        assert!(parsed.is_sorted_by(|a, b| a < b), "{parsed:?}");
        for (text, version) in ordered.iter().zip(&parsed) {
            assert_eq!(version.to_string(), *text);
        }
    }

    #[test]
    fn other_text_is_not_a_version() {
        for text in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "1.02.3",
            "1.2.x",
            "1.2.3-",
            "1.2.3-a..b",
            "1.2.3-01",
            "1.2.3+build",
            "1.2.3-베타",
            "-1.2.3",
            "99999999999999999999.0.0",
        ] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
    }
}
