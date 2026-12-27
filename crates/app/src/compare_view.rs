//! 구조 비교 화면(#174): 두 스키마나 두 관계의 구조가 어디가 다른지. 작업 영역의 도구 탭에 보인다.
//!
//! 메뉴를 연 쪽이 기준이고, 대상은 같은 종류의 DB에 연결된 연결 가운데 고른다. 두 쪽의 구조를 저마다의 트리 연결에
//! 묻고([`LoadTarget::SchemaOutline`]) 백그라운드에서 견준다. 구조는 견준 뒤 버리고 다른 곳만 남긴다. 연결을 끊어도 결과는 남고,
//! 다시 비교하기와 DDL 열기만 되지 않는다.
//!
//! 고르기와 단추는 `view`, 다른 곳의 표는 `table`에 있다.

use std::sync::Arc;

use dadb_config::ConnectionTag;
use dadb_core::{
    PartNames, ProductVersion, RelationDiff, SchemaDiff, SchemaOutline, SqlDialect, Text, compare,
    compare_one, display_label, tr, tr_format,
};
use gpui_kit::component::table::TableState;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    SharedString, Subscription, Task, Window,
};

use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::choice::{NameSelect, fill_names, name_select};
use crate::inquiry::{Answer, InquiryError};
use crate::live::LiveKey;
use crate::object_panel::{InspectRequest, ObjectTab};
use crate::server_names::{Names, same_name};
use crate::transfer::Asked;

mod table;
mod view;

use table::DiffDelegate;

/// 탭 이름에 보일 이름의 최대 글자 수.
const TAB_NAME_CHARS: usize = 40;
/// 두 쪽을 부르는 말. 기준이 앞이다.
const SIDES: [Text; 2] = [Text::new("기준", "Base"), Text::new("대상", "Target")];
const CLOSED_TEXT: Text = Text::new("연결이 끊겼습니다", "The connection was closed");
const GONE_TEXT: Text = Text::new(
    "이 테이블이나 뷰가 없습니다(삭제됐거나 이름이 바뀌었습니다)",
    "This table or view does not exist (it was dropped or renamed)",
);

/// 비교할 기준.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareRequest {
    pub live: LiveKey,
    pub schema: Arc<str>,
    /// 있으면 이 테이블이나 뷰만 비교한다.
    pub relation: Option<Arc<str>>,
}

/// 비교할 수 있는 연결.
#[derive(Clone)]
pub struct ComparePlace {
    pub live: LiveKey,
    pub connection: String,
    pub tag: ConnectionTag,
    pub dialect: SqlDialect,
    pub version: Option<ProductVersion>,
    pub catalog: Option<Entity<CatalogModel>>,
}

impl ComparePlace {
    /// 화면에 보이거나 조회에 쓰는 것이 모두 같은지.
    fn is_same(&self, other: &Self) -> bool {
        (self.live, &self.connection, self.tag, self.dialect)
            == (other.live, &other.connection, other.tag, other.dialect)
            && self.version == other.version
            && self.catalog == other.catalog
    }
}

/// 비교 화면이 `MainView`에 바라는 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareEvent {
    /// 테이블이나 뷰를 객체 패널에 연다.
    Inspect(InspectRequest),
    /// 탭에 보일 이름이나 쓰는 연결이 바뀌었다.
    Changed,
}

/// 비교한 한쪽.
#[derive(Clone)]
struct Side {
    live: LiveKey,
    schema: Arc<str>,
    /// 화면에 보일 자리: `개발 PG · public.users`.
    title: String,
    dialect: SqlDialect,
    version: Option<ProductVersion>,
}

enum Stage {
    /// 대상을 고르는 중이다.
    Choosing,
    /// 두 쪽의 구조를 읽는 중이다.
    Reading {
        sides: [Side; 2],
        outlines: [Asked<SchemaOutline>; 2],
    },
    /// 견주는 중이다. 버리면 멈춘다.
    Comparing {
        _task: Task<()>,
    },
    Ready(Outcome),
    Failed(SharedString),
}

/// 비교한 결과.
struct Outcome {
    sides: [Side; 2],
    diff: Arc<SchemaDiff>,
    table: Entity<TableState<DiffDelegate>>,
    _table: Subscription,
}

pub struct CompareView {
    request: CompareRequest,
    /// 연결되어 있는 연결 모두.
    places: Vec<ComparePlace>,
    /// 대상으로 고를 수 있는 연결. 상자의 차례와 같다.
    choices: Vec<LiveKey>,
    target: Option<LiveKey>,
    target_select: Entity<NameSelect>,
    schemas: Names,
    relations: Names,
    /// 목록이 오면 고를 이름. 처음에는 기준과 같은 이름이고, 고르면 그 이름이다. 다시 연결해도 고른 것으로 돌아온다.
    wanted_schema: Arc<str>,
    wanted_relation: Option<Arc<str>>,
    stage: Stage,
    /// 이름만 다른 제약과 인덱스도 보일지.
    part_names: PartNames,
    focus: FocusHandle,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<CompareEvent> for CompareView {}

impl Focusable for CompareView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CompareView {
    /// `request`를 기준으로 하는 화면을 만든다. `places`는 연결되어 있는 연결 모두다.
    pub fn new(
        request: CompareRequest,
        places: Vec<ComparePlace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (target_select, on_target) = name_select(Self::choose_target, window, cx);
        let (schema_select, on_schema) = name_select(Self::choose_schema, window, cx);
        let (relation_select, on_relation) = name_select(Self::choose_relation, window, cx);
        let mut view = Self {
            wanted_schema: Arc::clone(&request.schema),
            wanted_relation: request.relation.clone(),
            request,
            places,
            choices: Vec::new(),
            target: None,
            target_select,
            schemas: Names::new(schema_select),
            relations: Names::new(relation_select),
            stage: Stage::Choosing,
            part_names: PartNames::Hidden,
            focus: cx.focus_handle(),
            _subscriptions: [on_target, on_schema, on_relation],
        };
        view.offer(window, cx);
        view
    }

    /// 다른 기준으로 다시 연다. 같은 기준이면 고른 것과 결과를 그대로 둔다.
    pub fn open(&mut self, request: CompareRequest, window: &mut Window, cx: &mut Context<Self>) {
        if self.request == request {
            return;
        }
        self.withdraw(cx);
        self.wanted_schema = Arc::clone(&request.schema);
        self.wanted_relation.clone_from(&request.relation);
        self.request = request;
        self.stage = Stage::Choosing;
        self.target = None;
        self.offer(window, cx);
        cx.emit(CompareEvent::Changed);
        cx.notify();
    }

    /// 탭에 보일 이름.
    pub fn label(&self) -> String {
        let name = place_name(&self.request.schema, self.request.relation.as_deref());
        let name = display_label(&name, TAB_NAME_CHARS);
        tr_format!("구조 비교: {name}", "Compare: {name}")
    }

    /// 기준과 고른 대상의 연결.
    pub fn lives(&self) -> Vec<LiveKey> {
        let target = self.target.filter(|target| *target != self.request.live);
        Some(self.request.live).into_iter().chain(target).collect()
    }

    /// 나가 있는 조회를 거둔다. 화면을 버리기 전에 부른다.
    pub fn withdraw(&mut self, cx: &mut Context<Self>) {
        self.schemas.list.withdraw(cx);
        self.relations.list.withdraw(cx);
        self.stop(cx);
    }

    /// 읽거나 견주던 것을 그만둔다.
    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Stage::Reading { outlines, .. } = &mut self.stage {
            withdraw_both(outlines, cx);
            self.stage = Stage::Choosing;
        }
        if matches!(self.stage, Stage::Comparing { .. }) {
            self.stage = Stage::Choosing;
        }
    }

    fn place(&self, live: LiveKey) -> Option<&ComparePlace> {
        self.places.iter().find(|place| place.live == live)
    }

    fn base(&self) -> Option<&ComparePlace> {
        self.place(self.request.live)
    }

    /// 연결이 달라졌다. 쓰던 연결을 다시 맺었으면 이름들을 다시 읽는다. 결과는 그대로 둔다.
    pub fn set_places(
        &mut self,
        places: Vec<ComparePlace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = places.len() == self.places.len()
            && places
                .iter()
                .zip(&self.places)
                .all(|(new, old)| new.is_same(old));
        if same {
            return;
        }
        let catalog = |view: &Self| view.place(view.target?)?.catalog.clone();
        let before = catalog(self);
        self.places = places;
        let after = catalog(self);
        if after.is_some() && before == after {
            self.fill_choices(window, cx);
        } else {
            // 고른 연결이 끊겼거나 다시 연결됐다. 다시 연결되면 고르던 연결과 이름으로 돌아온다.
            self.offer(window, cx);
        }
        cx.notify();
    }

    /// 고를 수 있는 연결을 채운다. 고른 것이 없으면 짐작한다: 기준 말고 하나뿐이면 그것이고, 없으면 기준과 같은 연결이다.
    fn offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.target.is_none() {
            let others = self.possible_targets();
            let others: Vec<LiveKey> = others.filter(|live| *live != self.request.live).collect();
            self.target = match others[..] {
                [] => self.base().map(|base| base.live),
                [only] => Some(only),
                _ => None,
            };
        }
        match self.fill_choices(window, cx) {
            Some(chosen) => self.show_target(chosen, window, cx),
            None => self.forget_schemas(window, cx),
        }
    }

    /// 기준과 같은 종류의 DB에 연결된 연결들.
    fn possible_targets(&self) -> impl Iterator<Item = LiveKey> {
        let dialect = self.base().map(|base| base.dialect);
        self.places
            .iter()
            .filter(move |place| Some(place.dialect) == dialect)
            .map(|place| place.live)
    }

    /// 상자를 채우고 고른 연결의 차례를 돌려준다.
    fn fill_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        self.choices = self.possible_targets().collect();
        let chosen = self
            .target
            .and_then(|target| self.choices.iter().position(|live| *live == target));
        fill_names(&self.target_select, self.choice_names(), chosen, window, cx);
        chosen
    }

    fn choice_names(&self) -> Vec<SharedString> {
        self.choices
            .iter()
            .filter_map(|live| self.place(*live))
            .map(|place| place.connection.clone().into())
            .collect()
    }

    fn ask_target<T>(
        &self,
        load: LoadTarget,
        answered: fn(&mut Self, LoadId, Answer, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Asked<T> {
        let catalog = self
            .target
            .and_then(|live| self.place(live))
            .and_then(|place| place.catalog.clone());
        Asked::ask(catalog.as_ref(), load, CLOSED_TEXT, answered, window, cx)
    }

    /// 대상을 골랐다. 앞의 결과는 다른 대상의 것이라 지운다.
    fn choose_target(&mut self, choice: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_outcome(cx);
        self.show_target(choice, window, cx);
    }

    fn show_target(&mut self, choice: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.target = self.choices.get(choice).copied();
        self.forget_schemas(window, cx);
        self.schemas.list = self.ask_target(LoadTarget::Schemas, Self::schemas_arrived, window, cx);
        cx.emit(CompareEvent::Changed);
        cx.notify();
    }

    fn forget_schemas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.schemas.clear(window, cx);
        self.relations.clear(window, cx);
    }

    fn forget_outcome(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        self.stage = Stage::Choosing;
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
                // 자기 자신과 비교하지 않는다.
                let wanted = same_name(&schemas, &self.wanted_schema)
                    .filter(|wanted| !self.is_base_schema(&schemas[*wanted]));
                let chosen = wanted.or((schemas.len() == 1).then_some(0));
                self.schemas.fill(schemas, chosen, window, cx);
                if let Some(chosen) = chosen {
                    self.show_schema(chosen, window, cx);
                }
            }
            Ok(_) => self.schemas.fill(Vec::new(), None, window, cx),
            Err(error) => self.schemas.list = Asked::Failed(failure(&error)),
        }
        cx.notify();
    }

    /// 스키마를 비교할 때, 대상 연결의 `schema`가 바로 기준인지.
    fn is_base_schema(&self, schema: &str) -> bool {
        self.request.relation.is_none()
            && self.target == Some(self.request.live)
            && *self.request.schema == *schema
    }

    fn choose_schema(&mut self, schema: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_outcome(cx);
        self.show_schema(schema, window, cx);
        if let Some(schema) = self.schemas.chosen() {
            self.wanted_schema = Arc::clone(schema);
        }
    }

    fn show_schema(&mut self, schema: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.schemas.chosen = Some(schema);
        self.relations.clear(window, cx);
        if self.request.relation.is_some()
            && let Some(schema) = self.schemas.chosen().cloned()
        {
            let load = LoadTarget::Relations { schema };
            self.relations.list = self.ask_target(load, Self::relations_arrived, window, cx);
        }
        cx.notify();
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
                let names: Vec<Arc<str>> = relations
                    .iter()
                    .map(|relation| Arc::from(&*relation.name))
                    .collect();
                let chosen = self
                    .wanted_relation
                    .as_ref()
                    .and_then(|wanted| same_name(&names, wanted))
                    .filter(|chosen| !self.is_base_relation(&names[*chosen]));
                self.relations.fill(names, chosen, window, cx);
            }
            Ok(_) => self.relations.fill(Vec::new(), None, window, cx),
            Err(error) => self.relations.list = Asked::Failed(failure(&error)),
        }
        cx.notify();
    }

    fn is_base_relation(&self, relation: &str) -> bool {
        self.request.relation.as_deref() == Some(relation)
            && self.target == Some(self.request.live)
            && self
                .schemas
                .chosen()
                .is_some_and(|schema| *schema == self.request.schema)
    }

    fn choose_relation(&mut self, relation: usize, _: &mut Window, cx: &mut Context<Self>) {
        self.forget_outcome(cx);
        self.relations.chosen = Some(relation);
        self.wanted_relation = self.relations.chosen().cloned();
        cx.notify();
    }

    /// 비교할 두 쪽과 저마다의 조회. 아직 비교할 수 없으면 까닭이다.
    fn plan(&self) -> Result<[(Side, LoadTarget); 2], Text> {
        let base = self.base().ok_or(Text::new(
            "기준 연결이 끊겼습니다. 다시 연결하세요",
            "The base connection was closed. Connect again",
        ))?;
        let target = self
            .target
            .and_then(|live| self.place(live))
            .ok_or(Text::new(
                "비교할 연결을 고르세요",
                "Choose the connection to compare with",
            ))?;
        let schema = self.schemas.chosen().ok_or(Text::new(
            "비교할 스키마를 고르세요",
            "Choose the schema to compare with",
        ))?;
        if self.is_base_schema(schema) {
            return Err(Text::new(
                "기준과 같은 스키마입니다. 다른 스키마를 고르세요",
                "This is the base schema. Choose another one",
            ));
        }
        let relation = self.relations.chosen();
        if self.request.relation.is_some() {
            let chosen = relation.ok_or(Text::new(
                "비교할 테이블이나 뷰를 고르세요",
                "Choose the table or view to compare with",
            ))?;
            if self.is_base_relation(chosen) {
                return Err(Text::new(
                    "기준과 같은 테이블입니다. 다른 테이블을 고르세요",
                    "This is the base table. Choose another one",
                ));
            }
        }
        Ok([
            side(base, &self.request.schema, self.request.relation.as_ref()),
            side(target, schema, relation),
        ])
    }

    /// 두 쪽의 구조를 읽기 시작한다.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
        let Ok(plan) = self.plan() else {
            return;
        };
        let [(base, base_load), (other, other_load)] = plan;
        let mut ask =
            |side: &Side,
             load,
             answered: fn(&mut Self, LoadId, Answer, &mut Window, &mut Context<Self>)| {
                let catalog = self
                    .place(side.live)
                    .and_then(|place| place.catalog.clone());
                Asked::ask(catalog.as_ref(), load, CLOSED_TEXT, answered, window, cx)
            };
        let outlines = [
            ask(&base, base_load, Self::outline_arrived::<0>),
            ask(&other, other_load, Self::outline_arrived::<1>),
        ];
        self.stage = Stage::Reading {
            sides: [base, other],
            outlines,
        };
        self.advance(window, cx);
    }

    /// `SIDE`쪽의 답이다. 조회 번호는 연결마다 따로 매겨 두 쪽이 같을 수 있으므로 번호로 가르지 않는다.
    fn outline_arrived<const SIDE: usize>(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Stage::Reading { outlines, .. } = &mut self.stage else {
            return;
        };
        let outline = &mut outlines[SIDE];
        if !outline.waits_for(id) {
            return;
        }
        *outline = match answer {
            Ok(Loaded::SchemaOutline(found)) => Asked::Ready(*found),
            Ok(_) => return,
            Err(error) => Asked::Failed(error.text(str::to_owned, CLOSED_TEXT).into()),
        };
        self.advance(window, cx);
    }

    /// 두 쪽을 다 읽었으면 견준다. 한쪽이라도 읽지 못했으면 그만둔다.
    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Stage::Reading { sides, outlines } = &mut self.stage else {
            return;
        };
        let failed = sides
            .iter()
            .zip(&*outlines)
            .find_map(|(side, outline)| match outline {
                Asked::Failed(reason) => Some(read_failure(&side.title, reason)),
                Asked::Ready(found)
                    if self.request.relation.is_some() && found.relations.is_empty() =>
                {
                    Some(read_failure(&side.title, GONE_TEXT.get()))
                }
                _ => None,
            });
        if let Some(failed) = failed {
            withdraw_both(outlines, cx);
            self.stage = Stage::Failed(failed);
            return;
        }
        if outlines.iter().any(|outline| outline.ready().is_none()) {
            return;
        }
        let Stage::Reading { sides, outlines } =
            std::mem::replace(&mut self.stage, Stage::Choosing)
        else {
            return;
        };
        let [Asked::Ready(base), Asked::Ready(other)] = outlines else {
            return;
        };
        let dialect = sides[0].dialect;
        let whole = self.request.relation.is_none();
        let diff = cx.background_spawn(async move {
            if whole {
                Some(compare(&base, &other, dialect))
            } else {
                compare_one(&base, &other, dialect)
            }
        });
        let task = cx.spawn_in(window, async move |view, cx| {
            let diff = diff.await;
            view.update_in(cx, |view, window, cx| {
                view.stage = match diff {
                    Some(diff) => Stage::Ready(view.outcome(sides, diff, window, cx)),
                    None => Stage::Choosing,
                };
                cx.notify();
            })
            .ok();
        });
        self.stage = Stage::Comparing { _task: task };
    }

    fn outcome(
        &self,
        sides: [Side; 2],
        diff: SchemaDiff,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Outcome {
        let diff = Arc::new(diff);
        let delegate = DiffDelegate::new(
            Arc::clone(&diff),
            sides.each_ref().map(|side| side.title.clone()),
            self.part_names,
            cx.entity().downgrade(),
        );
        let table = cx.new(|cx| {
            let mut table = TableState::new(delegate, window, cx)
                .col_selectable(false)
                .col_movable(false)
                .sortable(false);
            if !table.delegate().is_empty() {
                table.set_selected_row(0, cx);
            }
            table
        });
        Outcome {
            sides,
            diff,
            _table: cx.observe(&table, |_, _, cx| cx.notify()),
            table,
        }
    }

    fn show_part_names(&mut self, names: PartNames, cx: &mut Context<Self>) {
        self.part_names = names;
        if let Stage::Ready(outcome) = &self.stage {
            outcome.table.update(cx, |table, cx| {
                table.delegate_mut().show(names);
                table.clear_selection(cx);
                table.refresh(cx);
            });
        }
        cx.notify();
    }

    /// 결과를 글로 복사한다.
    fn copy(&self, cx: &mut Context<Self>) {
        if let Stage::Ready(outcome) = &self.stage {
            let titles = outcome.sides.each_ref().map(|side| side.title.as_str());
            let text = outcome.diff.report(titles, self.part_names);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// 관계를 `side`쪽 연결에서 여는 요청. 그쪽에 없거나 연결이 끊겼으면 `None`이다.
    fn ddl_request(
        &self,
        relation: &RelationDiff,
        side: usize,
        cx: &App,
    ) -> Option<InspectRequest> {
        let Stage::Ready(outcome) = &self.stage else {
            return None;
        };
        let found = relation.sides.get(side)?.as_ref()?;
        let place = outcome.sides.get(side)?;
        let model = self.place(place.live)?.catalog.as_ref()?;
        let groups = model.read(cx).tree().groups();
        let name = (&*place.schema, &*found.name);
        Some(InspectRequest {
            tab: ObjectTab::Ddl,
            ..InspectRequest::of_relation(place.live, name, found.kind, groups)
        })
    }

    /// 표의 머리글과 행.
    #[cfg(test)]
    pub fn dump(&self, cx: &App) -> Option<(Vec<String>, Vec<Vec<String>>)> {
        match &self.stage {
            Stage::Ready(outcome) => Some(outcome.table.read(cx).dump(cx)),
            _ => None,
        }
    }
}

/// 비교할 한쪽과 그 구조를 읽는 조회.
fn side(
    place: &ComparePlace,
    schema: &Arc<str>,
    relation: Option<&Arc<str>>,
) -> (Side, LoadTarget) {
    let name = place_name(schema, relation.map(|relation| &**relation));
    let side = Side {
        live: place.live,
        schema: Arc::clone(schema),
        title: format!("{} · {name}", place.connection),
        dialect: place.dialect,
        version: place.version,
    };
    let load = LoadTarget::SchemaOutline {
        schema: Arc::clone(schema),
        relation: relation.cloned(),
    };
    (side, load)
}

/// 두 쪽의 조회를 거둔다. 한 연결은 받은 순서대로 읽으므로 줄 선 뒤쪽부터 거둔다. 앞쪽부터 거두면 앞쪽이 끝나는 사이에
/// 뒤쪽이 시작될 수 있다.
fn withdraw_both(outlines: &mut [Asked<SchemaOutline>; 2], cx: &mut App) {
    for outline in outlines.iter_mut().rev() {
        outline.withdraw(cx);
    }
}

fn place_name(schema: &str, relation: Option<&str>) -> String {
    match relation {
        Some(relation) => format!("{schema}.{relation}"),
        None => schema.to_owned(),
    }
}

fn failure(error: &InquiryError) -> SharedString {
    error.text(str::to_owned, CLOSED_TEXT).into()
}

fn read_failure(title: &str, reason: &str) -> SharedString {
    tr_format!(
        "{title}의 구조를 읽지 못했습니다: {reason}",
        "Could not read the structure of {title}: {reason}"
    )
    .into()
}

/// 두 서버의 버전이 다르면 그것을 알리는 글.
fn version_note(sides: &[Side; 2]) -> Option<String> {
    let [Some(base), Some(other)] = sides.each_ref().map(|side| side.version) else {
        return None;
    };
    (base != other).then(|| {
        tr_format!(
            "서버 버전이 다릅니다({base}, {other}). 같은 식도 버전에 따라 다르게 표시되어 다른 것으로 나올 수 있습니다",
            "The server versions differ ({base}, {other}). The same expression may be written \
             differently and show up as a difference"
        )
    })
}

/// 비교하지 않는 것.
fn scope_note() -> &'static str {
    tr!(
        "함수, 프로시저, 시퀀스, 트리거, 파티션, 권한과 데이터는 비교하지 않습니다",
        "Functions, procedures, sequences, triggers, partitions, permissions, and data are not \
         compared"
    )
}
