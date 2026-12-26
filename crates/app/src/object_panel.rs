//! 객체 패널(#69): 트리에서 연 관계·객체의 정보와 DDL. 작업 영역 오른쪽에 붙는 `work-split`의 둘째 칸이다.
//!
//! 패널은 트리에서 일부러 연 객체 하나를 보이고 트리 선택을 따라 바뀌지 않는다. 조회는 그 연결의 트리 작업에 보낸다
//! ([`CatalogModel::inspect`]). 관계는 `열`·묶음(그 DB의 묶음 표)·`DDL` 탭이고, 탭을 처음 볼 때 불러온다. 다른
//! 객체는 DDL만 보인다.
//!
//! 모델은 약하게 든다. 연결을 끊거나 다시 연결하면 모델이 사라져, 읽어 둔 글은 남고 새로고침은 되지 않는다. 패널은
//! 처음 열 때 만들고, 닫으면 버린다(에디터가 든 글자 모양 메모리를 놓는다).

use std::ops::Range;
use std::sync::Arc;

use dadb_core::{
    ColumnDetail, ColumnSource, Ddl, DdlGap, GroupParent, IdentityKind, ObjectGroup, ObjectInfo,
    RelationDetails, RelationKind, Text, VIEW_LIMITS, cut_long_line, tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, Entity,
    EventEmitter, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, SharedString, Styled as _, Subscription, Task, TestSupportExt as _,
    UniformListScrollHandle, WeakEntity, Window, div, px, uniform_list,
};

use crate::catalog_model::{CatalogModel, CatalogStatus, Inspected};
use crate::catalog_session::{DetailsLoaded, InspectTarget, LoadId, LoadTarget, Loaded};
use crate::catalog_tree::GroupTable;
use crate::live::LiveKey;
use crate::panel_rows::{
    column_detail_text, group_item_text, group_text, object_detail_text, relation_kind_text,
};
use crate::query_state::{query_error_text, with_commas};
use crate::tab_item::tab_item;

/// 패널의 처음 너비. 작업 영역과의 경계를 끌어 바꾸고, 바꾼 너비는 저장하지 않는다(#85).
/// 객체 패널의 처음 너비. 작업 영역과의 경계를 끌어 바꾸고, 바꾼 너비는 화면 배치 파일에 남긴다(#123).
pub const OBJECT_PANEL_WIDTH: Pixels = px(420.);
pub const OBJECT_PANEL_MIN_WIDTH: Pixels = px(300.);
pub const OBJECT_PANEL_MAX_WIDTH: Pixels = px(900.);

/// 패널 에디터에 넣는 DDL의 최대 크기(바이트). 넘으면 앞부분만 넣고 알린다. 복사와 새 탭은 전체를 쓴다.
/// 에디터는 여러 줄 SQL 글 1바이트에 약 100바이트를 들어(구문 색 포함, #69 6단계 측정: 약 `450 KiB` DDL에
/// +48 MB), 패널을 연 채로도 대기 메모리 목표(150 MB) 안에 두려고 `256 KiB`로 둔다.
pub const DDL_SHOWN_BYTES: usize = 256 << 10;

/// DDL에 넣지 않는 것(#69 수행계획서 2절).
pub const DDL_OMISSION_TEXT: Text = Text::new(
    "소유자·권한·정책은 넣지 않습니다",
    "Owners, permissions and policies are not included",
);
pub const LOADING_TEXT: Text = Text::new("불러오는 중…", "Loading…");
pub const MISSING_TEXT: Text = Text::new(
    "이 객체가 없습니다(삭제됐거나 이름이 바뀌었습니다)",
    "This object does not exist (it was dropped or renamed)",
);
pub const EMPTY_TEXT: Text = Text::new("(비어 있음)", "(empty)");

/// 목록 한 줄의 높이.
const ROW_HEIGHT: Pixels = px(24.);
/// 설명이 있는 줄에서 이름이 쓸 수 있는 가장 큰 너비.
const NAME_WIDTH: Pixels = px(160.);

/// 보일 탭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectTab {
    Columns,
    Group(ObjectGroup),
    Ddl,
}

/// 패널에 열 것. 트리 노드에서 만든다(`ConnectionPanel`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectRequest {
    pub live: LiveKey,
    pub target: InspectTarget,
    /// 관계면 그 관계 종류의 묶음(탭). 다른 객체는 비어 있다.
    pub groups: &'static [ObjectGroup],
    /// 머리 줄: 종류와 이름(`테이블 public.orders`, `인덱스 orders_pkey`). 이름이 없는 객체는 트리 행의 글이다.
    pub title: String,
    /// 객체가 있는 자리(`public.orders`). 관계는 `None`이다.
    pub subtitle: Option<String>,
    pub tab: ObjectTab,
}

impl InspectRequest {
    /// 관계의 `열` 탭. `groups`는 그 연결의 묶음 표다.
    pub fn of_relation(
        live: LiveKey,
        (schema, name): (&str, &str),
        kind: RelationKind,
        groups: GroupTable,
    ) -> Self {
        Self {
            live,
            target: InspectTarget::Relation {
                schema: schema.into(),
                name: name.into(),
                kind,
            },
            groups: groups.groups(GroupParent::Relation(kind)),
            title: relation_title(kind, schema, name),
            subtitle: None,
            tab: ObjectTab::Columns,
        }
    }

    /// 스키마 안의 함수나 프로시저의 `DDL` 탭. `arguments`는 겹쳐 정의할 수 있는 DB에만 있다.
    pub fn of_routine(
        live: LiveKey,
        (schema, name): (&str, &str),
        group: ObjectGroup,
        arguments: Option<&str>,
    ) -> Self {
        let shown = match arguments {
            Some(arguments) => format!("{name}({arguments})"),
            None => name.to_owned(),
        };
        Self {
            live,
            target: InspectTarget::Object {
                schema: schema.into(),
                relation: None,
                group,
                name: name.into(),
                arguments: arguments.map(Arc::from),
            },
            groups: &[],
            title: format!("{} {shown}", group_item_text(group)),
            subtitle: Some(schema.to_owned()),
            tab: ObjectTab::Ddl,
        }
    }
}

/// 관계를 연 패널의 머리 줄(`테이블 public.orders`).
pub fn relation_title(kind: RelationKind, schema: &str, name: &str) -> String {
    format!("{} {schema}.{name}", relation_kind_text(kind))
}

/// 패널이 `MainView`에 바라는 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectPanelEvent {
    /// DDL을 새 편집 탭에 연다. 그 객체의 연결이 열려 있으면 그 연결을 쓴다. 실행하지 않는다.
    /// `text`는 새 탭이 가질 사본이다. 탭은 고쳐 쓰는 글이라 패널의 글을 나눠 들 수 없어, 누를 때마다 한 번 복사한다.
    OpenInTab {
        text: String,
        live: LiveKey,
    },
    Close,
}

/// 탭 하나의 내용을 불러온 상태.
enum Part<T> {
    NotAsked,
    Loading(LoadId),
    Loaded(T),
    Failed(String),
}

impl<T> Part<T> {
    fn loading(&self) -> Option<LoadId> {
        match self {
            Self::Loading(id) => Some(*id),
            _ => None,
        }
    }
}

/// 보이는 대상.
struct Shown {
    request: InspectRequest,
    model: WeakEntity<CatalogModel>,
    tab: ObjectTab,
    details: Part<Box<DetailsLoaded>>,
    ddl: Part<Ddl>,
    /// 새로고침할 수 있다(모델이 있고 트리 연결이 열려 있다). 바뀔 때만 다시 그린다.
    refreshable: bool,
    _model: Vec<Subscription>,
}

pub struct ObjectPanel {
    /// 패널이 있는 창. 에디터 글은 창이 있어야 바꿀 수 있다.
    window: AnyWindowHandle,
    shown: Option<Shown>,
    /// DDL 글을 보이는 에디터. 읽기 전용으로 그려 고르기·복사·찾기만 된다. 보일 DDL 글이 있을 때만 둔다.
    editor: Option<Entity<EditorState>>,
    /// 에디터에 넣은 글이 DDL의 앞부분이다.
    cut: bool,
    fill: Option<Task<()>>,
    columns_scroll: UniformListScrollHandle,
    objects_scroll: UniformListScrollHandle,
}

impl EventEmitter<ObjectPanelEvent> for ObjectPanel {}

impl ObjectPanel {
    pub fn new(window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self {
            window: window.window_handle(),
            shown: None,
            editor: None,
            cut: false,
            fill: None,
            columns_scroll: UniformListScrollHandle::new(),
            objects_scroll: UniformListScrollHandle::new(),
        }
    }

    /// `request`를 보인다. 앞 대상의 요청은 거두고, 그 탭의 내용을 불러온다.
    pub fn open(
        &mut self,
        request: InspectRequest,
        model: &Entity<CatalogModel>,
        cx: &mut Context<Self>,
    ) {
        self.withdraw(cx);
        let subscriptions = vec![
            cx.subscribe(model, |panel, model, event: &Inspected, cx| {
                panel.on_inspected(&model, event.0, cx);
            }),
            cx.observe(model, |panel, model, cx| panel.on_model_changed(&model, cx)),
            // 연결을 끊거나 다시 연결하면 모델이 사라진다. 기다리던 요청은 오지 않는다.
            cx.observe_release(model, |panel, _, cx| {
                if let Some(shown) = &mut panel.shown {
                    shown.refreshable = false;
                    if shown.details.loading().is_some() {
                        shown.details = Part::Failed(CLOSED_TEXT.get().to_owned());
                    }
                    if shown.ddl.loading().is_some() {
                        shown.ddl = Part::Failed(CLOSED_TEXT.get().to_owned());
                    }
                }
                cx.notify();
            }),
        ];
        let tab = request.tab;
        // 다른 대상의 목록은 맨 위부터 보인다.
        self.columns_scroll = UniformListScrollHandle::new();
        self.objects_scroll = UniformListScrollHandle::new();
        self.shown = Some(Shown {
            refreshable: refreshable(model.read(cx)),
            request,
            model: model.downgrade(),
            tab,
            details: Part::NotAsked,
            ddl: Part::NotAsked,
            _model: subscriptions,
        });
        self.set_ddl_text(cx);
        self.load_tab(cx);
        cx.notify();
    }

    /// 보이는 탭. 대상이 없으면 `None`.
    #[cfg(test)]
    pub fn tab(&self) -> Option<ObjectTab> {
        self.shown.as_ref().map(|shown| shown.tab)
    }

    /// 탭을 바꾼다. 처음 보는 탭이면 불러온다.
    pub fn set_tab(&mut self, tab: ObjectTab, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.shown else {
            return;
        };
        if shown.tab != tab {
            shown.tab = tab;
            self.load_tab(cx);
            cx.notify();
        }
    }

    /// 보이는 탭을 다시 불러온다. 다른 탭은 다음에 볼 때 불러온다. 새로고침할 수 없으면 아무것도 하지 않는다.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.shown.as_ref().is_some_and(|shown| shown.refreshable) {
            return;
        }
        self.withdraw(cx);
        if let Some(shown) = &mut self.shown {
            shown.details = Part::NotAsked;
            shown.ddl = Part::NotAsked;
        }
        self.load_tab(cx);
        cx.notify();
    }

    /// 패널을 닫기 전에 부른다. 나가 있는 요청을 거두고 대상을 놓는다.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.withdraw(cx);
        self.shown = None;
    }

    /// 나가 있는 요청을 거둔다.
    fn withdraw(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        let ids: Vec<LoadId> = [shown.details.loading(), shown.ddl.loading()]
            .into_iter()
            .flatten()
            .collect();
        if let Some(model) = shown.model.upgrade() {
            model.update(cx, |model, _| {
                for id in ids {
                    model.withdraw_inspect(id);
                }
            });
        }
    }

    /// 보이는 탭의 내용을 아직 묻지 않았으면 불러온다.
    fn load_tab(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.shown else {
            return;
        };
        let target = match shown.tab {
            ObjectTab::Columns | ObjectTab::Group(_) => {
                if !matches!(shown.details, Part::NotAsked) {
                    return;
                }
                let InspectTarget::Relation { schema, name, .. } = &shown.request.target else {
                    return;
                };
                LoadTarget::Details {
                    schema: schema.clone(),
                    relation: name.clone(),
                    groups: shown.request.groups,
                }
            }
            ObjectTab::Ddl => {
                if !matches!(shown.ddl, Part::NotAsked) {
                    return;
                }
                LoadTarget::Ddl(shown.request.target.clone())
            }
        };
        let details = matches!(target, LoadTarget::Details { .. });
        let part = match shown.model.upgrade() {
            Some(model) => model.update(cx, |model, cx| match model.inspect(target, cx) {
                Some(id) => Ok(id),
                None => Err(status_text(model.status())),
            }),
            None => Err(CLOSED_TEXT.get().to_owned()),
        };
        match (details, part) {
            (true, Ok(id)) => shown.details = Part::Loading(id),
            (true, Err(message)) => shown.details = Part::Failed(message),
            (false, Ok(id)) => shown.ddl = Part::Loading(id),
            (false, Err(message)) => shown.ddl = Part::Failed(message),
        }
    }

    fn on_inspected(&mut self, model: &Entity<CatalogModel>, id: LoadId, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.shown else {
            return;
        };
        let ddl = if shown.details.loading() == Some(id) {
            false
        } else if shown.ddl.loading() == Some(id) {
            true
        } else {
            return;
        };
        let Some(result) = model.update(cx, |model, _| model.take_inspected(id)) else {
            return;
        };
        match (ddl, result) {
            (false, Ok(Loaded::Details(loaded))) => shown.details = Part::Loaded(loaded),
            (true, Ok(Loaded::Ddl(text))) => shown.ddl = Part::Loaded(text),
            (false, Err(err)) => shown.details = Part::Failed(query_error_text(&err)),
            (true, Err(err)) => shown.ddl = Part::Failed(query_error_text(&err)),
            // 요청과 다른 종류의 결과는 오지 않는다.
            (_, Ok(_)) => return,
        }
        if ddl {
            self.set_ddl_text(cx);
        }
        cx.notify();
    }

    /// 트리 연결의 상태가 바뀌었다. 연결을 열지 못하면 기다리던 요청은 오지 않아 실패로 둔다.
    fn on_model_changed(&mut self, model: &Entity<CatalogModel>, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.shown else {
            return;
        };
        let status = model.read(cx).status();
        let mut changed = false;
        if let CatalogStatus::Unavailable(message) = status {
            let message = message.to_owned();
            if shown.details.loading().is_some() {
                shown.details = Part::Failed(message.clone());
                changed = true;
            }
            if shown.ddl.loading().is_some() {
                shown.ddl = Part::Failed(message);
                changed = true;
            }
        }
        let refreshable = refreshable(model.read(cx));
        if shown.refreshable != refreshable {
            shown.refreshable = refreshable;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// 보이는 DDL 글(전체). 글이 아니면 `None`.
    pub fn ddl_text(&self) -> Option<&str> {
        match &self.shown.as_ref()?.ddl {
            Part::Loaded(Ddl::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// 에디터 글을 DDL 글의 앞부분으로 바꾼다. 글이 없으면 에디터를 버린다. 에디터는 창이 있어야 만들고 글을
    /// 바꾸므로 지금 일이 끝난 뒤 창에서 한다.
    fn set_ddl_text(&mut self, cx: &mut Context<Self>) {
        let window = self.window;
        self.fill = Some(cx.spawn(async move |panel, cx| {
            let _ = cx.update_window(window, |_, window, cx| {
                panel.update(cx, |panel, cx| panel.fill_editor(window, cx))
            });
        }));
    }

    fn fill_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(full) = self.shown.as_ref().and_then(|shown| match &shown.ddl {
            Part::Loaded(Ddl::Text(text)) => Some(text.as_str()),
            _ => None,
        }) else {
            self.cut = false;
            if self.editor.take().is_some() {
                cx.notify();
            }
            return;
        };
        let (text, cut) = shown_ddl(full);
        self.cut = cut;
        let editor = self.editor.get_or_insert_with(|| {
            cx.new(|cx| {
                EditorState::new(window, cx)
                    .language("sql")
                    .line_number(true)
                    .searchable(true)
            })
        });
        editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        cx.notify();
    }

    /// 에디터의 글. 에디터가 없으면 `None`.
    #[cfg(test)]
    pub fn editor_text(&self, cx: &App) -> Option<String> {
        self.editor
            .as_ref()
            .map(|editor| editor.read(cx).value().to_string())
    }

    #[cfg(test)]
    pub fn editor(&self) -> Option<&Entity<EditorState>> {
        self.editor.as_ref()
    }

    /// 새로고침할 수 있는지(단추가 켜졌는지).
    #[cfg(test)]
    pub fn refreshable(&self) -> bool {
        self.shown.as_ref().is_some_and(|shown| shown.refreshable)
    }

    fn copy_ddl(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.ddl_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    fn open_in_tab(&mut self, cx: &mut Context<Self>) {
        let (Some(text), Some(shown)) = (self.ddl_text(), &self.shown) else {
            return;
        };
        let event = ObjectPanelEvent::OpenInTab {
            text: text.to_owned(),
            live: shown.request.live,
        };
        cx.emit(event);
    }
}

/// 모델이 끊긴 뒤(연결을 끊었거나 다시 연결했다) 새로 불러오려 할 때의 문구.
pub const CLOSED_TEXT: Text = Text::new(
    "연결이 닫혀 새로고침할 수 없습니다",
    "Cannot refresh because the connection is closed",
);

fn refreshable(model: &CatalogModel) -> bool {
    matches!(model.status(), CatalogStatus::Open)
}

/// 트리 연결이 열려 있지 않을 때 보일 문구.
fn status_text(status: CatalogStatus<'_>) -> String {
    match status {
        CatalogStatus::Unavailable(message) | CatalogStatus::Lost(message) => message.to_owned(),
        CatalogStatus::Connecting | CatalogStatus::Open => CLOSED_TEXT.get().to_owned(),
    }
}

/// 에디터에 넣을 DDL 글과 잘랐는지. 앞 [`DDL_SHOWN_BYTES`](글자 경계)까지 넣고, 너무 긴 줄은 값 패널처럼 앞부분만
/// 둔다(`VIEW_LIMITS.line_bytes`, 에디터가 그린 줄의 글자 모양을 들고 있어서).
pub fn shown_ddl(full: &str) -> (&str, bool) {
    let mut end = full.len().min(DDL_SHOWN_BYTES);
    while !full.is_char_boundary(end) {
        end -= 1;
    }
    let text = cut_long_line(&full[..end], VIEW_LIMITS.line_bytes);
    (text, text.len() < full.len())
}

/// DDL을 앞부분만 보일 때의 알림.
pub fn cut_text() -> String {
    tr_format!(
        "DDL이 길어 앞부분만 보입니다({} KiB, 한 줄은 {} KiB까지). 복사와 새 탭에는 전체가 \
         들어갑니다",
        "The DDL is long, so only the beginning is shown ({} KiB, up to {} KiB per line). Copy \
         and Open in new tab include all of it",
        DDL_SHOWN_BYTES >> 10,
        VIEW_LIMITS.line_bytes >> 10
    )
}

/// DDL을 보일 수 없는 까닭.
pub fn gap_text(gap: DdlGap) -> &'static str {
    match gap {
        DdlGap::NoPrivilege => tr!(
            "권한이 없어 DDL을 읽지 못했습니다",
            "Could not read the DDL because you do not have permission"
        ),
        DdlGap::Encrypted => tr!(
            "암호화해 만든 객체라 DDL을 볼 수 없습니다",
            "The DDL is not available because the object was created encrypted"
        ),
        DdlGap::PartOfTable => tr!(
            "테이블 정의의 일부입니다. 테이블의 DDL에서 확인하세요",
            "This is part of the table definition. See the DDL of the table"
        ),
        DdlGap::Unsupported => tr!(
            "이 종류의 DDL은 표시하지 않습니다",
            "DDL is not shown for this kind of object"
        ),
    }
}

/// 바이트 수를 읽기 쉬운 단위로(1024 단위, 소수 한 자리).
pub fn bytes_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "보일 값은 소수 한 자리라 2^53을 넘는 바이트 수의 오차는 보이지 않는다"
    )]
    let mut value = bytes as f64 / 1024.;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < UNITS.len() {
        value /= 1024.;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// 관계 정보의 머리 줄: 행 수 어림, 크기, 저장 방식. 모르는 값은 `–`다.
pub fn summary_text(details: &RelationDetails) -> String {
    let rows = details.estimated_rows.map_or_else(
        || tr!("행 수 –", "Rows: –").to_owned(),
        |rows| {
            let rows = usize::try_from(rows).unwrap_or(usize::MAX);
            tr_format!("행 약 {}", "Rows: about {}", with_commas(rows))
        },
    );
    let sizes = details.sizes.map_or_else(
        || tr!("크기 –", "Size: –").to_owned(),
        |sizes| {
            tr_format!(
                "크기 {} (테이블 {}, 인덱스 {})",
                "Size: {} (table {}, indexes {})",
                bytes_text(sizes.total),
                bytes_text(sizes.table),
                bytes_text(sizes.indexes)
            )
        },
    );
    let mut parts = vec![rows, sizes];
    if let Some(storage) = &details.storage {
        parts.push(storage.to_string());
    }
    parts.join(" · ")
}

/// 열의 값이 어디서 오는지.
pub fn source_text(source: &ColumnSource) -> String {
    match source {
        ColumnSource::Default(expression) => {
            tr_format!("기본값 {expression}", "Default {expression}")
        }
        ColumnSource::Identity(IdentityKind::Always) => {
            tr!("자동 번호 (ALWAYS)", "Auto-increment (ALWAYS)").to_owned()
        }
        ColumnSource::Identity(IdentityKind::ByDefault) => {
            tr!("자동 번호 (BY DEFAULT)", "Auto-increment (BY DEFAULT)").to_owned()
        }
        ColumnSource::Identity(IdentityKind::AutoIncrement) => {
            tr!("자동 번호", "Auto-increment").to_owned()
        }
        ColumnSource::Generated { expression, stored } => {
            tr_format!(
                "생성 ({expression}){}",
                "Generated ({expression}){}",
                if *stored {
                    tr!(" 저장", " stored")
                } else {
                    ""
                }
            )
        }
    }
}

/// 열 한 줄의 둘째 글: 타입과 표시, 값의 출처, 주석.
pub fn column_text(column: &ColumnDetail) -> String {
    let meta = &column.meta;
    let mut parts = vec![column_detail_text(
        &meta.type_name,
        meta.nullability,
        meta.key,
    )];
    parts.extend(column.source.as_ref().map(source_text));
    parts.extend(
        column
            .comment
            .as_ref()
            .map(|comment| format!("-- {comment}")),
    );
    parts.join(" · ")
}

/// 탭 이름.
fn tab_text(tab: ObjectTab) -> &'static str {
    match tab {
        ObjectTab::Columns => tr!("열", "Columns"),
        ObjectTab::Group(group) => group_text(group),
        ObjectTab::Ddl => "DDL",
    }
}

/// 대상의 탭들. 관계는 열, 묶음, DDL이고 다른 객체는 DDL뿐이다.
fn tabs(request: &InspectRequest) -> Vec<ObjectTab> {
    match request.target {
        InspectTarget::Relation { .. } => std::iter::once(ObjectTab::Columns)
            .chain(request.groups.iter().map(|group| ObjectTab::Group(*group)))
            .chain(std::iter::once(ObjectTab::Ddl))
            .collect(),
        InspectTarget::Object { .. } => vec![ObjectTab::Ddl],
    }
}

impl ObjectPanel {
    fn render_header(shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        h_flex()
            .gap_2()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Label::new(shown.request.title.clone())
                            .id("object-title")
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .when_some(shown.request.subtitle.clone(), |this, subtitle| {
                        this.child(
                            Label::new(subtitle)
                                .id("object-subtitle")
                                .text_sm()
                                .text_color(muted)
                                .truncate(),
                        )
                    }),
            )
            .child(
                Button::new("object-refresh")
                    .label(tr!("새로고침", "Refresh"))
                    .ghost()
                    .xsmall()
                    .disabled(!shown.refreshable)
                    .on_click(cx.listener(|panel, _, _, cx| panel.refresh(cx))),
            )
            .child(
                Button::new("object-close")
                    .label(tr!("닫기", "Close"))
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ObjectPanelEvent::Close))),
            )
            .into_any_element()
    }

    fn render_tabs(shown: &Shown, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tabs = tabs(&shown.request);
        if tabs.len() < 2 {
            return None;
        }
        let selected = tabs.iter().position(|tab| *tab == shown.tab).unwrap_or(0);
        let mut bar = TabBar::new("object-tabs").selected_index(selected);
        for tab in &tabs {
            bar = bar.child(tab_item().label(tab_text(*tab)));
        }
        let bar = bar.on_click(cx.listener(move |panel, ix: &usize, _, cx| {
            if let Some(tab) = tabs.get(*ix) {
                panel.set_tab(*tab, cx);
            }
        }));
        Some(
            div()
                .id("object-tab-bar")
                .test_support()
                .child(bar)
                .into_any_element(),
        )
    }

    /// 불러오는 중이거나 실패한 탭의 글. 불러왔으면 `None`.
    fn render_part<T>(part: &Part<T>, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        match part {
            Part::NotAsked | Part::Loading(_) => Some(
                Label::new(LOADING_TEXT.get())
                    .id("object-loading")
                    .text_color(theme.muted_foreground)
                    .into_any_element(),
            ),
            Part::Failed(message) => Some(
                Label::new(message.clone())
                    .id("object-error")
                    .text_color(theme.danger)
                    .flex_1()
                    .min_w_0()
                    .into_any_element(),
            ),
            Part::Loaded(_) => None,
        }
    }

    fn render_body(&self, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        match shown.tab {
            ObjectTab::Columns | ObjectTab::Group(_) => {
                if let Some(element) = Self::render_part(&shown.details, cx) {
                    return element;
                }
                let Part::Loaded(loaded) = &shown.details else {
                    return div().into_any_element();
                };
                let Some(details) = &loaded.details else {
                    return notice("object-missing", MISSING_TEXT.get(), cx);
                };
                match shown.tab {
                    ObjectTab::Group(group) => self.render_objects(loaded, group, cx),
                    _ => self.render_columns(details, cx),
                }
            }
            ObjectTab::Ddl => {
                if let Some(element) = Self::render_part(&shown.ddl, cx) {
                    return element;
                }
                match &shown.ddl {
                    Part::Loaded(Ddl::Missing) => notice("object-missing", MISSING_TEXT.get(), cx),
                    Part::Loaded(Ddl::Unavailable(gap)) => notice("object-gap", gap_text(*gap), cx),
                    _ => self.render_ddl(cx),
                }
            }
        }
    }

    fn render_columns(&self, details: &RelationDetails, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .size_full()
            .gap_1()
            .child(
                Label::new(summary_text(details))
                    .id("object-summary")
                    .text_sm()
                    .text_color(muted),
            )
            .when_some(details.comment.clone(), |this, comment| {
                this.child(
                    Label::new(SharedString::from(comment.to_string()))
                        .id("object-comment")
                        .text_sm(),
                )
            })
            .child(
                uniform_list(
                    "object-columns",
                    details.columns.len(),
                    cx.processor(|panel, range: Range<usize>, _, cx| {
                        panel.render_column_rows(range, cx)
                    }),
                )
                .track_scroll(&self.columns_scroll)
                .flex_1()
                .min_h_0(),
            )
            .into_any_element()
    }

    fn render_column_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(Part::Loaded(loaded)) = self.shown.as_ref().map(|shown| &shown.details) else {
            return Vec::new();
        };
        let Some(details) = &loaded.details else {
            return Vec::new();
        };
        let muted = cx.theme().muted_foreground;
        range
            .filter_map(|ix| {
                let column = details.columns.get(ix)?;
                Some(
                    list_row(
                        COLUMN_IDS,
                        ix,
                        column.meta.name.to_string(),
                        column_text(column),
                        muted,
                    )
                    .into_any_element(),
                )
            })
            .collect()
    }

    fn render_objects(
        &self,
        loaded: &DetailsLoaded,
        group: ObjectGroup,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = objects_of(loaded, group).len();
        if count == 0 {
            return notice("object-empty", EMPTY_TEXT.get(), cx);
        }
        uniform_list(
            "object-objects",
            count,
            cx.processor(move |panel, range: Range<usize>, _, cx| {
                panel.render_object_rows(group, range, cx)
            }),
        )
        .track_scroll(&self.objects_scroll)
        .size_full()
        .into_any_element()
    }

    fn render_object_rows(
        &self,
        group: ObjectGroup,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(Part::Loaded(loaded)) = self.shown.as_ref().map(|shown| &shown.details) else {
            return Vec::new();
        };
        let objects = objects_of(loaded, group);
        let muted = cx.theme().muted_foreground;
        range
            .filter_map(|ix| {
                let object = objects.get(ix)?;
                let detail = object_detail_text(&object.detail).unwrap_or_default();
                let (name, detail) = match &object.name {
                    Some(name) => (name.to_string(), detail),
                    // 이름이 없는 객체(SQLite 제약)는 트리처럼 설명을 이름 자리에 둔다.
                    None => (detail, String::new()),
                };
                Some(list_row(OBJECT_IDS, ix, name, detail, muted).into_any_element())
            })
            .collect()
    }

    fn render_ddl(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        v_flex()
            .size_full()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Label::new(DDL_OMISSION_TEXT.get())
                            .id("object-ddl-notice")
                            .text_sm()
                            .text_color(muted)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(
                        Button::new("object-copy")
                            .label(tr!("복사", "Copy"))
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|panel, _, _, cx| panel.copy_ddl(cx))),
                    )
                    .child(
                        Button::new("object-open-tab")
                            .label(tr!("새 탭에 열기", "Open in new tab"))
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|panel, _, _, cx| panel.open_in_tab(cx))),
                    ),
            )
            .when(self.cut, |this| {
                this.child(
                    Label::new(cut_text())
                        .id("object-ddl-cut")
                        .text_sm()
                        .text_color(warning),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when_some(self.editor.as_ref(), |this, editor| {
                        this.child(
                            Editor::new(editor)
                                .readonly(true)
                                .bordered(false)
                                .h_full()
                                .aria_label("DDL"),
                        )
                    }),
            )
            .into_any_element()
    }
}

/// 관계 정보에서 그 묶음의 객체.
fn objects_of(loaded: &DetailsLoaded, group: ObjectGroup) -> &[ObjectInfo] {
    loaded
        .objects
        .iter()
        .find(|(found, _)| *found == group)
        .map_or(&[], |(_, objects)| objects.as_slice())
}

/// 목록 줄, 그 이름, 그 설명의 id(줄 번호를 붙인다).
const COLUMN_IDS: [&str; 3] = [
    "object-column",
    "object-column-name",
    "object-column-detail",
];
const OBJECT_IDS: [&str; 3] = [
    "object-object",
    "object-object-name",
    "object-object-detail",
];

/// 목록 한 줄: 이름과 흐린 설명. 이름은 설명에 자리를 남기도록 너비를 줄인다. 설명이 없으면(설명을 이름 자리에
/// 둔 이름 없는 객체, 시퀀스) 이름이 줄 너비를 다 쓴다.
fn list_row(
    [row, name_id, detail_id]: [&'static str; 3],
    ix: usize,
    name: String,
    detail: String,
    muted: gpui_kit::Hsla,
) -> impl IntoElement {
    h_flex()
        .id((row, ix))
        .test_support()
        .w_full()
        .h(ROW_HEIGHT)
        .px_1()
        .gap_2()
        .items_center()
        .text_sm()
        .child(
            Label::new(name)
                .id((name_id, ix))
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .map(|label| {
                    if detail.is_empty() {
                        label.flex_1().min_w_0()
                    } else {
                        label.flex_none().max_w(NAME_WIDTH)
                    }
                }),
        )
        .when(!detail.is_empty(), |row| {
            row.child(
                Label::new(detail)
                    .id((detail_id, ix))
                    .text_color(muted)
                    .truncate()
                    .flex_1()
                    .min_w_0(),
            )
        })
}

/// 탭 자리에 보일 한 줄 글.
fn notice(id: &'static str, text: &'static str, cx: &App) -> AnyElement {
    Label::new(text)
        .id(id)
        .text_color(cx.theme().muted_foreground)
        .flex_1()
        .min_w_0()
        .into_any_element()
}

impl Render for ObjectPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = v_flex()
            .id("object-panel")
            .test_support()
            .size_full()
            .p_2()
            .gap_2()
            .border_l_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background);
        let Some(shown) = &self.shown else {
            return panel;
        };
        let header = Self::render_header(shown, cx);
        let tabs = Self::render_tabs(shown, cx);
        let body = self.render_body(shown, cx);
        panel
            .child(header)
            .children(tabs)
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, DdlGap, IdentityKind,
        Nullability, RelationDetails, RelationSizes, VIEW_LIMITS,
    };

    use super::{
        DDL_SHOWN_BYTES, bytes_text, column_text, cut_text, gap_text, shown_ddl, source_text,
        summary_text,
    };

    fn details(
        estimated_rows: Option<u64>,
        sizes: Option<RelationSizes>,
        storage: Option<&str>,
    ) -> RelationDetails {
        RelationDetails {
            columns: Vec::new(),
            estimated_rows,
            sizes,
            storage: storage.map(Into::into),
            comment: None,
        }
    }

    #[test]
    fn summary_shows_rows_sizes_and_storage_or_dashes() {
        let sizes = RelationSizes {
            table: 1536,
            indexes: 8 << 20,
            total: 1536 + (8 << 20),
        };
        assert_eq!(
            summary_text(&details(Some(1_234_567), Some(sizes), Some("InnoDB"))),
            "행 약 1,234,567 · 크기 8.0 MiB (테이블 1.5 KiB, 인덱스 8.0 MiB) · InnoDB"
        );
        assert_eq!(summary_text(&details(None, None, None)), "행 수 – · 크기 –");
        assert_eq!(
            summary_text(&details(Some(0), None, Some("heap"))),
            "행 약 0 · 크기 – · heap"
        );
    }

    #[test]
    fn bytes_use_binary_units() {
        assert_eq!(bytes_text(0), "0 B");
        assert_eq!(bytes_text(1023), "1023 B");
        assert_eq!(bytes_text(1024), "1.0 KiB");
        assert_eq!(bytes_text(5 << 30), "5.0 GiB");
        assert_eq!(bytes_text(3 << 50), "3072.0 TiB");
    }

    #[test]
    fn column_text_has_type_source_and_comment() {
        let column = |source, comment: Option<&str>| ColumnDetail {
            meta: ColumnMeta {
                name: "id".into(),
                type_name: "integer".into(),
                nullability: Nullability::NotNull,
                key: ColumnKey::Plain,
                fill: ColumnFill::Client,
            },
            source,
            comment: comment.map(Into::into),
        };
        assert_eq!(
            column_text(&column(
                Some(ColumnSource::Identity(IdentityKind::Always)),
                Some("번호")
            )),
            "integer · NOT NULL · 자동 번호 (ALWAYS) · -- 번호"
        );
        assert_eq!(column_text(&column(None, None)), "integer · NOT NULL");
        assert_eq!(
            source_text(&ColumnSource::Default("now()".into())),
            "기본값 now()"
        );
        assert_eq!(
            source_text(&ColumnSource::Identity(IdentityKind::ByDefault)),
            "자동 번호 (BY DEFAULT)"
        );
        assert_eq!(
            source_text(&ColumnSource::Identity(IdentityKind::AutoIncrement)),
            "자동 번호"
        );
        assert_eq!(
            source_text(&ColumnSource::Generated {
                expression: "a * 2".into(),
                stored: true
            }),
            "생성 (a * 2) 저장"
        );
        assert_eq!(
            source_text(&ColumnSource::Generated {
                expression: "a * 2".into(),
                stored: false
            }),
            "생성 (a * 2)"
        );
    }

    #[test]
    fn gaps_have_their_own_notice() {
        let texts = [
            DdlGap::NoPrivilege,
            DdlGap::PartOfTable,
            DdlGap::Unsupported,
            DdlGap::Encrypted,
        ]
        .map(gap_text);
        assert!(texts[0].contains("권한"));
        assert!(texts[1].contains("테이블 정의의 일부입니다"));
        assert!(texts[2].contains("표시하지 않습니다"));
        assert!(texts[3].contains("암호화"));
        assert!(cut_text().contains("256 KiB"));
    }

    #[test]
    fn long_ddl_is_cut_at_a_character_boundary() {
        assert_eq!(
            shown_ddl("CREATE TABLE t ();"),
            ("CREATE TABLE t ();", false)
        );
        // 한글(3바이트)이 한도에 걸치게 한다.
        let line = "가".repeat(1000);
        let full = vec![line.as_str(); DDL_SHOWN_BYTES / 3001 + 2].join("\n");
        assert!(full.len() > DDL_SHOWN_BYTES);
        let (shown, cut) = shown_ddl(&full);
        assert!(cut);
        assert!(shown.len() <= DDL_SHOWN_BYTES);
        assert!(full.starts_with(shown));
        // 너무 긴 한 줄은 그 줄의 앞부분까지다.
        let long = "x".repeat(VIEW_LIMITS.line_bytes + 10);
        let (shown, cut) = shown_ddl(&long);
        assert!(cut);
        assert_eq!(shown.len(), VIEW_LIMITS.line_bytes);
    }
}
