//! 테마: OS의 밝게·어둡게를 따른다.
//!
//! 테마는 GPUI Kit 기본 테마 두 벌만 쓴다. 여기서는 어느 쪽을 쓸지만 정한다.

use gpui_kit::WindowAppearance;
use gpui_kit::component::ThemeMode;

/// 화면 확인용 테마 고정(`light`, `dark`). 자식 세션은 같은 사용자의 OS 설정을 함께 써서 OS 설정을 바꾸지
/// 않고 다른 테마를 띄우려고 둔다. 앱은 `main.rs`에서만 읽는다.
pub const PROBE_THEME_ENV: &str = "DADB_PROBE_THEME";

/// [`PROBE_THEME_ENV`]의 값을 읽는다. `light`·`dark`가 아니면 고정하지 않는다(OS를 따른다).
pub fn parse_probe_theme(text: Option<&str>) -> Option<ThemeMode> {
    match text {
        Some("light") => Some(ThemeMode::Light),
        Some("dark") => Some(ThemeMode::Dark),
        _ => None,
    }
}

/// 쓸 테마. 고정한 테마가 있으면 그것, 없으면 창의 모양(OS 설정)을 따른다.
pub fn theme_mode(fixed: Option<ThemeMode>, appearance: WindowAppearance) -> ThemeMode {
    fixed.unwrap_or_else(|| appearance.into())
}

#[cfg(test)]
mod tests {
    use gpui_kit::WindowAppearance;
    use gpui_kit::component::ThemeMode;

    use super::{parse_probe_theme, theme_mode};

    #[test]
    fn parse_probe_theme_reads_light_and_dark() {
        assert_eq!(parse_probe_theme(Some("light")), Some(ThemeMode::Light));
        assert_eq!(parse_probe_theme(Some("dark")), Some(ThemeMode::Dark));
        for other in ["", "Dark", "blue", " dark"] {
            assert_eq!(parse_probe_theme(Some(other)), None, "{other:?}");
        }
        assert_eq!(parse_probe_theme(None), None);
    }

    #[test]
    fn fixed_theme_wins_over_appearance() {
        assert_eq!(
            theme_mode(Some(ThemeMode::Light), WindowAppearance::Dark),
            ThemeMode::Light
        );
        assert_eq!(
            theme_mode(Some(ThemeMode::Dark), WindowAppearance::Light),
            ThemeMode::Dark
        );
    }

    #[test]
    fn appearance_decides_without_fixed() {
        for (appearance, mode) in [
            (WindowAppearance::Dark, ThemeMode::Dark),
            (WindowAppearance::VibrantDark, ThemeMode::Dark),
            (WindowAppearance::Light, ThemeMode::Light),
            (WindowAppearance::VibrantLight, ThemeMode::Light),
        ] {
            assert_eq!(theme_mode(None, appearance), mode, "{appearance:?}");
        }
    }
}
