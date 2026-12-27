//! 시간 그래프(#176). GPUI Kit의 꺾은선 차트는 선이 하나이고 가로축이 표본의 순서라, 같은 틀([`Plot`])로 선 여럿과 시간 축을
//! 그린다.
//!
//! 세로축은 늘 0에서 시작한다. 가로축의 오른쪽 끝은 마지막 표본이고, 처음에는 1분을 보이다가 표본이 쌓이면 10분까지 늘린다.

use std::ops::Range;
use std::rc::Rc;

use dadb_core::StatusUnit;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::plot::label::{Text as PlotText, measure_text_width};
use gpui_kit::component::plot::shape::Line;
use gpui_kit::component::plot::tooltip::{CrossLine, Dot, Tooltip};
use gpui_kit::component::plot::{
    Curve, Grid, PathCaches, Plot, PlotElement, PlotLabel, TooltipState,
};
use gpui_kit::{
    AnyElement, App, Bounds, ElementId, Hsla, IntoElement, Pixels, Point, SharedString, TextAlign,
    Window, point, px,
};

use crate::query_state::group_number;

/// 보일 시간의 폭(초). 표본이 다 들어가는 가장 작은 것을 쓴다. 마지막 것보다 오래된 표본은 버린다.
const SPANS: [u16; 4] = [60, 120, 360, 600];

/// 보일 가장 긴 시간(초).
pub(super) const LONGEST_SPAN: u16 = SPANS[SPANS.len() - 1];

const LABEL_SIZE: Pixels = px(11.);
/// 가로축의 글이 차지하는 높이.
const TIME_HEIGHT: f32 = 20.;
/// 가장 높은 값 위에 비워 두는 높이. 맨 위 눈금의 글이 잘리지 않는다.
const TOP_GAP: f32 = 8.;
/// 세로축의 글과 그림 사이.
const LABEL_GAP: f32 = 6.;
const LINE_WIDTH: f32 = 2.;
const DOT_SIZE: f32 = 8.;

/// 앞의 때와 이어지는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Joint {
    Joined,
    /// 쉬었다가 다시 읽었다. 그사이를 선으로 잇지 않는다.
    Apart,
}

/// 가로축의 한 점.
#[derive(Debug, Clone)]
pub(super) struct Moment {
    /// 마지막 표본보다 몇 초 앞인지.
    pub ago: f32,
    /// 그때의 시각(`14:03:05`).
    pub clock: SharedString,
    pub joint: Joint,
}

/// 그래프들이 함께 쓰는 가로축.
pub(super) struct TimeAxis {
    /// 오래된 것부터.
    pub moments: Vec<Moment>,
    /// 보이는 폭(초).
    pub span: u16,
    /// 왼쪽 끝, 가운데, 오른쪽 끝의 시각.
    pub ticks: [SharedString; 3],
}

/// 표본을 모두 담는 가장 작은 폭.
pub(super) fn span_for(oldest: f32) -> u16 {
    let fits = SPANS.into_iter().find(|span| f32::from(*span) >= oldest);
    fits.unwrap_or(LONGEST_SPAN)
}

/// 선 하나.
pub(super) struct Series {
    pub label: SharedString,
    pub color: Hsla,
    /// 가로축의 점마다 값. 알 수 없으면 `None`이다.
    pub values: Vec<Option<f64>>,
}

pub(super) struct TimeChart {
    id: ElementId,
    label: SharedString,
    unit: StatusUnit,
    axis: Rc<TimeAxis>,
    series: Vec<Series>,
    /// 세로축의 맨 위 값.
    top: f64,
    /// 세로축의 글이 차지하는 너비. 그리기 전에 잰다.
    gutter: f32,
}

impl TimeChart {
    /// `label`은 화면 읽기 프로그램이 읽는다.
    pub fn new(
        id: impl Into<ElementId>,
        label: SharedString,
        unit: StatusUnit,
        axis: Rc<TimeAxis>,
        series: Vec<Series>,
    ) -> Self {
        let values = series.iter().flat_map(|line| &line.values).flatten();
        let top = top_value(values.copied().fold(0., f64::max), unit);
        Self {
            id: id.into(),
            label,
            unit,
            axis,
            series,
            top,
            gutter: 0.,
        }
    }

    /// 눈금의 값: 0, 가운데, 맨 위.
    fn ticks(&self) -> [f64; 3] {
        [0., self.top / 2., self.top]
    }

    fn area(&self, bounds: Bounds<Pixels>) -> Area {
        Area {
            left: self.gutter,
            width: (bounds.size.width.as_f32() - self.gutter).max(1.),
            height: (bounds.size.height.as_f32() - TIME_HEIGHT).max(TOP_GAP + 1.),
            span: self.axis.span.into(),
            top: self.top,
        }
    }
}

/// 값을 그릴 자리.
#[derive(Debug, Clone, Copy)]
struct Area {
    left: f32,
    width: f32,
    /// 0이 놓이는 높이.
    height: f32,
    span: f32,
    top: f64,
}

impl Area {
    fn x(&self, ago: f32) -> f32 {
        self.left + self.width * (1. - ago / self.span)
    }

    fn y(&self, value: f64) -> f32 {
        #[expect(clippy::cast_possible_truncation, reason = "0과 1 사이의 비율이다")]
        let share = (value / self.top) as f32;
        self.height - (self.height - TOP_GAP) * share
    }
}

/// 값이 이어져 있는 구간들. 값이 없거나 쉬었던 곳에서 나뉜다.
fn runs(moments: &[Moment], values: &[Option<f64>]) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (at, (moment, value)) in moments.iter().zip(values).enumerate() {
        if value.is_none() {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.end == at && moment.joint == Joint::Joined => run.end = at + 1,
            _ => runs.push(at..at + 1),
        }
    }
    runs
}

/// `max`를 담는 읽기 쉬운 맨 위 값. 반도 읽기 쉽다.
fn top_value(max: f64, unit: StatusUnit) -> f64 {
    const STEPS: [f64; 6] = [1., 2., 4., 6., 8., 10.];
    let least = match unit {
        StatusUnit::Count => 2.,
        StatusUnit::PerSecond => 1.,
        StatusUnit::BytesPerSecond => 1024.,
    };
    let max = max.max(least);
    let scale = match unit {
        StatusUnit::BytesPerSecond => byte_unit(max).0,
        StatusUnit::Count | StatusUnit::PerSecond => 1.,
    };
    let value = max / scale;
    let power = 10_f64.powf(value.log10().floor());
    let step = STEPS.into_iter().find(|step| step * power >= value);
    let top = step.unwrap_or(10.) * power;
    // `1000 KB/s`보다 `1 MB/s`가 읽기 쉽고 반도 `512 KB/s`다.
    if unit == StatusUnit::BytesPerSecond && top > 800. {
        1024. * scale
    } else {
        top * scale
    }
}

/// `value`를 나타낼 바이트의 단위.
fn byte_unit(value: f64) -> (f64, &'static str) {
    const UNITS: [(f64, &str); 4] = [
        (1024. * 1024. * 1024. * 1024., "TB"),
        (1024. * 1024. * 1024., "GB"),
        (1024. * 1024., "MB"),
        (1024., "KB"),
    ];
    let fits = UNITS.into_iter().find(|(size, _)| value >= *size);
    fits.unwrap_or((1., "B"))
}

/// 값의 글. 눈금, 범례, 마우스를 올린 때에 쓴다.
pub(super) fn value_text(value: f64, unit: StatusUnit) -> String {
    match unit {
        // 5초에 한 번이면 0.2다. 0으로 보이면 멈춘 것과 헷갈린다.
        StatusUnit::PerSecond if value > 0. && value < 0.05 => "< 0.1".to_owned(),
        StatusUnit::PerSecond if value < 9.95 => short(value),
        StatusUnit::Count | StatusUnit::PerSecond => compact(value),
        StatusUnit::BytesPerSecond => {
            let (size, name) = byte_unit(value);
            format!("{} {name}/s", short(value / size))
        }
    }
}

/// 만이 넘으면 줄인다: `9,999`, `12.3K`, `4.5M`.
fn compact(value: f64) -> String {
    const UNITS: [(f64, &str); 3] = [(1e9, "B"), (1e6, "M"), (1e3, "K")];
    if value < 9_999.5 {
        return group_number(&format!("{value:.0}"));
    }
    let fits = UNITS.into_iter().find(|(size, _)| value >= *size);
    let (size, name) = fits.unwrap_or((1., ""));
    format!("{}{name}", short(value / size))
}

/// 100보다 작으면 소수 한 자리까지. `.0`은 뗀다.
fn short(value: f64) -> String {
    if value >= 99.95 {
        return format!("{value:.0}");
    }
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

impl IntoElement for TimeChart {
    type Element = PlotElement<Self>;

    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}

impl Plot for TimeChart {
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn accessibility_label(&self) -> Option<SharedString> {
        Some(self.label.clone())
    }

    fn prepaint(&mut self, _: Bounds<Pixels>, window: &mut Window, _: &mut App) -> Vec<AnyElement> {
        let widths = self.ticks().map(|tick| {
            let text = value_text(tick, self.unit).into();
            measure_text_width(&text, LABEL_SIZE, window)
        });
        self.gutter = widths.into_iter().fold(0., f32::max) + LABEL_GAP;
        Vec::new()
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let area = self.area(bounds);
        let (border, muted) = (cx.theme().border, cx.theme().muted_foreground);
        let plot = Bounds {
            origin: bounds.origin + point(px(area.left), px(0.)),
            size: gpui_kit::size(px(area.width), px(area.height)),
        };
        let ticks = self.ticks();
        Grid::new()
            .y(ticks.map(|tick| px(area.y(tick))))
            .stroke(border)
            .paint(&plot, window);

        let half = LABEL_SIZE.as_f32() / 2.;
        let values = ticks.map(|tick| {
            let at = point(px(area.left - LABEL_GAP), px(area.y(tick) - half));
            PlotText::new(value_text(tick, self.unit), at, muted).align(TextAlign::Right)
        });
        let [start, middle, end] = self.axis.ticks.clone();
        let times = [
            (start, area.left, TextAlign::Left),
            (middle, area.left + area.width / 2., TextAlign::Center),
            (end, area.left + area.width, TextAlign::Right),
        ];
        let times = times.map(|(text, x, align)| {
            PlotText::new(text, point(px(x), px(area.height + 5.)), muted).align(align)
        });
        let labels = values.into_iter().chain(times);
        PlotLabel::from(labels.map(|label| label.font_size(LABEL_SIZE))).paint(&bounds, window, cx);

        let caches = PathCaches::for_paint("lines", window, cx);
        let mut slot = 0;
        for line in &self.series {
            for run in runs(&self.axis.moments, &line.values) {
                let alone = run.len() == 1;
                let points: Vec<(f32, f32)> = run
                    .filter_map(|at| {
                        let ago = self.axis.moments[at].ago;
                        Some((area.x(ago), area.y(line.values[at]?)))
                    })
                    .collect();
                let mut stroke = Line::new()
                    .data(points)
                    .x(|(x, _): &(f32, f32)| Some(*x))
                    .y(|(_, y): &(f32, f32)| Some(*y))
                    .stroke(line.color)
                    .stroke_width(px(LINE_WIDTH))
                    .curve(Curve::Linear);
                // 점 하나로는 선이 그어지지 않는다.
                if alone {
                    stroke = stroke
                        .dot()
                        .dot_size(px(LINE_WIDTH * 2.))
                        .dot_fill(line.color);
                }
                caches.update(cx, |caches, _| {
                    stroke.paint_cached(&bounds, caches.slot(slot), window);
                });
                slot += 1;
            }
        }
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _: &App,
    ) -> Option<TooltipState> {
        let area = self.area(bounds);
        let (x, y) = (position.x.as_f32(), position.y.as_f32());
        if x < area.left || y > area.height {
            return None;
        }
        let distance = |moment: &Moment| (area.x(moment.ago) - x).abs();
        let moments = self.axis.moments.iter().enumerate();
        let nearest = moments.min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)));
        let (index, moment) = nearest?;
        let x = px(area.x(moment.ago));
        let values = self.series.iter().filter_map(|line| line.values[index]);
        let dots = values.map(|value| point(x, px(area.y(value)))).collect();
        Some(TooltipState::new(index, point(x, position.y), dots))
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let area = self.area(bounds);
        let moment = self.axis.moments.get(state.index)?;
        let known = self
            .series
            .iter()
            .filter(|line| line.values[state.index].is_some());
        let dots = known.zip(&state.dots).map(|(line, at)| {
            Dot::new(*at)
                .size(px(DOT_SIZE))
                .stroke(cx.theme().background)
                .fill(line.color)
        });
        let tooltip = Tooltip::new(cursor, bounds.size)
            .gap(px(8.))
            .cross_line(CrossLine::new(state.cross_line).height(area.height))
            .dots(dots)
            .title(moment.clock.clone());
        let tooltip = self.series.iter().fold(tooltip, |tooltip, line| {
            let value = line.values[state.index];
            let value = value.map_or_else(|| "—".to_owned(), |value| value_text(value, self.unit));
            tooltip.row(line.color, line.label.clone(), value)
        });
        Some(tooltip.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moments(joints: &[Joint]) -> Vec<Moment> {
        let joints = joints.iter().map(|joint| Moment {
            ago: 0.,
            clock: SharedString::default(),
            joint: *joint,
        });
        joints.collect()
    }

    /// 값이 없는 곳과 쉬었던 곳에서 선이 끊긴다.
    #[test]
    fn lines_break_where_nothing_is_known() {
        use Joint::{Apart, Joined};
        let moments = moments(&[Apart, Joined, Joined, Joined, Apart, Joined]);
        let known = Some(1.);
        let all = [known; 6];
        assert_eq!(runs(&moments, &all), [0..4, 4..6]);
        let gaps = [None, known, None, known, known, None];
        assert_eq!(runs(&moments, &gaps), [1..2, 3..4, 4..5]);
    }

    #[test]
    fn axis_tops_are_easy_to_read() {
        use StatusUnit::{BytesPerSecond, Count, PerSecond};
        let shown = |max, unit| value_text(top_value(max, unit), unit);
        for (max, unit, top) in [
            (0., Count, "2"),
            (3., Count, "4"),
            (10., Count, "10"),
            (61., Count, "80"),
            (150., Count, "200"),
            (0., PerSecond, "1"),
            (1.2, PerSecond, "2"),
            (12_345., PerSecond, "20K"),
            (0., BytesPerSecond, "1 KB/s"),
            (3. * 1024. * 1024., BytesPerSecond, "4 MB/s"),
            (700. * 1024., BytesPerSecond, "800 KB/s"),
            (900. * 1024., BytesPerSecond, "1 MB/s"),
        ] {
            assert_eq!(shown(max, unit), top, "{max} {unit:?}");
        }
    }

    #[test]
    fn values_are_short() {
        use StatusUnit::{BytesPerSecond, Count, PerSecond};
        for (value, unit, text) in [
            (0., PerSecond, "0"),
            (0.02, PerSecond, "< 0.1"),
            (0.2, PerSecond, "0.2"),
            (9.96, PerSecond, "10"),
            (1_234.4, PerSecond, "1,234"),
            (9_999.4, Count, "9,999"),
            (12_345., Count, "12.3K"),
            (250_000., Count, "250K"),
            (4_500_000., Count, "4.5M"),
            (512., BytesPerSecond, "512 B/s"),
            (1_536., BytesPerSecond, "1.5 KB/s"),
            (5. * 1024. * 1024. * 1024., BytesPerSecond, "5 GB/s"),
        ] {
            assert_eq!(value_text(value, unit), text);
        }
    }

    #[test]
    fn span_grows_with_the_samples() {
        for (oldest, span) in [(0., 60), (60., 60), (61., 120), (359., 360), (900., 600)] {
            assert_eq!(span_for(oldest), span);
        }
    }
}
