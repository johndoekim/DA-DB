//! 연결된 행 목록 창(#158). 고른 행과 외래 키로 이어진 테이블을 한 줄씩 보이고, 고르면 그 행들을 여는 SQL을 넘긴다.
//!
//! 열 수 없는 줄(값이 NULL, 결과에 없는 열)도 이유와 함께 흐리게 보인다. 외래 키가 있는데 목록에 없으면 앱이 놓친 것으로
//! 보이기 때문이다.

use dadb_core::{
    EditRelation, Link, LinkDirection, LinkedRelation, SqlDialect, Text, UtcOffsetSource, Value,
    tr, tr_format,
};
use gpui_kit::{App, Entity, SharedString, Window, px};

use crate::language::width_by_language;
use crate::pick_list::{CellStyle, CellWidth, PickCell, PickList, PickRow, open_pick_list};

/// 창의 제목.
pub const TITLE: Text = Text::new("연결된 행 열기", "Open related rows");

/// 연결된 행을 여는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenLinked {
    /// 새 탭의 이름(테이블 이름).
    pub name: SharedString,
    /// 실행할 SQL.
    pub sql: SharedString,
}

/// `links`를 목록의 줄로 만든다: 방향, 저쪽 테이블, 조건이나 열 수 없는 이유. `values`는 고른 행의 값, `cell`은 고른 결과
/// 열이다.
pub fn linked_rows(
    table: &LinkedRelation,
    links: &[Link],
    values: &[Option<Value>],
    cell: usize,
    dialect: SqlDialect,
    zone: &dyn UtcOffsetSource,
) -> Vec<PickRow<OpenLinked>> {
    links
        .iter()
        .map(|link| {
            let read = |col: usize| values.get(col)?.as_ref();
            let (detail, value) = match link.values(&table.columns, cell, dialect, read) {
                Ok(values) => (
                    link.condition(&values, dialect, zone),
                    Some(OpenLinked {
                        name: SharedString::from(link.relation.relation.to_string()),
                        sql: link.select_sql(&values, dialect, zone).into(),
                    }),
                ),
                Err(gap) => (gap.to_string(), None),
            };
            let cells = vec![
                PickCell {
                    text: direction_text(link.direction).into(),
                    width: CellWidth::Fixed(width_by_language(76., 92.)),
                    style: CellStyle::Note,
                },
                PickCell {
                    text: shown_name(&link.relation, &table.relation).into(),
                    width: CellWidth::Fixed(px(170.)),
                    style: CellStyle::Main,
                },
                PickCell {
                    text: detail.into(),
                    width: CellWidth::Fill,
                    style: CellStyle::Small,
                },
            ];
            PickRow { cells, value }
        })
        .collect()
}

/// 목록에 보일 테이블 이름. 고른 행의 테이블과 스키마가 다를 때만 스키마를 붙인다.
fn shown_name(relation: &EditRelation, from: &EditRelation) -> String {
    if relation.schema == from.schema {
        relation.relation.to_string()
    } else {
        format!("{}.{}", relation.schema, relation.relation)
    }
}

fn direction_text(direction: LinkDirection) -> &'static str {
    match direction {
        LinkDirection::Target => tr!("가리키는 행", "References"),
        LinkDirection::Referencing => tr!("참조하는 행", "Referenced by"),
    }
}

/// `view`를 창으로 띄운다. `from`은 고른 행의 테이블 이름이다.
pub fn open_linked_rows(
    window: &mut Window,
    cx: &mut App,
    from: &str,
    view: &Entity<PickList<OpenLinked>>,
) {
    let note = tr_format!(
        "{from}의 이 행과 외래 키로 연결된 행입니다",
        "Rows connected to this {from} row by a foreign key"
    );
    open_pick_list(TITLE.get(), note.into(), view, window, cx);
}
