//! 다른 연결로 복사하는 창의 그리기(#170).

use dadb_config::ConnectionTag;
use dadb_core::{ColumnKind, CopyBlock, CopyFit, tr, tr_format};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::Select;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
};

use super::{Arranged, CopyForm, CopyWhat, Names};
use crate::choice::{LABEL_WIDTH, NameSelect};
use crate::confirm_dialog::production_tag;
use crate::dialog_style::dialog_body;
use crate::transfer::{
    Asked, Stage, Tone, TransferForm as _, place_line, render_columns, render_notes,
    render_problem, render_stage, setup_notes,
};

impl CopyForm {
    /// 보내는 곳: 연결과 테이블이나 문장의 첫 줄.
    fn render_source(&self, cx: &App) -> impl IntoElement + use<> {
        let connection = &self.source.connection;
        let what = match &self.source.what {
            CopyWhat::Table { schema, relation } => format!("{schema}.{relation}"),
            CopyWhat::Query(query) => {
                let shown = query.recorded.as_ref().unwrap_or(&query.sql);
                shown.split_whitespace().collect::<Vec<_>>().join(" ")
            }
        };
        row(tr!("보내는 곳", "From")).child(place_line(
            ("copy-source", "copy-source-tag"),
            ConnectionTag::Untagged,
            format!("{connection} · {what}"),
            cx,
        ))
    }

    /// 받는 곳. 고르는 화면에서는 상자들이 보인다.
    fn render_place(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let place = self.place()?;
        let (schema, relation) = (self.schemas.chosen()?, self.relations.chosen()?);
        let text = format!("{} · {schema}.{relation}", place.connection);
        let line = place_line(("copy-target", "copy-target-tag"), place.tag, text, cx);
        Some(row(tr!("받는 곳", "To")).child(line))
    }

    fn render_choices(&self, cx: &App) -> impl IntoElement + use<> {
        let production = self
            .place()
            .is_some_and(|place| place.tag == ConnectionTag::Production);
        let label = tr!("받는 연결", "To connection");
        v_flex()
            .gap_2()
            .child(
                row(label)
                    .child(div().flex_1().min_w_0().child(choice(
                        "copy-connection",
                        label,
                        &self.place_select,
                        false,
                    )))
                    .when(production, |line| {
                        line.child(production_tag("copy-production", cx))
                    }),
            )
            .child(names_row(
                ("copy-schema", tr!("스키마", "Schema")),
                &self.schemas,
                cx,
            ))
            .child(names_row(
                ("copy-table", tr!("테이블", "Table")),
                &self.relations,
                cx,
            ))
    }

    /// `column`번째 열에 이은 열의 형식과 옮기는 방법.
    pub(super) fn render_fit(&self, column: usize, cx: &App) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let Some((field, fit)) = self.fit(column) else {
            return vec![
                div().flex_1().into_any_element(),
                div().flex_1().into_any_element(),
            ];
        };
        let from = Label::new(SharedString::from(&*field.type_name))
            .id(("copy-type", column))
            .text_color(muted)
            .truncate();
        let how = match fit {
            CopyFit::Same => Label::new(tr!("그대로", "As is")).text_color(muted),
            CopyFit::Converted => Label::new(tr!("변환해서", "Converted")),
            CopyFit::Blocked(block) => Label::new(block_text(block)).text_color(danger),
        };
        let how = how.id(("copy-how", column)).truncate();
        let cell = |id: &'static str| div().id((id, column)).flex_1().min_w_0().text_xs();
        let mut how_cell = cell("copy-how-cell").child(how);
        if let CopyFit::Blocked(block) = fit {
            how_cell = how_cell
                .tooltip(move |window, cx| Tooltip::new(block_text(block)).build(window, cx));
        }
        vec![
            cell("copy-type-cell").child(from).into_any_element(),
            how_cell.into_any_element(),
        ]
    }

    /// 시작하기 전에 알릴 것.
    fn notes(&self) -> Vec<(Tone, String)> {
        let mut notes = Vec::new();
        if self.places.is_empty() {
            let none = tr!(
                "받을 수 있는 다른 연결이 없습니다. 먼저 다른 데이터베이스에 연결하세요. 같은 연결 안에서는 \
                 INSERT … SELECT를 쓰세요",
                "There is no other connection to copy to. Connect to another database first. \
                 Within one connection, use INSERT … SELECT"
            );
            notes.push((Tone::Warning, none.to_owned()));
        }
        if !self.read_only.is_empty() {
            let names = self.read_only.join(", ");
            notes.push((
                Tone::Plain,
                tr_format!(
                    "읽기 전용이라 고를 수 없는 연결: {names}",
                    "Connections you cannot choose because they are read-only: {names}"
                ),
            ));
        }
        if self.target.ready().is_some() {
            notes.extend(self.column_notes());
        }
        if let CopyWhat::Query(query) = &self.source.what {
            let again = tr!(
                "문장을 다시 실행해 모든 행을 복사합니다. 그사이 데이터가 바뀌었으면 화면의 행과 다를 수 있습니다",
                "The statement runs again and all rows are copied. They can differ from the rows \
                 on screen if the data has changed"
            );
            notes.push((Tone::Plain, again.to_owned()));
            if query.arranged == Arranged::InApp {
                let ignored = tr!(
                    "결과 표에서 건 필터와 정렬, 숨긴 열은 적용하지 않습니다",
                    "Filters, sorting, and hidden columns in the result table are not applied"
                );
                notes.push((Tone::Warning, ignored.to_owned()));
            }
        }
        let place = self.place();
        let closes = self.source.closes_open || place.is_some_and(|place| place.closes_open);
        if self.target.ready().is_some() {
            let stays = place.is_some_and(|place| place.stays_open);
            notes.extend(setup_notes(self, stays, closes));
        }
        notes
    }

    /// 열을 이은 것에 대해 알릴 것.
    fn column_notes(&self) -> Vec<(Tone, String)> {
        let mut notes = Vec::new();
        if self.reads.ready().is_some() && self.fields.iter().all(Option::is_none) {
            let none = tr!(
                "이름이 같은 열이 없습니다. 열마다 보내는 열을 고르세요",
                "No columns have the same name. Choose a source column for each column"
            );
            notes.push((Tone::Warning, none.to_owned()));
        }
        if self.is_blocked() {
            let blocked = tr!(
                "옮길 수 없는 열이 있습니다. 다른 열을 고르거나 넣지 않도록 바꾸세요",
                "Some columns cannot be copied. Choose another column or skip them"
            );
            notes.push((Tone::Warning, blocked.to_owned()));
        }
        // 시간대가 없는 시각이 시간대가 있는 열로 간다.
        let zoned = (0..self.fields.len()).any(|column| {
            self.fit(column).is_some_and(|(field, _)| {
                matches!(field.kind, ColumnKind::Date | ColumnKind::Timestamp)
                    && self.columns()[column].kind == ColumnKind::TimestampTz
            })
        });
        if zoned {
            let zone = tr!(
                "시간대가 없는 시각은 이 PC의 시간대로 읽습니다",
                "Times without a time zone are read in the time zone of this PC"
            );
            notes.push((Tone::Plain, zone.to_owned()));
        }
        notes
    }

    fn render_setup(&self, cx: &mut Context<Self>) -> AnyElement {
        let danger = cx.theme().danger;
        let failed = match &self.reads {
            Asked::Failed(reason) => Some(reason.clone()),
            _ => None,
        };
        dialog_body()
            .child(self.render_choices(cx))
            .children(failed.map(|reason| {
                Label::new(reason)
                    .id("copy-source-problem")
                    .text_color(danger)
            }))
            .children(render_columns(self, cx))
            .child(render_notes(self.notes(), cx))
            .children(render_problem(self.problem.as_ref(), cx))
            .into_any_element()
    }
}

/// 이름표가 앞에 있는 한 줄.
fn row(label: &'static str) -> gpui_kit::Div {
    h_flex()
        .gap_2()
        .items_center()
        .child(div().w(LABEL_WIDTH).flex_none().child(label))
}

fn choice(
    id: &'static str,
    label: &'static str,
    select: &Entity<NameSelect>,
    loading: bool,
) -> Select<gpui_kit::component::select::SearchableVec<crate::choice::Named>> {
    let placeholder = if loading {
        tr!("읽는 중…", "Loading…")
    } else {
        tr!("고르세요", "Choose one")
    };
    Select::new(select)
        .id(id)
        .accessibility_label(label)
        .placeholder(placeholder)
        .search_placeholder(tr!("이름으로 찾기", "Find by name"))
}

/// 서버에서 읽은 이름을 고르는 한 줄. 읽지 못했으면 까닭을 아래에 보인다.
fn names_row(
    (id, label): (&'static str, &'static str),
    names: &Names,
    cx: &App,
) -> impl IntoElement + use<> {
    let loading = matches!(names.list, Asked::Loading(_));
    let select = choice(id, label, &names.select, loading).disabled(names.list.ready().is_none());
    let failed = match &names.list {
        Asked::Failed(reason) => Some(
            Label::new(reason.clone())
                .id((id, 1_usize))
                .text_color(cx.theme().danger),
        ),
        _ => None,
    };
    v_flex()
        .gap_1()
        .child(row(label).child(div().flex_1().min_w_0().child(select)))
        .children(failed)
}

/// 옮길 수 없는 까닭.
fn block_text(block: CopyBlock) -> &'static str {
    match block {
        CopyBlock::Kinds => tr!(
            "옮길 수 없음: 두 형식 사이에 변환 규칙이 없습니다",
            "Cannot copy: there is no conversion between these types"
        ),
        CopyBlock::Unreadable => tr!(
            "옮길 수 없음: 앱이 값을 읽지 못하는 형식입니다",
            "Cannot copy: the app cannot read values of this type"
        ),
        CopyBlock::NeedsText => tr!(
            "옮길 수 없음: 쿼리에서 이 열을 ::text로 바꾸세요",
            "Cannot copy: convert this column with ::text in the query"
        ),
    }
}

impl Render for CopyForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target = match self.stage {
            Stage::Setup => None,
            Stage::Running(_) | Stage::Ended(_) => self.render_place(cx),
        };
        dialog_body()
            .child(self.render_source(cx))
            .children(target)
            .child(render_stage(self, cx, Self::render_setup))
    }
}
