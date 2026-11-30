//! 연결 하나의 스키마 트리 모델. 트리 저장소([`CatalogTree`])와 트리 연결([`CatalogSession`])을 들고, 트리
//! 작업의 결과를 받아 저장소에 넣는다.
//!
//! 연결할 때 만들고 연결을 버릴 때 함께 버린다. 버리면 트리 연결이 닫히고 결과를 받던 작업도 멈춘다. 그래서
//! 다시 연결했을 때 옛 연결의 늦은 결과가 새 모델에 붙지 않는다.

use dadb_core::SqlDialect;
use gpui_kit::{Context, Task};

use crate::catalog_session::{CatalogSession, LoadId, LoadTarget};
use crate::catalog_tree::{CatalogTree, Parent};
use crate::connection_panel::connect_error_text;
use crate::session::CatalogOpen;

/// 트리 연결의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogStatus<'a> {
    Open,
    /// 트리 연결을 열지 못했다. 화면에 보일 원인이다.
    Unavailable(&'a str),
    /// 쓰는 도중 트리 연결이 끊겼다. 화면에 보일 원인이다.
    Lost(&'a str),
}

enum CatalogLink {
    Open(CatalogSession),
    Unavailable(String),
}

pub struct CatalogModel {
    tree: CatalogTree,
    link: CatalogLink,
    dialect: SqlDialect,
    _events: Option<Task<()>>,
}

impl CatalogModel {
    /// 트리 연결이 열렸으면 곧바로 스키마 목록을 불러온다. 스키마 목록은 이 모델이 원하는 것이라 트리
    /// 화면이 접어도 거두지 않는다.
    pub fn new(open: CatalogOpen, dialect: SqlDialect, cx: &mut Context<Self>) -> Self {
        match open {
            CatalogOpen::Open {
                session,
                mut events,
            } => {
                let task = cx.spawn(async move |this, cx| {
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
                    link: CatalogLink::Open(session),
                    dialect,
                    _events: Some(task),
                };
                let load = model.tree.request(Parent::Root);
                model.send(load);
                model
            }
            CatalogOpen::Failed(err) => Self {
                tree: CatalogTree::new(),
                link: CatalogLink::Unavailable(connect_error_text(&err)),
                dialect,
                _events: None,
            },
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
        let CatalogLink::Open(session) = &self.link else {
            return;
        };
        if let Some(id) = self.tree.withdraw(parent) {
            session.handle().withdraw(id);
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
        for (id, target) in self.tree.refresh(parent, expanded) {
            handle.load(id, target);
        }
        cx.notify();
    }

    fn send(&self, load: Option<(LoadId, LoadTarget)>) {
        if let (CatalogLink::Open(session), Some((id, target))) = (&self.link, load) {
            session.handle().load(id, target);
        }
    }
}
