//! 연결 하나의 스키마 트리 모델. 트리 저장소([`CatalogTree`])와 트리 연결([`CatalogSession`])을 들고, 트리
//! 작업의 결과를 받아 저장소에 넣는다.
//!
//! 연결할 때 만들고 연결을 버릴 때 함께 버린다. 버리면 트리 연결을 맺던 일도 멈추고, 맺었으면 닫히고, 결과를
//! 받던 작업도 멈춘다. 그래서 다시 연결했을 때 옛 연결의 늦은 결과가 새 모델에 붙지 않는다.

use dadb_core::SqlDialect;
use gpui_kit::{Context, Task};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::catalog_session::{CatalogEvent, CatalogSession, LoadId, LoadTarget};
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

pub struct CatalogModel {
    tree: CatalogTree,
    link: CatalogLink,
    dialect: SqlDialect,
    /// 트리 연결을 기다린 뒤 그 결과를 받는 작업
    _link: Task<()>,
}

impl CatalogModel {
    /// 곧바로 스키마 목록을 원한다. 트리 연결이 열리면 불러온다. 스키마 목록은 이 모델이 원하는 것이라 트리
    /// 화면이 접어도 거두지 않는다.
    pub fn new(connect: CatalogConnect, dialect: SqlDialect, cx: &mut Context<Self>) -> Self {
        let task = cx.spawn(async move |this, cx| {
            let open = connect.await;
            let Ok(Some(mut events)) = this.update(cx, |model, cx| model.link(open, cx)) else {
                return;
            };
            while let Some(event) = events.recv().await {
                let applied = this.update(cx, |model, cx| {
                    model.tree.apply(event);
                    cx.notify();
                });
                if applied.is_err() {
                    return;
                }
            }
        });
        let mut model = Self {
            tree: CatalogTree::new(),
            link: CatalogLink::Connecting(Vec::new()),
            dialect,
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
