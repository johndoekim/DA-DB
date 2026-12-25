//! 창의 크기와 위치를 화면 배치 파일에 남기고, 다시 열 때 지금 있는 모니터에 맞춘다(#147).
//!
//! GPUI의 창 좌표는 모니터마다 그 모니터의 배율로 나눈 값이다. 그래서 창을 열 때 자리와 함께 모니터도 넘긴다. 모니터를
//! 넘기지 않으면 주 모니터로 보고, 자리가 거기에 없으면 처음 자리로 돌아간다.

use dadb_config::{WindowLayout, WindowState};
use gpui_kit::{
    App, Bounds, DEFAULT_WINDOW_SIZE, DisplayId, Pixels, Size, WindowBounds, point, px, size,
};

/// 되살리는 창의 가장 작은 크기. 손으로 고친 파일이 보이지 않을 만큼 작은 창을 열지 않게 한다.
const MIN_SIZE: Size<Pixels> = Size {
    width: px(480.),
    height: px(360.),
};

/// 모니터 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    /// GPUI의 모니터 번호
    pub id: DisplayId,
    /// 작업 표시줄을 뺀 자리
    pub visible: Bounds<Pixels>,
}

/// 창을 열 자리.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowPlace {
    /// 자리와 최대화 여부
    pub bounds: WindowBounds,
    /// 자리를 잰 모니터
    pub display: DisplayId,
}

/// 남긴 자리(`saved`)로 창을 열 곳. `screens`의 첫째는 주 모니터다. 모니터가 없으면 `None`이고 GPUI의 처음 자리로 연다.
///
/// 창 가운데가 어느 모니터에 있고, 위쪽(제목 줄)이 가려지지 않으며, 그 모니터보다 크지 않으면 남긴 그대로 연다. 아니면
/// (모니터를 뺐거나 해상도가 바뀌었다) 그 모니터나 주 모니터의 가운데에, 들어가는 크기로 연다.
pub fn place(saved: &WindowLayout, screens: &[Screen]) -> Option<WindowPlace> {
    let wanted = saved_bounds(saved);
    let holder = screens
        .iter()
        .find(|screen| screen.visible.contains(&wanted.center()));
    let screen = holder.or(screens.first())?;
    let visible = screen.visible;
    let kept = holder.is_some()
        && wanted.origin.y >= visible.origin.y
        && wanted.size.width <= visible.size.width
        && wanted.size.height <= visible.size.height;
    let bounds = if kept {
        wanted
    } else {
        centered(wanted.size, visible)
    };
    Some(WindowPlace {
        bounds: match saved.state {
            WindowState::Normal => WindowBounds::Windowed(bounds),
            WindowState::Maximized => WindowBounds::Maximized(bounds),
        },
        display: screen.id,
    })
}

/// 남긴 자리가 없을 때 창을 열 곳. 주 모니터의 가운데다. GPUI에 맡기면 처음 크기를 화면에 맞추지 않아, 1080p 화면에서
/// 제목 줄이 화면 위로 잘린다.
pub fn first_place(screens: &[Screen]) -> Option<WindowPlace> {
    let screen = screens.first()?;
    Some(WindowPlace {
        bounds: WindowBounds::Windowed(centered(DEFAULT_WINDOW_SIZE, screen.visible)),
        display: screen.id,
    })
}

/// `size`를 `visible` 안에 들어가게 줄여 가운데에 놓는다. GPUI의 창 크기에는 제목 줄과 창틀이 들어 있지 않아, 화면을 꽉
/// 채우지 않고 그 자리를 남긴다.
fn centered(size: Size<Pixels>, visible: Bounds<Pixels>) -> Bounds<Pixels> {
    let room = visible.size.map(|side| side - side / 10.);
    Bounds::centered_at(visible.center(), size.min(&room))
}

/// 지금 있는 모니터. 주 모니터가 첫째다.
pub fn screens(cx: &App) -> Vec<Screen> {
    let primary = cx.primary_display().map(|display| display.id());
    let mut screens: Vec<Screen> = cx
        .displays()
        .iter()
        .map(|display| Screen {
            id: display.id(),
            visible: display.visible_bounds(),
        })
        .collect();
    screens.sort_by_key(|screen| Some(screen.id) != primary);
    screens
}

/// 파일에 남길 창 자리. 전체 화면은 되돌아갈 크기의 보통 창으로 남긴다.
pub fn saved_place(bounds: WindowBounds) -> WindowLayout {
    let rect = bounds.get_bounds();
    WindowLayout {
        x: whole(rect.origin.x),
        y: whole(rect.origin.y),
        width: whole(rect.size.width).unsigned_abs(),
        height: whole(rect.size.height).unsigned_abs(),
        state: match bounds {
            WindowBounds::Maximized(_) => WindowState::Maximized,
            WindowBounds::Windowed(_) | WindowBounds::Fullscreen(_) => WindowState::Normal,
        },
    }
}

/// 남긴 값의 자리와 크기.
fn saved_bounds(saved: &WindowLayout) -> Bounds<Pixels> {
    let wanted = size(
        exact(i32::try_from(saved.width).unwrap_or(i32::MAX)),
        exact(i32::try_from(saved.height).unwrap_or(i32::MAX)),
    );
    Bounds::new(point(exact(saved.x), exact(saved.y)), wanted.max(&MIN_SIZE))
}

/// f32가 정확히 담는 가장 큰 정수(2^24). 화면 좌표는 이보다 훨씬 작다.
const MAX_EXACT: i32 = 1 << 24;

fn exact(value: i32) -> Pixels {
    #[expect(
        clippy::cast_precision_loss,
        reason = "f32가 정확히 담는 범위로 먼저 자른다"
    )]
    let value = value.clamp(-MAX_EXACT, MAX_EXACT) as f32;
    px(value)
}

fn whole(value: Pixels) -> i32 {
    let value = f32::from(value).round();
    if value.is_finite() {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "i32에 드는 범위로 먼저 자른다"
        )]
        let value = value.clamp(-16_777_216., 16_777_216.) as i32;
        value
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use dadb_config::{WindowLayout, WindowState};
    use gpui_kit::{Bounds, DisplayId, Pixels, WindowBounds, point, px, size};

    use super::{Screen, WindowPlace, first_place, place, saved_place};

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    fn saved(x: i32, y: i32, width: u32, height: u32) -> WindowLayout {
        WindowLayout {
            x,
            y,
            width,
            height,
            state: WindowState::Normal,
        }
    }

    /// 주 모니터(1920×1040)와 왼쪽의 보조 모니터(1600×860).
    fn two_screens() -> [Screen; 2] {
        [
            Screen {
                id: DisplayId::new(1),
                visible: rect(0., 0., 1920., 1040.),
            },
            Screen {
                id: DisplayId::new(2),
                visible: rect(-1600., 0., 1600., 860.),
            },
        ]
    }

    fn windowed(display: u64, bounds: Bounds<Pixels>) -> WindowPlace {
        WindowPlace {
            bounds: WindowBounds::Windowed(bounds),
            display: DisplayId::new(display),
        }
    }

    #[test]
    fn saved_place_opens_on_its_monitor() {
        let screens = two_screens();
        assert_eq!(
            place(&saved(100, 80, 1200, 800), &screens),
            Some(windowed(1, rect(100., 80., 1200., 800.)))
        );
        assert_eq!(
            place(&saved(-1500, 40, 1200, 800), &screens),
            Some(windowed(2, rect(-1500., 40., 1200., 800.)))
        );
        // 옆으로 조금 나간 창은 사용자가 둔 그대로다.
        assert_eq!(
            place(&saved(1000, 80, 1200, 800), &screens),
            Some(windowed(1, rect(1000., 80., 1200., 800.)))
        );
    }

    /// 처음 여는 창은 작은 화면에서도 제목 줄과 창틀까지 화면 안에 든다.
    #[test]
    fn first_window_fits_the_primary_monitor() {
        assert_eq!(
            first_place(&two_screens()),
            Some(windowed(1, rect(192., 52., 1536., 936.)))
        );
        let large = Screen {
            id: DisplayId::new(3),
            visible: rect(0., 0., 2560., 1400.),
        };
        assert_eq!(
            first_place(&[large]),
            Some(windowed(3, rect(512., 152.5, 1536., 1095.)))
        );
        assert_eq!(first_place(&[]), None);
    }

    #[test]
    fn missing_monitor_opens_centered_on_primary() {
        let [primary, _] = two_screens();
        assert_eq!(
            place(&saved(-1500, 40, 1200, 800), &[primary]),
            Some(windowed(1, rect(360., 120., 1200., 800.)))
        );
    }

    #[test]
    fn hidden_title_bar_and_oversize_are_brought_back() {
        let screens = two_screens();
        // 제목 줄이 화면 위로 나가면 끌어올 수 없다.
        assert_eq!(
            place(&saved(100, -200, 1200, 800), &screens),
            Some(windowed(1, rect(360., 120., 1200., 800.)))
        );
        // 해상도가 낮아졌다.
        assert_eq!(
            place(&saved(0, 0, 2400, 1300), &screens),
            Some(windowed(1, rect(96., 52., 1728., 936.)))
        );
    }

    #[test]
    fn broken_numbers_still_give_a_usable_window() {
        let screens = two_screens();
        assert_eq!(
            place(&saved(100, 100, 0, 0), &screens),
            Some(windowed(1, rect(100., 100., 480., 360.)))
        );
        assert_eq!(
            place(&saved(i32::MAX, i32::MIN, u32::MAX, u32::MAX), &screens),
            Some(windowed(1, rect(96., 52., 1728., 936.)))
        );
        assert_eq!(place(&saved(0, 0, 800, 600), &[]), None);
    }

    #[test]
    fn maximized_keeps_the_size_to_return_to() {
        let bounds = rect(100., 80., 1200., 800.);
        let layout = saved_place(WindowBounds::Maximized(bounds));
        assert_eq!(
            layout,
            WindowLayout {
                state: WindowState::Maximized,
                ..saved(100, 80, 1200, 800)
            }
        );
        assert_eq!(
            place(&layout, &two_screens()).map(|place| place.bounds),
            Some(WindowBounds::Maximized(bounds))
        );
        // 전체 화면으로 닫아도 다음에는 보통 창으로 연다.
        assert_eq!(
            saved_place(WindowBounds::Fullscreen(bounds)),
            saved(100, 80, 1200, 800)
        );
    }
}
