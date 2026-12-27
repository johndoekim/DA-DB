//! 그림을 SVG 글로 쓴다. 글꼴은 여는 쪽의 것이라, 글자는 어림한 너비에 맞게 이미 줄여 둔 것을 쓴다.

use std::fmt::Write as _;

use super::{
    DIAGRAM_FONT_SIZE, DIAGRAM_HEADER_HEIGHT, DIAGRAM_MARK_WIDTH, DIAGRAM_PADDING,
    DIAGRAM_ROW_HEIGHT, Diagram, DiagramPlace, DiagramRect, DiagramTable, count,
};
use crate::tr_format;

/// 그림 둘레의 여백. 상자 오른쪽으로 돌아가는 선이 들어갈 만큼이다.
const MARGIN: f32 = 80.;
/// 줄의 가운데에서 글자의 밑줄까지.
const BASELINE: f32 = 4.5;

/// 그림의 색. `#rrggbb` 글이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvgColors {
    /// 바탕.
    pub background: String,
    /// 상자의 바탕.
    pub table: String,
    /// 상자 머리의 바탕.
    pub header: String,
    /// 상자의 테두리.
    pub border: String,
    /// 글.
    pub text: String,
    /// 타입처럼 옅은 글.
    pub muted: String,
    /// 외래 키의 선.
    pub link: String,
}

impl Diagram {
    /// 그림 전체를 SVG 파일의 내용으로 쓴다. 외래 키를 가진 쪽의 끝에 점이 있다.
    #[must_use]
    pub fn to_svg(&self, colors: &SvgColors) -> String {
        let bounds = self.bounds().unwrap_or(DiagramRect {
            x: 0.,
            y: 0.,
            width: 0.,
            height: 0.,
        });
        let (width, height) = (bounds.width + MARGIN * 2., bounds.height + MARGIN * 2.);
        let mut svg = String::new();
        // `String`에 쓰는 것은 실패하지 않는다.
        let _ = write!(
            svg,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
             viewBox=\"{} {} {width} {height}\" \
             font-family=\"'Segoe UI', 'Malgun Gothic', system-ui, sans-serif\" \
             font-size=\"{DIAGRAM_FONT_SIZE}\">\n\
             <rect x=\"{}\" y=\"{}\" width=\"{width}\" height=\"{height}\" fill=\"{}\"/>\n",
            bounds.x - MARGIN,
            bounds.y - MARGIN,
            bounds.x - MARGIN,
            bounds.y - MARGIN,
            colors.background,
        );
        let _ = writeln!(
            svg,
            "<g fill=\"none\" stroke=\"{}\" stroke-width=\"1.2\">",
            colors.link
        );
        let paths: Vec<_> = self.links.iter().map(|link| self.path(link)).collect();
        for path in &paths {
            let [start, turn, back, end] = path.points;
            let _ = writeln!(
                svg,
                "<path d=\"M{} {}H{}V{}H{}\"/>",
                start.x, start.y, turn.x, back.y, end.x
            );
        }
        let _ = writeln!(svg, "</g>\n<g fill=\"{}\">", colors.link);
        for path in &paths {
            let [start, turn, ..] = path.points;
            let side = if turn.x < start.x { -4. } else { 4. };
            let _ = writeln!(
                svg,
                "<circle cx=\"{}\" cy=\"{}\" r=\"3.5\"/>",
                start.x + side,
                start.y
            );
        }
        svg.push_str("</g>\n");
        for table in &self.tables {
            write_table(&mut svg, table, colors);
        }
        svg.push_str("</svg>\n");
        svg
    }
}

fn write_table(svg: &mut String, table: &DiagramTable, colors: &SvgColors) {
    let DiagramRect {
        x,
        y,
        width,
        height,
    } = table.rect;
    let dashes = match table.place {
        DiagramPlace::Inside => "",
        DiagramPlace::Outside => " stroke-dasharray=\"4 3\"",
    };
    let _ = write!(
        svg,
        "<g>\n<title>{}</title>\n\
         <rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" rx=\"4\" fill=\"{}\"/>\n\
         <path d=\"M{x} {}v{}a4 4 0 0 1 4 -4h{}a4 4 0 0 1 4 4v{}z\" fill=\"{}\"/>\n\
         <rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" rx=\"4\" fill=\"none\" \
         stroke=\"{}\"{dashes}/>\n",
        escaped(&format!("{}.{}", table.schema, table.name)),
        colors.table,
        y + DIAGRAM_HEADER_HEIGHT,
        4. - DIAGRAM_HEADER_HEIGHT,
        width - 8.,
        DIAGRAM_HEADER_HEIGHT - 4.,
        colors.header,
        colors.border,
    );
    let mut text = |x: f32, middle: f32, style: &str, color: &str, shown: &str| {
        if !shown.is_empty() {
            let _ = writeln!(
                svg,
                "<text x=\"{x}\" y=\"{}\"{style} fill=\"{color}\">{}</text>",
                middle + BASELINE,
                escaped(shown)
            );
        }
    };
    let left = x + DIAGRAM_PADDING;
    text(
        left,
        table.row_middle(None),
        " font-weight=\"600\"",
        &colors.text,
        &table.title,
    );
    for (index, row) in table.rows.iter().enumerate() {
        let middle = table.row_middle(Some(index));
        text(
            left,
            middle,
            " font-size=\"10\"",
            &colors.muted,
            row.key.mark(),
        );
        text(
            left + DIAGRAM_MARK_WIDTH,
            middle,
            "",
            &colors.text,
            &row.name,
        );
        text(
            table.rect.right() - DIAGRAM_PADDING,
            middle,
            " text-anchor=\"end\"",
            &colors.muted,
            &row.type_name,
        );
    }
    if table.hidden > 0 {
        let middle =
            y + DIAGRAM_HEADER_HEIGHT + DIAGRAM_ROW_HEIGHT * (count(table.rows.len()) + 0.5);
        text(
            left + DIAGRAM_MARK_WIDTH,
            middle,
            "",
            &colors.muted,
            &table.hidden_text(),
        );
    }
    svg.push_str("</g>\n");
}

impl DiagramTable {
    /// 보이지 않는 열의 수를 알리는 글.
    #[must_use]
    pub fn hidden_text(&self) -> String {
        let hidden = self.hidden;
        tr_format!("… 외 {hidden}개", "… {hidden} more")
    }
}

/// XML에 넣을 글. XML 1.0에 쓸 수 없는 글자는 `U+FFFD`로 바꾼다.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(ch),
            '\0'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => out.push('\u{FFFD}'),
            _ => out.push(ch),
        }
    }
    out
}
