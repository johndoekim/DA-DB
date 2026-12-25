//! 앱을 켤 때 화면 글의 언어 정하기(#152). 언어 값과 글을 고르는 매크로는 `dadb_core`에 있다.

use dadb_config::LanguageSetting;
use dadb_core::{Language, language};
use gpui_kit::{Pixels, px};

/// 화면 확인용 언어 고정(`ko`, `en`). 확인 스크립트가 사용자의 설정과 OS 언어에 휘둘리지 않게 넘긴다. 앱은 `main.rs`에서만
/// 읽는다.
pub const PROBE_LANGUAGE_ENV: &str = "DADB_PROBE_LANGUAGE";

/// [`PROBE_LANGUAGE_ENV`]의 값을 읽는다. `ko`·`en`이 아니면 고정하지 않는다.
pub fn parse_probe_language(text: Option<&str>) -> Option<Language> {
    match text {
        Some("ko") => Some(Language::Korean),
        Some("en") => Some(Language::English),
        _ => None,
    }
}

/// 쓸 언어. 고정한 언어, 설정에서 고른 언어, OS의 표시 언어 순서로 본다. OS의 언어는 필요할 때만 묻는다.
pub fn startup_language(
    fixed: Option<Language>,
    setting: LanguageSetting,
    system: impl FnOnce() -> Option<String>,
) -> Language {
    fixed.unwrap_or_else(|| match setting {
        LanguageSetting::Korean => Language::Korean,
        LanguageSetting::English => Language::English,
        LanguageSetting::System => Language::from_tag(&system().unwrap_or_default()),
    })
}

/// 글이 한 줄에 들어가야 하는 칸의 너비(px). 같은 글도 영어가 길어 언어마다 둔다.
pub fn width_by_language(korean: f32, english: f32) -> Pixels {
    px(match language() {
        Language::Korean => korean,
        Language::English => english,
    })
}

#[cfg(test)]
mod tests {
    use dadb_config::LanguageSetting;
    use dadb_core::Language;

    use super::{parse_probe_language, startup_language};

    #[test]
    fn fixed_then_setting_then_system() {
        let pick = |fixed, setting, system: Option<&str>| {
            startup_language(fixed, setting, || system.map(ToOwned::to_owned))
        };
        let (korean, english) = (Language::Korean, Language::English);

        assert_eq!(pick(None, LanguageSetting::System, Some("ko-KR")), korean);
        assert_eq!(pick(None, LanguageSetting::System, Some("ja-JP")), english);
        assert_eq!(pick(None, LanguageSetting::System, None), english);
        assert_eq!(pick(None, LanguageSetting::Korean, Some("en-US")), korean);
        assert_eq!(pick(None, LanguageSetting::English, Some("ko-KR")), english);
        assert_eq!(
            pick(Some(korean), LanguageSetting::English, Some("en-US")),
            korean
        );
    }

    #[test]
    fn unknown_probe_value_is_ignored() {
        assert_eq!(parse_probe_language(Some("ko")), Some(Language::Korean));
        assert_eq!(parse_probe_language(Some("en")), Some(Language::English));
        for text in [None, Some(""), Some("fr")] {
            assert_eq!(parse_probe_language(text), None, "{text:?}");
        }
    }
}
