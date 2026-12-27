//! 다른 곳의 표. 관계마다 한 줄이고, 그 아래에 다른 곳이 한 줄씩 온다.

use std::sync::Arc;

use dadb_core::{Change, PartNames, Presence, RelationDiff, SchemaDiff, plural, tr, tr_format};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClipboardItem, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Stateful, Styled as _, WeakEntity, Window, div, px,
};

use super::{CompareEvent, CompareView, SIDES};
use crate::panel_rows::relation_kind_text;

const NAME_WIDTH: Pixels = px(320.);
const VALUE_WIDTH: Pixels = px(360.);
/// 다른 곳을 관계의 이름보다 들여쓰는 너비.
const INDENT: Pixels = px(20.);

/// 표의 한 줄.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Row {
    /// `SchemaDiff::relations`의 차례.
    relation: usize,
    /// 그 관계의 `changes`의 차례. 관계의 줄이면 없다.
    change: Option<usize>,
}

pub(super) struct DiffDelegate {
    diff: Arc<SchemaDiff>,
    titles: [String; 2],
    rows: Vec<Row>,
    view: WeakEntity<CompareView>,
}

impl DiffDelegate {
    pub fn new(
        diff: Arc<SchemaDiff>,
        titles: [String; 2],
        names: PartNames,
        view: WeakEntity<CompareView>,
    ) -> Self {
        let mut delegate = Self {
            diff,
            titles,
            rows: Vec::new(),
            view,
        };
        delegate.show(names);
        delegate
    }

    /// 보일 줄을 다시 만든다.
    pub fn show(&mut self, names: PartNames) {
        self.rows.clear();
        for (relation, found) in self.diff.relations.iter().enumerate() {
            let shown = |change: &Change| names == PartNames::Shown || !change.is_part_name();
            let before = self.rows.len();
            self.rows.push(Row {
                relation,
                change: None,
            });
            let changes = found.changes.iter().enumerate();
            self.rows.extend(
                changes
                    .filter(|(_, change)| shown(change))
                    .map(|(at, _)| Row {
                        relation,
                        change: Some(at),
                    }),
            );
            // 이름만 다른 제약뿐이면 같은 것이다.
            if found.presence() == Presence::Both && self.rows.len() == before + 1 {
                self.rows.truncate(before);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// `row`번째 줄의 관계.
    pub fn relation(&self, row: usize) -> Option<&RelationDiff> {
        self.diff.relations.get(self.rows.get(row)?.relation)
    }

    /// `row`번째 줄의 다른 곳. 관계의 줄이면 `None`이다.
    pub fn change(&self, row: usize) -> Option<&Change> {
        self.relation(row)?.changes.get(self.rows.get(row)?.change?)
    }

    /// `row`번째 줄 아래에 보이는 다른 곳의 수.
    fn shown_changes(&self, row: usize) -> usize {
        let Some(relation) = self.rows.get(row).map(|row| row.relation) else {
            return 0;
        };
        let after = self.rows.iter().skip(row + 1);
        after.take_while(|row| row.relation == relation).count()
    }

    fn text(&self, row: usize, col: usize) -> Option<String> {
        let relation = self.relation(row)?;
        if let Some(change) = self.change(row) {
            return match col {
                0 => Some(change.label()),
                _ => change.previews().into_iter().nth(col - 1),
            };
        }
        match (relation.presence(), col) {
            (Presence::Both, 0) => {
                let changes = self.shown_changes(row);
                let places_en = plural(changes, "difference", "differences");
                Some(tr_format!(
                    "{} (다른 곳 {changes}개)",
                    "{} ({changes} {places_en})",
                    relation_text(relation)
                ))
            }
            (_, 0) => Some(relation_text(relation)),
            (Presence::Both, _) => None,
            _ => Some(presence_text(relation.sides.get(col - 1)?.as_ref())),
        }
    }
}

/// 관계의 종류와 이름.
pub(super) fn relation_text(relation: &RelationDiff) -> String {
    relation.shown().map_or_else(String::new, |info| {
        format!("{} {}", relation_kind_text(info.kind), info.name)
    })
}

/// 한쪽에 있는지.
fn presence_text<T>(side: Option<&T>) -> String {
    match side {
        Some(_) => tr!("있음", "Present"),
        None => tr!("없음", "None"),
    }
    .to_owned()
}

impl TableDelegate for DiffDelegate {
    fn columns_count(&self, _: &App) -> usize {
        1 + self.titles.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let side = col_ix
            .checked_sub(1)
            .and_then(|side| Some((SIDES.get(side)?, self.titles.get(side)?)));
        match side {
            Some((name, title)) => {
                Column::new(format!("compare-{col_ix}"), format!("{name}: {title}"))
                    .width(VALUE_WIDTH)
            }
            None => Column::new("compare-0", tr!("다른 곳", "Difference"))
                .width(NAME_WIDTH)
                // 옆으로 넘겨도 무엇의 값인지 보인다.
                .fixed_left(),
        }
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let heading = self.change(row_ix).is_none();
        div()
            .id(("compare-row", row_ix))
            .when(heading, |row| row.font_weight(FontWeight::SEMIBOLD))
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let text = SharedString::from(self.text(row_ix, col_ix).unwrap_or_default());
        let missing = match (self.change(row_ix), col_ix.checked_sub(1)) {
            (Some(change), Some(side)) => change.values.get(side).is_some_and(Option::is_none),
            (None, Some(side)) => self
                .relation(row_ix)
                .and_then(|relation| relation.sides.get(side))
                .is_some_and(Option::is_none),
            (_, None) => false,
        };
        div()
            .overflow_hidden()
            .text_ellipsis()
            .when(col_ix == 0 && self.change(row_ix).is_some(), |cell| {
                cell.pl(INDENT)
            })
            .when(missing, |cell| cell.text_color(cx.theme().muted_foreground))
            .child(text)
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        self.text(row_ix, col_ix).map(Into::into)
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.text(row_ix, col_ix).unwrap_or_default()
    }

    /// 두 쪽의 DDL 열기와 이름 복사.
    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let (Some(relation), Some(view)) = (self.relation(row_ix), self.view.upgrade()) else {
            return menu;
        };
        let menu = (0..SIDES.len()).fold(menu, |menu, side| {
            let request = view.read(cx).ddl_request(relation, side, cx);
            let view = self.view.clone();
            menu.item(
                PopupMenuItem::new(ddl_label(side))
                    .disabled(request.is_none())
                    .on_click(move |_, _, cx| {
                        if let Some(request) = request.clone() {
                            view.update(cx, |_, cx| cx.emit(CompareEvent::Inspect(request)))
                                .ok();
                        }
                    }),
            )
        });
        let name = relation.name().to_owned();
        menu.separator()
            .item(
                PopupMenuItem::new(tr!("이름 복사", "Copy name")).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
                }),
            )
    }
}

/// `side`쪽의 DDL을 여는 메뉴와 단추의 글.
pub(super) fn ddl_label(side: usize) -> &'static str {
    if side == 0 {
        tr!("기준의 DDL 보기", "View base DDL")
    } else {
        tr!("대상의 DDL 보기", "View target DDL")
    }
}
