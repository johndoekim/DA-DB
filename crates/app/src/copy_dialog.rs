//! 다른 연결로 복사하는 창(#170). 받을 연결, 스키마, 테이블을 고르고, 받는 열마다 보내는 열을 잇는다.
//!
//! 이름이 같으면 저절로 고르고 잇는다. 옮길 수 없는 열은 시작하기 전에 알리고, 그 열을 빼기 전에는 시작하지 않는다. 옮기는
//! 일은 화면([`crate::main_view`])이 두 세션에 시킨다.

mod view;

use std::sync::Arc;

use dadb_config::ConnectionTag;
use dadb_core::{
    ColumnInfo, ColumnKind, CopyColumns, CopyField, CopyFit, EmptyFields, IdentityValues,
    ImportPlan, ImportTarget, RelationKind, SqlDialect, TargetColumn, TargetValue, Text,
    copy_select, match_names,
};
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Subscription, Window};

use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::choice::{NameSelect, fill_names, name_select};
use crate::inquiry::{Answer, InquiryError};
use crate::live::LiveKey;
use crate::transfer::{Asked, RowUnit, Stage, TransferForm};

const NO_TREE_TEXT: Text = Text::new(
    "트리 연결이 없어 테이블을 읽을 수 없습니다",
    "The tables cannot be read because there is no tree connection",
);
const TABLE_GONE_TEXT: Text = Text::new(
    "테이블을 찾지 못했습니다. 다른 테이블을 고르세요",
    "The table was not found. Choose another table",
);

/// 보내는 곳.
pub struct CopySource {
    pub live: LiveKey,
    /// 창을 열 때의 연결. 다시 연결했으면 시작하지 않는다.
    pub generation: u64,
    /// 연결의 이름.
    pub connection: String,
    pub dialect: SqlDialect,
    /// 시작하면 더 받을 행이 남은 결과를 닫는다.
    pub closes_open: bool,
    pub what: CopyWhat,
}

/// 보낼 것.
pub enum CopyWhat {
    Table {
        schema: Arc<str>,
        relation: Arc<str>,
    },
    Query(QuerySource),
}

/// 결과를 낸 문장. 다시 실행해 모든 행을 옮긴다.
#[derive(Debug, Clone, PartialEq)]
pub struct QuerySource {
    pub sql: String,
    /// 실행 기록에 남길 글. 비밀번호 이름의 매개변수(#165)가 들었으면 값을 뺀 글이다.
    pub recorded: Option<String>,
    pub columns: Arc<[ColumnInfo]>,
    /// 테이블 하나를 읽는 문장이면 그 이름.
    pub relation: Option<String>,
    /// 앱 안에서 거르거나 정렬했거나 열을 숨겼는지. 옮길 때는 적용하지 않는다.
    pub arranged: Arranged,
}

/// 결과를 앱 안에서 다르게 보이고 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arranged {
    AsReceived,
    InApp,
}

/// 받을 수 있는 연결.
pub struct CopyPlace {
    pub live: LiveKey,
    pub generation: u64,
    pub connection: String,
    pub tag: ConnectionTag,
    pub dialect: SqlDialect,
    /// 넣은 뒤 트랜잭션에 남는다(수동 커밋이거나 이미 열린 트랜잭션).
    pub stays_open: bool,
    pub closes_open: bool,
    pub catalog: Option<Entity<CatalogModel>>,
}

/// 시작할 것.
pub struct CopyRequest {
    /// 보내는 연결에서 실행할 문장.
    pub select: String,
    /// 그 문장의 실행 기록에 남길 글.
    pub recorded: String,
    /// 그 문장의 결과 열. 다르면 넣지 않는다.
    pub columns: Vec<(Box<str>, ColumnKind)>,
    pub plan: ImportPlan,
}

/// 고르는 상자 하나: 고를 이름들과 고른 것.
struct Names {
    list: Asked<Vec<Arc<str>>>,
    chosen: Option<usize>,
    select: Entity<NameSelect>,
}

impl Names {
    fn chosen(&self) -> Option<&Arc<str>> {
        self.list.ready()?.get(self.chosen?)
    }

    /// 비운다. 기다리던 조회는 거둔다.
    fn clear(&mut self, window: &mut Window, cx: &mut App) {
        self.list.withdraw(cx);
        self.chosen = None;
        fill_names(&self.select, [], None, window, cx);
    }

    fn fill(
        &mut self,
        names: Vec<Arc<str>>,
        chosen: Option<usize>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let shown = names.iter().map(|name| SharedString::from(&**name));
        fill_names(&self.select, shown, chosen, window, cx);
        self.chosen = chosen;
        self.list = Asked::Ready(names);
    }
}

/// 복사 창의 내용.
pub struct CopyForm {
    source: CopySource,
    /// 보내는 열.
    reads: Asked<Vec<CopyField>>,
    places: Vec<CopyPlace>,
    /// 읽기 전용이라 고를 수 없는 연결의 이름.
    read_only: Vec<String>,
    place: Option<usize>,
    place_select: Entity<NameSelect>,
    /// 받는 서버가 이름을 찾는 스키마(`search_path`).
    search_path: Vec<Arc<str>>,
    schemas: Names,
    relations: Names,
    target: Asked<ImportTarget>,
    /// 받는 열마다 이은 보내는 열. 두 쪽의 열을 읽기 전에는 비어 있다.
    fields: Vec<Option<usize>>,
    stage: Stage,
    /// 시작하지 못한 까닭.
    problem: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl CopyForm {
    /// `source`를 `places` 가운데 하나로 옮기는 창을 만든다. `catalog`는 보내는 연결의 트리 모델이다.
    pub fn new(
        source: CopySource,
        catalog: Option<&Entity<CatalogModel>>,
        places: Vec<CopyPlace>,
        read_only: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (place_select, on_place) = name_select(Self::choose_place, window, cx);
        let (schema_select, on_schema) = name_select(Self::choose_schema, window, cx);
        let (relation_select, on_relation) = name_select(Self::choose_relation, window, cx);
        let names = |select| Names {
            list: Asked::Idle,
            chosen: None,
            select,
        };
        let reads = match &source.what {
            CopyWhat::Table { schema, relation } => {
                let load = LoadTarget::ReadColumns {
                    schema: Arc::clone(schema),
                    relation: Arc::clone(relation),
                    dialect: source.dialect,
                };
                let arrived = Self::reads_arrived;
                Asked::ask(catalog, load, NO_TREE_TEXT, arrived, window, cx)
            }
            CopyWhat::Query(query) => {
                Asked::Ready(CopyField::of_query(&query.columns, source.dialect))
            }
        };
        cx.on_release(|form, cx| {
            form.reads.withdraw(cx);
            form.schemas.list.withdraw(cx);
            form.relations.list.withdraw(cx);
            form.target.withdraw(cx);
        })
        .detach();
        let shown = places
            .iter()
            .map(|place| SharedString::from(place.connection.clone()));
        // 고를 연결이 하나면 그것이다. 여럿이면 잘못된 곳에 넣지 않게 고르게 한다.
        let only = (places.len() == 1).then_some(0);
        fill_names(&place_select, shown, only, window, cx);
        let mut form = Self {
            source,
            reads,
            places,
            read_only,
            place: None,
            place_select,
            search_path: Vec::new(),
            schemas: names(schema_select),
            relations: names(relation_select),
            target: Asked::Idle,
            fields: Vec::new(),
            stage: Stage::Setup,
            problem: None,
            _subscriptions: vec![on_place, on_schema, on_relation],
        };
        if let Some(only) = only {
            form.choose_place(only, window, cx);
        }
        form
    }

    pub fn source(&self) -> &CopySource {
        &self.source
    }

    /// 고른 받을 연결.
    pub fn place(&self) -> Option<&CopyPlace> {
        self.places.get(self.place?)
    }

    fn ask_place<T>(
        &self,
        target: LoadTarget,
        answered: fn(&mut Self, LoadId, Answer, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Asked<T> {
        let catalog = self.place().and_then(|place| place.catalog.clone());
        Asked::ask(catalog.as_ref(), target, NO_TREE_TEXT, answered, window, cx)
    }

    fn choose_place(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.place = Some(place);
        self.problem = None;
        self.search_path.clear();
        self.schemas.clear(window, cx);
        self.forget_relations(window, cx);
        self.schemas.list = self.ask_place(LoadTarget::SearchPath, Self::path_arrived, window, cx);
    }

    fn forget_relations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.relations.clear(window, cx);
        self.forget_target(cx);
    }

    fn forget_target(&mut self, cx: &mut Context<Self>) {
        self.target.withdraw(cx);
        self.fields.clear();
    }

    fn path_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.schemas.list.waits_for(id) {
            return;
        }
        match answer {
            Ok(Loaded::SearchPath(path)) => {
                self.search_path = path.iter().map(|schema| Arc::from(&*schema.name)).collect();
            }
            // 처음 고를 스키마를 짐작할 때만 쓴다. 읽지 못했으면 짐작하지 않는다.
            Ok(_) | Err(InquiryError::Query(_)) => {}
            Err(error) => {
                self.schemas.list = failed(&error);
                cx.notify();
                return;
            }
        }
        self.schemas.list = self.ask_place(LoadTarget::Schemas, Self::schemas_arrived, window, cx);
        cx.notify();
    }

    fn schemas_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.schemas.list.waits_for(id) {
            return;
        }
        match answer {
            Ok(Loaded::Schemas(schemas)) => {
                let schemas: Vec<Arc<str>> = schemas
                    .iter()
                    .map(|schema| Arc::from(&*schema.name))
                    .collect();
                let same = match &self.source.what {
                    CopyWhat::Table { schema, .. } => Some(&**schema),
                    CopyWhat::Query(_) => None,
                };
                let first = first_schema(&schemas, same, &self.search_path);
                self.schemas.fill(schemas, first, window, cx);
                if let Some(first) = first {
                    self.choose_schema(first, window, cx);
                }
            }
            Ok(_) => self.schemas.fill(Vec::new(), None, window, cx),
            Err(error) => self.schemas.list = failed(&error),
        }
        cx.notify();
    }

    fn choose_schema(&mut self, schema: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.schemas.chosen = Some(schema);
        self.forget_relations(window, cx);
        if let Some(schema) = self.schemas.chosen().cloned() {
            let load = LoadTarget::Relations { schema };
            self.relations.list = self.ask_place(load, Self::relations_arrived, window, cx);
        }
    }

    fn relations_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.relations.list.waits_for(id) {
            return;
        }
        match answer {
            Ok(Loaded::Relations(relations)) => {
                let tables: Vec<Arc<str>> = relations
                    .iter()
                    .filter(|relation| takes_rows(relation.kind))
                    .map(|relation| Arc::from(&*relation.name))
                    .collect();
                let same = match &self.source.what {
                    CopyWhat::Table { relation, .. } => Some(&**relation),
                    CopyWhat::Query(query) => query.relation.as_deref(),
                };
                let first = same.and_then(|name| same_name(&tables, name));
                self.relations.fill(tables, first, window, cx);
                if let Some(first) = first {
                    self.choose_relation(first, window, cx);
                }
            }
            Ok(_) => self.relations.fill(Vec::new(), None, window, cx),
            Err(error) => self.relations.list = failed(&error),
        }
        cx.notify();
    }

    fn choose_relation(&mut self, relation: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.relations.chosen = Some(relation);
        self.forget_target(cx);
        if let (Some(place), Some(schema), Some(relation)) =
            (self.place(), self.schemas.chosen(), self.relations.chosen())
        {
            let load = LoadTarget::ImportTarget {
                schema: Arc::clone(schema),
                relation: Arc::clone(relation),
                dialect: place.dialect,
            };
            self.target = self.ask_place(load, Self::columns_arrived, window, cx);
        }
    }

    fn columns_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.target.waits_for(id) {
            return;
        }
        self.target = match answer {
            Ok(Loaded::ImportTarget(Some(target))) => Asked::Ready(*target),
            Ok(_) => Asked::Failed(TABLE_GONE_TEXT.get().into()),
            Err(error) => failed(&error),
        };
        self.match_columns();
        cx.notify();
    }

    fn reads_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.reads.waits_for(id) {
            return;
        }
        self.reads = match answer {
            Ok(Loaded::ReadColumns(columns)) => {
                Asked::Ready(CopyField::of_table(&columns, self.source.dialect))
            }
            Ok(_) => Asked::Failed(TABLE_GONE_TEXT.get().into()),
            Err(error) => failed(&error),
        };
        self.match_columns();
        cx.notify();
    }

    /// 이름이 같은 열을 잇는다.
    fn match_columns(&mut self) {
        let (Some(target), Some(reads)) = (self.target.ready(), self.reads.ready()) else {
            self.fields.clear();
            return;
        };
        let names: Vec<&str> = reads.iter().map(|field| &*field.name).collect();
        let columns: Vec<&str> = target.columns.iter().map(|column| &*column.name).collect();
        self.fields = match_names(&names, &columns);
    }

    /// 받는 열과 이은 보내는 열의 번호.
    fn links(&self) -> impl Iterator<Item = (&TargetColumn, usize)> + Clone {
        self.columns()
            .iter()
            .zip(&self.fields)
            .filter_map(|(column, field)| Some((column, (*field)?)))
    }

    /// `column`번째 열에 이은 열과 옮기는 방법. 잇지 않았으면 `None`이다.
    fn fit(&self, column: usize) -> Option<(&CopyField, CopyFit)> {
        let field = self.reads.ready()?.get((*self.fields.get(column)?)?)?;
        Some((field, field.fit(self.columns().get(column)?.kind)))
    }

    /// 이은 열 가운데 옮길 수 없는 것이 있는지.
    fn is_blocked(&self) -> bool {
        (0..self.fields.len())
            .filter_map(|column| self.fit(column))
            .any(|(_, fit)| matches!(fit, CopyFit::Blocked(_)))
    }

    /// 시작할 것. 아직 시작할 수 없으면 `None`이다.
    pub fn request(&self) -> Option<CopyRequest> {
        let (place, schema) = (self.place()?, self.schemas.chosen()?);
        let relation = self.relations.chosen()?;
        let fields = self.reads.ready()?;
        if !matches!(self.stage, Stage::Setup) || self.links().next().is_none() || self.is_blocked()
        {
            return None;
        }
        let columns = match &self.source.what {
            CopyWhat::Table { .. } => {
                let links: Vec<(&CopyField, &TargetColumn)> = self
                    .links()
                    .filter_map(|(column, field)| Some((fields.get(field)?, column)))
                    .collect();
                CopyColumns::of_table(&links, place.dialect)
            }
            CopyWhat::Query(_) => {
                let links: Vec<(usize, &TargetColumn)> = self
                    .links()
                    .map(|(column, field)| (field, column))
                    .collect();
                CopyColumns::of_query(fields.clone(), &links, place.dialect)
            }
        };
        let numbered = self
            .links()
            .any(|(column, _)| column.otherwise == TargetValue::Generated);
        let (select, recorded) = match &self.source.what {
            CopyWhat::Table { schema, relation } => {
                let from = (&**schema, &**relation);
                let select = copy_select(from, &columns.reads, self.source.dialect);
                (select.clone(), select)
            }
            CopyWhat::Query(query) => {
                let recorded = query.recorded.as_ref().unwrap_or(&query.sql);
                (query.sql.clone(), recorded.clone())
            }
        };
        Some(CopyRequest {
            select,
            recorded,
            columns: columns
                .reads
                .iter()
                .map(|field| (field.name.clone(), field.kind))
                .collect(),
            plan: ImportPlan {
                schema: (&**schema).into(),
                relation: (&**relation).into(),
                width: columns.reads.len(),
                columns: columns.writes,
                empty: EmptyFields::default(),
                null_text: None,
                identity: if numbered {
                    IdentityValues::FromFile
                } else {
                    IdentityValues::Generated
                },
                dialect: place.dialect,
            },
        })
    }
}

impl TransferForm for CopyForm {
    const TITLE: Text = Text::new("다른 연결로 복사", "Copy to another connection");
    const START: Text = Text::new("복사", "Copy");
    const UNIT: RowUnit = RowUnit::Row;
    const FIELD_HEADING: Text = Text::new("보내는 열", "Source column");
    const DETAIL_HEADINGS: &'static [Text] = &[
        Text::new("보내는 형식", "Source type"),
        Text::new("옮기는 방법", "How it is copied"),
    ];

    fn stage(&self) -> &Stage {
        &self.stage
    }

    fn stage_mut(&mut self) -> &mut Stage {
        &mut self.stage
    }

    fn problem_mut(&mut self) -> &mut Option<SharedString> {
        &mut self.problem
    }

    fn target(&self) -> &Asked<ImportTarget> {
        &self.target
    }

    fn fields(&self) -> &[Option<usize>] {
        &self.fields
    }

    fn field_count(&self) -> usize {
        self.reads.ready().map_or(0, Vec::len)
    }

    fn field_name(&self, field: usize) -> SharedString {
        self.reads
            .ready()
            .and_then(|fields| fields.get(field))
            .map_or_else(SharedString::default, |field| (&*field.name).into())
    }

    fn choose_field(&mut self, column: usize, field: Option<usize>, _: &mut Context<Self>) {
        if let Some(slot) = self.fields.get_mut(column) {
            *slot = field;
        }
    }

    fn render_details(&self, column: usize, cx: &App) -> Vec<AnyElement> {
        self.render_fit(column, cx)
    }

    /// 읽어 보기 전에는 모두 몇 행인지 모른다.
    fn percent(&self, _: u64) -> Option<f32> {
        None
    }

    fn can_start(&self, _: &App) -> bool {
        self.request().is_some()
    }

    fn set_up_again(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.stage = Stage::Setup;
        cx.notify();
    }
}

fn failed<T>(error: &InquiryError) -> Asked<T> {
    Asked::Failed(error.text(str::to_owned, NO_TREE_TEXT).into())
}

/// 행을 넣을 수 있는 관계인지. 뷰는 넣을 수 있는 것과 없는 것이 섞여 있어 뺀다.
fn takes_rows(kind: RelationKind) -> bool {
    matches!(
        kind,
        RelationKind::Table | RelationKind::PartitionedTable | RelationKind::ForeignTable
    )
}

/// 이름이 `name`인 것. 똑같은 이름이 없으면 대소문자만 다른 것을 찾고, 그런 것이 여럿이면 고르지 않는다.
fn same_name(names: &[Arc<str>], name: &str) -> Option<usize> {
    let same = |other: &Arc<str>| other.to_lowercase() == name.to_lowercase();
    names.iter().position(|other| **other == *name).or_else(|| {
        let mut found = names.iter().enumerate().filter(|(_, other)| same(other));
        let (index, _) = found.next()?;
        found.next().is_none().then_some(index)
    })
}

/// 처음 고를 스키마: 보내는 테이블의 스키마와 이름이 같은 것, 하나뿐이면 그것, 서버가 이름을 먼저 찾는 것 차례다.
fn first_schema(
    schemas: &[Arc<str>],
    same: Option<&str>,
    search_path: &[Arc<str>],
) -> Option<usize> {
    same.and_then(|name| same_name(schemas, name))
        .or_else(|| (schemas.len() == 1).then_some(0))
        .or_else(|| {
            search_path
                .iter()
                .find_map(|name| schemas.iter().position(|schema| schema == name))
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{first_schema, same_name};

    fn names(names: &[&str]) -> Vec<Arc<str>> {
        names.iter().copied().map(Arc::from).collect()
    }

    #[test]
    fn same_name_prefers_exact_and_never_guesses() {
        let tables = names(&["items", "Items", "orders", "USERS", "Users"]);
        for (name, expected) in [
            ("Items", Some(1)),
            ("ORDERS", Some(2)),
            // 대소문자만 다른 것이 둘이면 어느 것인지 알 수 없다.
            ("users", None),
            ("item", None),
        ] {
            assert_eq!(same_name(&tables, name), expected, "{name}");
        }
    }

    #[test]
    fn schema_follows_the_source_then_the_server() {
        let schemas = names(&["app", "public", "sales"]);
        let path = names(&["nobody", "public"]);
        assert_eq!(first_schema(&schemas, Some("sales"), &path), Some(2));
        assert_eq!(first_schema(&schemas, Some("dbo"), &path), Some(1));
        assert_eq!(first_schema(&schemas, None, &path), Some(1));
        assert_eq!(first_schema(&schemas, None, &[]), None);
        assert_eq!(
            first_schema(&names(&["main"]), Some("public"), &[]),
            Some(0)
        );
    }
}
