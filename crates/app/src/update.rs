//! 새 버전 확인(#116). 배포 위치의 릴리스 목록을 읽어 지금보다 높은 버전이 있는지 본다. 내려받거나 설치하지 않는다.
//!
//! 배포 위치([`Source`])는 빌드할 때 `DADB_REPOSITORY`(`주인/이름`)로 넣는다. 없으면 확인하지 않고 화면에도 보이지 않는다.
//! 보내는 것은 앱 이름과 버전(User-Agent)뿐이다. 여는 주소는 빌드할 때 넣은 값으로만 만들고, 응답에 든 주소는 쓰지 않는다.

mod http;
mod version;

use std::sync::Arc;

use anyhow::Context as _;
use dadb_core::tr;
use gpui_kit::{App, Global};
use serde::Deserialize;

use crate::build_info;

pub use version::Version;

/// 릴리스 목록을 읽을 서버. 시험할 때만 바꿔 빌드한다(`DADB_UPDATE_API`, 예: 로컬 서버).
const API: &str = match option_env!("DADB_UPDATE_API") {
    Some(api) => api,
    None => "https://api.github.com",
};

/// 한 번에 읽을 릴리스 수. 최근 것부터 오고, 한 번에 받을 수 있는 가장 많은 수다. 적게 읽으면 시험판이 이어진 뒤에 정식 판이
/// 목록에서 밀려난다.
const RELEASES: u32 = 100;

/// 배포 위치.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    repository: &'static str,
}

impl Source {
    /// 이 빌드에 넣은 배포 위치. 없으면 새 버전을 확인하지 않는다.
    pub fn configured() -> Option<Self> {
        option_env!("DADB_REPOSITORY")
            .filter(|repository| !repository.is_empty())
            .map(|repository| Self { repository })
    }

    /// 시험이 쓰는 배포 위치.
    #[cfg(test)]
    pub const fn for_test(repository: &'static str) -> Self {
        Self { repository }
    }

    /// 내려받는 곳.
    pub fn download_url(self) -> String {
        format!("https://github.com/{}/releases", self.repository)
    }

    /// 문제를 알리는 곳.
    pub fn feedback_url(self) -> String {
        format!("https://github.com/{}/issues", self.repository)
    }

    /// 지금 버전보다 새 버전을 찾는다. 네트워크를 기다리므로 UI 스레드에서 부르지 않는다.
    pub fn find_newer(self) -> anyhow::Result<Option<Version>> {
        let current = current_version()?;
        let url = format!(
            "{API}/repos/{}/releases?per_page={RELEASES}",
            self.repository
        );
        let body = http::get(&url, &format!("DA-DB/{}", build_info::VERSION))?;
        newest(&body, &current)
    }
}

/// 이 앱의 버전.
fn current_version() -> anyhow::Result<Version> {
    Version::parse(build_info::VERSION).context(tr!(
        "앱 버전을 읽을 수 없습니다",
        "Could not read the app version"
    ))
}

/// 릴리스 하나에서 쓰는 칸. 초안은 목록에 나오지 않는다.
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    prerelease: bool,
}

/// 릴리스 목록(JSON)에서 `current`보다 높은 버전 가운데 가장 높은 것. 정식 판을 쓰는 사람에게는 정식 판만 고른다.
/// 버전이 아닌 태그는 건너뛴다.
fn newest(body: &[u8], current: &Version) -> anyhow::Result<Option<Version>> {
    let releases: Vec<Release> = serde_json::from_slice(body).context(tr!(
        "릴리스 목록을 읽을 수 없습니다",
        "Could not read the release list"
    ))?;
    Ok(releases
        .iter()
        .filter(|release| current.is_prerelease() || !release.prerelease)
        .filter_map(|release| Version::parse(release.tag_name.strip_prefix('v')?))
        .filter(|version| current.is_prerelease() || !version.is_prerelease())
        .filter(|version| version > current)
        .max())
}

/// 이번 실행에서 찾은 새 버전. 설정 창의 `정보`가 읽는다.
#[derive(Debug, Clone)]
pub struct NewVersion(pub Arc<Version>);

impl Global for NewVersion {}

impl NewVersion {
    /// 찾은 새 버전. 없거나 아직 확인하지 않았으면 없다.
    pub fn get(cx: &App) -> Option<Arc<Version>> {
        cx.try_global::<Self>().map(|found| Arc::clone(&found.0))
    }
}

#[cfg(test)]
mod tests {
    use super::{Source, Version, current_version, newest};

    fn pick(current: &str, releases: &[(&str, bool)]) -> Option<String> {
        let body: Vec<String> = releases
            .iter()
            .map(|(tag, prerelease)| {
                format!(
                    r#"{{"tag_name":"{tag}","prerelease":{prerelease},"name":"글","assets":[]}}"#
                )
            })
            .collect();
        let body = format!("[{}]", body.join(","));
        newest(body.as_bytes(), &Version::parse(current).unwrap())
            .unwrap()
            .map(|version| version.to_string())
    }

    #[test]
    fn beta_user_hears_of_newer_beta_and_final() {
        let releases = [
            ("v0.1.0-beta.2", true),
            ("v0.1.0-beta.10", true),
            ("v0.1.0-beta.1", true),
        ];
        assert_eq!(
            pick("0.1.0-beta.1", &releases).as_deref(),
            Some("0.1.0-beta.10")
        );
        assert_eq!(pick("0.1.0-beta.10", &releases), None);
        assert_eq!(
            pick("0.1.0-beta.10", &[("v0.1.0", false)]).as_deref(),
            Some("0.1.0")
        );
    }

    /// 정식 판을 쓰는 사람에게 시험판을 알리지 않는다. 태그와 표시 가운데 하나만 시험판이어도 그렇다.
    #[test]
    fn final_user_hears_only_of_final() {
        let releases = [
            ("v0.3.0-beta.1", true),
            ("v0.3.0-beta.2", false),
            ("v0.3.0", true),
            ("v0.2.0", false),
        ];
        assert_eq!(pick("0.1.0", &releases).as_deref(), Some("0.2.0"));
        assert_eq!(pick("0.2.0", &releases), None);
    }

    #[test]
    fn other_tags_are_skipped() {
        let releases = [
            ("nightly", false),
            ("0.9.0", false),
            ("v1", false),
            ("v0.2.0", false),
        ];
        assert_eq!(pick("0.1.0", &releases).as_deref(), Some("0.2.0"));
        assert_eq!(pick("0.1.0", &[]), None);
    }

    /// 목록이 아닌 응답(사용 한도 안내, 로그인 화면)은 에러다. 새 버전이 없다고 보지 않는다.
    #[test]
    fn unexpected_body_is_an_error() {
        let current = current_version().unwrap();
        for body in [r#"{"message":"rate limit"}"#, "<html></html>", ""] {
            assert!(newest(body.as_bytes(), &current).is_err(), "{body}");
        }
    }

    #[test]
    fn links_stay_in_the_configured_repository() {
        let source = Source::for_test("owner/app");
        assert_eq!(
            source.download_url(),
            "https://github.com/owner/app/releases"
        );
        assert_eq!(source.feedback_url(), "https://github.com/owner/app/issues");
    }
}
