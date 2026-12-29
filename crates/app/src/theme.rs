//! 테마: OS의 밝게·어둡게를 따르고, 칠한 바탕 위에서 읽히는 글자색을 고른다.
//!
//! 테마는 GPUI Kit 기본 테마 두 벌만 쓴다. 여기서는 어느 쪽을 쓸지와 테마 값 가운데 어느 색을 쓸지만 정한다.

use std::sync::Arc;

use dadb_config::ThemeSetting;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, HighlightStyle, Hsla, WindowAppearance};
use serde::Serialize;
use serde::de::DeserializeOwned;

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

/// 쓸 테마. 확인용으로 고정한 테마, 설정에서 고른 테마(#189), 창의 모양(OS 설정) 순서로 본다.
pub fn theme_mode(
    fixed: Option<ThemeMode>,
    setting: ThemeSetting,
    appearance: WindowAppearance,
) -> ThemeMode {
    let chosen = match setting {
        ThemeSetting::System => None,
        ThemeSetting::Light => Some(ThemeMode::Light),
        ThemeSetting::Dark => Some(ThemeMode::Dark),
    };
    fixed.or(chosen).unwrap_or_else(|| appearance.into())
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

/// 그래프의 선 색: 파랑, 주황, 청록. 테마의 차트 색은 모두 파랑이라 선끼리 가려지지 않는다.
///
/// 셋은 색각이 달라도 서로 가려지게 고른 값이고, 밝은 바탕과 어두운 바탕에 다른 값을 쓴다. 주황과 청록은 밝은 바탕에서 대비가
/// 낮으므로 범례에 이름과 값을 글로 함께 적는다.
pub fn chart_colors(theme: &Theme) -> [Hsla; 3] {
    let colors = if theme.is_dark() {
        [0x0033_8ced, 0x00e7_6624, 0x0000_a888]
    } else {
        [0x0025_7de0, 0x00f4_7230, 0x0000_b894]
    };
    colors.map(|color| gpui_kit::rgb(color).into())
}

/// [`readable_shade`]가 글자색을 옮기는 걸음 수.
const SHADE_STEPS: u8 = 20;

/// `text`를 `toward` 쪽으로 조금씩 옮겨, `fills` 모두에서 대비가 [`MIN_TEXT_CONTRAST`] 이상인 첫 색. 이미 넘으면 `text`
/// 그대로다. 끝까지 옮겨도 모자라면 `toward`다.
pub fn readable_shade(text: Hsla, fills: &[Hsla], toward: Hsla) -> Hsla {
    (0..=SHADE_STEPS)
        .map(|step| text.blend(toward.opacity(f32::from(step) / f32::from(SHADE_STEPS))))
        .find(|shade| {
            fills
                .iter()
                .all(|fill| contrast_ratio(*fill, *shade) >= MIN_TEXT_CONTRAST)
        })
        .unwrap_or(toward)
}

/// 위험 단추의 보통·올림·누름 바탕. 테마의 색은 비쳐 보이므로 대화상자 바탕에 겹친 색이다.
fn danger_button_fills(theme: &Theme) -> [Hsla; 3] {
    [
        theme.button_danger,
        theme.button_danger_hover,
        theme.button_danger_active,
    ]
    .map(|fill| theme.background.blend(fill))
}

/// 위험 단추의 글자를 읽히는 색으로 바꾼다(#124). GPUI Kit은 옅은 빨강 바탕에 빨강 글자를 쓰는데, 밝은 테마에서는 대비가
/// 3에도 못 미친다. 테마를 바꾸면 색을 다시 읽으므로 그때마다 부른다.
pub fn fix_danger_button(cx: &mut App) {
    let theme = Theme::global(cx);
    let text = readable_shade(
        theme.button_danger_foreground,
        &danger_button_fills(theme),
        theme.foreground,
    );
    if text != theme.button_danger_foreground {
        Theme::update(cx, |theme| theme.button_danger_foreground = text);
    }
}

/// 보조 글과 상태 글을 그리는 바탕: 화면, 옆 패널, 고른 행.
fn text_fills(theme: &Theme) -> [Hsla; 3] {
    [theme.background, theme.sidebar, theme.accent].map(|fill| theme.background.blend(fill))
}

/// 결과 표 머리글의 바탕.
fn table_head_fill(theme: &Theme) -> Hsla {
    theme.background.blend(theme.table_head)
}

/// 글자로 쓰는 테마 색 가운데 읽기 어려운 것을 읽히는 색으로 바꾼다(#146): 오류, 성공, 주의, 보조 글, 표 머리글. 이미
/// 읽히는 색은 그대로다. GPUI Kit의 기본 테마는 밝은 화면의 성공 글이 2.3, 어두운 화면의 표 머리글이 2.4다. 테마를
/// 바꾸면 색을 다시 읽으므로 그때마다 부른다.
pub fn fix_text_colors(cx: &mut App) {
    let theme = Theme::global(cx);
    let fills = text_fills(theme);
    let shade = |text| readable_shade(text, &fills, theme.foreground);
    let (danger, success, warning) = (
        shade(theme.danger),
        shade(theme.success),
        shade(theme.warning),
    );
    let muted = shade(theme.muted_foreground);
    let head = readable_shade(
        theme.table_head_foreground,
        &[table_head_fill(theme)],
        theme.foreground,
    );
    Theme::update(cx, |theme| {
        theme.danger = danger;
        theme.success = success;
        theme.warning = warning;
        theme.muted_foreground = muted;
        theme.table_head_foreground = head;
    });
    fix_comment_color(cx);
}

/// 에디터의 바탕: 보통 줄과 커서가 있는 줄.
fn editor_fills(theme: &Theme) -> [Hsla; 2] {
    let style = &theme.highlight_theme.style;
    let page = theme
        .background
        .blend(style.editor_background.unwrap_or(theme.background));
    [
        page,
        style
            .editor_active_line
            .map_or(page, |line| page.blend(line)),
    ]
}

/// SQL 주석의 색. 테마가 정하지 않았으면 없다.
fn comment_color(theme: &Theme) -> Option<Hsla> {
    let comment = theme.highlight_theme.style.syntax.comment?;
    HighlightStyle::from(comment).color
}

/// SQL 주석을 읽히는 색으로 바꾼다(#147). GPUI Kit의 밝은 테마는 3.5다.
fn fix_comment_color(cx: &mut App) {
    let theme = Theme::global(cx);
    let Some(color) = comment_color(theme) else {
        return;
    };
    let shade = readable_shade(color, &editor_fills(theme), theme.foreground);
    if shade == color {
        return;
    }
    let mut highlight = (*theme.highlight_theme).clone();
    let syntax = &mut highlight.style.syntax;
    syntax.comment = syntax.comment.map(|style| recolored(style, shade));
    syntax.comment_doc = syntax.comment_doc.map(|style| recolored(style, shade));
    Theme::update(cx, |theme| theme.highlight_theme = Arc::new(highlight));
}

/// 색만 바꾼 글 모양. GPUI Kit이 색 칸을 열어 두지 않아 테마 파일의 형식을 거친다. 바꾸지 못하면 그대로다.
fn recolored<S: Copy + Serialize + DeserializeOwned>(style: S, color: Hsla) -> S {
    let recolor = || {
        let mut value = serde_json::to_value(style).ok()?;
        *value.get_mut("color")? = serde_json::to_value(color).ok()?;
        serde_json::from_value(value).ok()
    };
    recolor().unwrap_or(style)
}

#[cfg(test)]
mod tests {
    use dadb_config::ThemeSetting;
    use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
    use gpui_kit::{Hsla, TestAppContext, WindowAppearance, black, hsla, rgb, white};

    use super::{
        MIN_TEXT_CONTRAST, comment_color, contrast_ratio, danger_button_fills, danger_text,
        editor_fills, fix_danger_button, fix_text_colors, parse_probe_theme, readable_shade,
        readable_text, table_head_fill, text_fills, theme_mode,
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

    #[test]
    fn readable_shade_moves_only_as_far_as_needed() {
        let red = hex(0xef_44_44);

        assert_eq!(readable_shade(black(), &[white()], white()), black());
        let shade = readable_shade(red, &[white()], black());
        let ratio = contrast_ratio(white(), shade);
        assert!((MIN_TEXT_CONTRAST..5.5).contains(&ratio), "{ratio}");
        // 바탕이 여럿이면 가장 읽기 어려운 바탕에 맞춘다.
        let both = readable_shade(red, &[white(), hex(0xfc_a5_a5)], black());
        assert!(contrast_ratio(hex(0xfc_a5_a5), both) >= MIN_TEXT_CONTRAST);
        // 넘는 색이 없으면 끝 색이다.
        assert_eq!(readable_shade(red, &[red], red), red);
    }

    /// 위험 단추의 글자는 보통·올림·누름 모두에서 읽힌다. 두 번 불러도 같은 색이다.
    #[gpui_kit::test]
    fn danger_button_is_readable_in_both_themes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                fix_danger_button(cx);
                let theme = cx.theme();
                let text = theme.button_danger_foreground;
                for fill in danger_button_fills(theme) {
                    let ratio = contrast_ratio(fill, text);
                    assert!(ratio >= MIN_TEXT_CONTRAST, "{mode:?}: {ratio}");
                }
                fix_danger_button(cx);
                assert_eq!(cx.theme().button_danger_foreground, text, "{mode:?}");
            });
        }
    }

    /// 글자로 쓰는 색은 화면, 옆 패널, 고른 행 어디에서도 읽힌다. 두 번 불러도 같은 색이다.
    #[gpui_kit::test]
    fn text_colors_are_readable_in_both_themes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                fix_text_colors(cx);
                let theme = cx.theme();
                let colors = [
                    ("오류", theme.danger),
                    ("성공", theme.success),
                    ("주의", theme.warning),
                    ("보조", theme.muted_foreground),
                ];
                for (name, text) in colors {
                    for fill in text_fills(theme) {
                        let ratio = contrast_ratio(fill, text);
                        assert!(ratio >= MIN_TEXT_CONTRAST, "{mode:?} {name}: {ratio}");
                    }
                }
                let head = theme.table_head_foreground;
                let ratio = contrast_ratio(table_head_fill(theme), head);
                assert!(ratio >= MIN_TEXT_CONTRAST, "{mode:?} 머리글: {ratio}");
                fix_text_colors(cx);
                let again = cx.theme();
                assert_eq!(again.danger, colors[0].1, "{mode:?}");
                assert_eq!(again.table_head_foreground, head, "{mode:?}");
            });
        }
    }

    #[gpui_kit::test]
    fn sql_comment_is_readable_in_both_themes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                fix_text_colors(cx);
                let theme = Theme::global(cx);
                let color = comment_color(theme).unwrap();
                for fill in editor_fills(theme) {
                    let ratio = contrast_ratio(fill, color);
                    assert!(ratio >= MIN_TEXT_CONTRAST, "{mode:?}: {ratio}");
                }
            });
        }
    }

    #[gpui_kit::test]
    fn danger_text_is_readable_in_both_themes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let ratio = cx.update(|cx| {
                Theme::change(mode, None, cx);
                fix_text_colors(cx);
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
            theme_mode(
                Some(ThemeMode::Light),
                ThemeSetting::Dark,
                WindowAppearance::Dark
            ),
            ThemeMode::Light
        );
        assert_eq!(
            theme_mode(
                Some(ThemeMode::Dark),
                ThemeSetting::System,
                WindowAppearance::Light
            ),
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
            assert_eq!(
                theme_mode(None, ThemeSetting::System, appearance),
                mode,
                "{appearance:?}"
            );
            for (setting, chosen) in [
                (ThemeSetting::Light, ThemeMode::Light),
                (ThemeSetting::Dark, ThemeMode::Dark),
            ] {
                assert_eq!(theme_mode(None, setting, appearance), chosen);
            }
        }
    }
}
