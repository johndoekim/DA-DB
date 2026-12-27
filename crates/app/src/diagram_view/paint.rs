//! 다이어그램 그리기. 화면에 드는 상자와 선만 그린다.
//!
//! 테이블마다 요소를 만들지 않고 네모와 글을 직접 그린다. 테이블이 수백 개여도 한 프레임의 일이 보이는 글의 수에만
//! 달린다. 작게 볼 때는 읽을 수 없는 글을 그리지 않고 테이블 이름만 읽을 수 있는 크기로 둔다.

use std::collections::HashSet;
use std::slice;

use dadb_core::diagram::{
    DIAGRAM_FONT_SIZE, DIAGRAM_HEADER_HEIGHT, DIAGRAM_MARK_WIDTH, DIAGRAM_PADDING,
    DIAGRAM_ROW_HEIGHT, Diagram, DiagramPlace, DiagramPoint, DiagramRect, DiagramTable, LinkPath,
    SvgColors,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, BorderStyle, Bounds, ContentMask, Context, Corners, Font, FontWeight, Hsla, Pixels, Point,
    Rgba, SharedString, TextAlign, TextRun, TruncateFrom, Window, fill, point, px, quad, size,
};

use super::DiagramView;
use super::camera::Camera;

/// 열을 그리는 가장 작은 배율. 더 작으면 글자를 읽을 수 없어 이름만 그린다.
const ROWS_FROM: f32 = 0.5;
/// 작게 볼 때 테이블 이름의 글자 크기와, 이름을 그리는 가장 작은 상자 높이.
const SMALL_TITLE: f32 = 9.;
/// 상자가 좁으면 이름을 이 크기까지 줄인다. 더 작으면 읽을 수 없다.
const SMALLEST_TITLE: f32 = 7.;
const SMALL_TITLE_ROOM: f32 = 8.;
/// 외래 키를 가진 쪽 끝에 두는 점의 크기. 작게 보면 그리지 않는다.
const DOT: f32 = 7.;
const DOT_FROM: f32 = 0.33;
/// 줄의 높이에서 표시(PK, FK) 글자의 크기.
const MARK_FONT: f32 = 10.;

/// 그리는 데 쓰는 색.
#[derive(Clone, Copy)]
struct Colors {
    table: Hsla,
    header: Hsla,
    border: Hsla,
    text: Hsla,
    muted: Hsla,
    link: Hsla,
    chosen: Hsla,
}

impl Colors {
    fn of(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            table: theme.background,
            header: theme.secondary,
            border: theme.border,
            text: theme.foreground,
            muted: theme.muted_foreground,
            link: theme.muted_foreground.opacity(0.7),
            chosen: theme.primary,
        }
    }
}

/// 그림의 바탕. 어두운 테마의 `muted`는 상자의 테두리와 이름 줄과 같은 색이라 쓰지 않는다.
pub(super) fn canvas(cx: &App) -> Hsla {
    cx.theme().group_box
}

/// 파일에 쓸 색. 화면의 색과 같다. 비치는 색은 바탕과 섞는다.
pub(super) fn svg_colors(cx: &App) -> SvgColors {
    let colors = Colors::of(cx);
    let background = cx.theme().background.blend(canvas(cx));
    let hex = |color: Hsla| {
        let Rgba { r, g, b, .. } = background.blend(color).to_rgb();
        let [r, g, b] = [r, g, b].map(|part| (part.clamp(0., 1.) * 255.).round());
        format!(
            "#{r:02x}{g:02x}{b:02x}",
            r = byte(r),
            g = byte(g),
            b = byte(b)
        )
    };
    SvgColors {
        background: hex(background),
        table: hex(colors.table),
        header: hex(colors.header),
        border: hex(colors.border),
        text: hex(colors.text),
        muted: hex(colors.muted),
        link: hex(colors.link),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0에서 255 사이로 자르고 반올림한 값이다"
)]
fn byte(part: f32) -> u8 {
    part as u8
}

/// 고른 테이블과 이어진 것.
#[derive(Default)]
struct Chosen {
    table: Option<usize>,
    near: HashSet<usize>,
}

impl Chosen {
    fn of(picture: &Diagram, table: Option<usize>) -> Self {
        let near = table.map_or_else(HashSet::new, |table| {
            let (targets, sources) = picture.neighbours(table);
            targets.into_iter().chain(sources).collect()
        });
        Self { table, near }
    }
}

/// 그리는 동안 쓰는 것.
struct Painter {
    camera: Camera,
    /// 칸의 자리.
    bounds: Bounds<Pixels>,
    colors: Colors,
    font: Font,
}

impl DiagramView {
    /// 그림을 `bounds`에 그린다.
    pub(super) fn paint(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let painter = Painter {
            camera: self.camera,
            bounds,
            colors: Colors::of(cx),
            font: window.text_style().font(),
        };
        let picture = &self.picture;
        let chosen = Chosen::of(picture, self.selected);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let (of_chosen, others): (Vec<_>, Vec<_>) = picture
                .links
                .iter()
                .partition(|link| chosen.table == Some(link.from) || chosen.table == Some(link.to));
            for link in others {
                painter.link(&picture.path(link), painter.colors.link, 1., window);
            }
            for (ix, table) in picture.tables.iter().enumerate() {
                painter.table(table, ix, &chosen, window, cx);
            }
            // 고른 테이블의 선은 다른 상자에 가리지 않게 맨 위에 그린다.
            for link in of_chosen {
                painter.link(&picture.path(link), painter.colors.chosen, 2., window);
            }
        });
    }
}

impl Painter {
    /// 그림의 네모가 창에 놓이는 자리. 보이지 않으면 `None`이다.
    fn visible(&self, rect: &DiagramRect) -> Option<Bounds<Pixels>> {
        let placed = self.camera.place(rect);
        let (width, height) = (self.bounds.size.width, self.bounds.size.height);
        let shown = placed.right() >= 0.
            && placed.bottom() >= 0.
            && px(placed.x) <= width
            && px(placed.y) <= height;
        shown.then(|| {
            Bounds::new(
                self.bounds.origin + point(px(placed.x), px(placed.y)),
                size(px(placed.width), px(placed.height)),
            )
        })
    }

    fn link(&self, path: &LinkPath, color: Hsla, width: f32, window: &mut Window) {
        let [start, .., end] = path.points;
        let around = path.points[1..].iter().fold(
            DiagramRect {
                x: start.x,
                y: start.y,
                width: 0.,
                height: 0.,
            },
            |all, corner| {
                all.union(&DiagramRect {
                    x: corner.x,
                    y: corner.y,
                    width: 0.,
                    height: 0.,
                })
            },
        );
        if self.visible(&around).is_none() {
            return;
        }
        let points = path.points.map(|corner| self.at(corner));
        for pair in points.windows(2) {
            let (from, to) = (pair[0].min(&pair[1]), pair[0].max(&pair[1]));
            // 꺾이는 곳에서 두 토막이 만나도록 굵기만큼 늘린다.
            let line = Bounds::new(
                from,
                size(to.x - from.x + px(width), to.y - from.y + px(width)),
            );
            window.paint_quad(fill(line, color));
        }
        if self.camera.scale() >= DOT_FROM && start != end {
            let side = (DOT * self.camera.scale()).max(4.);
            let toward = if path.points[1].x < start.x { -1. } else { 0. };
            let dot = Bounds::new(
                points[0] + point(px(side * toward), px((width - side) / 2.)),
                size(px(side), px(side)),
            );
            window.paint_quad(fill(dot, color).corner_radii(px(side / 2.)));
        }
    }

    fn at(&self, corner: DiagramPoint) -> Point<Pixels> {
        let placed = self.camera.place(&DiagramRect {
            x: corner.x,
            y: corner.y,
            width: 0.,
            height: 0.,
        });
        self.bounds.origin + point(px(placed.x), px(placed.y))
    }

    fn table(
        &self,
        table: &DiagramTable,
        ix: usize,
        chosen: &Chosen,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(place) = self.visible(&table.rect) else {
            return;
        };
        let scale = self.camera.scale();
        let with_rows = scale >= ROWS_FROM;
        let (border, width) = if chosen.table == Some(ix) {
            (self.colors.chosen, 2.)
        } else if chosen.near.contains(&ix) {
            (self.colors.chosen, 1.)
        } else {
            (self.colors.border, 1.)
        };
        let radius = px((4. * scale).max(2.));
        let header = Bounds::new(
            place.origin,
            size(
                place.size.width,
                if with_rows {
                    px(DIAGRAM_HEADER_HEIGHT * scale).min(place.size.height)
                } else {
                    place.size.height
                },
            ),
        );
        if with_rows {
            window.paint_quad(fill(place, self.colors.table).corner_radii(radius));
        }
        let bottom = if header.size.height < place.size.height {
            px(0.)
        } else {
            radius
        };
        window.paint_quad(fill(header, self.colors.header).corner_radii(Corners {
            top_left: radius,
            top_right: radius,
            bottom_left: bottom,
            bottom_right: bottom,
        }));
        let style = match table.place {
            DiagramPlace::Inside => BorderStyle::Solid,
            DiagramPlace::Outside => BorderStyle::Dashed,
        };
        window.paint_quad(quad(
            place,
            radius,
            gpui_kit::transparent_black(),
            px(width),
            border,
            style,
        ));
        if with_rows {
            let size = DIAGRAM_FONT_SIZE * scale;
            self.title(table, header, (size, size), window, cx);
            self.rows(table, place, window, cx);
        } else if place.size.height >= px(SMALL_TITLE_ROOM) {
            let largest = SMALL_TITLE.min(f32::from(place.size.height) - 1.);
            let sizes = (SMALLEST_TITLE.min(largest), largest);
            self.title(table, place, sizes, window, cx);
        }
    }

    /// 테이블 이름. `sizes`의 큰 글자로 쓰고, 상자보다 길면 작은 글자까지 줄인다. 그래도 길면 가운데를 줄임표로 바꾼다. 앞이나
    /// 뒤만 같은 이름이 많아 양 끝을 남긴다.
    fn title(
        &self,
        table: &DiagramTable,
        within: Bounds<Pixels>,
        (smallest, largest): (f32, f32),
        window: &mut Window,
        cx: &mut App,
    ) {
        let font = Font {
            weight: FontWeight::SEMIBOLD,
            ..self.font.clone()
        };
        let left = px((DIAGRAM_PADDING * self.camera.scale()).max(3.));
        let title: SharedString = table.title.clone().into();
        let run = text_run(&title, font.clone(), self.colors.text);
        let room = within.size.width - left * 2.;
        let natural = window
            .text_system()
            .shape_line(title.clone(), px(largest), slice::from_ref(&run), None)
            .width();
        let (title, font_size) = if natural <= room {
            (title, largest)
        } else {
            // 정해진 크기만 써서 글자 그림이 배율마다 쌓이지 않게 한다.
            let fitting = (largest * (room / natural)).floor();
            let font_size = fitting.clamp(smallest, largest);
            let mut wrapper = cx.text_system().line_wrapper(font.clone(), px(font_size));
            let (cut, _) = wrapper.truncate_line(title, room, "…", &[run], TruncateFrom::Middle);
            (cut, font_size)
        };
        draw_text(
            title,
            font,
            font_size,
            self.colors.text,
            Side::Left(within.left() + left),
            (within.top(), within.size.height),
            window,
            cx,
        );
    }

    fn rows(&self, table: &DiagramTable, place: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let scale = self.camera.scale();
        let height = px(DIAGRAM_ROW_HEIGHT * scale);
        let font_size = DIAGRAM_FONT_SIZE * scale;
        let left = place.left() + px(DIAGRAM_PADDING * scale);
        let name_at = left + px(DIAGRAM_MARK_WIDTH * scale);
        let right = place.right() - px(DIAGRAM_PADDING * scale);
        let mut top = place.top() + px(DIAGRAM_HEADER_HEIGHT * scale);
        let mut text = |text: SharedString, size, color, side, top, cx: &mut App| {
            if !text.is_empty() {
                let font = self.font.clone();
                draw_text(text, font, size, color, side, (top, height), window, cx);
            }
        };
        for row in &table.rows {
            if top > self.bounds.bottom() {
                return;
            }
            if top + height >= self.bounds.top() {
                let mark = SharedString::new_static(row.key.mark());
                let (muted, strong) = (self.colors.muted, self.colors.text);
                text(mark, MARK_FONT * scale, muted, Side::Left(left), top, cx);
                let name = row.name.clone().into();
                text(name, font_size, strong, Side::Left(name_at), top, cx);
                let type_name = row.type_name.clone().into();
                text(type_name, font_size, muted, Side::Right(right), top, cx);
            }
            top += height;
        }
        if table.hidden > 0 {
            let more = table.hidden_text().into();
            let muted = self.colors.muted;
            text(more, font_size, muted, Side::Left(name_at), top, cx);
        }
    }
}

/// 글 한 줄을 (위, 높이) 줄의 가운데 높이에 그린다.
#[expect(
    clippy::too_many_arguments,
    reason = "모두 다른 값이고 부르는 곳이 이 파일의 둘뿐이다"
)]
fn draw_text(
    text: SharedString,
    font: Font,
    font_size: f32,
    color: Hsla,
    side: Side,
    (top, height): (Pixels, Pixels),
    window: &mut Window,
    cx: &mut App,
) {
    let run = text_run(&text, font, color);
    let line = window
        .text_system()
        .shape_line(text, px(font_size), &[run], None);
    let x = match side {
        Side::Left(x) => x,
        Side::Right(x) => x - line.width(),
    };
    // 글자를 그리지 못해도 앱은 그대로 돈다. 다음 프레임에 다시 그린다.
    let _ = line.paint(point(x, top), height, TextAlign::Left, None, window, cx);
}

fn text_run(text: &str, font: Font, color: Hsla) -> TextRun {
    TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// 글을 맞출 쪽과 그 자리.
#[derive(Clone, Copy)]
enum Side {
    Left(Pixels),
    Right(Pixels),
}
