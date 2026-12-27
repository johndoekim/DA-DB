//! 다이어그램의 어디를 얼마나 크게 보는지. 창과 이어지지 않은 계산만 둔다.
//!
//! 길이는 화면의 픽셀이고, 보이는 칸의 왼쪽 위가 (0, 0)이다. 그림의 길이는 100%로 볼 때의 픽셀이다.

use dadb_core::diagram::{DiagramPoint, DiagramRect};

/// 확대 단계. 글자 크기가 이 수만큼만 생겨, 글자 그림을 담는 메모리가 확대할 때마다 늘지 않는다.
const STEPS: [f32; 13] = [
    0.05, 0.08, 0.12, 0.18, 0.25, 0.33, 0.5, 0.67, 0.8, 1., 1.25, 1.5, 2.,
];
/// 100%의 자리.
const FULL: usize = 9;
/// 그림을 옮길 때 화면에 남겨 두는 만큼. 그림을 잃어버리지 않게 한다.
const KEEP: f32 = 80.;
/// 맞추거나 테이블을 찾아갈 때 둘레에 두는 틈.
const MARGIN: f32 = 24.;

/// 보이는 칸의 크기.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ViewSize {
    pub width: f32,
    pub height: f32,
}

/// 확대와 축소.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
}

/// 보는 자리와 배율.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    step: usize,
    /// 그림의 (0, 0)이 놓이는 자리.
    x: f32,
    y: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            step: FULL,
            x: MARGIN,
            y: MARGIN,
        }
    }
}

impl Camera {
    /// `bounds`가 `size`에 다 들어가는 가장 큰 배율로, 가운데에 둔다. 100%보다 키우지는 않는다. 가장 작은 배율로도 들어가지
    /// 않으면 그림의 왼쪽 위를 보인다.
    pub fn fit(bounds: &DiagramRect, size: ViewSize) -> Self {
        let room = |length: f32| (length - MARGIN * 2.).max(1.);
        let fits = |scale: f32| {
            bounds.width * scale <= room(size.width) && bounds.height * scale <= room(size.height)
        };
        let step = (0..=FULL)
            .rev()
            .find(|step| fits(STEPS[*step]))
            .unwrap_or(0);
        let mut camera = Self { step, x: 0., y: 0. };
        camera.center_on(bounds, size);
        camera
    }

    /// 배율. 100%면 1이다.
    pub fn scale(&self) -> f32 {
        STEPS[self.step]
    }

    /// 단추에 보일 배율.
    pub fn percent(&self) -> String {
        format!("{:.0}%", self.scale() * 100.)
    }

    /// `zoom` 쪽으로 더 갈 수 있는지.
    pub fn can(&self, zoom: Zoom) -> bool {
        match zoom {
            Zoom::In => self.step + 1 < STEPS.len(),
            Zoom::Out => self.step > 0,
        }
    }

    /// 그림의 네모가 화면에 놓이는 자리.
    pub fn place(&self, rect: &DiagramRect) -> DiagramRect {
        let scale = self.scale();
        DiagramRect {
            x: self.x + rect.x * scale,
            y: self.y + rect.y * scale,
            width: rect.width * scale,
            height: rect.height * scale,
        }
    }

    /// 화면의 점이 가리키는 그림의 점.
    pub fn point_at(&self, view: DiagramPoint) -> DiagramPoint {
        let scale = self.scale();
        DiagramPoint {
            x: (view.x - self.x) / scale,
            y: (view.y - self.y) / scale,
        }
    }

    /// 화면에서 (`dx`, `dy`)만큼 옮긴다.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
    }

    /// 한 단계 키우거나 줄인다. 화면의 `at`에 있던 것은 그 자리에 남는다.
    pub fn zoom(&mut self, zoom: Zoom, at: DiagramPoint) {
        if self.can(zoom) {
            let step = match zoom {
                Zoom::In => self.step + 1,
                Zoom::Out => self.step - 1,
            };
            self.set_step(step, at);
        }
    }

    /// 100%로 본다. 화면의 `at`에 있던 것은 그 자리에 남는다.
    pub fn full_size(&mut self, at: DiagramPoint) {
        self.set_step(FULL, at);
    }

    fn set_step(&mut self, step: usize, at: DiagramPoint) {
        let kept = self.point_at(at);
        self.step = step;
        let scale = self.scale();
        self.x = at.x - kept.x * scale;
        self.y = at.y - kept.y * scale;
    }

    /// `rect`를 가운데에 둔다. 다 들어가지 않는 쪽은 앞머리를 보인다.
    pub fn center_on(&mut self, rect: &DiagramRect, size: ViewSize) {
        let scale = self.scale();
        let start = |length: f32, room: f32| {
            if length + MARGIN * 2. <= room {
                (room - length) / 2.
            } else {
                MARGIN
            }
        };
        self.x = start(rect.width * scale, size.width) - rect.x * scale;
        self.y = start(rect.height * scale, size.height) - rect.y * scale;
    }

    /// `rect`가 다 보이지 않으면 가운데로 가져온다.
    pub fn reveal(&mut self, rect: &DiagramRect, size: ViewSize) {
        let placed = self.place(rect);
        let inside = placed.x >= 0.
            && placed.y >= 0.
            && placed.right() <= size.width
            && placed.bottom() <= size.height;
        if !inside {
            self.center_on(rect, size);
        }
    }

    /// 그림(`bounds`)이 화면 밖으로 다 나가지 않게 당긴다.
    pub fn keep_visible(&mut self, bounds: &DiagramRect, size: ViewSize) {
        let placed = self.place(bounds);
        let shift = |start: f32, length: f32, room: f32| {
            let keep = KEEP.min(length).min(room);
            if start + length < keep {
                keep - (start + length)
            } else if start > room - keep {
                room - keep - start
            } else {
                0.
            }
        };
        self.x += shift(placed.x, placed.width, size.width);
        self.y += shift(placed.y, placed.height, size.height);
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::diagram::{DiagramPoint, DiagramRect};

    use super::{Camera, ViewSize, Zoom};

    const VIEW: ViewSize = ViewSize {
        width: 1000.,
        height: 600.,
    };

    fn rect(x: f32, y: f32, width: f32, height: f32) -> DiagramRect {
        DiagramRect {
            x,
            y,
            width,
            height,
        }
    }

    fn near(left: f32, right: f32) -> bool {
        (left - right).abs() < 0.01
    }

    fn inside(placed: &DiagramRect) -> bool {
        placed.x >= 0.
            && placed.y >= 0.
            && placed.right() <= VIEW.width
            && placed.bottom() <= VIEW.height
    }

    #[test]
    fn fit_shows_the_whole_picture_in_the_middle() {
        for bounds in [
            rect(0., 0., 300., 200.),
            rect(-500., 40., 3000., 900.),
            rect(0., 0., 400., 9000.),
        ] {
            let camera = Camera::fit(&bounds, VIEW);
            let placed = camera.place(&bounds);
            assert!(inside(&placed), "{placed:?}");
            assert!(camera.scale() <= 1.);
            assert!(near(placed.x + placed.width / 2., 500.));
            assert!(near(placed.y + placed.height / 2., 300.));
        }
        // 작은 그림은 키우지 않는다.
        assert_eq!(Camera::fit(&rect(0., 0., 10., 10.), VIEW).percent(), "100%");
    }

    #[test]
    fn picture_that_never_fits_starts_at_its_corner() {
        let bounds = rect(0., 0., 90_000., 90_000.);
        let camera = Camera::fit(&bounds, VIEW);
        assert!(!camera.can(Zoom::Out));
        let corner = camera.place(&bounds);
        assert!(corner.x > 0. && corner.y > 0.);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut camera = Camera::fit(&rect(0., 0., 5000., 2000.), VIEW);
        let pointer = DiagramPoint { x: 730., y: 140. };
        let before = camera.point_at(pointer);
        for zoom in [Zoom::In, Zoom::In, Zoom::Out] {
            camera.zoom(zoom, pointer);
            let after = camera.point_at(pointer);
            assert!((before.x - after.x).abs() < 0.1 && (before.y - after.y).abs() < 0.1);
        }
        camera.full_size(pointer);
        assert_eq!(camera.percent(), "100%");
        assert!((camera.point_at(pointer).x - before.x).abs() < 0.1);
    }

    #[test]
    fn zoom_stops_at_both_ends() {
        let mut camera = Camera::default();
        let at = DiagramPoint { x: 0., y: 0. };
        for _ in 0..40 {
            camera.zoom(Zoom::In, at);
        }
        assert!(!camera.can(Zoom::In));
        assert_eq!(camera.percent(), "200%");
        for _ in 0..40 {
            camera.zoom(Zoom::Out, at);
        }
        assert!(!camera.can(Zoom::Out));
        assert_eq!(camera.percent(), "5%");
    }

    #[test]
    fn picture_cannot_be_moved_out_of_sight() {
        let bounds = rect(0., 0., 800., 500.);
        for (dx, dy) in [(9000., 0.), (-9000., 0.), (0., 9000.), (0., -9000.)] {
            let mut camera = Camera::default();
            camera.pan(dx, dy);
            camera.keep_visible(&bounds, VIEW);
            let placed = camera.place(&bounds);
            let view = rect(0., 0., VIEW.width, VIEW.height);
            assert!(placed.overlaps(&view), "{placed:?}");
        }
        // 조금 옮긴 것은 그대로다.
        let mut camera = Camera::default();
        camera.pan(-100., 30.);
        let moved = camera;
        camera.keep_visible(&bounds, VIEW);
        assert_eq!(camera, moved);
    }

    #[test]
    fn table_is_brought_into_view_only_when_hidden() {
        let mut camera = Camera::default();
        let still = camera;
        camera.reveal(&rect(100., 100., 200., 200.), VIEW);
        assert_eq!(camera, still);

        camera.reveal(&rect(4000., 3000., 200., 200.), VIEW);
        assert!(inside(&camera.place(&rect(4000., 3000., 200., 200.))));

        // 화면보다 긴 테이블은 머리를 보인다.
        let tall = rect(0., 5000., 200., 4000.);
        camera.reveal(&tall, VIEW);
        let placed = camera.place(&tall);
        assert!(placed.y > 0. && placed.y < VIEW.height / 2.);
    }
}
