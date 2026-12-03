//! 스키마 트리가 불러온 이름을 드는 저장소. I/O가 없는 순수 로직이다.
//!
//! 연결마다 하나 둔다. 스키마 → 관계 → 열의 나무이고, 자식을 불러오는 자리(루트, 스키마, 관계)마다 불러온
//! 상태와 관심 수를 든다. 트리 화면의 펼침과 선택은 여기에 두지 않는다. 자동완성(#25)이 화면을 거치지 않고
//! 이 저장소를 읽고 불러오기를 요청할 수 있게 하기 위해서다.
//!
//! 불러오기는 요청한 쪽마다 따로 센다([`CatalogTree::request`], [`CatalogTree::withdraw`]). 아무도 원하지
//! 않게 된 조회만 거둔다. 늦게 온 응답(거두거나 새로고침한 조회, 사라진 노드의 조회)은 번호가 맞지 않아
//! 버린다.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dadb_core::{ColumnKey, Nullability, QueryError, RelationKind};

use crate::catalog_session::{CatalogEvent, LoadId, LoadTarget, Loaded};
use crate::query_state::query_error_text;

/// 노드 하나의 번호. 노드가 사라져도 다시 쓰지 않는다. 새로고침 뒤에도 이름이 남은 노드는 같은 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

/// 자식을 불러오는 자리. 루트의 자식은 스키마다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Parent {
    Root,
    Node(NodeId),
}

/// 노드 종류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    Schema,
    Relation(RelationKind),
    Column {
        type_name: Box<str>,
        nullability: Nullability,
        key: ColumnKey,
    },
}

/// 자식을 불러온 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadState {
    /// 불러온 적이 없거나, 불러오던 것을 거뒀다.
    NotLoaded,
    /// 처음 불러오는 중이다.
    Loading(LoadId),
    /// 불러왔다.
    Loaded,
    /// 불러온 자식을 그대로 두고 다시 불러오는 중이다(새로고침). 화면은 `Loaded`처럼 자식을 보인다.
    Refreshing(LoadId),
    /// 불러왔지만 접어 둔 채 위 자리를 새로고침했다. 다음에 원하면 자식을 보인 채 다시 불러온다.
    Stale,
    /// 불러오지 못했다. 화면에 보일 원인이다.
    Failed(String),
}

/// 노드 하나. 이름은 DB가 준 원래 이름이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub name: Box<str>,
    pub kind: NodeKind,
}

/// 자식을 불러오는 자리의 상태.
#[derive(Debug)]
struct Branch {
    children: Vec<NodeId>,
    state: LoadState,
    /// 이 자리를 원하는 쪽의 수.
    interest: u32,
}

impl Branch {
    fn new() -> Self {
        Self {
            children: Vec::new(),
            state: LoadState::NotLoaded,
            interest: 0,
        }
    }
}

#[derive(Debug)]
struct Slot {
    node: Node,
    parent: Parent,
    branch: Branch,
}

/// 연결 하나의 스키마 트리 저장소.
#[derive(Debug)]
pub struct CatalogTree {
    root: Branch,
    slots: Vec<Slot>,
    /// 나가 있는 불러오기와 그 자리.
    loads: HashMap<LoadId, Parent>,
    next_load: u64,
    /// 트리 연결이 끊겼으면 그 원인.
    lost: Option<String>,
    /// 서버가 이름을 찾는 스키마. 읽기 전이나 읽지 못했으면 비어 있다.
    search_path: Vec<Box<str>>,
    /// 나가 있는 `search_path` 불러오기.
    search_path_load: Option<LoadId>,
}

impl Default for CatalogTree {
    fn default() -> Self {
        Self::new()
    }
}

impl CatalogTree {
    pub fn new() -> Self {
        Self {
            root: Branch::new(),
            slots: Vec::new(),
            loads: HashMap::new(),
            next_load: 1,
            lost: None,
            search_path: Vec::new(),
            search_path_load: None,
        }
    }

    /// 서버가 스키마 없이 쓴 이름을 찾는 스키마. 찾는 순서다. 읽기 전이나 읽지 못했으면 비어 있다.
    pub fn search_path(&self) -> &[Box<str>] {
        &self.search_path
    }

    /// `search_path`를 (다시) 읽는다. 읽는 중이거나 트리 연결이 끊긴 뒤면 `None`이다. 읽지 못하면 전에 읽은 값을
    /// 그대로 둔다.
    pub fn request_search_path(&mut self) -> Option<(LoadId, LoadTarget)> {
        if self.search_path_load.is_some() || self.lost.is_some() {
            return None;
        }
        let id = LoadId(self.next_load);
        self.next_load += 1;
        self.search_path_load = Some(id);
        Some((id, LoadTarget::SearchPath))
    }

    pub fn state(&self, parent: Parent) -> &LoadState {
        &self.branch(parent).state
    }

    /// 자식 노드. 받은 순서다(드라이버가 이름순이나 정의 순서로 준다).
    pub fn children(&self, parent: Parent) -> &[NodeId] {
        &self.branch(parent).children
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.slot(id).node
    }

    pub fn parent(&self, id: NodeId) -> Parent {
        self.slot(id).parent
    }

    /// 그 자리의 자식을 불러올 조회. 열은 자식이 없어 `None`이다.
    pub fn target(&self, parent: Parent) -> Option<LoadTarget> {
        let Parent::Node(id) = parent else {
            return Some(LoadTarget::Schemas);
        };
        let slot = self.slot(id);
        match &slot.node.kind {
            NodeKind::Schema => Some(LoadTarget::Relations {
                schema: Arc::from(&*slot.node.name),
            }),
            NodeKind::Relation(_) => {
                let Parent::Node(schema) = slot.parent else {
                    return None;
                };
                Some(LoadTarget::Columns {
                    schema: Arc::from(&*self.node(schema).name),
                    relation: Arc::from(&*slot.node.name),
                })
            }
            NodeKind::Column { .. } => None,
        }
    }

    pub fn find_schema(&self, name: &str) -> Option<NodeId> {
        self.root
            .children
            .iter()
            .copied()
            .find(|id| &*self.node(*id).name == name)
    }

    /// 그 자리를 원하는 쪽을 하나 더한다. 아직 불러오지 않았거나, 실패했거나, 낡았으면 불러오기를 시작하고 그
    /// 조회를 돌려준다. 트리 연결이 끊긴 뒤면 조회 없이 끊긴 원인으로 실패한다.
    pub fn request(&mut self, parent: Parent) -> Option<(LoadId, LoadTarget)> {
        let target = self.target(parent)?;
        let lost = self.lost.clone();
        let branch = self.branch_mut(parent);
        branch.interest += 1;
        if !matches!(
            branch.state,
            LoadState::NotLoaded | LoadState::Failed(_) | LoadState::Stale
        ) {
            return None;
        }
        if let Some(message) = lost {
            branch.state = LoadState::Failed(message);
            return None;
        }
        Some((self.start_load(parent), target))
    }

    /// 실패한 자리를 다시 불러온다. 원하는 쪽은 늘리지 않는다(실패 행을 눌러 다시 시도할 때 쓴다). 실패한
    /// 상태가 아니면 `None`이다. 끊긴 뒤면 조회 없이 끊긴 원인으로 실패한다.
    pub fn retry(&mut self, parent: Parent) -> Option<(LoadId, LoadTarget)> {
        let target = self.target(parent)?;
        if !matches!(self.state(parent), LoadState::Failed(_)) {
            return None;
        }
        if let Some(message) = self.lost.clone() {
            self.branch_mut(parent).state = LoadState::Failed(message);
            return None;
        }
        Some((self.start_load(parent), target))
    }

    /// 그 자리를 원하는 쪽을 하나 뺀다. 아무도 원하지 않게 됐고 처음 불러오는 중이면 불러오기 전으로
    /// 되돌리고 거둘 번호를 돌려준다. 새로고침은 거두지 않는다(자식이 이미 있다).
    pub fn withdraw(&mut self, parent: Parent) -> Option<LoadId> {
        let branch = self.branch_mut(parent);
        branch.interest = branch.interest.saturating_sub(1);
        let LoadState::Loading(id) = branch.state else {
            return None;
        };
        if branch.interest > 0 {
            return None;
        }
        branch.state = LoadState::NotLoaded;
        self.loads.remove(&id);
        Some(id)
    }

    /// 그 자리와, 그 아래에서 `expanded`이고 불러온 자리를 모두 다시 불러온다. 불러온 자식은 응답이 올
    /// 때까지 그대로 둔다. 접어 둔 채 불러온 자리(그 아래 포함)는 낡은 것(`Stale`)으로 두어, 다음에 펼칠 때
    /// 다시 불러온다. 끊긴 뒤면 아무것도 하지 않는다.
    pub fn refresh(
        &mut self,
        parent: Parent,
        expanded: impl Fn(Parent) -> bool,
    ) -> Vec<(LoadId, LoadTarget)> {
        if self.lost.is_some() {
            return Vec::new();
        }
        let mut order = Vec::new();
        let mut stale = Vec::new();
        self.collect_refresh(parent, &expanded, &mut order, &mut stale);
        for parent in stale {
            self.branch_mut(parent).state = LoadState::Stale;
        }
        order
            .into_iter()
            .filter_map(|parent| {
                let target = self.target(parent)?;
                Some((self.start_load(parent), target))
            })
            .collect()
    }

    /// 트리 작업이 보낸 결과를 넣는다. 지금 기다리는 번호가 아니면 버린다.
    pub fn apply(&mut self, event: CatalogEvent) {
        if self.search_path_load == Some(event.id) {
            self.search_path_load = None;
            match event.result {
                Ok(Loaded::SearchPath(path)) => {
                    self.search_path = path.into_iter().map(|schema| schema.name).collect();
                }
                Err(QueryError::ConnectionLost(cause)) => self.lose(cause.to_string()),
                // 읽지 못하면 전에 읽은 값을 그대로 둔다. 다른 종류의 결과는 이 조회에 오지 않는다.
                Ok(_) | Err(_) => {}
            }
            return;
        }
        let Some(parent) = self.loads.remove(&event.id) else {
            return;
        };
        let waiting = match self.branch(parent).state {
            LoadState::Loading(id) | LoadState::Refreshing(id) => id == event.id,
            LoadState::NotLoaded | LoadState::Loaded | LoadState::Stale | LoadState::Failed(_) => {
                false
            }
        };
        if !waiting {
            return;
        }
        match event.result {
            Ok(loaded) => {
                self.merge(parent, loaded);
                self.branch_mut(parent).state = LoadState::Loaded;
            }
            Err(err) => {
                if let QueryError::ConnectionLost(cause) = &err {
                    // 트리 상태 행은 "트리 연결이 끊겼다: {원인}"이라, "연결이 끊겼습니다"를 겹쳐 쓰지 않게
                    // 드라이버가 준 원인 글자를 둔다. 드라이버 에러에는 비밀번호가 들어가지 않는다.
                    self.lose(cause.to_string());
                }
                self.branch_mut(parent).state = LoadState::Failed(query_error_text(&err));
            }
        }
    }

    /// 트리 연결이 끊겼다. 불러온 노드는 남는다. 그 뒤의 불러오기는 이 원인으로 바로 실패한다.
    pub fn lose(&mut self, message: String) {
        self.lost.get_or_insert(message);
    }

    pub fn lost(&self) -> Option<&str> {
        self.lost.as_deref()
    }

    fn start_load(&mut self, parent: Parent) -> LoadId {
        let id = LoadId(self.next_load);
        self.next_load += 1;
        let branch = self.branch_mut(parent);
        // 불러온 자식이 있으면(새로고침이 실패한 자리 포함) 자식을 보인 채 다시 불러온다.
        let refreshing = match branch.state {
            LoadState::Loaded | LoadState::Refreshing(_) | LoadState::Stale => true,
            LoadState::Failed(_) => !branch.children.is_empty(),
            LoadState::NotLoaded | LoadState::Loading(_) => false,
        };
        let previous = std::mem::replace(
            &mut branch.state,
            if refreshing {
                LoadState::Refreshing(id)
            } else {
                LoadState::Loading(id)
            },
        );
        if let LoadState::Loading(old) | LoadState::Refreshing(old) = previous {
            self.loads.remove(&old);
        }
        self.loads.insert(id, parent);
        id
    }

    /// 다시 불러올 자리(`order`)와 낡은 것으로 둘 자리(`stale`)를 모은다.
    fn collect_refresh(
        &self,
        parent: Parent,
        expanded: &impl Fn(Parent) -> bool,
        order: &mut Vec<Parent>,
        stale: &mut Vec<Parent>,
    ) {
        order.push(parent);
        for &child in self.children(parent) {
            let child = Parent::Node(child);
            match self.state(child) {
                LoadState::Loaded | LoadState::Stale if expanded(child) => {
                    self.collect_refresh(child, expanded, order, stale);
                }
                LoadState::Loaded => self.collect_stale(child, stale),
                _ => {}
            }
        }
    }

    /// 접어 둔 채 불러온 자리와 그 아래의 불러온 자리를 모은다.
    fn collect_stale(&self, parent: Parent, stale: &mut Vec<Parent>) {
        stale.push(parent);
        for &child in self.children(parent) {
            let child = Parent::Node(child);
            if matches!(self.state(child), LoadState::Loaded) {
                self.collect_stale(child, stale);
            }
        }
    }

    /// 받은 자식을 이름으로 맞춘다. 남은 이름은 같은 노드(그 아래 포함)를 그대로 두고 종류만 새 값으로 바꾼다.
    /// 사라진 이름은 자식에서 뺀다. 새 이름은 불러오기 전 노드로 더한다. 순서는 받은 순서다.
    fn merge(&mut self, parent: Parent, loaded: Loaded) {
        let items: Vec<Node> = match loaded {
            Loaded::Schemas(schemas) => schemas
                .into_iter()
                .map(|schema| Node {
                    name: schema.name,
                    kind: NodeKind::Schema,
                })
                .collect(),
            Loaded::Relations(relations) => relations
                .into_iter()
                .map(|relation| Node {
                    name: relation.name,
                    kind: NodeKind::Relation(relation.kind),
                })
                .collect(),
            Loaded::Columns(columns) => columns
                .into_iter()
                .map(|column| Node {
                    name: column.name,
                    kind: NodeKind::Column {
                        type_name: column.type_name,
                        nullability: column.nullability,
                        key: column.key,
                    },
                })
                .collect(),
            // 노드 자리의 조회는 `search_path`를 돌려주지 않는다. 그런 응답이 오면 자식을 건드리지 않는다.
            Loaded::SearchPath(_) => return,
        };
        let old = std::mem::take(&mut self.branch_mut(parent).children);
        let matched: Vec<Option<NodeId>> = {
            let by_name: HashMap<&str, NodeId> = old
                .iter()
                .map(|id| (&*self.slot(*id).node.name, *id))
                .collect();
            items
                .iter()
                .map(|item| by_name.get(&*item.name).copied())
                .collect()
        };
        let kept: HashSet<NodeId> = matched.iter().flatten().copied().collect();
        let children = items
            .into_iter()
            .zip(matched)
            .map(|(item, found)| match found {
                Some(id) => {
                    self.slot_mut(id).node.kind = item.kind;
                    id
                }
                None => self.push_slot(item, parent),
            })
            .collect();
        for id in old {
            if !kept.contains(&id) {
                self.remove(id);
            }
        }
        self.branch_mut(parent).children = children;
    }

    fn push_slot(&mut self, node: Node, parent: Parent) -> NodeId {
        let id = NodeId(u32::try_from(self.slots.len()).expect("노드 수는 u32 범위 안이다"));
        self.slots.push(Slot {
            node,
            parent,
            branch: Branch::new(),
        });
        id
    }

    /// 사라진 노드와 그 아래를 비운다. 그 노드를 기다리던 불러오기는 응답이 와도 버려진다.
    fn remove(&mut self, id: NodeId) {
        let branch = &mut self.slot_mut(id).branch;
        let state = std::mem::replace(&mut branch.state, LoadState::NotLoaded);
        let children = std::mem::take(&mut branch.children);
        if let LoadState::Loading(load) | LoadState::Refreshing(load) = state {
            self.loads.remove(&load);
        }
        for child in children {
            self.remove(child);
        }
    }

    fn branch(&self, parent: Parent) -> &Branch {
        match parent {
            Parent::Root => &self.root,
            Parent::Node(id) => &self.slot(id).branch,
        }
    }

    fn branch_mut(&mut self, parent: Parent) -> &mut Branch {
        match parent {
            Parent::Root => &mut self.root,
            Parent::Node(id) => &mut self.slot_mut(id).branch,
        }
    }

    fn slot(&self, id: NodeId) -> &Slot {
        &self.slots[id.0 as usize]
    }

    fn slot_mut(&mut self, id: NodeId) -> &mut Slot {
        &mut self.slots[id.0 as usize]
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        ColumnKey, ColumnMeta, Nullability, QueryError, RelationInfo, RelationKind, SchemaInfo,
        ServerError,
    };

    use super::{CatalogTree, LoadState, NodeId, Parent};
    use crate::catalog_session::{CatalogEvent, LoadId, LoadTarget, Loaded};
    use crate::query_state::query_error_text;

    fn schemas(names: &[&str]) -> Loaded {
        Loaded::Schemas(
            names
                .iter()
                .map(|name| SchemaInfo {
                    name: (*name).into(),
                })
                .collect(),
        )
    }

    fn relations(names: &[&str]) -> Loaded {
        Loaded::Relations(
            names
                .iter()
                .map(|name| RelationInfo {
                    name: (*name).into(),
                    kind: RelationKind::Table,
                })
                .collect(),
        )
    }

    fn columns(names: &[&str]) -> Loaded {
        Loaded::Columns(
            names
                .iter()
                .map(|name| ColumnMeta {
                    name: (*name).into(),
                    type_name: "int8".into(),
                    nullability: Nullability::NotNull,
                    key: ColumnKey::Plain,
                })
                .collect(),
        )
    }

    fn ok(id: LoadId, loaded: Loaded) -> CatalogEvent {
        CatalogEvent {
            id,
            result: Ok(loaded),
        }
    }

    fn denied() -> QueryError {
        QueryError::Server(ServerError {
            sqlstate: "42501".into(),
            message: "permission denied for schema app".into(),
            detail: None,
            hint: None,
            position: None,
            native_code: None,
        })
    }

    fn names(tree: &CatalogTree, parent: Parent) -> Vec<String> {
        tree.children(parent)
            .iter()
            .map(|id| tree.node(*id).name.to_string())
            .collect()
    }

    fn child(tree: &CatalogTree, parent: Parent, name: &str) -> NodeId {
        *tree
            .children(parent)
            .iter()
            .find(|id| &*tree.node(**id).name == name)
            .unwrap()
    }

    /// 스키마 `[audit, public]`을 불러 두고, `public` 아래에 `relations_of_public`을 불러 둔 트리.
    fn loaded_public(relations_of_public: &[&str]) -> (CatalogTree, NodeId) {
        let mut tree = CatalogTree::new();
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(ok(id, schemas(&["audit", "public"])));
        let public = child(&tree, Parent::Root, "public");
        let (id, target) = tree.request(Parent::Node(public)).unwrap();
        assert_eq!(
            target,
            LoadTarget::Relations {
                schema: "public".into()
            }
        );
        tree.apply(ok(id, relations(relations_of_public)));
        (tree, public)
    }

    #[test]
    fn request_starts_load_once() {
        let mut tree = CatalogTree::new();

        let (id, target) = tree.request(Parent::Root).unwrap();

        assert_eq!(target, LoadTarget::Schemas);
        assert_eq!(tree.request(Parent::Root), None);
        assert_eq!(*tree.state(Parent::Root), LoadState::Loading(id));
    }

    #[test]
    fn apply_fills_children_in_order() {
        let mut tree = CatalogTree::new();
        let (id, _) = tree.request(Parent::Root).unwrap();

        tree.apply(ok(id, schemas(&["audit", "public"])));

        assert_eq!(names(&tree, Parent::Root), ["audit", "public"]);
        assert_eq!(*tree.state(Parent::Root), LoadState::Loaded);
        assert_eq!(
            tree.find_schema("public"),
            Some(child(&tree, Parent::Root, "public"))
        );
    }

    #[test]
    fn withdraw_last_interest_reverts_loading() {
        let mut tree = CatalogTree::new();
        let (id, _) = tree.request(Parent::Root).unwrap();

        assert_eq!(tree.withdraw(Parent::Root), Some(id));
        assert_eq!(*tree.state(Parent::Root), LoadState::NotLoaded);

        tree.apply(ok(id, schemas(&["audit"])));
        assert_eq!(tree.children(Parent::Root), []);
    }

    #[test]
    fn withdraw_keeps_load_while_other_interest() {
        let mut tree = CatalogTree::new();
        let (id, _) = tree.request(Parent::Root).unwrap();
        assert_eq!(tree.request(Parent::Root), None);

        assert_eq!(tree.withdraw(Parent::Root), None);
        assert_eq!(*tree.state(Parent::Root), LoadState::Loading(id));
    }

    #[test]
    fn failed_load_can_be_retried() {
        let mut tree = CatalogTree::new();
        let (first, _) = tree.request(Parent::Root).unwrap();

        tree.apply(CatalogEvent {
            id: first,
            result: Err(denied()),
        });

        assert_eq!(
            *tree.state(Parent::Root),
            LoadState::Failed(query_error_text(&denied()))
        );
        let (second, target) = tree.request(Parent::Root).unwrap();
        assert_ne!(second, first);
        assert_eq!(target, LoadTarget::Schemas);
    }

    #[test]
    fn retry_reloads_failed_without_more_interest() {
        let mut tree = CatalogTree::new();
        let (first, _) = tree.request(Parent::Root).unwrap();
        tree.apply(CatalogEvent {
            id: first,
            result: Err(denied()),
        });

        let (second, target) = tree.retry(Parent::Root).unwrap();

        assert_ne!(second, first);
        assert_eq!(target, LoadTarget::Schemas);
        assert_eq!(
            tree.retry(Parent::Root),
            None,
            "불러오는 중이면 다시 하지 않는다"
        );
        // 관심은 처음 요청 하나뿐이라 한 번 거두면 불러오기를 거둔다.
        assert_eq!(tree.withdraw(Parent::Root), Some(second));
    }

    #[test]
    fn parent_follows_the_tree() {
        let (tree, public) = loaded_public(&["users"]);
        let users = child(&tree, Parent::Node(public), "users");

        assert_eq!(tree.parent(users), Parent::Node(public));
        assert_eq!(tree.parent(public), Parent::Root);
    }

    #[test]
    fn refresh_keeps_surviving_children() {
        let (mut tree, public) = loaded_public(&["orders", "users"]);
        let users = child(&tree, Parent::Node(public), "users");
        let (id, target) = tree.request(Parent::Node(users)).unwrap();
        assert_eq!(
            target,
            LoadTarget::Columns {
                schema: "public".into(),
                relation: "users".into()
            }
        );
        tree.apply(ok(id, columns(&["id", "email"])));

        let loads = tree.refresh(Parent::Node(public), |p| p == Parent::Node(users));

        let targets: Vec<&LoadTarget> = loads.iter().map(|(_, target)| target).collect();
        assert_eq!(
            targets,
            [
                &LoadTarget::Relations {
                    schema: "public".into()
                },
                &LoadTarget::Columns {
                    schema: "public".into(),
                    relation: "users".into()
                },
            ]
        );
        tree.apply(ok(loads[0].0, relations(&["users", "zeta"])));
        assert_eq!(child(&tree, Parent::Node(public), "users"), users);
        assert_eq!(names(&tree, Parent::Node(public)), ["users", "zeta"]);
        assert_eq!(names(&tree, Parent::Node(users)), ["id", "email"]);
        let zeta = child(&tree, Parent::Node(public), "zeta");
        assert_eq!(*tree.state(Parent::Node(zeta)), LoadState::NotLoaded);
    }

    /// 새로고침이 실패해도 불러온 자식은 남는다. 다시 시도하는 동안에도 자식을 보인다(`Refreshing`).
    #[test]
    fn retry_after_failed_refresh_keeps_children() {
        let (mut tree, public) = loaded_public(&["orders", "users"]);
        let loads = tree.refresh(Parent::Node(public), |_| false);
        tree.apply(CatalogEvent {
            id: loads[0].0,
            result: Err(denied()),
        });
        assert_eq!(
            *tree.state(Parent::Node(public)),
            LoadState::Failed(query_error_text(&denied()))
        );
        assert_eq!(names(&tree, Parent::Node(public)), ["orders", "users"]);

        let (id, _) = tree.retry(Parent::Node(public)).unwrap();

        assert_eq!(*tree.state(Parent::Node(public)), LoadState::Refreshing(id));
    }

    /// 새로고침은 접어 둔 채 불러온 자리(그 아래 포함)를 낡은 것으로 표시한다. 다시 펼치면 자식을 보인 채
    /// 다시 불러온다.
    #[test]
    fn refresh_marks_collapsed_loaded_branches_stale() {
        let (mut tree, public) = loaded_public(&["orders", "users"]);
        let users = child(&tree, Parent::Node(public), "users");
        let (id, _) = tree.request(Parent::Node(users)).unwrap();
        tree.apply(ok(id, columns(&["id", "email"])));

        let loads = tree.refresh(Parent::Root, |_| false);

        assert_eq!(loads.len(), 1, "펼친 자리(루트)만 바로 다시 불러온다");
        assert_eq!(*tree.state(Parent::Node(public)), LoadState::Stale);
        assert_eq!(*tree.state(Parent::Node(users)), LoadState::Stale);
        let (id, target) = tree.request(Parent::Node(users)).unwrap();
        assert_eq!(
            target,
            LoadTarget::Columns {
                schema: "public".into(),
                relation: "users".into()
            }
        );
        assert_eq!(*tree.state(Parent::Node(users)), LoadState::Refreshing(id));
        assert_eq!(names(&tree, Parent::Node(users)), ["id", "email"]);
    }

    #[test]
    fn late_result_for_removed_node_is_ignored() {
        let (mut tree, public) = loaded_public(&["orders", "users"]);
        let orders = child(&tree, Parent::Node(public), "orders");
        let (late, _) = tree.request(Parent::Node(orders)).unwrap();
        let loads = tree.refresh(Parent::Node(public), |_| false);
        tree.apply(ok(loads[0].0, relations(&["users"])));

        tree.apply(ok(late, columns(&["id"])));

        assert_eq!(names(&tree, Parent::Node(public)), ["users"]);
    }

    #[test]
    fn lost_connection_fails_new_requests() {
        let (mut tree, public) = loaded_public(&["orders", "users"]);
        let audit = child(&tree, Parent::Root, "audit");
        let (id, _) = tree.request(Parent::Node(audit)).unwrap();
        let lost = QueryError::ConnectionLost("server closed the connection".into());
        let failed = query_error_text(&lost);

        tree.apply(CatalogEvent {
            id,
            result: Err(lost),
        });

        // 끊긴 원인은 드라이버가 준 글자다. 트리 상태 행이 "트리 연결이 끊겼다: …"로 보인다.
        assert_eq!(tree.lost(), Some("server closed the connection"));
        assert_eq!(*tree.state(Parent::Node(audit)), LoadState::Failed(failed));
        assert_eq!(names(&tree, Parent::Node(public)), ["orders", "users"]);
        let users = child(&tree, Parent::Node(public), "users");
        assert_eq!(tree.request(Parent::Node(users)), None);
        assert_eq!(
            *tree.state(Parent::Node(users)),
            LoadState::Failed("server closed the connection".to_owned())
        );
    }

    fn search_path(names: &[&str]) -> Loaded {
        Loaded::SearchPath(
            names
                .iter()
                .map(|name| SchemaInfo {
                    name: (*name).into(),
                })
                .collect(),
        )
    }

    fn path_of(tree: &CatalogTree) -> Vec<String> {
        tree.search_path().iter().map(ToString::to_string).collect()
    }

    #[test]
    fn search_path_is_applied() {
        let mut tree = CatalogTree::new();
        assert_eq!(tree.search_path(), []);
        let (id, target) = tree.request_search_path().unwrap();
        assert_eq!(target, LoadTarget::SearchPath);
        assert_eq!(
            tree.request_search_path(),
            None,
            "읽는 중에는 다시 요청하지 않는다"
        );

        tree.apply(ok(id, search_path(&["app", "public"])));

        assert_eq!(path_of(&tree), ["app", "public"]);
    }

    #[test]
    fn failed_search_path_keeps_previous() {
        let mut tree = CatalogTree::new();
        let (first, _) = tree.request_search_path().unwrap();
        tree.apply(ok(first, search_path(&["public"])));
        let (second, _) = tree.request_search_path().unwrap();

        tree.apply(CatalogEvent {
            id: second,
            result: Err(denied()),
        });

        assert_eq!(path_of(&tree), ["public"]);
        assert!(
            tree.request_search_path().is_some(),
            "실패한 뒤에는 다시 읽을 수 있다"
        );
    }

    #[test]
    fn late_search_path_is_ignored() {
        let mut tree = CatalogTree::new();
        let (first, _) = tree.request_search_path().unwrap();
        tree.apply(ok(first, search_path(&["public"])));
        let (second, _) = tree.request_search_path().unwrap();
        tree.apply(ok(second, search_path(&["app"])));

        tree.apply(ok(first, search_path(&["late"])));

        assert_eq!(path_of(&tree), ["app"]);
    }
}
