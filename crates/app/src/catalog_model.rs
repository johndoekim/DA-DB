//! 연결 하나의 스키마 트리 모델. 트리 저장소([`CatalogTree`])와 트리 연결([`CatalogSession`])을 들고, 트리
//! 작업의 결과를 받아 저장소에 넣는다.
//!
//! 연결할 때 만들고 연결을 버릴 때 함께 버린다. 버리면 트리 연결을 맺던 일도 멈추고, 맺었으면 닫히고, 결과를
//! 받던 작업도 멈춘다. 그래서 다시 연결했을 때 옛 연결의 늦은 결과가 새 모델에 붙지 않는다.

use std::sync::Arc;

use dadb_core::{MaintenanceTool, QueryError, SessionTools, SqlDialect, StatusGraph};
use gpui_kit::{Context, EventEmitter, Task};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::catalog_session::{CatalogEvent, CatalogSession, LoadId, LoadTarget, Loaded};
use crate::catalog_tree::{CatalogTree, Parent};
use crate::connection_panel::connect_error_text;
use crate::session::{CatalogConnect, CatalogOpen};

/// 트리 연결의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogStatus<'a> {
    /// 트리 연결을 맺는 중이다. 그동안 원한 자리는 불러오는 중으로 보이고, 열리면 불러온다.
    Connecting,
    Open,
    /// 트리 연결을 열지 못했다. 화면에 보일 원인이다.
    Unavailable(&'a str),
    /// 쓰는 도중 트리 연결이 끊겼다. 화면에 보일 원인이다.
    Lost(&'a str),
}

enum CatalogLink {
    /// 맺는 중. 그동안 원한 불러오기를 들고 있다가 열리면 보낸다.
    Connecting(Vec<(LoadId, LoadTarget)>),
    Open(CatalogSession),
    Unavailable(String),
}

/// 객체 패널의 요청(#69) 결과가 왔다. 결과는 [`CatalogModel::take_inspected`]로 꺼낸다(큰 DDL 글을 복사하지
/// 않으려고 이벤트에 싣지 않는다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inspected(pub LoadId);

impl EventEmitter<Inspected> for CatalogModel {}

/// 트리 맨 앞에 서버의 다른 DB 폴더를 둘지(#161). 드라이버가 다른 DB가 없다고 하면 어느 쪽이든 두지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseFolder {
    Shown,
    /// 저장된 연결에서 연 다른 DB의 트리다. 폴더는 그 연결의 트리에 이미 있다.
    Hidden,
}

pub struct CatalogModel {
    tree: CatalogTree,
    link: CatalogLink,
    dialect: SqlDialect,
    folder: DatabaseFolder,
    /// 나가 있는 객체 패널 요청.
    inspects: Vec<LoadId>,
    /// 왔지만 아직 꺼내지 않은 객체 패널 결과.
    inspected: Vec<(LoadId, Result<Loaded, QueryError>)>,
    /// 트리 연결을 기다린 뒤 그 결과를 받는 작업
    _link: Task<()>,
}

impl CatalogModel {
    /// 곧바로 스키마 목록을 원한다. 트리 연결이 열리면 불러온다. 스키마 목록은 이 모델이 원하는 것이라 트리
    /// 화면이 접어도 거두지 않는다.
    pub fn new(
        connect: CatalogConnect,
        dialect: SqlDialect,
        folder: DatabaseFolder,
        cx: &mut Context<Self>,
    ) -> Self {
        let task = cx.spawn(async move |this, cx| {
            let open = connect.await;
            let Ok(Some(mut events)) = this.update(cx, |model, cx| model.link(open, cx)) else {
                return;
            };
            while let Some(event) = events.recv().await {
                let applied = this.update(cx, |model, cx| model.receive(event, cx));
                if applied.is_err() {
                    return;
                }
            }
        });
        let mut model = Self {
            tree: CatalogTree::new(),
            link: CatalogLink::Connecting(Vec::new()),
            dialect,
            folder,
            inspects: Vec::new(),
            inspected: Vec::new(),
            _link: task,
        };
        // `search_path`를 스키마 목록보다 먼저 읽는다. 트리 연결은 하나씩 처리하므로, 스키마 목록이 왔으면
        // `search_path`도 끝나 있다. 자동완성은 루트가 불러와졌는지만 보고 기다린다.
        let search_path = model.tree.request_search_path();
        model.send(search_path);
        let load = model.tree.request(Parent::Root);
        model.send(load);
        model
    }

    /// 트리 연결을 맺었으면 기다리던 불러오기를 보내고 결과 채널을 돌려준다. 맺지 못했으면 불러오는 중이던
    /// 자리를 지운다.
    fn link(
        &mut self,
        open: CatalogOpen,
        cx: &mut Context<Self>,
    ) -> Option<UnboundedReceiver<CatalogEvent>> {
        cx.notify();
        match open {
            CatalogOpen::Open { session, events } => {
                // 기다리던 불러오기는 스키마 목록과 `search_path`뿐이라, 관계 목록이 오기 전에 묶음 표가 들어 있다.
                self.tree.set_groups(session.groups());
                if self.folder == DatabaseFolder::Shown {
                    self.tree.set_other_databases(session.other_databases());
                }
                if let CatalogLink::Connecting(waiting) = &mut self.link {
                    let handle = session.handle();
                    for (id, target) in waiting.drain(..) {
                        handle.load(id, target);
                    }
                }
                self.link = CatalogLink::Open(session);
                Some(events)
            }
            CatalogOpen::Failed(err) => {
                self.tree = CatalogTree::new();
                self.link = CatalogLink::Unavailable(connect_error_text(&err));
                // 기다리던 객체 패널 요청은 오지 않는다. 패널은 상태를 보고 실패로 둔다.
                self.inspects.clear();
                None
            }
        }
    }

    pub fn tree(&self) -> &CatalogTree {
        &self.tree
    }

    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    /// 서버의 다른 세션에 할 수 있는 일(#175). 트리 연결이 열리기 전이면 없음이다.
    pub fn session_tools(&self) -> SessionTools {
        match &self.link {
            CatalogLink::Open(session) => session.session_tools(),
            CatalogLink::Connecting(_) | CatalogLink::Unavailable(_) => SessionTools::None,
        }
    }

    /// 서버 상태로 그릴 그래프(#176). 볼 것이 없거나 트리 연결이 열리기 전이면 `None`이다.
    pub fn status_graphs(&self) -> Option<&Arc<[StatusGraph]>> {
        match &self.link {
            CatalogLink::Open(session) => {
                Some(session.status_graphs()).filter(|graphs| !graphs.is_empty())
            }
            CatalogLink::Connecting(_) | CatalogLink::Unavailable(_) => None,
        }
    }

    /// 이 서버에서 되는 유지보수 작업(#177). 트리 연결이 열리기 전이면 비어 있다.
    pub fn maintenance(&self) -> &[MaintenanceTool] {
        match &self.link {
            CatalogLink::Open(session) => session.maintenance(),
            CatalogLink::Connecting(_) | CatalogLink::Unavailable(_) => &[],
        }
    }

    pub fn status(&self) -> CatalogStatus<'_> {
        match &self.link {
            CatalogLink::Connecting(_) => CatalogStatus::Connecting,
            CatalogLink::Unavailable(message) => CatalogStatus::Unavailable(message),
            CatalogLink::Open(_) => match self.tree.lost() {
                Some(message) => CatalogStatus::Lost(message),
                None => CatalogStatus::Open,
            },
        }
    }

    /// 그 자리의 자식을 원한다([`CatalogTree::request`]).
    pub fn request(&mut self, parent: Parent, cx: &mut Context<Self>) {
        if matches!(self.link, CatalogLink::Unavailable(_)) {
            return;
        }
        let load = self.tree.request(parent);
        self.send(load);
        cx.notify();
    }

    /// 실패한 자리를 다시 불러온다([`CatalogTree::retry`]).
    pub fn retry(&mut self, parent: Parent, cx: &mut Context<Self>) {
        if matches!(self.link, CatalogLink::Unavailable(_)) {
            return;
        }
        let load = self.tree.retry(parent);
        self.send(load);
        cx.notify();
    }

    /// 그 자리를 더는 원하지 않는다([`CatalogTree::withdraw`]).
    pub fn withdraw(&mut self, parent: Parent, cx: &mut Context<Self>) {
        if matches!(self.link, CatalogLink::Unavailable(_)) {
            return;
        }
        if let Some(id) = self.tree.withdraw(parent) {
            match &mut self.link {
                CatalogLink::Open(session) => session.handle().withdraw(id),
                CatalogLink::Connecting(waiting) => waiting.retain(|(waiting, _)| *waiting != id),
                CatalogLink::Unavailable(_) => {}
            }
        }
        cx.notify();
    }

    /// 그 자리와 펼쳐 둔 아래 자리를 다시 불러온다([`CatalogTree::refresh`]).
    pub fn refresh(
        &mut self,
        parent: Parent,
        expanded: impl Fn(Parent) -> bool,
        cx: &mut Context<Self>,
    ) {
        let CatalogLink::Open(session) = &self.link else {
            return;
        };
        let handle = session.handle();
        if parent == Parent::Root
            && let Some((id, target)) = self.tree.request_search_path()
        {
            handle.load(id, target);
        }
        for (id, target) in self.tree.refresh(parent, expanded) {
            handle.load(id, target);
        }
        cx.notify();
    }

    /// 트리 작업의 결과를 받는다. 객체 패널 요청이면 들고 있다가 알리고, 아니면 트리 저장소에 넣는다.
    fn receive(&mut self, event: CatalogEvent, cx: &mut Context<Self>) {
        if let Some(at) = self.inspects.iter().position(|id| *id == event.id) {
            self.inspects.swap_remove(at);
            if let Err(err) = &event.result {
                self.tree.note_failure(err);
            }
            self.inspected.push((event.id, event.result));
            cx.emit(Inspected(event.id));
        } else {
            self.tree.apply(event);
        }
        cx.notify();
    }

    /// 객체 패널이 `target`(DDL이나 관계 정보)을 불러온다. 결과가 오면 [`Inspected`]를 낸다. 트리 연결을 열지
    /// 못했거나 끊겼으면 보내지 않고 `None`이다(화면은 [`Self::status`]의 원인을 보인다).
    pub fn inspect(&mut self, target: LoadTarget, cx: &mut Context<Self>) -> Option<LoadId> {
        if !matches!(
            self.status(),
            CatalogStatus::Connecting | CatalogStatus::Open
        ) {
            return None;
        }
        let id = self.tree.issue_load();
        self.inspects.push(id);
        self.send(Some((id, target)));
        cx.notify();
        Some(id)
    }

    /// 객체 패널 요청을 거둔다. 줄 서 있으면 빼고 실행 중이면 취소한다. 이미 온 결과는 버린다.
    pub fn withdraw_inspect(&mut self, id: LoadId) {
        self.inspected.retain(|(done, _)| *done != id);
        let Some(at) = self.inspects.iter().position(|waiting| *waiting == id) else {
            return;
        };
        self.inspects.swap_remove(at);
        match &mut self.link {
            CatalogLink::Open(session) => session.handle().withdraw(id),
            CatalogLink::Connecting(waiting) => waiting.retain(|(waiting, _)| *waiting != id),
            CatalogLink::Unavailable(_) => {}
        }
    }

    /// 온 객체 패널 결과를 꺼낸다.
    pub fn take_inspected(&mut self, id: LoadId) -> Option<Result<Loaded, QueryError>> {
        let at = self.inspected.iter().position(|(done, _)| *done == id)?;
        Some(self.inspected.swap_remove(at).1)
    }

    fn send(&mut self, load: Option<(LoadId, LoadTarget)>) {
        let Some((id, target)) = load else {
            return;
        };
        match &mut self.link {
            CatalogLink::Open(session) => session.handle().load(id, target),
            CatalogLink::Connecting(waiting) => waiting.push((id, target)),
            CatalogLink::Unavailable(_) => {}
        }
    }
}
