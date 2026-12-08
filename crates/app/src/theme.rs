//! 테마: OS의 밝게·어둡게를 따르고, 칠한 바탕 위에서 읽히는 글자색을 고른다.
//!
//! 테마는 GPUI Kit 기본 테마 두 벌만 쓴다. 여기서는 어느 쪽을 쓸지와 테마 값 가운데 어느 색을 쓸지만 정한다.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{Hsla, WindowAppearance};

/// 보통 크기 글자의 최소 대비(WCAG 2 AA).
pub const MIN_TEXT_CONTRAST: f32 = 4.5;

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

/// 두 색의 대비(WCAG 2, 1~21). 알파는 보지 않는다.
pub fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (relative_luminance(a), relative_luminance(b));
    let (lighter, darker) = if a >= b { (a, b) } else { (b, a) };
    (lighter + 0.05) / (darker + 0.05)
}

/// WCAG 2의 상대 휘도. sRGB 값을 선형으로 바꿔 더한다.
fn relative_luminance(color: Hsla) -> f32 {
    let rgb = color.to_rgb();
    let linear = |channel: f32| {
        if channel <= 0.040_45 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
}

/// `fill` 바탕 위에 쓸 글자색. `preferred`의 대비가 [`MIN_TEXT_CONTRAST`] 이상이면 그것을 쓰고, 아니면
/// `preferred`와 `fallbacks` 가운데 대비가 가장 큰 색을 쓴다(같으면 앞의 것).
pub fn readable_text(fill: Hsla, preferred: Hsla, fallbacks: &[Hsla]) -> Hsla {
    if contrast_ratio(fill, preferred) >= MIN_TEXT_CONTRAST {
        return preferred;
    }
    fallbacks
        .iter()
        .copied()
        .fold(preferred, |best, candidate| {
            if contrast_ratio(fill, candidate) > contrast_ratio(fill, best) {
                candidate
            } else {
                best
            }
        })
}

/// `danger`로 칠한 바탕(운영 표시) 위의 글자색. 테마가 준 `danger_foreground`가 읽기 어려우면(기본 어두운
/// 테마는 red-400 위 red-600이라 약 1.75:1이다) 테마의 바탕색과 글자색 가운데 대비가 큰 쪽을 쓴다.
pub fn danger_text(theme: &Theme) -> Hsla {
    readable_text(
        theme.danger,
        theme.danger_foreground,
        &[theme.background, theme.foreground],
    )
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
    use gpui_kit::{Hsla, TestAppContext, WindowAppearance, black, hsla, rgb, white};

    use super::{
        MIN_TEXT_CONTRAST, contrast_ratio, danger_text, parse_probe_theme, readable_text,
        theme_mode,
    };

    fn hex(value: u32) -> Hsla {
        rgb(value).into()
    }

    #[test]
    fn contrast_ratio_matches_wcag() {
        assert!((contrast_ratio(white(), black()) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(black(), white()) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(hex(0xf8_71_71), hex(0xf8_71_71)) - 1.0).abs() < 0.001);
        // 알파는 보지 않는다(칠한 바탕 위의 글자는 불투명하게 그린다).
        let faded_black = hsla(0.0, 0.0, 0.0, 0.5);
        assert!((contrast_ratio(white(), faded_black) - 21.0).abs() < 0.01);
        // 기본 어두운 테마의 danger(red-400) 위 danger_foreground(red-600).
        let red_on_red = contrast_ratio(hex(0xf8_71_71), hex(0xdc_26_26));
        assert!((1.7..1.8).contains(&red_on_red), "{red_on_red}");
    }

    #[test]
    fn readable_text_keeps_preferred_when_enough() {
        assert_eq!(readable_text(white(), black(), &[white()]), black());
    }

    #[test]
    fn readable_text_falls_back_to_best_contrast() {
        let (fill, preferred) = (hex(0xf8_71_71), hex(0xdc_26_26));
        let (dark, light) = (hex(0x0a_0a_0a), hex(0xfa_fa_fa));

        assert_eq!(readable_text(fill, preferred, &[light, dark]), dark);
        assert_eq!(readable_text(fill, preferred, &[dark, light]), dark);
        // 후보가 모두 더 나쁘면 선호한 색을 그대로 쓴다.
        assert_eq!(readable_text(fill, preferred, &[fill]), preferred);
    }

    #[gpui_kit::test]
    fn danger_text_is_readable_in_both_themes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let ratio = cx.update(|cx| {
                Theme::change(mode, None, cx);
                let theme = cx.theme();
                contrast_ratio(theme.danger, danger_text(theme))
            });
            assert!(ratio >= MIN_TEXT_CONTRAST, "{mode:?}: {ratio}");
        }
    }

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
