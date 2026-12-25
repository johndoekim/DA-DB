//! 로그, 크래시 기록, 설정 창의 `정보`에 넣을 OS 버전.

use std::fmt;

use dadb_core::tr_format;

/// OS 이름과 버전.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OsVersion {
    name: &'static str,
    /// 주 버전, 부 버전, 빌드(Linux는 커널의 셋째 숫자). 알 수 없으면 없다.
    version: Option<[u32; 3]>,
}

impl OsVersion {
    /// 지금 도는 OS.
    pub fn current() -> Self {
        Self {
            name: std::env::consts::OS,
            version: version(),
        }
    }

    /// 화면에 보일 이름. Windows 11도 버전이 10.0이라 그대로 보이면 헷갈린다. Windows가 쓰는 말(OS 빌드)로 보인다.
    pub fn label(self) -> String {
        match (self.name, self.version) {
            ("windows", Some([_, _, build])) => {
                tr_format!("Windows 빌드 {build}", "Windows build {build}")
            }
            _ => self.to_string(),
        }
    }
}

impl fmt::Display for OsVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)?;
        match self.version {
            Some([major, minor, build]) => write!(f, "-{major}.{minor}.{build}"),
            None => f.write_str("-unknown"),
        }
    }
}

/// `GetVersionEx`는 호환 정보(manifest)가 없는 앱에 옛 버전을 알려 `RtlGetVersion`을 쓴다. GPUI도 이 함수를 쓴다.
#[cfg(windows)]
fn version() -> Option<[u32; 3]> {
    use windows::Wdk::System::SystemServices::RtlGetVersion;
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: u32::try_from(size_of::<OSVERSIONINFOW>()).ok()?,
        ..OSVERSIONINFOW::default()
    };
    // SAFETY: `info`는 이 호출 동안 살아 있는 구조체이고, 크기 칸을 함수가 요구하는 대로 채웠다.
    let status = unsafe { RtlGetVersion(&raw mut info) };
    status
        .is_ok()
        .then_some([info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber])
}

#[cfg(target_os = "linux")]
fn version() -> Option<[u32; 3]> {
    parse_kernel(&std::fs::read_to_string("/proc/sys/kernel/osrelease").ok()?)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn version() -> Option<[u32; 3]> {
    None
}

/// 커널 버전 글(`6.6.87.2-microsoft-standard-WSL2`)의 앞 세 숫자.
#[cfg(any(target_os = "linux", test))]
fn parse_kernel(release: &str) -> Option<[u32; 3]> {
    let mut numbers = release
        .split(|c: char| !c.is_ascii_digit())
        .map(|part| part.parse::<u32>().ok());
    Some([numbers.next()??, numbers.next()??, numbers.next()??])
}

#[cfg(test)]
mod tests {
    use super::{OsVersion, parse_kernel};

    #[test]
    fn kernel_version_takes_three_numbers() {
        assert_eq!(
            parse_kernel("6.6.87.2-microsoft-standard-WSL2\n"),
            Some([6, 6, 87])
        );
        assert_eq!(parse_kernel("5.15"), None);
        assert_eq!(parse_kernel(""), None);
    }

    #[test]
    fn label_shows_windows_build() {
        let os = |name, version| OsVersion { name, version }.label();
        assert_eq!(os("windows", Some([10, 0, 26300])), "Windows 빌드 26300");
        assert_eq!(os("windows", None), "windows-unknown");
        assert_eq!(os("linux", Some([6, 6, 87])), "linux-6.6.87");
    }

    #[test]
    fn current_version_is_known_on_supported_systems() {
        let text = OsVersion::current().to_string();
        if cfg!(any(windows, target_os = "linux")) {
            assert!(!text.ends_with("unknown"), "{text}");
        }
    }
}
