//! SQL 에디터와 결과 표의 글꼴과 크기(#189).
//!
//! 고른 글꼴은 이 PC에 있을 때만 쓴다. Windows의 GPUI는 글꼴을 찾지 못하면 시스템 글꼴 목록을 새로 읽어 느리다(#129). 그래서
//! 목록([`FontNames`])을 백그라운드에서 한 번 읽어 견주고, 읽기 전에는 기본 글꼴로 그린다. 글꼴을 고르지 않았으면 읽지 않는다.

use std::sync::Arc;

use dadb_config::{DisplaySettings, FontSetting, FontSize};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Global, Pixels, SharedString, px};

use crate::result_panel::TABLE_FONT;
use crate::settings::AppSettings;

/// 결과 표의 기본 글자 크기. GPUI Kit `DataTable`의 보통 크기와 같다.
pub const RESULTS_SIZE: u8 = 14;
/// 에디터의 기본 글자 크기. GPUI Kit 테마의 고정폭 글자 크기와 같다(시험으로 확인한다).
pub const EDITOR_SIZE: u8 = 13;

/// 이 PC의 글꼴 이름. 아직 읽지 않았으면 비어 있다.
#[derive(Default)]
pub struct FontNames {
    names: Option<Arc<[SharedString]>>,
    loading: bool,
}

impl Global for FontNames {}

impl FontNames {
    /// 읽은 이름. 가나다순이다.
    pub fn get(cx: &App) -> Option<Arc<[SharedString]>> {
        cx.try_global::<Self>()?.names.clone()
    }

    /// 목록을 읽기 시작한다. 이미 읽었거나 읽는 중이면 아무 일도 하지 않는다. 다 읽으면 창을 다시 그린다.
    pub fn load(cx: &mut App) {
        let state = cx.default_global::<Self>();
        if state.loading || state.names.is_some() {
            return;
        }
        state.loading = true;
        let system = cx.text_system().clone();
        let reading = cx
            .background_executor()
            .spawn(async move { system.all_font_names() });
        cx.spawn(async move |cx| {
            let names: Arc<[SharedString]> = reading
                .await
                .into_iter()
                // Windows의 세로쓰기 글꼴이다. 가로로 쓰면 글자가 눕는다.
                .filter(|name| !name.starts_with('@'))
                .map(SharedString::from)
                .collect();
            cx.update(|cx| {
                cx.set_global(Self {
                    names: Some(names),
                    loading: false,
                });
                cx.refresh_windows();
            });
        })
        .detach();
    }

    /// `family`를 이 PC에서 쓸 수 있는지. 목록을 읽기 전이면 모른다.
    pub fn installed(family: &str, cx: &App) -> Option<bool> {
        let names = Self::get(cx)?;
        Some(
            names
                .iter()
                .any(|name| name.to_lowercase() == family.to_lowercase()),
        )
    }
}

/// 고른 글꼴이 있으면 목록을 읽어 둔다. 설정을 읽었을 때와 바꿨을 때 부른다.
pub fn check_chosen(cx: &mut App) {
    let display = AppSettings::display(cx);
    if display.editor.family.is_some() || display.results.family.is_some() {
        FontNames::load(cx);
    }
}

fn usable(setting: &FontSetting, cx: &App) -> Option<SharedString> {
    let family = setting.family.as_deref()?;
    FontNames::installed(family, cx)?.then(|| SharedString::from(family.to_owned()))
}

/// 에디터에 쓸 글꼴과 크기.
pub fn editor(cx: &App) -> (SharedString, Pixels) {
    let setting = AppSettings::display(cx).editor;
    let theme = cx.theme();
    (
        usable(&setting, cx).unwrap_or_else(|| theme.mono_font_family.clone()),
        setting.size.map_or(theme.mono_font_size, pixels),
    )
}

/// 결과 표에 쓸 글꼴. 없으면 화면의 글꼴이다.
pub fn results_family(cx: &App) -> Option<SharedString> {
    usable(&AppSettings::display(cx).results, cx).or(TABLE_FONT.map(SharedString::from))
}

/// 결과 표의 글자 크기.
pub fn results_size(cx: &App) -> Pixels {
    AppSettings::display(cx)
        .results
        .size
        .map_or(px(f32::from(RESULTS_SIZE)), pixels)
}

fn pixels(size: FontSize) -> Pixels {
    px(f32::from(size.get()))
}

/// 글자 크기를 바꿀 자리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoomed {
    Editor,
    Results,
}

/// `target`의 글꼴과 크기 설정.
pub fn font_of(display: &DisplaySettings, target: Zoomed) -> &FontSetting {
    match target {
        Zoomed::Editor => &display.editor,
        Zoomed::Results => &display.results,
    }
}

pub fn font_of_mut(display: &mut DisplaySettings, target: Zoomed) -> &mut FontSetting {
    match target {
        Zoomed::Editor => &mut display.editor,
        Zoomed::Results => &mut display.results,
    }
}

gpui_kit::actions!(
    fonts,
    [
        /// SQL 에디터의 글자를 한 단계 크게 한다.
        EnlargeEditor,
        /// SQL 에디터의 글자를 한 단계 작게 한다.
        ShrinkEditor,
        /// SQL 에디터의 글자를 기본 크기로 되돌린다.
        ResetEditorSize,
        /// 결과 표의 글자를 한 단계 크게 한다.
        EnlargeResults,
        /// 결과 표의 글자를 한 단계 작게 한다.
        ShrinkResults,
        /// 결과 표의 글자를 기본 크기로 되돌린다.
        ResetResultsSize,
    ]
);

/// 크기를 바꾸는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    Larger,
    Smaller,
    /// 기본 크기로
    Reset,
}

/// `setting`의 크기를 `zoom`대로 바꾼다. 기본 크기가 되면 적지 않는다.
pub fn zoomed(size: Option<FontSize>, target: Zoomed, zoom: Zoom) -> Option<FontSize> {
    let default = FontSize::new(match target {
        Zoomed::Editor => EDITOR_SIZE,
        Zoomed::Results => RESULTS_SIZE,
    });
    let steps = match zoom {
        Zoom::Larger => 1,
        Zoom::Smaller => -1,
        Zoom::Reset => return None,
    };
    let next = size.or(default)?.stepped(steps);
    (Some(next) != default).then_some(next)
}

#[cfg(test)]
mod tests {
    use dadb_config::FontSize;
    use gpui_kit::TestAppContext;
    use gpui_kit::component::ActiveTheme as _;

    use super::{EDITOR_SIZE, Zoom, Zoomed, zoomed};

    #[test]
    fn zoom_steps_by_one_and_forgets_the_default() {
        let size = |size| FontSize::new(size);
        assert_eq!(zoomed(None, Zoomed::Editor, Zoom::Larger), size(14));
        assert_eq!(zoomed(None, Zoomed::Results, Zoom::Larger), size(15));
        assert_eq!(zoomed(size(14), Zoomed::Editor, Zoom::Smaller), None);
        assert_eq!(zoomed(size(20), Zoomed::Editor, Zoom::Reset), None);
        assert_eq!(zoomed(size(32), Zoomed::Results, Zoom::Larger), size(32));
        assert_eq!(zoomed(size(8), Zoomed::Results, Zoom::Smaller), size(8));
    }

    /// 에디터의 기본 크기는 GPUI Kit의 테마가 정한다. 컴포넌트를 올려 달라지면 여기서 안다.
    #[gpui_kit::test]
    fn editor_default_matches_the_theme(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let size = cx.update(|cx| cx.theme().mono_font_size);
        assert_eq!(size, gpui_kit::px(f32::from(EDITOR_SIZE)));
    }
}
