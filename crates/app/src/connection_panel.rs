//! 창 왼쪽의 연결 패널: 저장된 연결 목록, 새 연결·편집·삭제·연결 버튼, 연결 상태.
//!
//! 패널은 무엇을 할지 [`PanelEvent`]로 알리기만 하고, 대화상자와 연결은 `MainView`가 한다.
//! 화면에 보이는 문자열(이름, 연결 대상, 상태, 에러)에는 비밀번호가 들어가지 않는다.

use std::collections::HashSet;

use dadb_config::{ConnectionId, ConnectionProfile, ConnectionTag};
use dadb_core::{
    AccessMode, AuthFailure, ConnectError, TlsFailure, TlsMode, TransactionStatus, Transport,
    display_label, preview_select, qualified_name, quote_identifier,
};
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, ElementId, Entity, EventEmitter,
    FocusHandle, InteractiveElement as _, IntoElement, KeyBinding, ListAlignment, ListState,
    ParentElement as _, Pixels, Render, Role, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, WeakEntity, Window, div, list, px,
};

use crate::catalog_model::{CatalogModel, CatalogStatus};
use crate::catalog_tree::{LoadState, NodeId, NodeKind, Parent};
use crate::connection_store::{ConnectionStore, StoreState};
use crate::driver_choice::{DriverChoice, DriverMatch, match_driver, row_target_text};
use crate::panel_rows::{
    LiveRow, Nav, NavKey, PanelRow, TreeKey, changed_span, column_detail_text, navigate,
    panel_rows, relation_kind_text,
};
use crate::tunnel::{ConnectPath, ssh_failure_text};

/// 연결된 항목의 읽기 전용이나 운영 표시를 바꿨는데 아직 다시 연결하지 않았다는 안내.
const RECONNECT_HINT: &str = "다시 연결하면 반영된다";
/// 패널의 처음 너비. 열 타입이 보이게 #18의 240px보다 넓다. 경계를 끌어 바꾸고, 저장하지 않는다.
pub const PANEL_DEFAULT_WIDTH: Pixels = px(300.);
/// 패널을 끌어 줄일 수 있는 가장 작은 너비.
pub const PANEL_MIN_WIDTH: Pixels = px(200.);
/// 패널을 끌어 늘릴 수 있는 가장 큰 너비.
pub const PANEL_MAX_WIDTH: Pixels = px(640.);
/// 목록 키를 묶는 문맥.
const KEY_CONTEXT: &str = "ConnectionPanel";
/// 목록의 접근성 이름.
const LIST_LABEL: &str = "연결과 스키마";
const LOADING_TEXT: &str = "불러오는 중…";
const EMPTY_TEXT: &str = "(비어 있음)";
/// 측정 모드 연결 행의 이름.
const PROBE_NAME: &str = "측정 연결";
/// 트리 이름을 그릴 때의 최대 글자 묶음 수. PostgreSQL 이름은 63바이트까지라 넉넉하다.
const NAME_CHARS: usize = 128;
/// 트리 깊이 하나의 들여쓰기.
const INDENT: Pixels = px(12.);
/// 펼침 화살표 칸의 너비. 펼칠 수 없는 행도 이만큼 비워 이름을 맞춘다.
const TOGGLE_WIDTH: Pixels = px(12.);
/// 가상 목록이 보이는 곳 위아래로 더 그리는 높이.
const LIST_OVERDRAW: Pixels = px(200.);
/// 아직 재지 않은 행의 높이 힌트. 트리 행 한 줄의 높이에 가깝다. 그린 행은 실제 높이로 바뀐다.
const ROW_HEIGHT_HINT: Pixels = px(24.);
const MENU_COPY_NAME: &str = "이름 복사";
const MENU_INSERT_SELECT: &str = "SELECT 넣기";
const MENU_REFRESH: &str = "새로고침";
const MENU_CONNECT: &str = "연결";
const MENU_EDIT: &str = "편집";
const MENU_DELETE: &str = "삭제";

gpui_kit::actions!(
    connection_panel,
    [
        SelectPrevious,
        SelectNext,
        SelectFirst,
        SelectLast,
        ExpandRow,
        CollapseRow,
        ActivateRow
    ]
);

/// 연결 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connecting {
        name: String,
    },
    /// `name`, `access`, `tag`는 연결할 때의 값이다(연결한 뒤 편집해도 다시 연결하기 전까지 그대로다).
    /// `transport`는 연결이 실제로 암호화됐는지, `path`는 터널을 거치는지, `transaction`은 마지막으로 본
    /// 트랜잭션 상태다.
    Connected {
        name: String,
        transport: Transport,
        access: AccessMode,
        tag: ConnectionTag,
        path: ConnectPath,
        transaction: TransactionStatus,
    },
    Failed {
        message: String,
    },
}

/// 패널이 `MainView`에 알리는 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelEvent {
    New,
    Edit(ConnectionId),
    Delete(ConnectionId),
    Connect(ConnectionId),
    /// 트리에서 고른 이름(따옴표를 붙인 글자)을 에디터 커서 자리에 넣는다.
    InsertName(String),
    /// 미리 보기 `SELECT` 문장을 에디터의 커서가 있는 문장 뒤에 넣는다.
    InsertSelect(String),
}

/// 연결 에러를 화면에 보일 문장으로 바꾼다.
pub fn connect_error_text(err: &ConnectError) -> String {
    match err {
        ConnectError::Unreachable(source) => format!("서버에 연결하지 못했습니다: {source}"),
        ConnectError::Rejected(server) => server.to_string(),
        ConnectError::Tls(failure) => tls_failure_text(failure),
        ConnectError::Auth(AuthFailure::UnsupportedMethod { supported }) => format!(
            "서버가 요구한 인증 방식을 지원하지 않는다. 지원하는 방식: {}. 서버의 인증 설정을 바꾼다",
            supported.join(", ")
        ),
        ConnectError::Auth(AuthFailure::Other(source)) => format!("인증 중에 실패했다: {source}"),
        ConnectError::Ssh(failure) => ssh_failure_text(failure),
        ConnectError::ReadOnlyNotApplied => concat!(
            "읽기 전용을 걸지 못했다. 연결 풀러나 프록시를 거친다면 ",
            "세션 설정(PostgreSQL은 시작 매개변수 options)을 넘기도록 설정한다"
        )
        .to_owned(),
        ConnectError::UnsupportedTarget => {
            "연결 설정이 드라이버와 맞지 않는다. 연결을 새로 만든다".to_owned()
        }
    }
}

/// TLS 실패를 사용자가 할 일과 함께 보일 문장으로 바꾼다.
fn tls_failure_text(failure: &TlsFailure) -> String {
    match failure {
        TlsFailure::ServerRefused => {
            "서버가 TLS를 지원하지 않는다. 서버에서 TLS를 켜거나 TLS 모드를 \"가능하면\"으로 바꾼다"
                .to_owned()
        }
        TlsFailure::UnknownIssuer => concat!(
            "서버 인증서를 발급한 기관을 믿을 수 없다. 그 서버의 CA 파일을 지정하거나, ",
            "암호화만 하려면 TLS 모드를 \"필수\"로 바꾼다"
        )
        .to_owned(),
        TlsFailure::NameMismatch { host, presented } => {
            let names = if presented.is_empty() {
                String::new()
            } else {
                format!(" 인증서에 적힌 이름: {}.", presented.join(", "))
            };
            format!(
                "서버 인증서가 이 호스트({host}) 것이 아니다.{names} {}",
                "IP나 터널로 연결한다면 \"인증서 검증(CA만)\"을 쓴다"
            )
        }
        TlsFailure::Expired { not_after } => match not_after {
            Some(date) => format!("서버 인증서의 유효 기간이 끝났다({date})"),
            None => "서버 인증서의 유효 기간이 끝났다".to_owned(),
        },
        TlsFailure::NotYetValid { not_before } => match not_before {
            Some(date) => format!("서버 인증서의 유효 기간이 아직 시작되지 않았다({date}부터)"),
            None => "서버 인증서의 유효 기간이 아직 시작되지 않았다".to_owned(),
        },
        TlsFailure::Revoked => "서버 인증서가 폐기되었다".to_owned(),
        TlsFailure::CaFile { path, reason } => {
            format!("CA 파일을 읽지 못했다: {}: {reason}", path.display())
        }
        // 암호화를 요구한 연결(운영 DB일 수 있다)에는 암호화를 끄라고 안내하지 않는다. "가능하면"은 이미
        // 평문을 받아들인 모드다.
        TlsFailure::Other { source, mode } => match mode {
            TlsMode::Prefer => format!(
                "TLS 연결에 실패했다: {source}. {}",
                "서버의 TLS 설정을 확인하거나, 암호화 없이 연결하려면 TLS 모드를 \"끔\"으로 바꾼다"
            ),
            TlsMode::Disable
            | TlsMode::Require
            | TlsMode::VerifyCa { .. }
            | TlsMode::VerifyFull { .. } => {
                format!("TLS 연결에 실패했다: {source}. 서버의 TLS 설정을 확인한다")
            }
        },
    }
}

/// 연결 상태를 화면에 보일 문장으로 바꾼다.
pub fn status_text(status: &ConnectionStatus) -> String {
    match status {
        ConnectionStatus::Disconnected => "연결 안 됨".to_owned(),
        ConnectionStatus::Connecting { .. } => "연결 중…".to_owned(),
        ConnectionStatus::Connected {
            name,
            transport,
            access,
            path,
            transaction,
            ..
        } => {
            // 파일 DB(`Local`)는 네트워크를 거치지 않아 암호화 표시를 붙이지 않는다. 터널은 SSH 서버까지만
            // 암호화하므로 그 뒤(DB 구간)가 평문인지를 보인다.
            let transport = match (transport, path) {
                (Transport::Tls, _) => Some("TLS"),
                (Transport::Plain, ConnectPath::Direct) => Some("암호화 안 됨"),
                (Transport::Plain, ConnectPath::Ssh) => Some("DB 구간 암호화 안 됨"),
                (Transport::Local, _) => None,
            };
            let mut text = format!("연결됨: {name}");
            if *path == ConnectPath::Ssh {
                text.push_str(" · SSH 터널");
            }
            if let Some(transport) = transport {
                text.push_str(" · ");
                text.push_str(transport);
            }
            if *access == AccessMode::ReadOnly {
                text.push_str(" · 읽기 전용");
            }
            match transaction {
                TransactionStatus::Idle => {}
                TransactionStatus::InTransaction => text.push_str(" · 트랜잭션 안"),
                TransactionStatus::Failed => text.push_str(" · 실패한 트랜잭션(ROLLBACK 필요)"),
            }
            text
        }
        ConnectionStatus::Failed { message } => format!("연결 실패: {message}"),
    }
}

/// 운영 연결에 연결된 동안 작업 영역 위에 보이는 띠의 문구.
pub fn production_band_text(name: &str, access: AccessMode) -> String {
    match access {
        AccessMode::ReadOnly => format!("운영 · {name} · 읽기 전용"),
        AccessMode::ReadWrite => format!("운영 · {name} · 쓰기 가능"),
    }
}

/// 저장된 설정(`profile`)이 지금 연결(`status`)과 달라 다시 연결해야 반영되는지. 읽기 전용은 세션에 걸리는
/// 설정이라 편집만으로는 바뀌지 않는다.
pub fn needs_reconnect(profile: &ConnectionProfile, status: &ConnectionStatus) -> bool {
    match status {
        ConnectionStatus::Connected { access, tag, .. } => {
            (*access, *tag) != (profile.access, profile.tag)
        }
        ConnectionStatus::Disconnected
        | ConnectionStatus::Connecting { .. }
        | ConnectionStatus::Failed { .. } => false,
    }
}

/// 연결 패널 뷰. 저장된 연결 목록과, 연결된 행 아래의 스키마 트리를 가상 목록 하나로 그린다.
///
/// 행은 [`panel_rows`]가 만들고, 바뀌면 바뀐 구간만 가상 목록에 알린다(보던 스크롤 자리를 잃지 않는다).
/// 보이는 행만 그린다.
pub struct ConnectionPanel {
    store: Entity<ConnectionStore>,
    /// 이 빌드에 있는 드라이버. 없는 드라이버나 모양이 다른 연결은 연결할 수 없다.
    drivers: Vec<DriverChoice>,
    /// 고른 행.
    selected: Option<RowKey>,
    status: ConnectionStatus,
    /// 지금 연결(또는 연결 중)인 저장된 연결. 측정 모드 연결은 `None`이다.
    active: Option<ConnectionId>,
    /// 측정 모드 연결의 대상(`사용자@호스트:포트/DB`). 있고 연결되면 목록 맨 위에 측정 연결 행을 둔다.
    probe: Option<String>,
    /// 측정 모드에서 스키마 목록을 불러오면 펼칠 스키마.
    probe_expand: Option<String>,
    /// 지금 연결의 스키마 트리 모델.
    catalog: Option<Entity<CatalogModel>>,
    /// 펼친 자리. 접어도 그 아래의 펼침은 남겨 두어, 다시 펼치면 되살린다.
    expanded: HashSet<TreeKey>,
    /// 스키마 목록을 처음 불러온 뒤의 펼치기(스키마가 하나뿐이면 그 스키마, 측정 모드의 스키마)를 했는지.
    auto_expanded: bool,
    /// 지금 그리는 행.
    rows: Vec<PanelRow>,
    list: ListState,
    focus: FocusHandle,
    _observe: Subscription,
    catalog_observer: Option<Subscription>,
}

/// 고른 행을 가리키는 키. 행 목록이 바뀌어도 같은 것을 다시 찾는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKey {
    Connection(ConnectionId),
    Probe,
    Node(NodeId),
    Placeholder(TreeKey),
    Status,
}

impl EventEmitter<PanelEvent> for ConnectionPanel {}

/// 목록 키를 키 문맥 [`KEY_CONTEXT`]에 묶는다. 패널을 만들 때 부른다.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(KEY_CONTEXT)),
        KeyBinding::new("home", SelectFirst, Some(KEY_CONTEXT)),
        KeyBinding::new("end", SelectLast, Some(KEY_CONTEXT)),
        KeyBinding::new("right", ExpandRow, Some(KEY_CONTEXT)),
        KeyBinding::new("left", CollapseRow, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", ActivateRow, Some(KEY_CONTEXT)),
    ]);
}

impl ConnectionPanel {
    pub fn new(
        store: Entity<ConnectionStore>,
        drivers: Vec<DriverChoice>,
        cx: &mut Context<Self>,
    ) -> Self {
        bind_keys(cx);
        let observe = cx.observe(&store, |panel, _, cx| {
            panel.rebuild_rows(cx);
            cx.notify();
        });
        let mut panel = Self {
            store,
            drivers,
            selected: None,
            status: ConnectionStatus::Disconnected,
            active: None,
            probe: None,
            probe_expand: None,
            catalog: None,
            expanded: HashSet::new(),
            auto_expanded: false,
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, LIST_OVERDRAW),
            focus: cx.focus_handle(),
            _observe: observe,
            catalog_observer: None,
        };
        panel.rebuild_rows(cx);
        panel
    }

    pub fn status(&self) -> &ConnectionStatus {
        &self.status
    }

    /// 지금 연결(또는 연결 중)인 저장된 연결.
    pub fn active(&self) -> Option<ConnectionId> {
        self.active
    }

    pub fn set_status(
        &mut self,
        status: ConnectionStatus,
        active: Option<ConnectionId>,
        cx: &mut Context<Self>,
    ) {
        self.status = status;
        self.active = active;
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// 연결된 동안 마지막으로 본 트랜잭션 상태를 바꾼다. 연결되어 있지 않거나 같으면 아무것도 하지 않는다.
    pub fn set_transaction(&mut self, status: TransactionStatus, cx: &mut Context<Self>) {
        if let ConnectionStatus::Connected { transaction, .. } = &mut self.status
            && *transaction != status
        {
            *transaction = status;
            cx.notify();
        }
    }

    /// 측정 모드 연결의 대상과, 스키마 목록을 불러오면 펼칠 스키마.
    pub fn set_probe(&mut self, target: String, expand: Option<String>, cx: &mut Context<Self>) {
        self.probe = Some(target);
        self.probe_expand = expand;
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// 지금 연결의 스키마 트리 모델. 펼침은 연결된 행(트리 전체)만 남기고 비운다.
    pub fn set_catalog(&mut self, catalog: Option<Entity<CatalogModel>>, cx: &mut Context<Self>) {
        self.catalog_observer = catalog
            .as_ref()
            .map(|model| cx.observe(model, |panel, _, cx| panel.on_catalog_changed(cx)));
        self.catalog = catalog;
        self.expanded.clear();
        self.expanded.insert(TreeKey::Live);
        self.auto_expanded = false;
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// 고른 트리 노드.
    #[cfg(test)]
    pub fn selected_node(&self) -> Option<NodeId> {
        match self.selected {
            Some(RowKey::Node(id)) => Some(id),
            _ => None,
        }
    }

    /// 목록 맨 위에 보이는 행 번호와 행 수.
    #[cfg(test)]
    pub fn scroll_top_row(&self) -> (usize, usize) {
        (self.list.logical_scroll_top().item_ix, self.rows.len())
    }

    /// 고른 연결 행. 패널 아래 버튼은 이것을 따른다. 트리 행을 고르면 `None`이다.
    fn selected_connection(&self) -> Option<ConnectionId> {
        match self.selected {
            Some(RowKey::Connection(id)) => Some(id),
            _ => None,
        }
    }

    /// `id`가 지금 연결됐거나 연결 중인 항목인지.
    fn is_live(&self, id: ConnectionId) -> bool {
        self.active == Some(id)
            && matches!(
                self.status,
                ConnectionStatus::Connected { .. } | ConnectionStatus::Connecting { .. }
            )
    }

    fn driver_match(&self, profile: &ConnectionProfile) -> DriverMatch<'_> {
        match_driver(&self.drivers, profile)
    }

    fn emit_for_selected(&mut self, event: fn(ConnectionId) -> PanelEvent, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_connection() {
            cx.emit(event(id));
        }
    }

    /// 트리를 붙일 행. 트리 모델이 있을 때만이다.
    fn live_row(&self, cx: &App) -> Option<LiveRow> {
        self.catalog.as_ref()?;
        match self.active {
            Some(id) => self
                .store
                .read(cx)
                .profiles()
                .iter()
                .position(|profile| profile.id == id)
                .map(LiveRow::Saved),
            None => self.probe.as_ref().map(|_| LiveRow::Probe),
        }
    }

    fn rebuild_rows(&mut self, cx: &App) {
        let connections = {
            let store = self.store.read(cx);
            if *store.state() == StoreState::Ready {
                store.profiles().len()
            } else {
                0
            }
        };
        let live = self.live_row(cx);
        let model = self.catalog.as_ref().map(|model| model.read(cx));
        let rows = panel_rows(
            connections,
            live,
            model.map(|model| (model.tree(), model.status())),
            &self.expanded,
        );
        let (range, count) = changed_span(&self.rows, &rows);
        if !range.is_empty() || count > 0 {
            self.list.splice(range, count);
            hint_row_heights(&self.list);
        }
        self.rows = rows;
        self.reselect(cx);
    }

    fn row_key(&self, row: PanelRow, cx: &App) -> Option<RowKey> {
        Some(match row {
            PanelRow::Connection { index } => {
                RowKey::Connection(self.store.read(cx).profiles().get(index)?.id)
            }
            PanelRow::Probe => RowKey::Probe,
            PanelRow::Node { id, .. } => RowKey::Node(id),
            PanelRow::Loading { parent, .. }
            | PanelRow::Failed { parent, .. }
            | PanelRow::Empty { parent, .. } => RowKey::Placeholder(tree_key(parent)),
            PanelRow::TreeStatus => RowKey::Status,
        })
    }

    fn row_index(&self, key: RowKey, cx: &App) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| self.row_key(*row, cx) == Some(key))
    }

    fn selected_index(&self, cx: &App) -> Option<usize> {
        self.row_index(self.selected?, cx)
    }

    /// 고른 행이 목록에서 사라졌으면 가장 가까운 남은 조상(없으면 연결된 행)으로 옮긴다.
    fn reselect(&mut self, cx: &App) {
        let Some(key) = self.selected else {
            return;
        };
        if self.row_index(key, cx).is_none() {
            self.selected = self.fallback(key, cx);
        }
    }

    fn fallback(&self, key: RowKey, cx: &App) -> Option<RowKey> {
        let tree = self.catalog.as_ref().map(|model| model.read(cx).tree());
        let mut parent = match key {
            RowKey::Node(id) => tree.map(|tree| tree.parent(id)),
            RowKey::Placeholder(TreeKey::Node(id)) => Some(Parent::Node(id)),
            RowKey::Placeholder(TreeKey::Live) | RowKey::Status => Some(Parent::Root),
            RowKey::Connection(_) | RowKey::Probe => return None,
        };
        while let (Some(Parent::Node(id)), Some(tree)) = (parent, tree) {
            if self.row_index(RowKey::Node(id), cx).is_some() {
                return Some(RowKey::Node(id));
            }
            parent = Some(tree.parent(id));
        }
        let live = match self.live_row(cx)? {
            LiveRow::Saved(_) => RowKey::Connection(self.active?),
            LiveRow::Probe => RowKey::Probe,
        };
        self.row_index(live, cx).map(|_| live)
    }

    fn on_catalog_changed(&mut self, cx: &mut Context<Self>) {
        if !self.auto_expanded && self.schemas_loaded(cx) {
            self.auto_expanded = true;
            if let Some(id) = self.auto_expand_node(cx) {
                self.expand(TreeKey::Node(id), cx);
                return;
            }
        }
        self.rebuild_rows(cx);
        cx.notify();
    }

    fn schemas_loaded(&self, cx: &App) -> bool {
        self.catalog
            .as_ref()
            .is_some_and(|model| *model.read(cx).tree().state(Parent::Root) == LoadState::Loaded)
    }

    /// 스키마 목록을 처음 불러왔을 때 펼칠 스키마. 측정 모드면 `DADB_PROBE_EXPAND`의 스키마, 아니면 스키마가
    /// 하나뿐일 때 그 스키마다.
    fn auto_expand_node(&self, cx: &App) -> Option<NodeId> {
        let tree = self.catalog.as_ref()?.read(cx).tree();
        match &self.probe_expand {
            Some(name) if self.active.is_none() => tree.find_schema(name),
            _ => match tree.children(Parent::Root) {
                [only] => Some(*only),
                _ => None,
            },
        }
    }

    fn toggle(&mut self, key: TreeKey, cx: &mut Context<Self>) {
        if self.expanded.contains(&key) {
            self.collapse(key, cx);
        } else {
            self.expand(key, cx);
        }
    }

    /// 펼친다. 그 자리와, 그 아래에서 펼쳐 두었던 자리의 자식을 원한다(처음이면 불러온다).
    fn expand(&mut self, key: TreeKey, cx: &mut Context<Self>) {
        if !self.expanded.insert(key) {
            return;
        }
        let parents = self.wanted_by(key, cx);
        if let Some(model) = self.catalog.clone() {
            model.update(cx, |model, cx| {
                for parent in parents {
                    model.request(parent, cx);
                }
            });
        }
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// 접는다. 그 자리와 그 아래에서 펼쳐 둔 자리를 더는 원하지 않는다(불러오는 중이면 거둔다). 아래의
    /// 펼침은 남겨 다시 펼치면 되살린다.
    fn collapse(&mut self, key: TreeKey, cx: &mut Context<Self>) {
        if !self.expanded.remove(&key) {
            return;
        }
        let parents = self.wanted_by(key, cx);
        if let Some(model) = self.catalog.clone() {
            model.update(cx, |model, cx| {
                for parent in parents {
                    model.withdraw(parent, cx);
                }
            });
        }
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// `key`를 펼쳤을 때 트리가 원하는 자리: `key` 자신(연결된 행이면 빼고, 스키마 목록은 모델이 원한다)과
    /// 그 아래에서 펼쳐 둔 노드들.
    fn wanted_by(&self, key: TreeKey, cx: &App) -> Vec<Parent> {
        let mut wanted = match key {
            TreeKey::Live => Vec::new(),
            TreeKey::Node(id) => vec![Parent::Node(id)],
        };
        let Some(model) = &self.catalog else {
            return wanted;
        };
        let tree = model.read(cx).tree();
        let mut stack = vec![key.parent()];
        while let Some(parent) = stack.pop() {
            for &child in tree.children(parent) {
                if self.expanded.contains(&TreeKey::Node(child)) {
                    wanted.push(Parent::Node(child));
                    stack.push(Parent::Node(child));
                }
            }
        }
        wanted
    }

    fn retry(&mut self, parent: Parent, cx: &mut Context<Self>) {
        if let Some(model) = self.catalog.clone() {
            model.update(cx, |model, cx| model.retry(parent, cx));
        }
    }

    fn is_schema(&self, id: NodeId, cx: &App) -> bool {
        self.catalog
            .as_ref()
            .is_some_and(|model| model.read(cx).tree().node(id).kind == NodeKind::Schema)
    }

    fn select(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(key);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn on_nav(&mut self, key: NavKey, cx: &mut Context<Self>) {
        let live = self.live_row(cx);
        let current = self.selected_index(cx);
        match navigate(&self.rows, current, key, &self.expanded, live) {
            Nav::Select(ix) => {
                if let Some(row) = self.rows.get(ix).copied() {
                    self.selected = self.row_key(row, cx);
                    self.list.scroll_to_reveal_item(ix);
                    cx.notify();
                }
            }
            Nav::Expand(key) => self.expand(key, cx),
            Nav::Collapse(key) => self.collapse(key, cx),
            Nav::Stay => {}
        }
    }

    /// Enter. 연결 행은 연결(이미 연결된 항목은 다시 연결하지 않는다), 스키마는 펼치기·접기, 실패 행은 다시
    /// 불러오기다.
    fn activate(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self
            .selected_index(cx)
            .and_then(|ix| self.rows.get(ix).copied())
        else {
            return;
        };
        match row {
            PanelRow::Connection { index } => {
                let Some((id, known)) = self
                    .store
                    .read(cx)
                    .profiles()
                    .get(index)
                    .map(|profile| (profile.id, self.driver_match(profile).usable()))
                else {
                    return;
                };
                if known && !self.is_live(id) {
                    cx.emit(PanelEvent::Connect(id));
                }
            }
            PanelRow::Node { id, .. } if self.is_schema(id, cx) => {
                self.toggle(TreeKey::Node(id), cx);
            }
            PanelRow::Node { id, .. } => self.insert_name(id, cx),
            PanelRow::Failed { parent, .. } => self.retry(parent, cx),
            PanelRow::Probe
            | PanelRow::Loading { .. }
            | PanelRow::Empty { .. }
            | PanelRow::TreeStatus => {}
        }
    }

    /// 노드의 이름을 SQL에 넣을 글자로 만든다(따옴표 포함). 관계는 늘 `스키마.이름`이다(수행계획서 3.7절).
    /// 이름 넣기와 이름 복사가 같은 글자를 쓴다.
    fn name_text(&self, id: NodeId, cx: &App) -> Option<String> {
        let model = self.catalog.as_ref()?.read(cx);
        let (tree, dialect) = (model.tree(), model.dialect());
        let node = tree.node(id);
        match &node.kind {
            NodeKind::Schema | NodeKind::Column { .. } => {
                Some(quote_identifier(&node.name, dialect).into_owned())
            }
            NodeKind::Relation(_) => {
                let Parent::Node(schema) = tree.parent(id) else {
                    return None;
                };
                Some(qualified_name(&tree.node(schema).name, &node.name, dialect))
            }
        }
    }

    /// 관계의 미리 보기 `SELECT`. 관계가 아니면 `None`이다.
    fn preview_text(&self, id: NodeId, cx: &App) -> Option<String> {
        let model = self.catalog.as_ref()?.read(cx);
        let tree = model.tree();
        let node = tree.node(id);
        let (NodeKind::Relation(_), Parent::Node(schema)) = (&node.kind, tree.parent(id)) else {
            return None;
        };
        Some(preview_select(
            &tree.node(schema).name,
            &node.name,
            model.dialect(),
        ))
    }

    /// 관계·열의 이름을 에디터에 넣게 한다. 실행하지 않는다.
    fn insert_name(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if let Some(text) = self.name_text(id, cx) {
            cx.emit(PanelEvent::InsertName(text));
        }
    }

    /// 그 자리와, 그 아래에서 펼쳐 둔 자리를 다시 불러온다. 펼친 채로 둔다.
    fn refresh(&mut self, parent: Parent, cx: &mut Context<Self>) {
        let Some(model) = self.catalog.clone() else {
            return;
        };
        let expanded = self.expanded.clone();
        model.update(cx, |model, cx| {
            model.refresh(parent, |parent| expanded.contains(&tree_key(parent)), cx);
        });
    }

    /// 오른쪽 클릭 메뉴를 열 때 그 행을 고른다. 포커스는 메뉴가 가져간다.
    fn mark_selected(&mut self, key: RowKey, cx: &mut Context<Self>) {
        self.selected = Some(key);
        cx.notify();
    }

    /// 목록의 `ix`번째 행을 그린다. 가상 목록이 보이는 행에만 부른다.
    fn render_row(
        &self,
        ix: usize,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let Some(row) = self.rows.get(ix).copied() else {
            return div().into_any_element();
        };
        let selected = self
            .row_key(row, cx)
            .is_some_and(|key| self.selected == Some(key));
        let theme = cx.theme();
        let selected_bg = theme.accent;
        match row {
            PanelRow::Connection { index } => {
                self.render_connection(index, selected, entity, window, cx)
            }
            PanelRow::Probe => self.render_probe(selected, entity, window, cx),
            PanelRow::Node {
                id,
                depth,
                expandable,
            } => self.render_node(id, depth, expandable, selected, entity, window, cx),
            PanelRow::Loading { parent, depth } => indent(depth)
                .when(selected, |row| row.bg(selected_bg))
                .child(
                    Label::new(LOADING_TEXT)
                        .id(("tree-loading", parent_slot(parent)))
                        .text_sm()
                        .text_color(theme.muted_foreground),
                )
                .into_any_element(),
            PanelRow::Empty { parent, depth } => indent(depth)
                .when(selected, |row| row.bg(selected_bg))
                .child(
                    Label::new(EMPTY_TEXT)
                        .id(("tree-empty", parent_slot(parent)))
                        .text_sm()
                        .text_color(theme.muted_foreground),
                )
                .into_any_element(),
            PanelRow::Failed { parent, depth } => {
                let reason = self.catalog.as_ref().and_then(|model| {
                    match model.read(cx).tree().state(parent) {
                        LoadState::Failed(message) => Some(failed_text(message)),
                        _ => None,
                    }
                });
                indent(depth)
                    .id(("tree-failed-row", parent_slot(parent)))
                    .cursor_pointer()
                    .when(selected, |row| row.bg(selected_bg))
                    .child(
                        Label::new(reason.unwrap_or_default())
                            .id(("tree-failed", parent_slot(parent)))
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(theme.danger),
                    )
                    .on_click(window.listener_for(
                        entity,
                        move |panel, _: &ClickEvent, window, cx| {
                            panel.select(RowKey::Placeholder(tree_key(parent)), window, cx);
                            panel.retry(parent, cx);
                        },
                    ))
                    .test_support()
                    .into_any_element()
            }
            PanelRow::TreeStatus => {
                let text = self.catalog.as_ref().map_or_else(String::new, |model| {
                    tree_status_text(model.read(cx).status())
                });
                indent(1)
                    .when(selected, |row| row.bg(selected_bg))
                    .child(
                        Label::new(text)
                            .id("tree-status")
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(theme.danger),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_connection(
        &self,
        index: usize,
        selected: bool,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let store = self.store.read(cx);
        let Some(profile) = store.profiles().get(index) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let (muted, danger, danger_foreground) = (
            theme.muted_foreground,
            theme.danger,
            theme.danger_foreground,
        );
        let id = profile.id;
        let name = match (&self.status, self.active == Some(id)) {
            (ConnectionStatus::Connected { .. }, true) => format!("● {}", profile.name),
            (ConnectionStatus::Connecting { .. }, true) => {
                format!("{} 연결 중…", profile.name)
            }
            _ => profile.name.clone(),
        };
        let matched = self.driver_match(profile);
        let known = matched.usable();
        let target = row_target_text(matched, profile);
        let production = profile.tag == ConnectionTag::Production;
        let live = self.live_row(cx) == Some(LiveRow::Saved(index));
        let toggle =
            live.then(|| self.render_toggle("conn-toggle".into(), TreeKey::Live, entity, window));
        let row = div()
            .id(("conn-item", index))
            .px_2()
            .py_1()
            .rounded_md()
            .overflow_hidden()
            .when(selected, |item| item.bg(cx.theme().accent))
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .children(toggle)
                    .when(production, |row| {
                        row.child(
                            Label::new("운영")
                                .id(("conn-tag", index))
                                .flex_none()
                                .px_1()
                                .rounded_sm()
                                .text_xs()
                                .bg(danger)
                                .text_color(danger_foreground),
                        )
                    })
                    .child(Label::new(name).id(("conn-name", index)).text_ellipsis()),
            )
            .child(
                Label::new(target)
                    .id(("conn-target", index))
                    .text_xs()
                    .text_color(muted)
                    .text_ellipsis(),
            )
            .on_click(
                window.listener_for(entity, move |panel, event: &ClickEvent, window, cx| {
                    panel.select(RowKey::Connection(id), window, cx);
                    // 이미 연결(또는 연결 중)인 항목은 두 번 클릭으로 다시 연결하지 않는다. 다시 연결하면 실행
                    // 중인 쿼리와 커밋하지 않은 트랜잭션이 확인 없이 사라진다. 일부러 다시 연결할 때는 연결
                    // 버튼을 쓴다.
                    if event.click_count() >= 2 && known && !panel.is_live(id) {
                        cx.emit(PanelEvent::Connect(id));
                    }
                }),
            )
            .test_support();
        let panel = entity.downgrade();
        div()
            .child(row)
            .context_menu(move |menu, _, cx| connection_menu(menu, &panel, id, known, live, cx))
            .into_any_element()
    }

    fn render_probe(
        &self,
        selected: bool,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let name = match self.status {
            ConnectionStatus::Connected { .. } => format!("● {PROBE_NAME}"),
            _ => PROBE_NAME.to_owned(),
        };
        div()
            .id("conn-probe")
            .px_2()
            .py_1()
            .rounded_md()
            .overflow_hidden()
            .when(selected, |item| item.bg(cx.theme().accent))
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .child(self.render_toggle("conn-toggle".into(), TreeKey::Live, entity, window))
                    .child(Label::new(name).id("conn-probe-name").text_ellipsis()),
            )
            .child(
                Label::new(self.probe.clone().unwrap_or_default())
                    .id("conn-probe-target")
                    .text_xs()
                    .text_color(muted)
                    .text_ellipsis(),
            )
            .on_click(
                window.listener_for(entity, |panel, _: &ClickEvent, window, cx| {
                    panel.select(RowKey::Probe, window, cx);
                }),
            )
            .test_support()
            .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "행 하나를 그리는 데 행의 값과 그리기 문맥이 함께 든다"
    )]
    fn render_node(
        &self,
        id: NodeId,
        depth: usize,
        expandable: bool,
        selected: bool,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let Some(model) = &self.catalog else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let node = model.read(cx).tree().node(id);
        let name = display_label(&node.name, NAME_CHARS);
        let detail = match &node.kind {
            NodeKind::Schema => None,
            NodeKind::Relation(kind) => Some(relation_kind_text(*kind).to_owned()),
            NodeKind::Column {
                type_name,
                nullability,
                key,
            } => Some(column_detail_text(type_name, *nullability, *key)),
        };
        let schema = node.kind == NodeKind::Schema;
        let slot = id.0 as usize;
        let key = TreeKey::Node(id);
        let expanded = self.expanded.contains(&key);
        let row = indent(depth)
            .id(("tree-node", slot))
            .gap_1()
            .when(selected, |row| row.bg(theme.accent))
            .role(Role::TreeItem)
            .aria_label(name.clone())
            .when(expandable, |row| row.aria_expanded(expanded))
            .map(|row| {
                if expandable {
                    row.child(self.render_toggle(("tree-toggle", slot).into(), key, entity, window))
                } else {
                    row.child(div().w(TOGGLE_WIDTH).flex_none())
                }
            })
            .child(
                Label::new(name)
                    .id(("tree-name", slot))
                    .text_sm()
                    .text_ellipsis(),
            )
            .children(detail.map(|detail| {
                Label::new(detail)
                    .id(("tree-detail", slot))
                    .flex_none()
                    .text_xs()
                    .text_color(theme.muted_foreground)
            }))
            .on_click(
                window.listener_for(entity, move |panel, event: &ClickEvent, window, cx| {
                    panel.select(RowKey::Node(id), window, cx);
                    if event.click_count() < 2 {
                        return;
                    }
                    // 스키마는 두 번 누르면 펼치거나 접고, 관계·열은 이름을 에디터에 넣는다.
                    if schema {
                        panel.toggle(key, cx);
                    } else {
                        panel.insert_name(id, cx);
                    }
                }),
            )
            .test_support();
        let panel = entity.downgrade();
        div()
            .child(row)
            .context_menu(move |menu, _, cx| node_menu(menu, &panel, id, expandable, cx))
            .into_any_element()
    }

    /// 펼침 화살표. 누르면 펼치거나 접고, 행의 누르기(고르기, 두 번 누르기)로 넘기지 않는다.
    fn render_toggle(
        &self,
        id: ElementId,
        key: TreeKey,
        entity: &Entity<Self>,
        window: &mut Window,
    ) -> impl IntoElement {
        let arrow = if self.expanded.contains(&key) {
            "▾"
        } else {
            "▸"
        };
        div()
            .id(id)
            .w(TOGGLE_WIDTH)
            .flex_none()
            .cursor_pointer()
            .child(arrow)
            .on_click(
                window.listener_for(entity, move |panel, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    panel.toggle(key, cx);
                }),
            )
            .test_support()
    }
}

/// 트리 노드의 오른쪽 클릭 메뉴. 관계: 이름 복사, `SELECT` 넣기, 새로고침. 스키마: 이름 복사, 새로고침.
/// 열: 이름 복사. 메뉴를 열면 그 행을 고른다. 모든 항목은 글을 넣거나 복사하기만 하고 실행하지 않는다.
fn node_menu(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    id: NodeId,
    expandable: bool,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(entity) = panel.upgrade() else {
        return menu;
    };
    entity.update(cx, |panel, cx| panel.mark_selected(RowKey::Node(id), cx));
    let (name, preview) = {
        let view = entity.read(cx);
        (view.name_text(id, cx), view.preview_text(id, cx))
    };
    let mut menu = menu;
    if let Some(name) = name {
        menu = menu.item(
            PopupMenuItem::new(MENU_COPY_NAME).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
            }),
        );
    }
    if let Some(sql) = preview {
        let panel = panel.clone();
        menu = menu.item(
            PopupMenuItem::new(MENU_INSERT_SELECT).on_click(move |_, _, cx| {
                let sql = sql.clone();
                panel
                    .update(cx, |_, cx| cx.emit(PanelEvent::InsertSelect(sql)))
                    .ok();
            }),
        );
    }
    if expandable {
        let panel = panel.clone();
        menu = menu.item(PopupMenuItem::new(MENU_REFRESH).on_click(move |_, _, cx| {
            panel
                .update(cx, |panel, cx| panel.refresh(Parent::Node(id), cx))
                .ok();
        }));
    }
    menu
}

/// 연결 행의 오른쪽 클릭 메뉴: 연결, 편집, 삭제(패널 아래 버튼과 같은 동작과 확인), 연결된 행이면 새로고침
/// (스키마 목록). 메뉴를 열면 그 행을 고른다.
fn connection_menu(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    id: ConnectionId,
    known: bool,
    live: bool,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    if let Some(entity) = panel.upgrade() {
        entity.update(cx, |panel, cx| {
            panel.mark_selected(RowKey::Connection(id), cx);
        });
    }
    let emit = |event: PanelEvent| {
        let panel = panel.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let event = event.clone();
            panel.update(cx, |_, cx| cx.emit(event)).ok();
        }
    };
    let menu = menu
        .item(
            PopupMenuItem::new(MENU_CONNECT)
                .disabled(!known)
                .on_click(emit(PanelEvent::Connect(id))),
        )
        .item(PopupMenuItem::new(MENU_EDIT).on_click(emit(PanelEvent::Edit(id))))
        .item(PopupMenuItem::new(MENU_DELETE).on_click(emit(PanelEvent::Delete(id))));
    if !live {
        return menu;
    }
    let panel = panel.clone();
    menu.item(PopupMenuItem::new(MENU_REFRESH).on_click(move |_, _, cx| {
        panel
            .update(cx, |panel, cx| panel.refresh(Parent::Root, cx))
            .ok();
    }))
}

/// 아직 재지 않은 행에 높이 힌트를 넣는다.
///
/// GPUI `list`는 재지 않은 행을 높이 0으로 쳐서, 휠과 스크롤 막대가 잰 곳까지만 움직인다. 관계 1만 개를
/// 펼치면 스크롤 막대 손잡이가 실제보다 크고 끝까지 끌 수 없다(Task #24 4단계에서 쟀다). 그래서 행을 바꿀
/// 때마다 재지 않은 행에 한 줄 높이를 넣는다. 스크롤 자리는 그대로이고, 그린 행은 실제 높이로 다시 잰다.
fn hint_row_heights(list: &ListState) {
    // `with_uniform_item_height`는 같은 상태(`Rc`)를 바꾸고 그 손잡이를 돌려준다.
    let _hinted = list.clone().with_uniform_item_height(ROW_HEIGHT_HINT);
}

/// 트리 행의 들여쓰기. 깊이마다 [`INDENT`]다.
fn indent(depth: usize) -> gpui_kit::Div {
    let depth = u16::try_from(depth).unwrap_or(u16::MAX);
    h_flex()
        .w_full()
        .min_w_0()
        .px_2()
        .py_0p5()
        .rounded_md()
        .pl(INDENT * f32::from(depth))
}

/// 자리표시 행 id의 번호. 루트 0, 노드 `NodeId + 1`.
fn parent_slot(parent: Parent) -> usize {
    match parent {
        Parent::Root => 0,
        Parent::Node(id) => id.0 as usize + 1,
    }
}

fn tree_key(parent: Parent) -> TreeKey {
    match parent {
        Parent::Root => TreeKey::Live,
        Parent::Node(id) => TreeKey::Node(id),
    }
}

/// 실패 행의 문구.
fn failed_text(reason: &str) -> String {
    format!("불러오지 못했다: {reason} · 누르면 다시 불러온다")
}

/// 트리 상태 행의 문구. 트리 연결이 열려 있으면 빈 문자열이다(그 행이 없다).
fn tree_status_text(status: CatalogStatus<'_>) -> String {
    match status {
        CatalogStatus::Connecting | CatalogStatus::Open => String::new(),
        CatalogStatus::Unavailable(reason) => {
            format!("트리 연결을 열지 못했다: {reason} · 다시 연결하면 다시 시도한다")
        }
        CatalogStatus::Lost(reason) => {
            format!("트리 연결이 끊겼다: {reason} · 다시 연결하면 다시 연다")
        }
    }
}

impl Render for ConnectionPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let ready = *store.state() == StoreState::Ready;
        // 지워진 항목을 가리키던 선택은 없는 것으로 본다.
        let selected = self.selected_connection().and_then(|id| store.profile(id));
        let can_act = ready && selected.is_some();
        let can_connect = can_act && selected.is_some_and(|p| self.driver_match(p).usable());
        let save_error = store.save_error().map(str::to_owned);
        let reconnect = self
            .active
            .and_then(|id| store.profile(id))
            .is_some_and(|profile| needs_reconnect(profile, &self.status));
        let theme = cx.theme();
        let (danger, muted) = (theme.danger, theme.muted_foreground);
        let message = match store.state() {
            StoreState::Unreadable { message } => Some(
                Label::new(message.clone())
                    .id("conn-load-error")
                    .text_color(danger),
            ),
            StoreState::Ready if store.profiles().is_empty() => Some(
                Label::new("저장된 연결이 없다")
                    .id("conn-empty")
                    .text_color(muted),
            ),
            StoreState::Loading | StoreState::Ready => None,
        };

        let header = h_flex()
            .justify_between()
            .items_center()
            .child(Label::new("연결"))
            .child(
                Button::new("conn-new")
                    .label("+ 새 연결")
                    .disabled(!ready)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::New))),
            );
        let actions = h_flex()
            .gap_1()
            .child(
                Button::new("conn-connect")
                    .label("연결")
                    .disabled(!can_connect)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emit_for_selected(PanelEvent::Connect, cx);
                    })),
            )
            .child(
                Button::new("conn-edit")
                    .label("편집")
                    .disabled(!can_act)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emit_for_selected(PanelEvent::Edit, cx);
                    })),
            )
            .child(
                Button::new("conn-delete")
                    .label("삭제")
                    .disabled(!can_act)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emit_for_selected(PanelEvent::Delete, cx);
                    })),
            );
        // Label은 글자를 접근성 값으로 남겨 화면 테스트가 보이는 문구를 읽을 수 있다.
        let footer = v_flex()
            .gap_1()
            .when_some(save_error, |footer, message| {
                footer.child(
                    Label::new(message)
                        .id("conn-store-error")
                        .text_color(danger),
                )
            })
            .child(Label::new(status_text(&self.status)).id("conn-status"))
            .when(reconnect, |footer| {
                footer.child(
                    Label::new(RECONNECT_HINT)
                        .id("conn-reconnect-hint")
                        .text_color(muted),
                )
            });

        v_flex()
            .size_full()
            .p_2()
            .gap_2()
            .child(header)
            .children(message)
            .child(self.render_list(cx))
            .child(actions)
            .child(footer)
    }
}

impl ConnectionPanel {
    /// 연결 행과 트리 행의 가상 목록. 키보드는 이 목록에 포커스가 있을 때 쓴다.
    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let rows = list(self.list.clone(), move |ix, window, cx| {
            let panel = entity.read(cx);
            panel.render_row(ix, &entity, window, cx)
        })
        .size_full();
        div()
            .id("conn-list")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .role(Role::Tree)
            .aria_label(LIST_LABEL)
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.on_nav(NavKey::Up, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.on_nav(NavKey::Down, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.on_nav(NavKey::Home, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.on_nav(NavKey::End, cx)))
            .on_action(cx.listener(|this, _: &ExpandRow, _, cx| this.on_nav(NavKey::Right, cx)))
            .on_action(cx.listener(|this, _: &CollapseRow, _, cx| this.on_nav(NavKey::Left, cx)))
            .on_action(cx.listener(|this, _: &ActivateRow, _, cx| this.activate(cx)))
            .flex_1()
            .min_h_0()
            // 화면 테스트가 목록을 찾아 스크롤할 수 있게 감싸 둔다.
            .child(div().id("conn-rows").size_full().child(rows).test_support())
            .vertical_scrollbar(&self.list)
    }
}

#[cfg(test)]
mod tests {
    use dadb_config::{
        ConnectionId, ConnectionProfile, ConnectionTag, NetworkProfile, PasswordStorage,
        ProfileTarget,
    };
    use dadb_core::{
        AccessMode, AuthFailure, ConnectError, ServerError, TlsMode, TransactionStatus, Transport,
    };

    use super::{ConnectionStatus, connect_error_text, needs_reconnect, status_text};
    use crate::tunnel::ConnectPath;

    #[test]
    fn status_texts() {
        assert_eq!(status_text(&ConnectionStatus::Disconnected), "연결 안 됨");
        assert_eq!(
            status_text(&ConnectionStatus::Connecting {
                name: "로컬 PG".into()
            }),
            "연결 중…"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Plain,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
            }),
            "연결됨: 로컬 PG · 암호화 안 됨"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "운영 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Production,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
            }),
            "연결됨: 운영 PG · TLS"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "운영 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadOnly,
                tag: ConnectionTag::Production,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
            }),
            "연결됨: 운영 PG · TLS · 읽기 전용"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Plain,
                access: AccessMode::ReadOnly,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
            }),
            "연결됨: 로컬 PG · 암호화 안 됨 · 읽기 전용"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Failed {
                message: "서버에 연결하지 못했습니다".into()
            }),
            "연결 실패: 서버에 연결하지 못했습니다"
        );
    }

    /// 트랜잭션이 열려 있거나 실패했으면 상태 줄 끝에 붙인다(#35).
    #[test]
    fn status_shows_transaction() {
        let connected = |access, transaction| {
            status_text(&ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Plain,
                access,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction,
            })
        };

        assert_eq!(
            connected(AccessMode::ReadWrite, TransactionStatus::Idle),
            "연결됨: 로컬 PG · 암호화 안 됨"
        );
        assert_eq!(
            connected(AccessMode::ReadWrite, TransactionStatus::InTransaction),
            "연결됨: 로컬 PG · 암호화 안 됨 · 트랜잭션 안"
        );
        assert_eq!(
            connected(AccessMode::ReadOnly, TransactionStatus::Failed),
            "연결됨: 로컬 PG · 암호화 안 됨 · 읽기 전용 · 실패한 트랜잭션(ROLLBACK 필요)"
        );
    }

    #[test]
    fn status_shows_ssh_tunnel() {
        let connected = |transport, access| {
            status_text(&ConnectionStatus::Connected {
                name: "운영".into(),
                transport,
                access,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Ssh,
                transaction: TransactionStatus::Idle,
            })
        };

        assert_eq!(
            connected(Transport::Tls, AccessMode::ReadWrite),
            "연결됨: 운영 · SSH 터널 · TLS"
        );
        assert_eq!(
            connected(Transport::Tls, AccessMode::ReadOnly),
            "연결됨: 운영 · SSH 터널 · TLS · 읽기 전용"
        );
        // SSH 서버와 DB 사이는 암호화되지 않는다.
        assert_eq!(
            connected(Transport::Plain, AccessMode::ReadWrite),
            "연결됨: 운영 · SSH 터널 · DB 구간 암호화 안 됨"
        );
    }

    #[test]
    fn needs_reconnect_compares_access_and_tag() {
        let profile = ConnectionProfile {
            id: ConnectionId(1),
            name: "운영 PG".into(),
            driver: "postgres".into(),
            target: ProfileTarget::Network(NetworkProfile {
                host: "db".into(),
                port: 5432,
                user: "app".into(),
                database: "app".into(),
                password: PasswordStorage::Ask,
                tls: TlsMode::Prefer,
                ssh: None,
            }),
            access: AccessMode::ReadOnly,
            tag: ConnectionTag::Production,
        };
        let connected = |access, tag| ConnectionStatus::Connected {
            name: "운영 PG".into(),
            transport: Transport::Tls,
            access,
            tag,
            path: ConnectPath::Direct,
            transaction: TransactionStatus::Idle,
        };

        assert!(!needs_reconnect(
            &profile,
            &connected(AccessMode::ReadOnly, ConnectionTag::Production)
        ));
        assert!(needs_reconnect(
            &profile,
            &connected(AccessMode::ReadWrite, ConnectionTag::Production)
        ));
        assert!(needs_reconnect(
            &profile,
            &connected(AccessMode::ReadOnly, ConnectionTag::Untagged)
        ));
        assert!(!needs_reconnect(&profile, &ConnectionStatus::Disconnected));
    }

    #[test]
    fn tls_failure_texts() {
        use std::path::PathBuf;

        use dadb_core::{Date, TlsFailure, TlsMode};

        let text = |failure| connect_error_text(&ConnectError::Tls(failure));
        let date = Date::from_ymd(2025, 3, 1).unwrap();

        assert_eq!(
            text(TlsFailure::ServerRefused),
            "서버가 TLS를 지원하지 않는다. 서버에서 TLS를 켜거나 TLS 모드를 \"가능하면\"으로 바꾼다"
        );
        assert_eq!(
            text(TlsFailure::UnknownIssuer),
            "서버 인증서를 발급한 기관을 믿을 수 없다. 그 서버의 CA 파일을 지정하거나, 암호화만 하려면 TLS 모드를 \"필수\"로 바꾼다"
        );
        assert_eq!(
            text(TlsFailure::NameMismatch {
                host: "10.0.0.5".into(),
                presented: vec!["db.example.test".into(), "db2.example.test".into()],
            }),
            "서버 인증서가 이 호스트(10.0.0.5) 것이 아니다. 인증서에 적힌 이름: db.example.test, db2.example.test. IP나 터널로 연결한다면 \"인증서 검증(CA만)\"을 쓴다"
        );
        assert_eq!(
            text(TlsFailure::NameMismatch {
                host: "10.0.0.5".into(),
                presented: Vec::new(),
            }),
            "서버 인증서가 이 호스트(10.0.0.5) 것이 아니다. IP나 터널로 연결한다면 \"인증서 검증(CA만)\"을 쓴다"
        );
        assert_eq!(
            text(TlsFailure::Expired {
                not_after: Some(date)
            }),
            "서버 인증서의 유효 기간이 끝났다(2025-03-01)"
        );
        assert_eq!(
            text(TlsFailure::Expired { not_after: None }),
            "서버 인증서의 유효 기간이 끝났다"
        );
        assert_eq!(
            text(TlsFailure::NotYetValid {
                not_before: Some(date)
            }),
            "서버 인증서의 유효 기간이 아직 시작되지 않았다(2025-03-01부터)"
        );
        assert_eq!(
            text(TlsFailure::NotYetValid { not_before: None }),
            "서버 인증서의 유효 기간이 아직 시작되지 않았다"
        );
        assert_eq!(text(TlsFailure::Revoked), "서버 인증서가 폐기되었다");
        let path = PathBuf::from(r"C:\인증서\ca.pem");
        assert_eq!(
            text(TlsFailure::CaFile {
                path: path.clone(),
                reason: "파일이 없다".into(),
            }),
            format!("CA 파일을 읽지 못했다: {}: 파일이 없다", path.display())
        );
        assert_eq!(
            text(TlsFailure::Other {
                source: "handshake failure".into(),
                mode: TlsMode::Prefer,
            }),
            "TLS 연결에 실패했다: handshake failure. 서버의 TLS 설정을 확인하거나, 암호화 없이 연결하려면 TLS 모드를 \"끔\"으로 바꾼다"
        );
        // 암호화를 요구한 연결(운영 DB일 수 있다)에는 암호화를 끄라고 안내하지 않는다.
        for mode in [
            TlsMode::Require,
            TlsMode::VerifyCa {
                ca_file: path.clone(),
            },
            TlsMode::VerifyFull { ca_file: None },
        ] {
            assert_eq!(
                text(TlsFailure::Other {
                    source: "handshake failure".into(),
                    mode: mode.clone(),
                }),
                "TLS 연결에 실패했다: handshake failure. 서버의 TLS 설정을 확인한다",
                "{mode:?}"
            );
        }
    }

    #[test]
    fn connect_error_texts() {
        let rejected = ConnectError::Rejected(ServerError {
            sqlstate: "28P01".into(),
            message: "password authentication failed".into(),
            detail: None,
            hint: None,
            position: None,
            native_code: None,
        });
        let unreachable = ConnectError::Unreachable("connection refused".into());

        assert_eq!(
            connect_error_text(&rejected),
            "password authentication failed (SQLSTATE 28P01)"
        );
        assert_eq!(
            connect_error_text(&unreachable),
            "서버에 연결하지 못했습니다: connection refused"
        );
        assert_eq!(
            connect_error_text(&ConnectError::Auth(AuthFailure::UnsupportedMethod {
                supported: &["password", "md5", "scram-sha-256"],
            })),
            "서버가 요구한 인증 방식을 지원하지 않는다. 지원하는 방식: password, md5, scram-sha-256. 서버의 인증 설정을 바꾼다"
        );
        assert_eq!(
            connect_error_text(&ConnectError::Auth(AuthFailure::Other(
                "invalid nonce".into()
            ))),
            "인증 중에 실패했다: invalid nonce"
        );
        assert_eq!(
            connect_error_text(&ConnectError::ReadOnlyNotApplied),
            "읽기 전용을 걸지 못했다. 연결 풀러나 프록시를 거친다면 세션 설정(PostgreSQL은 시작 매개변수 options)을 넘기도록 설정한다"
        );
        assert_eq!(
            connect_error_text(&ConnectError::UnsupportedTarget),
            "연결 설정이 드라이버와 맞지 않는다. 연결을 새로 만든다"
        );
    }

    /// 파일 DB 연결은 네트워크를 거치지 않아 암호화 표시를 붙이지 않는다.
    #[test]
    fn local_transport_has_no_encryption_mark() {
        let connected = |access| ConnectionStatus::Connected {
            name: "로컬 파일".into(),
            transport: Transport::Local,
            access,
            tag: ConnectionTag::Untagged,
            path: ConnectPath::Direct,
            transaction: TransactionStatus::Idle,
        };

        assert_eq!(
            status_text(&connected(AccessMode::ReadWrite)),
            "연결됨: 로컬 파일"
        );
        assert_eq!(
            status_text(&connected(AccessMode::ReadOnly)),
            "연결됨: 로컬 파일 · 읽기 전용"
        );
    }
}
