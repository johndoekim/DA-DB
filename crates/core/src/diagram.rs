//! ER 다이어그램(#173): 테이블 상자의 자리와 외래 키 선.
//!
//! [`SchemaMap`]에서 보일 테이블을 고르고, 상자의 크기와 자리, 선이 지나는 점을 정한다. 화면은 이것을 그대로 확대하거나
//! 줄여 그리고, 파일로는 [`Diagram::to_svg`]가 쓴다.
//!
//! 길이의 단위는 100%로 볼 때의 픽셀이다. 글자의 너비는 글꼴을 모른 채 어림한다([`text_width`]). 조금 넉넉하게 잡아, 화면의
//! 글꼴로 그려도 상자를 넘지 않게 한다.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation as _;

use crate::schema_map::{MappedTable, SchemaMap};
use crate::{ColumnKey, ColumnMeta, display_label};

mod layout;
mod route;
mod svg;
#[cfg(test)]
mod tests;

pub use route::LinkPath;
pub use svg::SvgColors;

/// 상자 머리(테이블 이름)의 높이.
pub const DIAGRAM_HEADER_HEIGHT: f32 = 28.;
/// 열 한 줄의 높이.
pub const DIAGRAM_ROW_HEIGHT: f32 = 20.;
/// 마지막 줄과 상자 아래 사이의 틈. 열이 없는 상자에는 없다.
const BOTTOM_GAP: f32 = 6.;
/// 상자 안 글의 좌우 여백.
pub const DIAGRAM_PADDING: f32 = 10.;
/// 열 이름 앞의 키 표시가 차지하는 너비.
pub const DIAGRAM_MARK_WIDTH: f32 = 26.;
/// 글자 크기.
pub const DIAGRAM_FONT_SIZE: f32 = 13.;

/// 상자의 가장 작은 너비와 가장 큰 너비.
const MIN_WIDTH: f32 = 140.;
const MAX_WIDTH: f32 = 360.;
/// 열 이름과 타입 사이의 가장 작은 틈.
const TYPE_GAP: f32 = 12.;
/// 타입이 쓸 수 있는 가장 큰 너비. MySQL `enum(…)`처럼 긴 타입은 줄인다.
const MAX_TYPE_WIDTH: f32 = 140.;
/// 한 상자에 보일 열의 수. 넘으면 키를 먼저 남기고 나머지는 수만 알린다.
const MAX_ROWS: usize = 60;
/// 화면에 넣을 이름의 최대 글자 묶음 수.
const NAME_CHARS: usize = 128;

/// 그림의 점.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiagramPoint {
    /// 왼쪽에서의 거리.
    pub x: f32,
    /// 위에서의 거리.
    pub y: f32,
}

/// 그림의 네모.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiagramRect {
    /// 왼쪽.
    pub x: f32,
    /// 위.
    pub y: f32,
    /// 너비.
    pub width: f32,
    /// 높이.
    pub height: f32,
}

impl DiagramRect {
    /// 오른쪽.
    #[must_use]
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// 아래.
    #[must_use]
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// `point`가 안에 있는지.
    #[must_use]
    pub fn contains(&self, point: DiagramPoint) -> bool {
        (self.x..self.right()).contains(&point.x) && (self.y..self.bottom()).contains(&point.y)
    }

    /// `other`와 겹치는지. 맞닿기만 한 것은 겹친 것이 아니다.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    /// 둘을 모두 담는 가장 작은 네모.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }
}

/// 보일 테이블.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagramScope {
    /// 스키마의 테이블 모두와, 외래 키로 이어진 다른 스키마의 테이블.
    Schema,
    /// 이 테이블과, 외래 키로 바로 이어진 테이블.
    Table(Box<str>),
}

/// 상자에 보일 열.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShownColumns {
    /// 모든 열.
    #[default]
    All,
    /// 기본 키, 외래 키, 외래 키가 가리키는 열.
    Keys,
    /// 테이블 이름만.
    NameOnly,
}

/// 열이 키인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagramKey {
    /// 기본 키.
    Primary,
    /// 외래 키.
    Foreign,
    /// 기본 키이면서 외래 키.
    PrimaryForeign,
    /// 키가 아니다.
    None,
}

impl DiagramKey {
    /// 열 이름 앞에 보일 표시.
    #[must_use]
    pub fn mark(self) -> &'static str {
        match self {
            Self::Primary => "PK",
            Self::Foreign => "FK",
            Self::PrimaryForeign => "PF",
            Self::None => "",
        }
    }
}

/// 상자의 열 한 줄. 글은 상자의 너비에 맞게 줄여 두었다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramRow {
    /// 열 이름.
    pub name: Arc<str>,
    /// 타입. 자리가 없으면 비어 있다.
    pub type_name: Arc<str>,
    /// 키인지.
    pub key: DiagramKey,
}

/// 테이블이 그림의 스키마에 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagramPlace {
    /// 이 스키마의 테이블.
    Inside,
    /// 다른 스키마의 테이블이거나 찾지 못한 테이블. 외래 키에 든 열만 안다.
    Outside,
}

/// 테이블 상자 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagramTable {
    /// 스키마의 원래 이름.
    pub schema: Box<str>,
    /// 테이블의 원래 이름.
    pub name: Box<str>,
    /// 이 스키마의 테이블인지.
    pub place: DiagramPlace,
    /// 머리에 보일 이름. 너비에 맞게 줄여 두었다. 다른 스키마의 테이블은 `스키마.이름`이다.
    pub title: Arc<str>,
    /// 보일 열.
    pub rows: Vec<DiagramRow>,
    /// 너무 많아 보이지 않는 열의 수. 0이 아니면 마지막 줄 자리를 비워 둔다.
    pub hidden: usize,
    /// 자리.
    pub rect: DiagramRect,
}

impl DiagramTable {
    /// `row`번째 줄의 가운데 높이. 보이지 않는 열이면 머리의 가운데다.
    #[must_use]
    pub fn row_middle(&self, row: Option<usize>) -> f32 {
        self.rect.y
            + row.map_or(DIAGRAM_HEADER_HEIGHT / 2., |row| {
                DIAGRAM_HEADER_HEIGHT + DIAGRAM_ROW_HEIGHT * (count(row) + 0.5)
            })
    }
}

/// 외래 키 하나의 선. 복합 키는 첫 열에서 나온다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagramLink {
    /// 외래 키를 가진 테이블([`Diagram::tables`]의 번호).
    pub from: usize,
    /// 가리키는 테이블.
    pub to: usize,
    /// 가진 쪽의 줄. 보이지 않으면 `None`이다.
    pub from_row: Option<usize>,
    /// 가리키는 쪽의 줄.
    pub to_row: Option<usize>,
    /// 세로로 지나는 길의 번호. 같은 열을 가리키는 선은 같은 길을 쓴다.
    lane: u8,
}

/// 배치한 그림.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Diagram {
    /// 테이블. 이 스키마의 테이블이 이름순으로 먼저 온다.
    pub tables: Vec<DiagramTable>,
    /// 외래 키.
    pub links: Vec<DiagramLink>,
}

impl Diagram {
    /// `schema`의 `map`에서 `scope`의 테이블을 골라 배치한다. 같은 것을 주면 같은 그림이다.
    ///
    /// 테이블이 수천 개면 오래 걸릴 수 있으니 UI 스레드에서 부르지 않는다.
    #[must_use]
    pub fn new(map: &SchemaMap, schema: &str, scope: &DiagramScope, columns: ShownColumns) -> Self {
        let picked = Picked::new(map, schema, scope);
        let (mut tables, rows): (Vec<_>, Vec<_>) = picked
            .tables
            .iter()
            .map(|source| source.boxed(columns))
            .unzip();
        let links = picked.links(&rows);
        layout::place(&mut tables, &links);
        Self { tables, links }
    }

    /// `index`번째 테이블을 옮긴다.
    pub fn move_table(&mut self, index: usize, dx: f32, dy: f32) {
        if let Some(table) = self.tables.get_mut(index) {
            table.rect.x += dx;
            table.rect.y += dy;
        }
    }

    /// 상자를 모두 담는 네모. 테이블이 없으면 `None`이다.
    #[must_use]
    pub fn bounds(&self) -> Option<DiagramRect> {
        self.tables
            .iter()
            .map(|table| table.rect)
            .reduce(|all, rect| all.union(&rect))
    }

    /// `point`에 있는 테이블. 겹쳤으면 나중에 그리는 것이다.
    #[must_use]
    pub fn table_at(&self, point: DiagramPoint) -> Option<usize> {
        self.tables
            .iter()
            .rposition(|table| table.rect.contains(point))
    }

    /// `link`의 선이 지나는 점.
    #[must_use]
    pub fn path(&self, link: &DiagramLink) -> LinkPath {
        route::path(link, &self.tables[link.from], &self.tables[link.to])
    }

    /// `index`번째 테이블이 가리키는 테이블들과, 그 테이블을 가리키는 테이블들. 저마다 한 번씩만 번호순으로 담는다. 자기 자신도
    /// 든다.
    #[must_use]
    pub fn neighbours(&self, index: usize) -> (Vec<usize>, Vec<usize>) {
        let sorted = |mut found: Vec<usize>| {
            found.sort_unstable();
            found.dedup();
            found
        };
        let targets = self.links.iter().filter(|link| link.from == index);
        let sources = self.links.iter().filter(|link| link.to == index);
        (
            sorted(targets.map(|link| link.to).collect()),
            sorted(sources.map(|link| link.from).collect()),
        )
    }
}

/// 테이블의 스키마와 이름.
type TableName<'a> = (&'a str, &'a str);

/// 보이는 열의 이름마다 줄 번호.
type RowNumbers<'a> = HashMap<&'a str, usize>;

/// 그림에 넣을 테이블 하나의 원래 정보.
struct Source<'a> {
    name: TableName<'a>,
    /// 이 스키마의 테이블이면 그 열.
    table: Option<&'a MappedTable>,
    /// 외래 키에 든 열. 가진 쪽과 가리키는 쪽 모두다.
    foreign: HashSet<&'a str>,
    linked: HashSet<&'a str>,
    /// 다른 스키마의 테이블이면 외래 키에 든 열. 나온 순서다.
    outside: Vec<&'a str>,
}

/// 그림에 넣을 것.
struct Picked<'a> {
    tables: Vec<Source<'a>>,
    index: HashMap<TableName<'a>, usize>,
    map: &'a SchemaMap,
}

impl<'a> Picked<'a> {
    fn new(map: &'a SchemaMap, schema: &'a str, scope: &'a DiagramScope) -> Self {
        let ends = || {
            map.links.iter().map(|link| {
                let from: TableName<'a> = (&link.schema, &link.table);
                let to: TableName<'a> = (&link.target.schema, &link.target.relation);
                (from, to)
            })
        };
        // 테이블 하나를 볼 때 보일 것. 스키마를 볼 때는 `None`이다.
        let near: Option<HashSet<TableName<'a>>> = match scope {
            DiagramScope::Schema => None,
            DiagramScope::Table(name) => {
                let center: TableName<'a> = (schema, name);
                let mut near = HashSet::from([center]);
                for (from, to) in ends() {
                    if from == center {
                        near.insert(to);
                    }
                    if to == center {
                        near.insert(from);
                    }
                }
                Some(near)
            }
        };
        let shown = |name: &TableName<'a>| near.as_ref().is_none_or(|near| near.contains(name));

        let mut picked = Self {
            tables: Vec::new(),
            index: HashMap::new(),
            map,
        };
        for table in &map.tables {
            let name: TableName<'a> = (schema, &table.name);
            if shown(&name) {
                picked.add(name, Some(table));
            }
        }
        let mut outside: Vec<TableName<'a>> = ends()
            .flat_map(|(from, to)| [from, to])
            .filter(|name| shown(name) && !picked.index.contains_key(name))
            .collect();
        outside.sort_unstable();
        outside.dedup();
        for name in outside {
            picked.add(name, None);
        }
        for (link, (from, to)) in map.links.iter().zip(ends()) {
            let (Some(&from), Some(&to)) = (picked.index.get(&from), picked.index.get(&to)) else {
                continue;
            };
            picked.tables[from].use_columns(&link.columns, true);
            picked.tables[to].use_columns(&link.target.columns, false);
        }
        picked
    }

    fn add(&mut self, name: TableName<'a>, table: Option<&'a MappedTable>) {
        self.index.insert(name, self.tables.len());
        self.tables.push(Source {
            name,
            table,
            foreign: HashSet::new(),
            linked: HashSet::new(),
            outside: Vec::new(),
        });
    }

    /// 두 끝이 모두 보이는 외래 키의 선. `rows`는 테이블마다 보이는 열의 줄 번호다.
    fn links(&self, rows: &[RowNumbers<'_>]) -> Vec<DiagramLink> {
        let row_of = |table: usize, columns: &[Box<str>]| {
            columns
                .first()
                .and_then(|column| rows[table].get(&**column))
                .copied()
        };
        let mut lanes: HashMap<(usize, Option<usize>), usize> = HashMap::new();
        self.map
            .links
            .iter()
            .filter_map(|link| {
                let from = *self.index.get(&(&*link.schema, &*link.table))?;
                let target = &link.target;
                let to = *self.index.get(&(&*target.schema, &*target.relation))?;
                let to_row = row_of(to, &target.columns);
                let next = lanes.len();
                let lane = *lanes.entry((to, to_row)).or_insert(next);
                Some(DiagramLink {
                    from,
                    to,
                    from_row: row_of(from, &link.columns),
                    to_row,
                    lane: u8::try_from(lane % route::LANES).unwrap_or(0),
                })
            })
            .collect()
    }
}

/// 상자에 넣을 열 하나.
struct Column<'a> {
    name: &'a str,
    type_name: &'a str,
    key: DiagramKey,
    linked: bool,
}

impl<'a> Source<'a> {
    fn use_columns(&mut self, columns: &'a [Box<str>], foreign: bool) {
        for column in columns {
            if foreign {
                self.foreign.insert(column);
            }
            if self.linked.insert(column) && self.table.is_none() {
                self.outside.push(column);
            }
        }
    }

    fn columns(&self) -> Vec<Column<'a>> {
        let column = |name: &'a str, type_name: &'a str, primary: bool| Column {
            name,
            type_name,
            key: match (primary, self.foreign.contains(name)) {
                (true, true) => DiagramKey::PrimaryForeign,
                (true, false) => DiagramKey::Primary,
                (false, true) => DiagramKey::Foreign,
                (false, false) => DiagramKey::None,
            },
            linked: self.linked.contains(name),
        };
        match self.table {
            Some(table) => table
                .columns
                .iter()
                .map(|meta: &ColumnMeta| {
                    column(&meta.name, &meta.type_name, meta.key == ColumnKey::Primary)
                })
                .collect(),
            None => self
                .outside
                .iter()
                .map(|name| column(name, "", false))
                .collect(),
        }
    }

    /// 보일 열과 보이지 않는 열의 수.
    fn shown_columns(&self, shown: ShownColumns) -> (Vec<Column<'a>>, usize) {
        let is_key = |column: &Column<'_>| column.linked || column.key != DiagramKey::None;
        let mut columns = self.columns();
        match shown {
            ShownColumns::All => {}
            ShownColumns::Keys => columns.retain(is_key),
            ShownColumns::NameOnly => columns.clear(),
        }
        if columns.len() <= MAX_ROWS {
            return (columns, 0);
        }
        let hidden = columns.len() - MAX_ROWS;
        // 키를 먼저 남기고, 남은 자리를 앞의 열로 채운다.
        let keys = columns.iter().filter(|column| is_key(column)).count();
        let (mut keys_left, mut plain_left) = (keys.min(MAX_ROWS), MAX_ROWS.saturating_sub(keys));
        columns.retain(|column| {
            let left = if is_key(column) {
                &mut keys_left
            } else {
                &mut plain_left
            };
            let keep = *left > 0;
            *left = left.saturating_sub(1);
            keep
        });
        (columns, hidden)
    }

    /// 자리를 정하지 않은 상자와, 보이는 열의 줄 번호.
    fn boxed(&self, shown: ShownColumns) -> (DiagramTable, RowNumbers<'a>) {
        let (schema, name) = self.name;
        let place = if self.table.is_some() {
            DiagramPlace::Inside
        } else {
            DiagramPlace::Outside
        };
        let title = match place {
            DiagramPlace::Inside => display_label(name, NAME_CHARS),
            DiagramPlace::Outside => display_label(&format!("{schema}.{name}"), NAME_CHARS),
        };
        let (columns, hidden) = self.shown_columns(shown);
        let texts: Vec<(String, String)> = columns
            .iter()
            .map(|column| {
                let type_name = display_label(column.type_name, NAME_CHARS);
                (
                    display_label(column.name, NAME_CHARS),
                    fit(&type_name, MAX_TYPE_WIDTH),
                )
            })
            .collect();
        let padding = DIAGRAM_PADDING * 2.;
        // 머리의 글은 굵어서 조금 넓다.
        let title_width = text_width(&title) * 1.08 + padding;
        let row_width = |(name, type_name): &(String, String)| {
            let gap = if type_name.is_empty() { 0. } else { TYPE_GAP };
            DIAGRAM_MARK_WIDTH + text_width(name) + gap + text_width(type_name) + padding
        };
        let width = texts
            .iter()
            .map(row_width)
            .fold(title_width, f32::max)
            .clamp(MIN_WIDTH, MAX_WIDTH)
            .ceil();
        let rows: Vec<DiagramRow> = columns
            .iter()
            .zip(texts)
            .map(|(column, (name, type_name))| {
                let room = width - padding - DIAGRAM_MARK_WIDTH;
                let name = fit(&name, room);
                let left = room - text_width(&name) - TYPE_GAP;
                DiagramRow {
                    type_name: fit(&type_name, left).into(),
                    name: name.into(),
                    key: column.key,
                }
            })
            .collect();
        let lines = rows.len() + usize::from(hidden > 0);
        let table = DiagramTable {
            schema: schema.into(),
            name: name.into(),
            place,
            title: fit(&title, (width - padding) / 1.08).into(),
            rect: DiagramRect {
                x: 0.,
                y: 0.,
                width,
                height: DIAGRAM_HEADER_HEIGHT
                    + DIAGRAM_ROW_HEIGHT * count(lines)
                    + if lines > 0 { BOTTOM_GAP } else { 0. },
            },
            rows,
            hidden,
        };
        let numbers = columns
            .iter()
            .enumerate()
            .map(|(row, column)| (column.name, row))
            .collect();
        (table, numbers)
    }
}

/// `text`를 [`DIAGRAM_FONT_SIZE`]로 그릴 때의 너비 어림.
#[must_use]
pub fn text_width(text: &str) -> f32 {
    text.chars().map(char_width).sum::<f32>() * DIAGRAM_FONT_SIZE
}

/// 글자 하나의 너비를 글자 크기로 나눈 값.
fn char_width(ch: char) -> f32 {
    match ch {
        'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.32,
        'f' | 't' | 'r' | '(' | ')' | '[' | ']' | ' ' | '-' | '/' => 0.42,
        'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.95,
        'A'..='Z' => 0.72,
        '\u{0300}'..='\u{036F}' | '\u{200B}'..='\u{200D}' | '\u{FE00}'..='\u{FE0F}' => 0.,
        '\0'..='\u{10FF}' | '\u{1200}'..='\u{2E7F}' => 0.6,
        _ => 1.02,
    }
}

/// `text`를 `width`에 들어가게 뒤를 줄이고 `…`를 붙인다. 한 글자도 들어가지 않으면 비어 있다.
fn fit(text: &str, width: f32) -> String {
    const MORE: &str = "…";
    if text_width(text) <= width {
        return text.to_owned();
    }
    let mut left = width - text_width(MORE);
    let mut shown: String = text
        .graphemes(true)
        .take_while(|cluster| {
            left -= text_width(cluster);
            left >= 0.
        })
        .collect();
    if shown.is_empty() {
        return shown;
    }
    shown.push_str(MORE);
    shown
}

/// 줄이나 상자의 수를 길이 계산에 쓴다.
fn count(number: usize) -> f32 {
    f32::from(u16::try_from(number).unwrap_or(u16::MAX))
}
