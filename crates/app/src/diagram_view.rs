//! ER 다이어그램 화면(#173): 스키마의 테이블 상자와 외래 키 선. 작업 영역의 다이어그램 탭에 보인다.
//!
//! 구조는 그 연결의 트리 작업에 한 번 묻는다([`LoadTarget::SchemaMap`]). 어떤 테이블과 열을 보일지 바꾸면 다시 묻지 않고
//! 받아 둔 구조로 다시 배치한다. 배치([`Diagram::new`])는 오래 걸릴 수 있어 백그라운드에서 한다. 옮긴 테이블의 자리는
//! 저장하지 않는다.
//!
//! 그리기는 `paint`, 보는 자리와 배율은 `camera`, 도구 줄은 `toolbar`에 있다. 화면에 드는 테이블만 그린다. 연결을 끊어도 그림은
//! 남고, 새로고침과 테이블 열기만 되지 않는다.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dadb_core::diagram::{
    Diagram, DiagramPlace, DiagramPoint, DiagramScope, DiagramTable, ShownColumns,
};
use dadb_core::{SchemaMap, SqlDialect, Text, display_label, table_select, tr, tr_format};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::NotificationType;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, Render, Role, ScrollDelta,
    ScrollEvent, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, WeakEntity, Window, canvas, div, px,
};

use crate::catalog_model::{CatalogModel, CatalogStatus};
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::catalog_tree::GroupTable;
use crate::inquiry::{Answer, Inquiry, InquiryError};
use crate::live::LiveKey;
use crate::note::push_note;
use crate::object_panel::{CLOSED_TEXT, InspectRequest, LOADING_TEXT, ObjectTab};

mod camera;
mod paint;
mod toolbar;

use camera::{Camera, ViewSize, Zoom};

pub const NO_TABLES_TEXT: Text = Text::new(
    "이 스키마에는 테이블이 없습니다",
    "This schema has no tables",
);
pub const TABLE_GONE_TEXT: Text = Text::new(
    "이 테이블이 없습니다(삭제됐거나 이름이 바뀌었습니다)",
    "This table does not exist (it was dropped or renamed)",
);
pub const MENU_DATA: Text = Text::new("데이터 보기", "View data");
pub const MENU_INFO: Text = Text::new("정보 보기", "View info");
pub const MENU_DDL: Text = Text::new("DDL 보기", "View DDL");
pub const MENU_COPY_NAME: Text = Text::new("이름 복사", "Copy name");
pub const MENU_NEAR: Text = Text::new("이어진 테이블만 보기", "Show only linked tables");
pub const MENU_WHOLE: Text = Text::new("스키마 전체 보기", "Show the whole schema");

/// 화살표 키 한 번에 옮기는 거리.
const KEY_STEP: f32 = 60.;
/// 휠 한 줄의 거리.
const WHEEL_LINE: Pixels = px(20.);
/// 터치패드로 확대할 때 이만큼 밀면 한 단계다.
const WHEEL_ZOOM: f32 = 40.;
/// 누른 채 이만큼 움직여야 테이블을 옮긴다. 고르려고 누르다 조금 밀린 것은 옮기지 않는다.
const DRAG_START: f32 = 4.;
/// 탭 이름에 보일 이름의 최대 글자 수.
const TAB_NAME_CHARS: usize = 40;

/// 볼 다이어그램.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramRequest {
    pub live: LiveKey,
    pub schema: Arc<str>,
    /// 있으면 이 테이블과 바로 이어진 테이블만 보인다.
    pub table: Option<Arc<str>>,
}

impl DiagramRequest {
    fn scope(&self) -> DiagramScope {
        match &self.table {
            Some(table) => DiagramScope::Table((&**table).into()),
            None => DiagramScope::Schema,
        }
    }

    /// 탭에 보일 이름.
    pub fn label(&self) -> String {
        let name = match &self.table {
            Some(table) => format!("{}.{table}", self.schema),
            None => self.schema.to_string(),
        };
        let name = display_label(&name, TAB_NAME_CHARS);
        tr_format!("다이어그램: {name}", "Diagram: {name}")
    }
}

/// 다이어그램이 `MainView`에 바라는 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagramEvent {
    /// 테이블의 데이터를 새 편집 탭에 연다.
    OpenData {
        live: LiveKey,
        name: String,
        sql: String,
    },
    /// 테이블을 객체 패널에 연다.
    Inspect(InspectRequest),
    /// 탭에 보일 이름이 바뀌었다.
    Renamed,
}

/// 그림을 얻는 일의 상태. 그림이 이미 있으면 다시 얻는 동안에도 그대로 보인다.
enum Stage {
    /// 서버에 묻는 중이다.
    Loading(Inquiry),
    /// 배치하는 중이다. 버리면 멈춘다.
    Arranging {
        _task: Task<()>,
    },
    Ready,
    Failed(String),
}

/// 새 그림이 오면 어디를 볼지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrival {
    /// 전체를 화면에 맞춘다.
    Fit,
    /// 보던 자리를 그대로 둔다.
    Stay,
}

/// 마우스로 끄는 중인 것.
#[derive(Debug, Clone, Copy)]
enum Drag {
    /// 바탕을 끌어 그림을 옮긴다. 마지막 자리를 든다.
    Picture(DiagramPoint),
    /// 테이블을 누르고 있다. 누른 자리를 든다.
    Pressed(usize, DiagramPoint),
    /// 테이블을 옮긴다. 마지막 자리를 든다.
    Table(usize, DiagramPoint),
}

pub struct DiagramView {
    request: DiagramRequest,
    source: Source,
    stage: Stage,
    /// 받은 구조. 보일 테이블이나 열을 바꾸면 이것으로 다시 배치한다.
    map: Option<Arc<SchemaMap>>,
    picture: Diagram,
    columns: ShownColumns,
    camera: Camera,
    /// 그림이 놓이는 칸. 처음 그리기 전에는 비어 있다.
    bounds: Bounds<Pixels>,
    /// 칸의 크기를 알게 되면 그림을 화면에 맞춘다.
    fit_later: bool,
    selected: Option<usize>,
    drag: Option<Drag>,
    /// 터치패드로 확대하다 남은 거리.
    zoom_rest: f32,
    search: Entity<InputState>,
    /// 찾는 이름이 든 테이블.
    found: Vec<usize>,
    /// 찾은 것 가운데 보고 있는 것.
    found_at: usize,
    _search: Subscription,
    focus: FocusHandle,
    /// 마지막으로 그림을 저장한 폴더.
    save_folder: Option<PathBuf>,
}

impl EventEmitter<DiagramEvent> for DiagramView {}

impl Focusable for DiagramView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DiagramView {
    /// `request`를 묻기 시작한 화면을 만든다.
    pub fn new(
        request: DiagramRequest,
        model: &Entity<CatalogModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx
            .new(|cx| InputState::new(window, cx).placeholder(tr!("테이블 찾기", "Find a table")));
        let on_search = cx.subscribe_in(&search, window, Self::on_search_event);
        let mut view = Self {
            request,
            source: Source::of(model, cx),
            stage: Stage::Ready,
            map: None,
            picture: Diagram::default(),
            columns: ShownColumns::default(),
            camera: Camera::default(),
            bounds: Bounds::default(),
            fit_later: false,
            selected: None,
            drag: None,
            zoom_rest: 0.,
            search,
            found: Vec::new(),
            found_at: 0,
            _search: on_search,
            focus: cx.focus_handle(),
            save_folder: None,
        };
        view.load(Arrival::Fit, window, cx);
        view
    }

    /// `request`를 보인다. 같은 연결의 같은 것을 이미 보이고 있으면 그대로 둔다.
    pub fn open(
        &mut self,
        request: DiagramRequest,
        model: &Entity<CatalogModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same_model = self
            .source
            .model
            .upgrade()
            .is_some_and(|shown| shown.entity_id() == model.entity_id());
        if same_model && self.request == request && !matches!(self.stage, Stage::Failed(_)) {
            return;
        }
        self.withdraw(cx);
        if !same_model {
            self.source = Source::of(model, cx);
        }
        self.request = request;
        self.map = None;
        self.show(Diagram::default());
        self.load(Arrival::Fit, window, cx);
        cx.emit(DiagramEvent::Renamed);
    }

    pub fn live(&self) -> LiveKey {
        self.request.live
    }

    /// 탭에 보일 이름.
    pub fn label(&self) -> String {
        self.request.label()
    }

    /// 나가 있는 조회를 거둔다. 화면을 버리기 전에 부른다.
    pub fn withdraw(&mut self, cx: &mut Context<Self>) {
        if let Stage::Loading(inquiry) = std::mem::replace(&mut self.stage, Stage::Ready) {
            inquiry.withdraw(cx);
        }
    }

    /// 서버에 구조를 묻는다.
    fn load(&mut self, arrival: Arrival, window: &mut Window, cx: &mut Context<Self>) {
        self.withdraw(cx);
        let target = LoadTarget::SchemaMap {
            schema: Arc::clone(&self.request.schema),
        };
        let sent = match self.source.model.upgrade() {
            Some(model) => Inquiry::send(
                &model,
                target,
                window,
                cx,
                move |view: &mut Self, id, answer, _, cx| view.arrived(id, answer, arrival, cx),
            ),
            None => Err(InquiryError::Closed),
        };
        self.stage = match sent {
            Ok(inquiry) => Stage::Loading(inquiry),
            Err(error) => Stage::Failed(failure(&error)),
        };
        cx.notify();
    }

    fn arrived(&mut self, id: LoadId, answer: Answer, arrival: Arrival, cx: &mut Context<Self>) {
        if !matches!(&self.stage, Stage::Loading(inquiry) if inquiry.id() == id) {
            return;
        }
        match answer {
            Ok(Loaded::SchemaMap(map)) => {
                self.map = Some(Arc::new(*map));
                self.arrange(arrival, cx);
            }
            // 요청과 다른 종류의 결과는 오지 않는다.
            Ok(_) => return,
            Err(error) => self.stage = Stage::Failed(failure(&error)),
        }
        cx.notify();
    }

    /// 받은 구조로 그림을 다시 배치한다.
    fn arrange(&mut self, arrival: Arrival, cx: &mut Context<Self>) {
        let Some(map) = self.map.clone() else {
            return;
        };
        let (request, columns) = (self.request.clone(), self.columns);
        let picture = cx.background_spawn(async move {
            Diagram::new(&map, &request.schema, &request.scope(), columns)
        });
        let task = cx.spawn(async move |view, cx| {
            let picture = picture.await;
            view.update(cx, |view, cx| {
                view.show(picture);
                view.stage = Stage::Ready;
                if arrival == Arrival::Fit {
                    view.fit(cx);
                }
                cx.notify();
            })
            .ok();
        });
        self.stage = Stage::Arranging { _task: task };
        cx.notify();
    }

    /// 그림을 바꾼다. 고른 테이블이 새 그림에도 있으면 그대로 고른다.
    fn show(&mut self, picture: Diagram) {
        let selected = self
            .selected
            .and_then(|ix| self.picture.tables.get(ix))
            .and_then(|old| {
                let same = |new: &DiagramTable| new.name == old.name && new.schema == old.schema;
                picture.tables.iter().position(same)
            });
        self.picture = picture;
        self.selected = selected;
        self.drag = None;
        self.found.clear();
        self.found_at = 0;
    }

    /// 새로고침. 보던 자리와 배율은 그대로다. 옮긴 테이블은 배치한 자리로 돌아간다.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.source.open {
            let arrival = if self.picture.tables.is_empty() {
                Arrival::Fit
            } else {
                Arrival::Stay
            };
            self.load(arrival, window, cx);
        }
    }

    fn set_columns(&mut self, columns: ShownColumns, cx: &mut Context<Self>) {
        if self.columns != columns {
            self.columns = columns;
            self.arrange(Arrival::Fit, cx);
        }
    }

    /// 이 테이블과 이어진 테이블만 보이거나, `None`이면 스키마 전체를 보인다.
    fn set_table(&mut self, table: Option<Arc<str>>, cx: &mut Context<Self>) {
        if self.request.table != table {
            self.request.table = table;
            self.arrange(Arrival::Fit, cx);
            cx.emit(DiagramEvent::Renamed);
        }
    }

    /// 그림이 놓이는 칸의 크기. 아직 모르면 `None`이다.
    fn size(&self) -> Option<ViewSize> {
        let size = self.bounds.size;
        (size.width > px(0.) && size.height > px(0.)).then(|| ViewSize {
            width: size.width.into(),
            height: size.height.into(),
        })
    }

    /// 칸의 가운데.
    fn middle(&self) -> DiagramPoint {
        let size = self.size().unwrap_or_default();
        DiagramPoint {
            x: size.width / 2.,
            y: size.height / 2.,
        }
    }

    /// 창의 `position`을 칸 안의 자리로 바꾼다.
    fn local(&self, position: Point<Pixels>) -> DiagramPoint {
        let at = position - self.bounds.origin;
        DiagramPoint {
            x: at.x.into(),
            y: at.y.into(),
        }
    }

    /// 칸의 크기나 자리가 바뀌었다.
    fn resized(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        self.bounds = bounds;
        if std::mem::take(&mut self.fit_later) {
            self.fit(cx);
        } else {
            self.keep_visible();
        }
        cx.notify();
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        match (self.picture.bounds(), self.size()) {
            (Some(bounds), Some(size)) => self.camera = Camera::fit(&bounds, size),
            (Some(_), None) => self.fit_later = true,
            (None, _) => {}
        }
        cx.notify();
    }

    fn keep_visible(&mut self) {
        if let (Some(bounds), Some(size)) = (self.picture.bounds(), self.size()) {
            self.camera.keep_visible(&bounds, size);
        }
    }

    fn pan(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        self.camera.pan(dx, dy);
        self.keep_visible();
        cx.notify();
    }

    fn zoom(&mut self, zoom: Zoom, at: DiagramPoint, cx: &mut Context<Self>) {
        self.camera.zoom(zoom, at);
        self.keep_visible();
        cx.notify();
    }

    fn full_size(&mut self, cx: &mut Context<Self>) {
        self.camera.full_size(self.middle());
        self.keep_visible();
        cx.notify();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let at = self.local(event.position);
        let table = self.picture.table_at(self.camera.point_at(at));
        self.selected = table;
        // 오른쪽 단추는 고르기만 한다. 이어서 뜨는 메뉴가 고른 테이블의 것이다.
        self.drag = (event.button == MouseButton::Left)
            .then(|| table.map_or(Drag::Picture(at), |table| Drag::Pressed(table, at)));
        if event.button == MouseButton::Left && event.click_count == 2 {
            self.inspect_selected(ObjectTab::Columns, cx);
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else {
            return;
        };
        // 칸 밖에서 단추를 놓았다.
        if !event.dragging() {
            self.drag = None;
            return;
        }
        let at = self.local(event.position);
        match drag {
            Drag::Picture(last) => {
                self.drag = Some(Drag::Picture(at));
                self.pan(at.x - last.x, at.y - last.y, cx);
            }
            Drag::Pressed(table, start) => {
                if (at.x - start.x).abs().max((at.y - start.y).abs()) >= DRAG_START {
                    self.move_table(table, start, at, cx);
                }
            }
            Drag::Table(table, last) => self.move_table(table, last, at, cx),
        }
    }

    fn move_table(
        &mut self,
        table: usize,
        from: DiagramPoint,
        to: DiagramPoint,
        cx: &mut Context<Self>,
    ) {
        let scale = self.camera.scale();
        self.picture
            .move_table(table, (to.x - from.x) / scale, (to.y - from.y) / scale);
        self.drag = Some(Drag::Table(table, to));
        cx.notify();
    }

    /// 휠은 그림을 옮기고, Ctrl+휠은 포인터가 있는 곳을 중심으로 확대하거나 축소한다.
    fn on_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(WHEEL_LINE);
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        if !event.modifiers.secondary(cx) {
            self.pan(dx, dy, cx);
            return;
        }
        let at = self.local(event.position);
        match event.delta {
            ScrollDelta::Lines(_) => self.zoom_by(dy, at, cx),
            ScrollDelta::Pixels(_) => {
                self.zoom_rest += dy;
                if self.zoom_rest.abs() >= WHEEL_ZOOM {
                    let rest = std::mem::take(&mut self.zoom_rest);
                    self.zoom_by(rest, at, cx);
                }
            }
        }
    }

    fn zoom_by(&mut self, delta: f32, at: DiagramPoint, cx: &mut Context<Self>) {
        if delta > 0. {
            self.zoom(Zoom::In, at, cx);
        } else if delta < 0. {
            self.zoom(Zoom::Out, at, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, modifiers) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        if modifiers.alt {
            return;
        }
        let command = modifiers.secondary(cx);
        match key {
            "f" if command => self
                .search
                .update(cx, |search, cx| search.focus(window, cx)),
            "+" | "=" => self.zoom(Zoom::In, self.middle(), cx),
            "-" => self.zoom(Zoom::Out, self.middle(), cx),
            "0" => self.fit(cx),
            _ if command => return,
            "1" => self.full_size(cx),
            "left" => self.pan(KEY_STEP, 0., cx),
            "right" => self.pan(-KEY_STEP, 0., cx),
            "up" => self.pan(0., KEY_STEP, cx),
            "down" => self.pan(0., -KEY_STEP, cx),
            "enter" => self.inspect_selected(ObjectTab::Columns, cx),
            "escape" if self.selected.is_some() => {
                self.selected = None;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_search_event(
        &mut self,
        search: &Entity<InputState>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let text = search.read(cx).value();
                self.find(&text, cx);
            }
            InputEvent::PressEnter { shift, .. } => {
                if self.found.is_empty() {
                    let text = search.read(cx).value();
                    self.find(&text, cx);
                } else {
                    self.step_found(if *shift { -1 } else { 1 }, cx);
                }
            }
            InputEvent::Focus | InputEvent::Blur => {}
        }
    }

    /// 이름에 `text`가 든 테이블을 찾아 첫 번째 것을 보인다. `text`로 시작하는 이름이 먼저다.
    fn find(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_lowercase();
        self.found.clear();
        self.found_at = 0;
        if !text.is_empty() {
            let mut found: Vec<(bool, usize)> = self
                .picture
                .tables
                .iter()
                .enumerate()
                .filter_map(|(ix, table)| {
                    let name = table.name.to_lowercase();
                    name.contains(&text).then(|| (!name.starts_with(&text), ix))
                })
                .collect();
            found.sort_unstable();
            self.found = found.into_iter().map(|(_, ix)| ix).collect();
        }
        self.show_found();
        cx.notify();
    }

    /// 찾은 테이블 가운데 `step`만큼 뒤의 것을 보인다. 끝을 넘으면 돌아간다.
    fn step_found(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.found.len();
        self.found_at = self
            .found_at
            .checked_add_signed(step)
            .map_or(count - 1, |next| if next < count { next } else { 0 });
        self.show_found();
        cx.notify();
    }

    fn show_found(&mut self) {
        let Some(ix) = self.found.get(self.found_at).copied() else {
            return;
        };
        self.selected = Some(ix);
        if let (Some(table), Some(size)) = (self.picture.tables.get(ix), self.size()) {
            self.camera.reveal(&table.rect, size);
        }
    }

    /// 고른 테이블의 이름.
    #[cfg(test)]
    pub fn selected_name(&self) -> Option<String> {
        self.selected_table().map(|table| table.name.to_string())
    }

    fn selected_table(&self) -> Option<&DiagramTable> {
        self.picture.tables.get(self.selected?)
    }

    /// 테이블을 객체 패널에 여는 요청. 다른 스키마의 테이블은 종류를 몰라 열지 않는다.
    fn inspect_request(
        &self,
        table: &DiagramTable,
        tab: ObjectTab,
        cx: &App,
    ) -> Option<InspectRequest> {
        let model = self.source.live()?;
        let map = self.map.as_ref()?;
        if table.place == DiagramPlace::Outside {
            return None;
        }
        let kind = map.tables.iter().find(|of| of.name == table.name)?.kind;
        let groups: GroupTable = model.read(cx).tree().groups();
        let name = (&*table.schema, &*table.name);
        Some(InspectRequest {
            tab,
            ..InspectRequest::of_relation(self.request.live, name, kind, groups)
        })
    }

    fn inspect_selected(&mut self, tab: ObjectTab, cx: &mut Context<Self>) {
        let request = self
            .selected_table()
            .and_then(|table| self.inspect_request(table, tab, cx));
        if let Some(request) = request {
            cx.emit(DiagramEvent::Inspect(request));
        }
    }

    /// 테이블의 데이터를 여는 요청.
    fn data_request(&self, table: &DiagramTable, cx: &App) -> Option<DiagramEvent> {
        let model = self.source.live()?;
        let dialect: SqlDialect = model.read(cx).dialect();
        Some(DiagramEvent::OpenData {
            live: self.request.live,
            name: table.name.to_string(),
            sql: table_select(&table.schema, &table.name, dialect),
        })
    }

    /// 그림 전체를 SVG 파일로 저장한다.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picture.tables.is_empty() {
            return;
        }
        let folder = self
            .save_folder
            .clone()
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let name = file_name(&self.request);
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            // 고르는 동안 바뀐 그림도 담게 저장할 때의 그림을 쓴다.
            let Ok(svg) = view.update(cx, |view, cx| {
                view.save_folder = path.parent().map(Path::to_owned);
                view.picture.to_svg(&paint::svg_colors(cx))
            }) else {
                return;
            };
            let (saved, path) = cx
                .background_spawn(async move { (std::fs::write(&path, svg), path) })
                .await;
            view.update_in(cx, |_, window, cx| {
                let file = path.display();
                let (kind, id, text) = match saved {
                    Ok(()) => (
                        NotificationType::Success,
                        "diagram-saved",
                        tr_format!(
                            "다이어그램을 저장했습니다: {file}",
                            "Saved the diagram: {file}"
                        ),
                    ),
                    Err(error) => (
                        NotificationType::Error,
                        "diagram-not-saved",
                        tr_format!(
                            "다이어그램을 저장하지 못했습니다({file}): {error}",
                            "Could not save the diagram ({file}): {error}"
                        ),
                    ),
                };
                push_note(kind, id, text, window, cx);
            })
            .ok();
        })
        .detach();
    }
}

/// 그림을 읽어 온 트리 연결.
struct Source {
    model: WeakEntity<CatalogModel>,
    /// 연결이 열려 있다. 새로고침하고 테이블을 열 수 있다.
    open: bool,
    _changes: [Subscription; 2],
}

impl Source {
    fn of(model: &Entity<CatalogModel>, cx: &mut Context<DiagramView>) -> Self {
        Self {
            model: model.downgrade(),
            open: is_open(model.read(cx)),
            _changes: [
                cx.observe(model, |view, model, cx| {
                    let open = is_open(model.read(cx));
                    if view.source.open != open {
                        view.source.open = open;
                        cx.notify();
                    }
                }),
                // 연결을 끊거나 다시 연결하면 모델이 사라진다. 그림은 남는다.
                cx.observe_release(model, |view, _, cx| {
                    view.source.open = false;
                    cx.notify();
                }),
            ],
        }
    }

    /// 열려 있는 연결. 끊겼으면 `None`이다.
    fn live(&self) -> Option<Entity<CatalogModel>> {
        self.model.upgrade().filter(|_| self.open)
    }
}

fn is_open(model: &CatalogModel) -> bool {
    matches!(model.status(), CatalogStatus::Open)
}

fn failure(error: &InquiryError) -> String {
    let failed = |message: &str| {
        tr_format!(
            "구조를 읽지 못했습니다: {message}",
            "Could not read the structure: {message}"
        )
    };
    error.text(failed, CLOSED_TEXT)
}

/// 저장할 파일의 이름. 파일 이름에 쓸 수 없는 글자는 `_`로 바꾼다.
fn file_name(request: &DiagramRequest) -> String {
    let name = match &request.table {
        Some(table) => format!("{}.{table}", request.schema),
        None => request.schema.to_string(),
    };
    let safe: String = name
        .chars()
        .map(|ch| match ch {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            ch if ch.is_control() => '_',
            ch => ch,
        })
        .collect();
    format!("{safe}.svg")
}

/// 그림 위에서 오른쪽 단추를 누른 메뉴. 테이블 위면 그 테이블의 일을 먼저 둔다.
fn diagram_menu(
    menu: PopupMenu,
    view: &WeakEntity<DiagramView>,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(entity) = view.upgrade() else {
        return menu;
    };
    let shown = entity.read(cx);
    let run = |act: fn(&mut DiagramView, &mut Window, &mut Context<DiagramView>)| {
        let view = view.clone();
        move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
            view.update(cx, |view, cx| act(view, window, cx)).ok();
        }
    };
    let emit = |event: Option<DiagramEvent>| {
        let view = view.clone();
        move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(event) = event.clone() {
                view.update(cx, |_, cx| cx.emit(event)).ok();
            }
        }
    };
    let mut menu = menu;
    if let Some(table) = shown.selected_table() {
        let data = shown.data_request(table, cx);
        let inspect = |tab| {
            shown
                .inspect_request(table, tab, cx)
                .map(DiagramEvent::Inspect)
        };
        for (label, event) in [
            (MENU_DATA, data),
            (MENU_INFO, inspect(ObjectTab::Columns)),
            (MENU_DDL, inspect(ObjectTab::Ddl)),
        ] {
            menu = menu.item(
                PopupMenuItem::new(label.get())
                    .disabled(event.is_none())
                    .on_click(emit(event)),
            );
        }
        let name = table.name.to_string();
        menu = menu.item(
            PopupMenuItem::new(MENU_COPY_NAME.get()).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
            }),
        );
        if table.place == DiagramPlace::Inside
            && shown.request.table.as_deref() != Some(&*table.name)
        {
            let (view, name) = (view.clone(), Arc::<str>::from(&*table.name));
            menu = menu.item(
                PopupMenuItem::new(MENU_NEAR.get()).on_click(move |_, _, cx| {
                    view.update(cx, |view, cx| view.set_table(Some(name.clone()), cx))
                        .ok();
                }),
            );
        }
        menu = menu.separator();
    }
    if shown.request.table.is_some() {
        menu = menu.item(
            PopupMenuItem::new(MENU_WHOLE.get())
                .on_click(run(|view, _, cx| view.set_table(None, cx))),
        );
    }
    menu.item(
        PopupMenuItem::new(toolbar::FIT_LABEL.get()).on_click(run(|view, _, cx| view.fit(cx))),
    )
    .item(
        PopupMenuItem::new(toolbar::REFRESH_LABEL.get())
            .disabled(!shown.source.open)
            .on_click(run(DiagramView::refresh)),
    )
    .item(
        PopupMenuItem::new(toolbar::SAVE_LABEL.get())
            .disabled(shown.picture.tables.is_empty())
            .on_click(run(DiagramView::save)),
    )
}

impl DiagramView {
    /// 그림이 없을 때 가운데에 보일 것. 그림이 있으면 `None`이다.
    fn render_empty(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.picture.tables.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let label = |id: &'static str, text: String, color| {
            Label::new(text)
                .id(id)
                .max_w(px(560.))
                .text_center()
                .text_color(color)
        };
        let missing = match self.request.table {
            Some(_) => TABLE_GONE_TEXT,
            None => NO_TABLES_TEXT,
        };
        let message = match &self.stage {
            Stage::Loading(_) | Stage::Arranging { .. } => {
                label("diagram-loading", LOADING_TEXT.get().to_owned(), muted)
            }
            Stage::Failed(message) => label("diagram-error", message.clone(), danger),
            Stage::Ready => label("diagram-empty", missing.get().to_owned(), muted),
        };
        let retry = matches!(self.stage, Stage::Failed(_)) && self.source.open;
        Some(
            v_flex()
                .absolute()
                .inset_0()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .child(message)
                .when(retry, |column| {
                    column.child(
                        Button::new("diagram-retry")
                            .outline()
                            .label(tr!("다시 시도", "Try again"))
                            .on_click(cx.listener(|view, _, window, cx| view.refresh(window, cx))),
                    )
                })
                .into_any_element(),
        )
    }

    /// 보이는 테이블의 이름과 자리. 그림은 글자를 직접 그려 화면 읽기 프로그램이 읽을 수 없으므로, 화면 읽기가 켜진 동안에만
    /// 보이지 않는 상자를 겹쳐 둔다. 화면 테스트도 이것으로 테이블을 찾는다.
    fn render_names(&self, window: &Window) -> Vec<AnyElement> {
        if !cfg!(test) && !window.is_a11y_active() {
            return Vec::new();
        }
        let Some(size) = self.size() else {
            return Vec::new();
        };
        self.picture
            .tables
            .iter()
            .enumerate()
            .filter_map(|(ix, table)| {
                let placed = self.camera.place(&table.rect);
                let (left, top) = (placed.x.max(0.), placed.y.max(0.));
                let (right, bottom) = (
                    placed.right().min(size.width),
                    placed.bottom().min(size.height),
                );
                (left < right && top < bottom).then(|| {
                    div()
                        .id(("diagram-table", ix))
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(right - left))
                        .h(px(bottom - top))
                        .role(Role::ListItem)
                        .aria_label(self.table_text(ix, table))
                        .test_support()
                        .into_any_element()
                })
            })
            .collect()
    }

    /// 화면 읽기 프로그램이 읽을 글: 테이블 이름과 가리키는 테이블들.
    fn table_text(&self, ix: usize, table: &DiagramTable) -> String {
        let (targets, _) = self.picture.neighbours(ix);
        let names: Vec<&str> = targets
            .iter()
            .map(|target| &*self.picture.tables[*target].title)
            .collect();
        if names.is_empty() {
            return table.title.to_string();
        }
        tr_format!(
            "{}, 외래 키가 가리키는 테이블: {}",
            "{}, foreign keys to: {}",
            table.title,
            names.join(", ")
        )
    }

    fn render_canvas(&self, cx: &mut Context<Self>) -> AnyElement {
        let (measured, painted) = (cx.entity().downgrade(), cx.entity().downgrade());
        let known = self.bounds;
        canvas(
            move |bounds, _, cx| {
                if bounds != known {
                    // 그리는 동안에는 다시 그리라고 알릴 수 없다. 다 그린 뒤에 알린다.
                    cx.defer(move |cx| {
                        measured
                            .update(cx, |view, cx| view.resized(bounds, cx))
                            .ok();
                    });
                }
            },
            move |bounds, (), window, cx| {
                painted
                    .update(cx, |view, cx| view.paint(bounds, window, cx))
                    .ok();
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

impl Render for DiagramView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let ring = cx.theme().ring;
        let picture = div()
            .id("diagram")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(paint::canvas(cx))
            .border_1()
            .border_color(cx.theme().border)
            .track_focus(&self.focus)
            .focus_visible(move |style| style.border_color(ring))
            .role(Role::List)
            .aria_label(self.label())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            // 메뉴가 뜨기 전에 고르도록 캡처 단계에서 받는다.
            .capture_any_mouse_down(cx.listener(|view, event: &MouseDownEvent, window, cx| {
                if event.button == MouseButton::Right && view.bounds.contains(&event.position) {
                    view.on_mouse_down(event, window, cx);
                }
            }))
            .on_mouse_move(cx.listener(|view, event, _, cx| view.on_mouse_move(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.drag = None),
            )
            .on_scroll(cx.listener(|view, event, _, cx| view.on_wheel(event, cx)))
            .on_key_down(cx.listener(Self::on_key))
            .child(self.render_canvas(cx))
            .children(self.render_names(window))
            .children(self.render_empty(cx))
            .test_support()
            .context_menu(move |menu, _, cx| diagram_menu(menu, &view, cx));
        v_flex()
            .size_full()
            .child(self.render_toolbar(cx))
            .child(picture)
    }
}
