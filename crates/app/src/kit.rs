//! GPUI Kit 초기화.

use dadb_core::{Language, language};
use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry, set_locale};

/// 테마의 고정폭 글꼴. 기본값(`Consolas`)과 같은 글꼴을 소문자로 적은 것이다(Windows는 글꼴 이름의 대소문자를 가리지
/// 않는다). [`init`]이 쓰는 까닭을 설명한다. 다른 OS는 기본 글꼴이 없을 수 있어 GPUI Kit이 고르게 둔다.
#[cfg(windows)]
const MONO_FONT: Option<&str> = Some("consolas");
#[cfg(not(windows))]
const MONO_FONT: Option<&str> = None;

/// GPUI Kit을 초기화하고 그 글을 앱의 언어로 맞춘다. 창을 열기 전에 한 번 부른다.
///
/// 테마의 고정폭 글꼴이 기본값 그대로면 GPUI Kit은 그 글꼴이 설치됐는지 보려고 없는 글꼴을 한 번 찾는다. Windows의
/// GPUI는 글꼴을 찾지 못할 때마다 시스템 글꼴 목록을 새로 읽어, 이 한 번에 콜드 스타트가 약 120 ms 늘었다(#129).
/// 기본값과 다른 이름을 먼저 넣어 두면 찾지 않는다.
pub fn init(cx: &mut App) {
    if let Some(font) = MONO_FONT {
        init_with_mono_font(font, cx);
    } else {
        gpui_kit::init(cx);
    }
    follow_language();
}

/// GPUI Kit이 스스로 붙이는 글(입력란의 우클릭 메뉴, 화면 읽기 프로그램이 읽는 단추 이름)을 앱의 언어로 맞춘다. 정하지
/// 않으면 영어다. 앱의 언어를 정한 뒤에 부른다.
pub fn follow_language() {
    set_locale(locale_name(language()));
}

const fn locale_name(language: Language) -> &'static str {
    match language {
        Language::Korean => "ko",
        Language::English => "en",
    }
}

/// 고정폭 글꼴을 `font`로 정한 테마로 초기화한다. 글꼴 이름 말고는 `gpui_kit::init`과 같은 테마가 된다.
fn init_with_mono_font(font: &'static str, cx: &mut App) {
    let mut theme = Theme::default();
    theme.mono_font_family = font.into();
    cx.set_global(theme);
    gpui_kit::init(cx);
    // 테마가 이미 있으면 초기화는 기본 테마 파일을 넣지 않는다. 여기서 넣고 다시 적용한다.
    let registry = ThemeRegistry::global(cx);
    let light = registry.default_light_theme().clone();
    let dark = registry.default_dark_theme().clone();
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
    Theme::change(ThemeMode::Light, None, cx);
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::component::{Theme, ThemeMode, locale};

    use super::{MONO_FONT, init, init_with_mono_font};

    /// 화면에 쓰이는 테마 값 전부. 고정폭 글꼴 이름은 일부러 다르므로 뺀다. 화면 글꼴 이름도 뺀다. 테스트의 가짜 글꼴은
    /// 모든 이름이 같은 글꼴이라 먼저 찾은 이름이 들어간다.
    fn shown_theme(mode: ThemeMode, cx: &mut TestAppContext) -> serde_json::Value {
        cx.update(|cx| {
            Theme::change(mode, None, cx);
            let mut theme = serde_json::to_value(Theme::global(cx)).unwrap();
            let values = theme.as_object_mut().unwrap();
            for font in ["mono_font_family", "font_family"] {
                assert!(values.remove(font).is_some(), "{font}");
            }
            theme
        })
    }

    /// 글꼴을 먼저 정해도 색, 글자 크기, 문법 강조, 밝은·어두운 테마 파일이 GPUI Kit의 기본 초기화와 같다.
    #[gpui_kit::test]
    fn theme_matches_default_init(ours: &mut TestAppContext, kit: &mut TestAppContext) {
        ours.update(|cx| init_with_mono_font("consolas", cx));
        kit.update(gpui_kit::init);

        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Light] {
            assert_eq!(shown_theme(mode, ours), shown_theme(mode, kit), "{mode:?}");
        }
    }

    /// 정한 글꼴 이름은 테마를 바꿔도 남는다. 기본 이름으로 돌아가면 그때 글꼴을 찾느라 화면이 멈춘다.
    #[gpui_kit::test]
    fn mono_font_survives_theme_change(cx: &mut TestAppContext) {
        cx.update(|cx| init_with_mono_font("consolas", cx));

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|cx| Theme::change(mode, None, cx));
            let font = cx.read(|cx| Theme::global(cx).mono_font_family.clone());
            assert_eq!(font.as_ref(), "consolas");
        }
    }
    /// 앱의 초기화가 글꼴 이름을 실제로 정하고, GPUI Kit의 글을 앱의 언어로 보인다. 기본 이름 그대로면 시작할 때 글꼴을
    /// 찾느라 느려진다.
    #[gpui_kit::test]
    fn app_init_sets_font_and_language(cx: &mut TestAppContext) {
        let default_font = Theme::default().mono_font_family;
        cx.update(init);

        assert_eq!(&*locale(), "ko");
        if let Some(font) = MONO_FONT {
            let shown = cx.read(|cx| Theme::global(cx).mono_font_family.clone());
            assert_eq!(shown.as_ref(), font);
            assert_ne!(shown, default_font);
        }
    }
}
