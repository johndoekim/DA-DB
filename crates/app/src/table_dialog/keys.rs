//! 테이블 창의 제약과 인덱스 화면: 이미 있는 것을 지울지 고르고, 새로 만들 것을 더한다.

use std::ops::Range;
use std::sync::Arc;

use dadb_core::{
    ColumnId, ColumnKey, ColumnMeta, ConstraintKind, DraftProblem, ForeignDraft, ForeignPair,
    FragmentPlace, IndexKey, IndexKind, KeyDraft, KeySpec, ObjectDetail, ObjectInfo,
    ReferentialAction, SqlDialect, TableDraft, tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::select::Select;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
    uniform_list,
};

use super::{ROW_HEIGHT, SHOWN_ROWS, TableForm, failed, half, pair_row, typed_input};
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::choice::{LabelSelect, choice_select, name_select};
use crate::dialog_style::footer_gap;
use crate::inquiry::Answer;
use crate::panel_rows::object_detail_text;
use crate::server_names::{Names, holds_rows, names_row};
use crate::single_line::single_line_input;
use crate::transfer::Asked;

use super::NO_TREE_TEXT;

/// 열을 고르는 메뉴와 자리의 높이. 넘으면 스크롤한다.
const MENU_HEIGHT: gpui_kit::Pixels = px(320.);
const COLUMNS_HEIGHT: gpui_kit::Pixels = px(96.);

/// 고른 새 제약이나 인덱스와 그 칸들. 이미 있는 것은 고르지 않는다.
pub(super) struct KeyEditor {
    /// [`TableDraft::keys`]의 자리.
    selected: Option<usize>,
    name: Entity<InputState>,
    condition: Entity<InputState>,
    schemas: Names,
    relations: Names,
    /// 가리킬 테이블의 열.
    targets: Asked<Vec<ColumnMeta>>,
    /// 가리키는 행을 지울 때와 키를 바꿀 때.
    actions: [Entity<LabelSelect>; 2],
}

impl KeyEditor {
    pub fn new(
        dialect: SqlDialect,
        window: &mut Window,
        cx: &mut Context<TableForm>,
    ) -> (Self, Vec<Subscription>) {
        let (name, on_name) = typed_input(
            |form, text| {
                if let Some(key) = form.selected_key_mut() {
                    key.name = text;
                }
            },
            window,
            cx,
        );
        let (condition, on_condition) = typed_input(
            |form, text| {
                if let Some(KeyDraft {
                    spec: KeySpec::Check(condition),
                    ..
                }) = form.selected_key_mut()
                {
                    *condition = text;
                }
            },
            window,
            cx,
        );
        let (schemas, on_schema) = name_select(TableForm::choose_schema, window, cx);
        let (relations, on_relation) = name_select(TableForm::choose_relation, window, cx);
        let offered = ReferentialAction::offered(dialect);
        let first = Some(ReferentialAction::NoAction);
        let (on_delete, chose_delete) = choice_select(
            offered,
            first,
            ReferentialAction::sql,
            |form: &mut TableForm, action, _, cx| {
                form.change_foreign(|foreign| foreign.on_delete = action, cx);
            },
            window,
            cx,
        );
        let (on_update, chose_update) = choice_select(
            offered,
            first,
            ReferentialAction::sql,
            |form: &mut TableForm, action, _, cx| {
                form.change_foreign(|foreign| foreign.on_update = action, cx);
            },
            window,
            cx,
        );
        let editor = Self {
            selected: None,
            name,
            condition,
            schemas: Names::new(schemas),
            relations: Names::new(relations),
            targets: Asked::Idle,
            actions: [on_delete, on_update],
        };
        let subscriptions = vec![
            on_name,
            on_condition,
            on_schema,
            on_relation,
            chose_delete,
            chose_update,
        ];
        (editor, subscriptions)
    }

    pub fn withdraw(&mut self, cx: &mut gpui_kit::App) {
        self.schemas.list.withdraw(cx);
        self.relations.list.withdraw(cx);
        self.targets.withdraw(cx);
    }
}

/// 목록의 한 줄.
#[derive(Debug, Clone, Copy)]
enum KeyRow {
    /// 이미 있는 제약. 처음 구조의 자리다.
    Constraint(usize),
    /// 이미 있는 인덱스.
    Index(usize),
    /// 새로 만들 것.
    New(usize),
}

impl TableForm {
    fn selected_key(&self) -> Option<&KeyDraft> {
        self.draft.keys.get(self.keys.selected?)
    }

    fn selected_key_mut(&mut self) -> Option<&mut KeyDraft> {
        self.draft.keys.get_mut(self.keys.selected?)
    }

    fn foreign(&self) -> Option<&ForeignDraft> {
        match &self.selected_key()?.spec {
            KeySpec::Foreign(foreign) => Some(foreign),
            _ => None,
        }
    }

    fn change_foreign(&mut self, change: impl FnOnce(&mut ForeignDraft), cx: &mut Context<Self>) {
        if let Some(KeyDraft {
            spec: KeySpec::Foreign(foreign),
            ..
        }) = self.selected_key_mut()
        {
            change(foreign);
        }
        self.edited(cx);
    }

    fn add_key(&mut self, spec: KeySpec, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.keys.push(KeyDraft {
            name: String::new(),
            spec,
        });
        self.select_key(Some(self.draft.keys.len() - 1), window, cx);
        self.edited(cx);
    }

    fn remove_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.keys.selected.filter(|at| *at < self.draft.keys.len()) else {
            return;
        };
        self.draft.keys.remove(at);
        let next = self
            .draft
            .keys
            .len()
            .checked_sub(1)
            .map(|last| last.min(at));
        self.select_key(next, window, cx);
        self.edited(cx);
    }

    /// 새 제약이나 인덱스를 고르고 그 값으로 칸을 채운다.
    fn select_key(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.selected = at;
        self.keys.relations.clear(window, cx);
        self.keys.targets.withdraw(cx);
        let name = self.selected_key().map(|key| key.name.clone());
        let condition = match self.selected_key().map(|key| &key.spec) {
            Some(KeySpec::Check(condition)) => condition.clone(),
            _ => String::new(),
        };
        for (input, text) in [
            (&self.keys.name, name.unwrap_or_default()),
            (&self.keys.condition, condition),
        ] {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        if let Some(foreign) = self.foreign() {
            let chosen = [foreign.on_delete, foreign.on_update];
            let offered = ReferentialAction::offered(self.dialect());
            for (select, action) in self.keys.actions.iter().zip(chosen) {
                let index = offered.iter().position(|offered| *offered == action);
                select.update(cx, |select, cx| {
                    select.set_selected_index(index.map(IndexPath::new), window, cx);
                });
            }
            self.show_schemas(window, cx);
        }
        cx.notify();
    }

    fn ask<T>(
        &self,
        load: LoadTarget,
        answered: fn(&mut Self, LoadId, Answer, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Asked<T> {
        let catalog = self.catalog.clone();
        Asked::ask(catalog.as_ref(), load, NO_TREE_TEXT, answered, window, cx)
    }

    /// 외래 키가 가리킬 스키마를 고르게 한다. `SQLite`의 외래 키는 같은 파일 안만 가리키므로 고를 것이 없다.
    fn show_schemas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialect() == SqlDialect::Sqlite {
            self.load_relations(window, cx);
        } else if let Some(schemas) = self.keys.schemas.list.ready().cloned() {
            self.fill_schemas(schemas, window, cx);
        } else {
            self.keys.schemas.clear(window, cx);
            self.keys.schemas.list =
                self.ask(LoadTarget::Schemas, Self::schemas_arrived, window, cx);
        }
    }

    fn schemas_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.keys.schemas.list.waits_for(id) {
            return;
        }
        match answer {
            Ok(Loaded::Schemas(schemas)) => {
                let schemas = schemas.iter().map(|schema| Arc::from(&*schema.name));
                self.fill_schemas(schemas.collect(), window, cx);
            }
            Ok(_) => self.keys.schemas.fill(Vec::new(), None, window, cx),
            Err(error) => self.keys.schemas.list = failed(&error),
        }
        cx.notify();
    }

    fn fill_schemas(
        &mut self,
        schemas: Vec<Arc<str>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = self
            .foreign()
            .and_then(|foreign| schemas.iter().position(|name| **name == *foreign.schema));
        self.keys.schemas.fill(schemas, chosen, window, cx);
        self.load_relations(window, cx);
    }

    fn load_relations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.relations.clear(window, cx);
        self.keys.targets.withdraw(cx);
        let Some(schema) = self.foreign().map(|foreign| Arc::from(&*foreign.schema)) else {
            return;
        };
        let load = LoadTarget::Relations { schema };
        self.keys.relations.list = self.ask(load, Self::relations_arrived, window, cx);
    }

    fn relations_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.keys.relations.list.waits_for(id) {
            return;
        }
        match answer {
            Ok(Loaded::Relations(relations)) => {
                let tables: Vec<Arc<str>> = relations
                    .iter()
                    .filter(|relation| holds_rows(relation.kind))
                    .map(|relation| Arc::from(&*relation.name))
                    .collect();
                let chosen = self
                    .foreign()
                    .and_then(|foreign| tables.iter().position(|name| **name == *foreign.relation));
                self.keys.relations.fill(tables, chosen, window, cx);
                if chosen.is_some() {
                    self.load_targets(window, cx);
                }
            }
            Ok(_) => self.keys.relations.fill(Vec::new(), None, window, cx),
            Err(error) => self.keys.relations.list = failed(&error),
        }
        cx.notify();
    }

    fn load_targets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.targets.withdraw(cx);
        let Some(foreign) = self.foreign() else {
            return;
        };
        let load = LoadTarget::Columns {
            schema: Arc::from(&*foreign.schema),
            relation: Arc::from(&*foreign.relation),
        };
        self.keys.targets = self.ask(load, Self::targets_arrived, window, cx);
    }

    fn targets_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.keys.targets.waits_for(id) {
            return;
        }
        self.keys.targets = match answer {
            Ok(Loaded::Columns(columns)) => Asked::Ready(columns),
            Ok(_) => Asked::Ready(Vec::new()),
            Err(error) => failed(&error),
        };
        // 테이블을 막 골랐으면 그 기본 키를 가리키게 한다.
        if self
            .foreign()
            .is_some_and(|foreign| foreign.pairs.is_empty())
            && let Some(targets) = self.keys.targets.ready()
        {
            let pairs = primary_pairs(&self.draft, targets);
            self.change_foreign(|foreign| foreign.pairs = pairs, cx);
        }
        cx.notify();
    }

    fn choose_schema(&mut self, schema: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.schemas.chosen = Some(schema);
        let Some(name) = self.keys.schemas.chosen().cloned() else {
            return;
        };
        self.change_foreign(
            |foreign| {
                foreign.schema = name.to_string();
                foreign.relation.clear();
                foreign.pairs.clear();
            },
            cx,
        );
        self.load_relations(window, cx);
    }

    fn choose_relation(&mut self, relation: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.relations.chosen = Some(relation);
        let Some(name) = self.keys.relations.chosen().cloned() else {
            return;
        };
        self.change_foreign(
            |foreign| {
                foreign.relation = name.to_string();
                foreign.pairs.clear();
            },
            cx,
        );
        self.load_targets(window, cx);
    }

    /// 제약이나 인덱스의 열에 넣거나 뺀다. 넣는 차례가 키의 순서다.
    fn toggle_key_column(&mut self, id: ColumnId, cx: &mut Context<Self>) {
        if let Some(KeyDraft {
            spec: KeySpec::Unique(columns) | KeySpec::Index { columns, .. },
            ..
        }) = self.selected_key_mut()
        {
            match columns.iter().position(|column| *column == id) {
                Some(at) => {
                    columns.remove(at);
                }
                None => columns.push(id),
            }
        }
        self.edited(cx);
    }

    /// 이미 있는 것을 지우거나 남긴다.
    fn toggle_drop(&mut self, row: KeyRow, cx: &mut Context<Self>) {
        let (dropped, at) = match row {
            KeyRow::Constraint(at) => (&mut self.draft.dropped_constraints, at),
            KeyRow::Index(at) => (&mut self.draft.dropped_indexes, at),
            KeyRow::New(_) => return,
        };
        if !dropped.remove(&at) {
            dropped.insert(at);
        }
        self.edited(cx);
    }

    fn key_rows(&self) -> Vec<KeyRow> {
        let (constraints, indexes) = self.design().map_or((0, 0), |design| {
            (design.constraints.len(), design.indexes.len())
        });
        (0..constraints)
            .map(KeyRow::Constraint)
            .chain((0..indexes).map(KeyRow::Index))
            .chain((0..self.draft.keys.len()).map(KeyRow::New))
            .collect()
    }

    pub(super) fn render_keys(&self, cx: &mut Context<Self>) -> AnyElement {
        let (border, muted) = (cx.theme().border, cx.theme().muted_foreground);
        let rows = self.key_rows();
        let list = uniform_list(
            "design-keys",
            rows.len(),
            cx.processor(move |form: &mut Self, range: Range<usize>, _, cx| {
                range
                    .filter_map(|ix| form.render_key(*rows.get(ix)?, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .h(px(ROW_HEIGHT * f32::from(SHOWN_ROWS)));
        let locked = self.constraints_locked().then(|| {
            Label::new(tr!(
                "이 데이터베이스에서는 이미 있는 테이블의 제약을 바꿀 수 없습니다. 인덱스는 추가하고 삭제할 수 있습니다",
                "This database cannot change the constraints of an existing table. Indexes can be \
                 added and deleted"
            ))
            .id("design-keys-locked")
            .text_xs()
            .text_color(muted)
        });
        v_flex()
            .gap_2()
            .child(self.render_key_tools(cx))
            .child(
                div()
                    .border_1()
                    .border_color(border)
                    .rounded_sm()
                    .child(list),
            )
            .children(locked)
            .children(self.render_key_form(cx))
            .into_any_element()
    }

    fn render_key_tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let locked = self.constraints_locked();
        let schema = self.schema.to_string();
        let new: [(&'static str, &'static str, KeySpec, bool); 4] = [
            (
                "design-add-index",
                tr!("인덱스 추가", "Add index"),
                KeySpec::Index {
                    columns: Vec::new(),
                    kind: IndexKind::Plain,
                },
                false,
            ),
            (
                "design-add-unique",
                tr!("고유 제약 추가", "Add unique"),
                KeySpec::Unique(Vec::new()),
                locked,
            ),
            (
                "design-add-foreign",
                tr!("외래 키 추가", "Add foreign key"),
                KeySpec::Foreign(ForeignDraft {
                    schema,
                    ..ForeignDraft::default()
                }),
                locked,
            ),
            (
                "design-add-check",
                tr!("검사 제약 추가", "Add check"),
                KeySpec::Check(String::new()),
                locked,
            ),
        ];
        h_flex()
            .gap_2()
            .children(new.map(|(id, label, spec, disabled)| {
                Button::new(id)
                    .small()
                    .label(label)
                    .disabled(disabled)
                    .on_click(cx.listener(move |form, _, window, cx| {
                        form.add_key(spec.clone(), window, cx);
                    }))
            }))
            .child(footer_gap())
            .child(
                Button::new("design-remove-key")
                    .small()
                    .label(tr!("추가 취소", "Remove new"))
                    .disabled(self.selected_key().is_none())
                    .on_click(cx.listener(|form, _, window, cx| form.remove_key(window, cx))),
            )
    }

    fn render_key(&self, row: KeyRow, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = match row {
            KeyRow::New(at) => return self.render_new_key(at, cx),
            KeyRow::Constraint(at) | KeyRow::Index(at) => at,
        };
        let design = self.design()?;
        let (object, dropped, [id, name_id, detail_id]) = match row {
            KeyRow::Constraint(_) => (
                design.constraints.get(at)?,
                self.draft.dropped_constraints.contains(&at),
                [
                    "design-drop-constraint",
                    "design-constraint",
                    "design-constraint-detail",
                ],
            ),
            _ => (
                design.indexes.get(at)?,
                self.draft.dropped_indexes.contains(&at),
                ["design-drop-index", "design-index", "design-index-detail"],
            ),
        };
        let theme = cx.theme();
        let danger = theme.danger;
        let name = SharedString::from(object.name.as_deref().unwrap_or_default().to_owned());
        let detail = match &object.detail {
            // 이 목록에는 제약도 함께 있어 인덱스라고 적는다.
            ObjectDetail::Index { key, columns } => index_text(*key, &columns.join(", ")),
            detail => object_detail_text(detail).unwrap_or_default(),
        };
        let shown = if dropped {
            tr_format!("{name} · 삭제할 항목", "{name} · to be deleted")
        } else {
            name.to_string()
        };
        let label = if dropped {
            tr!("삭제 취소", "Keep")
        } else {
            tr!("삭제", "Delete")
        };
        // 기본 키는 열 화면에서 바꾼다.
        let action = (!is_primary(object)).then(|| {
            Button::new((id, at))
                .xsmall()
                .label(label)
                .accessibility_label(format!("{label}: {name}"))
                .disabled(matches!(row, KeyRow::Constraint(_)) && self.constraints_locked())
                .on_click(cx.listener(move |form, _, _, cx| form.toggle_drop(row, cx)))
        });
        Some(
            h_flex()
                .w_full()
                .h(px(ROW_HEIGHT))
                .px_3()
                .gap_2()
                .items_center()
                .child(
                    name_label((name_id, at), shown)
                        .when(dropped, |label| label.text_color(danger)),
                )
                .child(detail_label((detail_id, at), detail, cx))
                .children(action)
                .into_any_element(),
        )
    }

    fn render_new_key(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.draft.keys.get(at)?;
        let name = match (key.name.trim(), &key.spec) {
            ("", KeySpec::Index { .. }) => self.draft.index_name(key),
            ("", _) => tr!("(자동 이름)", "(automatic name)").to_owned(),
            (name, _) => name.to_owned(),
        };
        let about = described(&self.draft, &key.spec);
        let label = format!("{name} {about}");
        let warning = cx.theme().warning;
        Some(
            Button::new(("design-key", at))
                .ghost()
                .w_full()
                .h(px(ROW_HEIGHT))
                .px_3()
                .selected(self.keys.selected == Some(at))
                .accessibility_label(label)
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(name_label(("design-key-row", at), name))
                        .child(detail_label(("design-key-detail", at), about, cx))
                        .child(
                            Label::new(tr!("새 항목", "New"))
                                .id(("design-key-mark", at))
                                .flex_none()
                                .text_xs()
                                .text_color(warning),
                        ),
                )
                .on_click(cx.listener(move |form, _, window, cx| {
                    form.select_key(Some(at), window, cx);
                }))
                .into_any_element(),
        )
    }

    /// 고른 새 항목의 칸들.
    fn render_key_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.selected_key()?;
        let name = half(
            tr!("이름", "Name"),
            single_line_input(&self.keys.name)
                .id("design-key-name")
                .aria_label(tr!("제약이나 인덱스 이름", "Constraint or index name")),
        );
        let hint = Label::new(tr!(
            "이름을 비우면 자동으로 짓습니다",
            "Leave the name empty to get an automatic one"
        ))
        .flex_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground);
        let form = v_flex().gap_2().child(pair_row().child(name).child(hint));
        Some(
            match &key.spec {
                KeySpec::Unique(columns) => form.child(self.render_key_columns(columns, cx)),
                KeySpec::Index { columns, kind } => form
                    .child(self.render_key_columns(columns, cx))
                    .child(Self::render_unique(*kind, cx)),
                KeySpec::Check(_) => form.child(half(
                    tr!("조건", "Condition"),
                    single_line_input(&self.keys.condition)
                        .id("design-key-condition")
                        .aria_label(tr!("조건", "Condition")),
                )),
                KeySpec::Foreign(foreign) => form.child(self.render_foreign(foreign, cx)),
            }
            .into_any_element(),
        )
    }

    fn render_unique(kind: IndexKind, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        Checkbox::new("design-index-unique")
            .label(tr!(
                "같은 값이 두 번 들어오지 못하게 막기(고유)",
                "Reject duplicate values (unique)"
            ))
            .checked(kind == IndexKind::Unique)
            .on_click(cx.listener(|form, checked: &bool, _, cx| {
                let chosen = if *checked {
                    IndexKind::Unique
                } else {
                    IndexKind::Plain
                };
                if let Some(KeyDraft {
                    spec: KeySpec::Index { kind, .. },
                    ..
                }) = form.selected_key_mut()
                {
                    *kind = chosen;
                }
                form.edited(cx);
            }))
    }

    /// 키에 넣을 열들. 고른 열에는 키에서의 차례를 붙인다.
    fn render_key_columns(
        &self,
        chosen: &[ColumnId],
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let boxes = self.draft.columns.iter().map(|column| {
            let id = column.id;
            let order = chosen.iter().position(|chosen| *chosen == id);
            let name = column.name.trim();
            let label = match order {
                Some(at) => format!("{}. {name}", at + 1),
                None => name.to_owned(),
            };
            Checkbox::new(("design-key-column", id.number()))
                .label(label)
                .checked(order.is_some())
                .on_click(cx.listener(move |form, _: &bool, _, cx| form.toggle_key_column(id, cx)))
        });
        v_flex()
            .gap_1()
            .child(tr!(
                "열(고른 순서대로)",
                "Columns (in the order you choose them)"
            ))
            .child(
                div()
                    .id("design-key-columns")
                    .max_h(COLUMNS_HEIGHT)
                    .overflow_y_scroll()
                    .child(h_flex().flex_wrap().gap_x_4().gap_y_1().children(boxes)),
            )
    }

    fn render_foreign(
        &self,
        foreign: &ForeignDraft,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let schema = (self.dialect() != SqlDialect::Sqlite).then(|| {
            let label = ("design-foreign-schema", tr!("대상 스키마", "To schema"));
            div()
                .flex_1()
                .min_w_0()
                .child(names_row(label, &self.keys.schemas, cx))
        });
        let table = ("design-foreign-table", tr!("대상 테이블", "To table"));
        let targets = match &self.keys.targets {
            Asked::Failed(reason) => Some(
                Label::new(reason.clone())
                    .id("design-foreign-problem")
                    .text_color(cx.theme().danger),
            ),
            _ => None,
        };
        let [on_delete, on_update] = &self.keys.actions;
        let action =
            |id, label, select| half(label, Select::new(select).id(id).accessibility_label(label));
        v_flex()
            .gap_2()
            .child(
                pair_row()
                    .children(schema)
                    .child(div().flex_1().min_w_0().child(names_row(
                        table,
                        &self.keys.relations,
                        cx,
                    ))),
            )
            .children(targets)
            .children((0..foreign.pairs.len()).map(|at| self.render_pair(at, foreign, cx)))
            .child(
                h_flex().child(
                    Button::new("design-add-pair")
                        .small()
                        .label(tr!("짝지을 열 추가", "Add column pair"))
                        .disabled(self.keys.targets.ready().is_none())
                        .on_click(cx.listener(|form, _, _, cx| {
                            form.change_foreign(
                                |foreign| foreign.pairs.push(ForeignPair::default()),
                                cx,
                            );
                        })),
                ),
            )
            .child(
                pair_row()
                    .child(action(
                        "design-on-delete",
                        tr!("삭제할 때", "On delete"),
                        on_delete,
                    ))
                    .child(action(
                        "design-on-update",
                        tr!("변경할 때", "On update"),
                        on_update,
                    )),
            )
    }

    /// 외래 키의 열 한 짝.
    fn render_pair(
        &self,
        at: usize,
        foreign: &ForeignDraft,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let pair = &foreign.pairs[at];
        let from = pair.from.and_then(|id| self.draft.column(id));
        let ours: Vec<(SharedString, ForeignPair)> = self
            .draft
            .columns
            .iter()
            .map(|column| {
                let chosen = ForeignPair {
                    from: Some(column.id),
                    to: pair.to.clone(),
                };
                (column.name.trim().to_owned().into(), chosen)
            })
            .collect();
        let theirs: Vec<(SharedString, ForeignPair)> = self
            .keys
            .targets
            .ready()
            .into_iter()
            .flatten()
            .map(|column| {
                let chosen = ForeignPair {
                    from: pair.from,
                    to: column.name.to_string(),
                };
                (column.name.to_string().into(), chosen)
            })
            .collect();
        h_flex()
            .gap_2()
            .items_center()
            .child(pair_button(
                ("design-pair-from", at),
                (
                    tr!("이 테이블의 열", "Column of this table"),
                    from.map(|column| column.name.trim().to_owned().into()),
                ),
                ours,
                cx,
            ))
            .child("→")
            .child(pair_button(
                ("design-pair-to", at),
                (
                    tr!("대상 테이블의 열", "Column of the other table"),
                    (!pair.to.is_empty()).then(|| pair.to.clone().into()),
                ),
                theirs,
                cx,
            ))
            .child(
                Button::new(("design-pair-remove", at))
                    .small()
                    .label(tr!("빼기", "Remove"))
                    .on_click(cx.listener(move |form, _, _, cx| {
                        form.change_foreign(
                            |foreign| {
                                foreign.pairs.remove(at);
                            },
                            cx,
                        );
                    })),
            )
    }
}

/// 짝의 한쪽 열을 고르는 단추. `choices`는 열의 이름과, 고르면 될 짝이다.
fn pair_button(
    (id, at): (&'static str, usize),
    (label, chosen): (&'static str, Option<SharedString>),
    choices: Vec<(SharedString, ForeignPair)>,
    cx: &mut Context<TableForm>,
) -> impl IntoElement + use<> {
    let form = cx.entity().downgrade();
    let shown = chosen
        .clone()
        .unwrap_or_else(|| tr!("열 고르기", "Choose a column").into());
    div().flex_1().min_w_0().child(
        Button::new((id, at))
            .small()
            .w_full()
            .accessibility_label(format!("{label}: {shown}"))
            .child(div().flex_1().min_w_0().truncate().child(shown))
            .dropdown_caret(true)
            .disabled(choices.is_empty())
            .dropdown_menu(move |menu, _, _| {
                choices.iter().fold(
                    menu.scrollable(true).max_h(MENU_HEIGHT),
                    |menu, (name, pair)| {
                        let (form, pair) = (form.clone(), pair.clone());
                        let item = PopupMenuItem::new(name.clone())
                            .checked(chosen.as_ref() == Some(name))
                            .on_click(move |_, _, cx| {
                                let pair = pair.clone();
                                form.update(cx, |form, cx| {
                                    form.change_foreign(
                                        |foreign| {
                                            if let Some(slot) = foreign.pairs.get_mut(at) {
                                                *slot = pair;
                                            }
                                        },
                                        cx,
                                    );
                                })
                                .ok();
                            });
                        menu.item(item)
                    },
                )
            }),
    )
}

/// 새 제약이나 인덱스에서 고칠 문제인지.
pub(super) fn is_about_keys(problem: &DraftProblem) -> bool {
    matches!(
        problem,
        DraftProblem::NoKeyColumns
            | DraftProblem::NoCondition
            | DraftProblem::ForeignColumns
            | DraftProblem::Fragment {
                place: FragmentPlace::Condition,
                ..
            }
    )
}

fn is_primary(object: &ObjectInfo) -> bool {
    matches!(
        object.detail,
        ObjectDetail::Constraint {
            kind: ConstraintKind::PrimaryKey,
            ..
        }
    )
}

/// 대상의 기본 키 열마다 한 짝. 이 테이블에 이름이 같고 기본 키가 아닌 열이 있으면 잇는다. 기본 키끼리는 뜻이 같은지 알 수 없다.
fn primary_pairs(draft: &TableDraft, targets: &[ColumnMeta]) -> Vec<ForeignPair> {
    targets
        .iter()
        .filter(|target| target.key == ColumnKey::Primary)
        .map(|target| {
            let same = draft.columns.iter().find(|column| {
                column.key == ColumnKey::Plain
                    && column.name.trim().eq_ignore_ascii_case(&target.name)
            });
            ForeignPair {
                from: same.map(|column| column.id),
                to: target.name.to_string(),
            }
        })
        .collect()
}

/// 목록의 첫 칸(이름). 있던 행과 새 행의 칸이 한 줄로 선다.
fn name_label(id: (&'static str, usize), name: impl Into<SharedString>) -> Label {
    Label::new(name).id(id).w(px(260.)).flex_none().truncate()
}

/// 목록의 둘째 칸(종류와 열).
fn detail_label(id: (&'static str, usize), detail: impl Into<SharedString>, cx: &App) -> Label {
    Label::new(detail)
        .id(id)
        .flex_1()
        .min_w_0()
        .truncate()
        .text_color(cx.theme().muted_foreground)
}

fn index_text(key: IndexKey, columns: &str) -> String {
    match key {
        IndexKey::Primary => tr_format!("기본 키 ({columns})", "Primary key ({columns})"),
        IndexKey::Unique => tr_format!("고유 인덱스 ({columns})", "Unique index ({columns})"),
        IndexKey::Plain => tr_format!("인덱스 ({columns})", "Index ({columns})"),
    }
}

/// 새 제약이나 인덱스의 내용 한 줄.
fn described(draft: &TableDraft, spec: &KeySpec) -> String {
    let names = |columns: &[ColumnId]| {
        let columns = columns.iter().filter_map(|id| draft.column(*id));
        columns
            .map(|column| column.name.trim())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match spec {
        KeySpec::Unique(columns) => {
            tr_format!("고유 ({})", "Unique ({})", names(columns))
        }
        KeySpec::Index { columns, kind } => {
            let key = match kind {
                IndexKind::Plain => IndexKey::Plain,
                IndexKind::Unique => IndexKey::Unique,
            };
            index_text(key, &names(columns))
        }
        KeySpec::Check(condition) => tr_format!("검사 ({condition})", "Check ({condition})"),
        KeySpec::Foreign(foreign) => {
            let from: Vec<ColumnId> = foreign.pairs.iter().filter_map(|pair| pair.from).collect();
            let relation = &foreign.relation;
            tr_format!(
                "외래 키 ({}) → {relation}",
                "Foreign key ({}) → {relation}",
                names(&from)
            )
        }
    }
}
