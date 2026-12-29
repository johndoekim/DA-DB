//! 스키마 트리가 불러온 이름을 드는 저장소. I/O가 없는 순수 로직이다.
//!
//! 연결마다 하나 둔다. 스키마 → 관계 → 열의 나무이고, 스키마와 관계 아래에는 객체 묶음(폴더: 함수, 인덱스
//! 등)이 있다. 스키마 앞에는 서버의 다른 DB를 담은 폴더가 올 수 있다(#161). 자식을 불러오는 자리(루트, 스키마, 관계, 폴더)마다 불러온 상태와 관심 수를 든다. 트리 화면의 펼침과 선택은 여기에 두지 않는다. 자동완성(#25)이 화면을 거치지 않고
//! 이 저장소를 읽고 불러오기를 요청할 수 있게 하기 위해서다.
//!
//! 불러오기는 요청한 쪽마다 따로 센다([`CatalogTree::request`], [`CatalogTree::withdraw`]). 아무도 원하지
//! 않게 된 조회만 거둔다. 늦게 온 응답(거두거나 새로고침한 조회, 사라진 노드의 조회)은 번호가 맞지 않아
//! 버린다.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dadb_core::{
    ColumnKey, GroupLevel, GroupParent, NameScope, Nullability, ObjectDetail, ObjectGroup,
    ObjectInfo, OtherDatabases, QueryError, RelationKind,
};

use crate::catalog_session::{CatalogEvent, InspectTarget, LoadId, LoadTarget, Loaded};
use crate::query_state::query_error_text;

/// 노드 하나의 번호. 노드가 사라져도 다시 쓰지 않는다. 새로고침 뒤에도 이름이 남은 노드는 같은 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

/// 자식을 불러오는 자리. 루트의 자식은 스키마와, 그 앞의 다른 DB 폴더다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Parent {
    Root,
    Node(NodeId),
}

/// 노드 종류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    /// 서버의 다른 DB를 담은 폴더(#161). 노드 이름은 비어 있다. 루트의 맨 앞에 온다.
    Databases,
    /// 다른 DB 하나. 이 연결로는 안을 볼 수 없어 자식이 없다.
    Database,
    Schema,
    Relation(RelationKind),
    Column {
        type_name: Box<str>,
        nullability: Nullability,
        key: ColumnKey,
    },
    /// 객체 묶음(폴더). 노드 이름은 비어 있다. 스키마 아래에서는 관계 앞에, 관계 아래에서는 열 뒤에 온다.
    Group(ObjectGroup),
    /// 폴더 안의 객체. 내용은 따로 둔다(객체가 아닌 노드도 이 종류의 크기를 차지하므로, 관계 1만 개인 스키마의
    /// 노드를 작게 두려고).
    Object {
        detail: Box<ObjectDetail>,
        naming: Naming,
    },
}

impl NodeKind {
    /// 두 번 누르기와 Enter가 펼치거나 접는 노드인지. 관계는 펼칠 수 있어도 데이터를 연다.
    pub fn toggles_on_activate(&self) -> bool {
        matches!(self, Self::Databases | Self::Schema | Self::Group(_))
    }
}

/// 객체에 이름이 있는지. 이름이 없는 객체(SQLite 제약)는 노드 이름이 빈 글이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Naming {
    Named,
    Unnamed,
}

/// 부모마다의 객체 묶음(폴더)과 그 순서, 묶음마다 이름의 범위(#69). 트리 연결을 맺을 때 드라이버에게 읽는다
/// (`Connection::object_groups`, `Connection::name_scope`). 기본값은 어느 부모에도 묶음이 없고, 이름의 범위는 묶음이
/// 사는 높이다(스키마 묶음은 스키마, 관계 묶음은 관계).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupTable {
    groups: [&'static [ObjectGroup]; 6],
    scopes: [NameScope; 6],
}

/// 묶음 여섯 가지. [`GroupTable`]의 이름 범위 자리 순서다.
const ALL_GROUPS: [ObjectGroup; 6] = [
    ObjectGroup::Functions,
    ObjectGroup::Procedures,
    ObjectGroup::Sequences,
    ObjectGroup::Constraints,
    ObjectGroup::Indexes,
    ObjectGroup::Triggers,
];

impl Default for GroupTable {
    fn default() -> Self {
        Self {
            groups: [&[]; 6],
            scopes: ALL_GROUPS.map(|group| match group.level() {
                GroupLevel::Schema => NameScope::Schema,
                GroupLevel::Relation => NameScope::Relation,
            }),
        }
    }
}

impl GroupTable {
    /// 부모 여섯 가지(스키마와 관계 종류 다섯)의 묶음을 `groups`로 읽는다. 이름의 범위는 기본값이다.
    pub fn read(groups: impl Fn(GroupParent) -> &'static [ObjectGroup]) -> Self {
        Self {
            groups: [
                GroupParent::Schema,
                GroupParent::Relation(RelationKind::Table),
                GroupParent::Relation(RelationKind::PartitionedTable),
                GroupParent::Relation(RelationKind::View),
                GroupParent::Relation(RelationKind::MaterializedView),
                GroupParent::Relation(RelationKind::ForeignTable),
            ]
            .map(groups),
            ..Self::default()
        }
    }

    /// 묶음마다의 이름 범위를 `scope`로 읽어 넣는다.
    #[must_use]
    pub fn with_scopes(self, scope: impl Fn(ObjectGroup) -> NameScope) -> Self {
        Self {
            scopes: ALL_GROUPS.map(scope),
            ..self
        }
    }

    /// 그 묶음의 이름이 스키마 안의 이름인지 관계 안의 이름인지.
    pub fn name_scope(&self, group: ObjectGroup) -> NameScope {
        let at = match group {
            ObjectGroup::Functions => 0,
            ObjectGroup::Procedures => 1,
            ObjectGroup::Sequences => 2,
            ObjectGroup::Constraints => 3,
            ObjectGroup::Indexes => 4,
            ObjectGroup::Triggers => 5,
        };
        self.scopes[at]
    }

    pub fn groups(&self, parent: GroupParent) -> &'static [ObjectGroup] {
        let at = match parent {
            GroupParent::Schema => 0,
            GroupParent::Relation(RelationKind::Table) => 1,
            GroupParent::Relation(RelationKind::PartitionedTable) => 2,
            GroupParent::Relation(RelationKind::View) => 3,
            GroupParent::Relation(RelationKind::MaterializedView) => 4,
            GroupParent::Relation(RelationKind::ForeignTable) => 5,
        };
        self.groups[at]
    }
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
    /// 트리 연결이 끊겼으면 그 까닭.
    lost: Option<Lost>,
    /// 부모마다의 객체 묶음. 트리 연결을 맺기 전에는 비어 있다.
    groups: GroupTable,
    /// 다른 DB 폴더를 둘지. 트리 연결을 맺기 전에는 두지 않는다.
    other_databases: OtherDatabases,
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
            groups: GroupTable::default(),
            other_databases: OtherDatabases::None,
            search_path: Vec::new(),
            search_path_load: None,
        }
    }

    /// 부모마다의 객체 묶음 표.
    pub fn groups(&self) -> GroupTable {
        self.groups
    }

    /// 객체 묶음 표를 넣는다. 트리 연결을 맺으면, 관계 목록을 불러오기 전에 넣는다.
    pub fn set_groups(&mut self, groups: GroupTable) {
        self.groups = groups;
    }

    /// 다른 DB 폴더를 둘지 넣는다(#161). 트리 연결을 맺으면, 스키마 목록을 불러오기 전에 넣는다.
    pub fn set_other_databases(&mut self, databases: OtherDatabases) {
        self.other_databases = databases;
    }

    /// 그 묶음의 이름 범위(묶음 표에서 읽은 것).
    pub fn name_scope(&self, group: ObjectGroup) -> NameScope {
        self.groups.name_scope(group)
    }

    /// 트리 자리에 붙지 않는 요청(객체 패널, #69)의 번호. 트리의 요청과 같은 차례로 늘기만 한다(트리 작업이
    /// 기대는 불변식).
    pub fn issue_load(&mut self) -> LoadId {
        let id = LoadId(self.next_load);
        self.next_load += 1;
        id
    }

    /// 트리 자리에 붙지 않는 요청이 실패했다. 연결이 끊긴 에러면 트리 연결이 끊긴 것으로 둔다([`Self::apply`]의
    /// 실패와 같다).
    pub fn note_failure(&mut self, err: &QueryError) {
        self.lose(err);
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

    /// 그 자리의 자식을 불러올 조회. 열, 객체, 다른 DB는 자식이 없어 `None`이다.
    pub fn target(&self, parent: Parent) -> Option<LoadTarget> {
        let Parent::Node(id) = parent else {
            return Some(LoadTarget::Schemas);
        };
        let slot = self.slot(id);
        match &slot.node.kind {
            NodeKind::Databases => Some(LoadTarget::Databases),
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
            NodeKind::Group(group) => {
                let Parent::Node(owner) = slot.parent else {
                    return None;
                };
                let owner = self.slot(owner);
                match owner.node.kind {
                    NodeKind::Schema => Some(LoadTarget::Objects {
                        schema: Arc::from(&*owner.node.name),
                        relation: None,
                        group: *group,
                    }),
                    NodeKind::Relation(_) => {
                        let Parent::Node(schema) = owner.parent else {
                            return None;
                        };
                        Some(LoadTarget::Objects {
                            schema: Arc::from(&*self.node(schema).name),
                            relation: Some(Arc::from(&*owner.node.name)),
                            group: *group,
                        })
                    }
                    NodeKind::Databases
                    | NodeKind::Database
                    | NodeKind::Column { .. }
                    | NodeKind::Group(_)
                    | NodeKind::Object { .. } => None,
                }
            }
            NodeKind::Database | NodeKind::Column { .. } | NodeKind::Object { .. } => None,
        }
    }

    /// 노드를 객체 패널(#69)에 열 대상과, 관계면 그 관계 종류의 묶음(패널의 탭). 관계와 객체가 아니면 `None`이다.
    /// 이름이 없는 객체(SQLite 제약)는 이름이 빈 글인 대상이다.
    pub fn inspect_target(&self, id: NodeId) -> Option<(InspectTarget, &'static [ObjectGroup])> {
        let slot = self.slot(id);
        match &slot.node.kind {
            NodeKind::Relation(kind) => {
                let Parent::Node(schema) = slot.parent else {
                    return None;
                };
                let target = InspectTarget::Relation {
                    schema: Arc::from(&*self.node(schema).name),
                    name: Arc::from(&*slot.node.name),
                    kind: *kind,
                };
                Some((target, self.groups.groups(GroupParent::Relation(*kind))))
            }
            NodeKind::Object { detail, .. } => {
                let Some(LoadTarget::Objects {
                    schema,
                    relation,
                    group,
                }) = self.target(slot.parent)
                else {
                    return None;
                };
                let arguments = match &**detail {
                    ObjectDetail::Routine { arguments, .. } => Some(Arc::from(&**arguments)),
                    _ => None,
                };
                let target = InspectTarget::Object {
                    schema,
                    relation,
                    group,
                    name: Arc::from(&*slot.node.name),
                    arguments,
                };
                Some((target, &[]))
            }
            NodeKind::Databases
            | NodeKind::Database
            | NodeKind::Schema
            | NodeKind::Column { .. }
            | NodeKind::Group(_) => None,
        }
    }

    /// 관계 아래의 노드(열, 묶음 폴더, 객체)가 딸린 관계의 종류. 관계 아래가 아니면 `None`이다.
    pub fn relation_kind_above(&self, id: NodeId) -> Option<RelationKind> {
        let mut parent = self.parent(id);
        while let Parent::Node(above) = parent {
            if let NodeKind::Relation(kind) = self.node(above).kind {
                return Some(kind);
            }
            parent = self.parent(above);
        }
        None
    }

    /// 스키마 노드. 받은 순서다. 루트의 자식에는 다른 DB 폴더도 있어 스키마만 볼 때 이것을 쓴다.
    pub fn schemas(&self) -> impl Iterator<Item = NodeId> {
        self.root
            .children
            .iter()
            .copied()
            .filter(|id| self.node(*id).kind == NodeKind::Schema)
    }

    pub fn find_schema(&self, name: &str) -> Option<NodeId> {
        self.schemas().find(|id| &*self.node(*id).name == name)
    }

    /// 그 자리를 원하는 쪽을 하나 더한다. 아직 불러오지 않았거나, 실패했거나, 낡았으면 불러오기를 시작하고 그
    /// 조회를 돌려준다. 트리 연결이 끊긴 뒤면 조회 없이 끊긴 원인으로 실패한다.
    pub fn request(&mut self, parent: Parent) -> Option<(LoadId, LoadTarget)> {
        let target = self.target(parent)?;
        let lost = self.lost.as_ref().map(|lost| lost.failed.clone());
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
        if let Some(lost) = &self.lost {
            self.branch_mut(parent).state = LoadState::Failed(lost.failed.clone());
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
                // 읽지 못하면 전에 읽은 값을 그대로 둔다. 다른 종류의 결과는 이 조회에 오지 않는다.
                Err(err) => self.lose(&err),
                Ok(_) => {}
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
                self.lose(&err);
                self.branch_mut(parent).state = LoadState::Failed(query_error_text(&err));
            }
        }
    }

    /// 연결이 끊긴 에러면 트리 연결이 끊긴 것으로 둔다. 불러온 노드는 남는다. 그 뒤의 불러오기는 끊긴 그
    /// 조회의 실패 문구로 바로 실패한다(다시 시도해도 문구가 바뀌지 않게).
    fn lose(&mut self, err: &QueryError) {
        let QueryError::ConnectionLost(cause) = err else {
            return;
        };
        self.lost.get_or_insert_with(|| Lost {
            cause: cause.to_string(),
            failed: query_error_text(err),
        });
    }

    /// 트리 연결이 끊겼으면 드라이버가 준 원인 글자.
    pub fn lost(&self) -> Option<&str> {
        self.lost.as_ref().map(|lost| &*lost.cause)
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

    /// 받은 자식을 옛 자식과 맞춘다([`match_key`]). 맞은 것은 같은 노드(그 아래 포함)를 그대로 두고 종류만 새
    /// 값으로 바꾼다. 맞지 않은 옛 자식은 뺀다. 새것은 불러오기 전 노드로 더한다. 순서는 받은 순서다.
    ///
    /// 관계 목록 앞에는 스키마의 폴더를, 열 뒤에는 그 관계 종류의 폴더를 둔다(묶음 표). 스키마 목록 앞에는 다른 DB
    /// 폴더를 둔다(#161).
    fn merge(&mut self, parent: Parent, loaded: Loaded) {
        let items: Vec<Node> = match loaded {
            Loaded::Schemas(schemas) => database_folder(self.other_databases)
                .into_iter()
                .chain(schemas.into_iter().map(|schema| Node {
                    name: schema.name,
                    kind: NodeKind::Schema,
                }))
                .collect(),
            Loaded::Databases(databases) => databases
                .into_iter()
                .map(|database| Node {
                    name: database.name,
                    kind: NodeKind::Database,
                })
                .collect(),
            Loaded::Relations(relations) => group_nodes(self.groups.groups(GroupParent::Schema))
                .chain(relations.into_iter().map(|relation| Node {
                    name: relation.name,
                    kind: NodeKind::Relation(relation.kind),
                }))
                .collect(),
            Loaded::Columns(columns) => {
                let groups = match parent {
                    Parent::Node(id) => match self.node(id).kind {
                        NodeKind::Relation(kind) => self.groups.groups(GroupParent::Relation(kind)),
                        _ => &[],
                    },
                    Parent::Root => &[],
                };
                columns
                    .into_iter()
                    .map(|column| Node {
                        name: column.name,
                        kind: NodeKind::Column {
                            type_name: column.type_name,
                            nullability: column.nullability,
                            key: column.key,
                        },
                    })
                    .chain(group_nodes(groups))
                    .collect()
            }
            Loaded::Objects(objects) => objects.into_iter().map(object_node).collect(),
            // 노드 자리의 조회는 `search_path`, 객체 패널, 셀 편집의 결과를 돌려주지 않는다. 그런 응답이 오면 자식을
            // 건드리지 않는다.
            Loaded::SearchPath(_)
            | Loaded::Ddl(_)
            | Loaded::Details(_)
            | Loaded::EditTarget(_)
            | Loaded::Links(_)
            | Loaded::Names(_)
            | Loaded::Value(_)
            | Loaded::RowCount(_)
            | Loaded::ImportTarget(_)
            | Loaded::TableDesign(_)
            | Loaded::SchemaMap(_)
            | Loaded::SchemaOutline(_)
            | Loaded::Activity(_)
            | Loaded::ServerStatus(_)
            | Loaded::Stopped(_)
            | Loaded::ReadColumns(_) => {
                return;
            }
        };
        let old = std::mem::take(&mut self.branch_mut(parent).children);
        let matched: Vec<Option<NodeId>> = {
            // 열쇠가 같은 것이 여럿이면(내용까지 같은 이름 없는 객체) 나온 차례끼리 맞춘다.
            let mut seen: HashMap<MatchKey<'_>, usize> = HashMap::new();
            let by_key: HashMap<(MatchKey<'_>, usize), NodeId> = old
                .iter()
                .map(|id| {
                    let key = match_key(&self.slot(*id).node);
                    ((key, nth(&mut seen, key)), *id)
                })
                .collect();
            seen.clear();
            items
                .iter()
                .map(|item| {
                    let key = match_key(item);
                    by_key.get(&(key, nth(&mut seen, key))).copied()
                })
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

    /// 사라진 노드와 그 아래를 비운다. 그 노드를 기다리던 불러오기는 응답이 와도 버려진다. 번호를 다시 쓰지
    /// 않으므로 칸은 남기되 이름은 놓는다(새로고침마다 사라진 관계 이름이 쌓이지 않게).
    fn remove(&mut self, id: NodeId) {
        let slot = self.slot_mut(id);
        slot.node.name = Box::default();
        let branch = &mut slot.branch;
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

/// 트리 연결이 끊긴 까닭.
#[derive(Debug)]
struct Lost {
    /// 드라이버가 준 원인 글자. 트리 상태 행이 "트리 연결이 끊겼다: {원인}"이라, "연결이 끊겼습니다"를 겹쳐 쓰지
    /// 않게 이 글자를 보인다. 드라이버 에러에는 비밀번호가 들어가지 않는다.
    cause: String,
    /// 끊긴 뒤 불러오는 자리의 실패 문구. 끊긴 그 조회의 실패 행과 같은 글이다.
    failed: String,
}

/// 새로고침 앞뒤의 자식을 맞추는 열쇠. 한 부모의 자식끼리만 비교한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum MatchKey<'a> {
    /// 스키마·관계·열·다른 DB: 이름
    Name(&'a str),
    /// 다른 DB 폴더. 스키마와 형제라, 이름이 빈 스키마와 섞이지 않게 따로 둔다.
    Databases,
    /// 폴더: 묶음
    Group(ObjectGroup),
    /// 이름 있는 객체: 이름과, 함수면 인자(같은 이름으로 겹쳐 정의한 함수를 가른다)
    Object(&'a str, Option<&'a str>),
    /// 이름 없는 객체: 내용
    Unnamed(&'a ObjectDetail),
}

fn match_key(node: &Node) -> MatchKey<'_> {
    match &node.kind {
        NodeKind::Database | NodeKind::Schema | NodeKind::Relation(_) | NodeKind::Column { .. } => {
            MatchKey::Name(&node.name)
        }
        NodeKind::Databases => MatchKey::Databases,
        NodeKind::Group(group) => MatchKey::Group(*group),
        NodeKind::Object {
            detail,
            naming: Naming::Named,
        } => {
            let arguments = match &**detail {
                ObjectDetail::Routine { arguments, .. } => Some(&**arguments),
                ObjectDetail::Sequence
                | ObjectDetail::Index { .. }
                | ObjectDetail::Constraint { .. }
                | ObjectDetail::Trigger { .. } => None,
            };
            MatchKey::Object(&node.name, arguments)
        }
        NodeKind::Object {
            detail,
            naming: Naming::Unnamed,
        } => MatchKey::Unnamed(detail),
    }
}

/// `key`가 몇 번째로 나왔는지(0부터).
fn nth<'a>(seen: &mut HashMap<MatchKey<'a>, usize>, key: MatchKey<'a>) -> usize {
    let count = seen.entry(key).or_default();
    *count += 1;
    *count - 1
}

/// 스키마 앞에 두는 다른 DB 폴더(#161).
fn database_folder(databases: OtherDatabases) -> Option<Node> {
    match databases {
        OtherDatabases::None => None,
        OtherDatabases::Listed => Some(Node {
            name: Box::default(),
            kind: NodeKind::Databases,
        }),
    }
}

fn group_nodes(groups: &'static [ObjectGroup]) -> impl Iterator<Item = Node> {
    groups.iter().map(|group| Node {
        name: Box::default(),
        kind: NodeKind::Group(*group),
    })
}

fn object_node(object: ObjectInfo) -> Node {
    let (name, naming) = match object.name {
        Some(name) => (name, Naming::Named),
        None => (Box::default(), Naming::Unnamed),
    };
    Node {
        name,
        kind: NodeKind::Object {
            detail: Box::new(object.detail),
            naming,
        },
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        ColumnFill, ColumnKey, ColumnMeta, ConstraintKind, DatabaseInfo, GroupParent, IndexKey,
        NameScope, Nullability, ObjectDetail, ObjectGroup, ObjectInfo, OtherDatabases, QueryError,
        RelationInfo, RelationKind, RoutineKind, SchemaInfo, ServerError,
    };

    use super::{ALL_GROUPS, CatalogTree, GroupTable, LoadState, Naming, NodeId, NodeKind, Parent};
    use crate::catalog_session::{CatalogEvent, InspectTarget, LoadId, LoadTarget, Loaded};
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
                    fill: ColumnFill::Client,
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

    /// 끊긴 뒤의 요청과 다시 시도는 끊긴 그 조회의 실패 행과 같은 문구로 실패한다(24-12).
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
        assert_eq!(
            *tree.state(Parent::Node(audit)),
            LoadState::Failed(failed.clone())
        );
        assert_eq!(names(&tree, Parent::Node(public)), ["orders", "users"]);
        let users = child(&tree, Parent::Node(public), "users");
        assert_eq!(tree.request(Parent::Node(users)), None);
        assert_eq!(
            *tree.state(Parent::Node(users)),
            LoadState::Failed(failed.clone())
        );
        assert_eq!(tree.retry(Parent::Node(audit)), None);
        assert_eq!(*tree.state(Parent::Node(audit)), LoadState::Failed(failed));
    }

    /// 사라진 노드는 칸만 남고 이름과 자식 목록을 놓는다(24-10).
    #[test]
    fn removed_node_releases_its_name() {
        let (mut tree, public) = loaded_public(&["orders", "users"]);
        let users = child(&tree, Parent::Node(public), "users");
        let (id, _) = tree.request(Parent::Node(users)).unwrap();
        tree.apply(ok(id, columns(&["id", "email"])));
        let loads = tree.refresh(Parent::Node(public), |_| false);

        tree.apply(ok(loads[0].0, relations(&["orders"])));

        assert_eq!(&*tree.node(users).name, "");
        assert_eq!(tree.children(Parent::Node(users)), []);
        assert_eq!(*tree.state(Parent::Node(users)), LoadState::NotLoaded);
    }

    // ---- 객체 묶음(폴더)과 객체(Task #68)

    /// 스키마에 함수·시퀀스, 테이블에 제약·인덱스 폴더가 있는 묶음 표. 뷰 등에는 폴더가 없다.
    fn table_groups() -> GroupTable {
        GroupTable::read(|parent| match parent {
            GroupParent::Schema => &[ObjectGroup::Functions, ObjectGroup::Sequences],
            GroupParent::Relation(RelationKind::Table) => {
                &[ObjectGroup::Constraints, ObjectGroup::Indexes]
            }
            GroupParent::Relation(_) => &[],
        })
    }

    fn relations_of(items: &[(&str, RelationKind)]) -> Loaded {
        Loaded::Relations(
            items
                .iter()
                .map(|(name, kind)| RelationInfo {
                    name: (*name).into(),
                    kind: *kind,
                })
                .collect(),
        )
    }

    /// 자식의 모양: 폴더는 `[묶음]`, 이름 있는 것은 이름, 이름 없는 객체는 `?`.
    fn shape(tree: &CatalogTree, parent: Parent) -> Vec<String> {
        tree.children(parent)
            .iter()
            .map(|id| {
                let node = tree.node(*id);
                match &node.kind {
                    NodeKind::Group(group) => format!("[{group:?}]"),
                    NodeKind::Object {
                        naming: Naming::Unnamed,
                        ..
                    } => "?".to_owned(),
                    _ => node.name.to_string(),
                }
            })
            .collect()
    }

    fn function(name: &str, arguments: &str) -> ObjectInfo {
        ObjectInfo {
            name: Some(name.into()),
            detail: ObjectDetail::Routine {
                kind: RoutineKind::Function,
                arguments: arguments.into(),
            },
        }
    }

    fn unnamed(kind: ConstraintKind, columns: &[&str]) -> ObjectInfo {
        ObjectInfo {
            name: None,
            detail: ObjectDetail::Constraint {
                kind,
                columns: columns.iter().map(|column| (*column).into()).collect(),
            },
        }
    }

    /// 묶음 표를 넣고 스키마 `public`에 테이블 `orders`와 뷰 `totals`를 불러 둔 트리.
    fn grouped_public() -> (CatalogTree, NodeId) {
        let mut tree = CatalogTree::new();
        tree.set_groups(table_groups());
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(ok(id, schemas(&["public"])));
        let public = child(&tree, Parent::Root, "public");
        let (id, _) = tree.request(Parent::Node(public)).unwrap();
        tree.apply(ok(
            id,
            relations_of(&[
                ("orders", RelationKind::Table),
                ("totals", RelationKind::View),
            ]),
        ));
        (tree, public)
    }

    /// `parent`를 불러와 `loaded`를 넣는다.
    fn load(tree: &mut CatalogTree, parent: NodeId, loaded: Loaded) {
        let (id, _) = tree.request(Parent::Node(parent)).unwrap();
        tree.apply(ok(id, loaded));
    }

    #[test]
    fn folders_come_before_relations_and_after_columns() {
        let (mut tree, public) = grouped_public();
        let orders = child(&tree, Parent::Node(public), "orders");
        let totals = child(&tree, Parent::Node(public), "totals");

        load(&mut tree, orders, columns(&["id", "total"]));
        load(&mut tree, totals, columns(&["n"]));

        assert_eq!(
            shape(&tree, Parent::Node(public)),
            ["[Functions]", "[Sequences]", "orders", "totals"]
        );
        assert_eq!(
            shape(&tree, Parent::Node(orders)),
            ["id", "total", "[Constraints]", "[Indexes]"]
        );
        assert_eq!(
            shape(&tree, Parent::Node(totals)),
            ["n"],
            "뷰는 폴더가 없습니다"
        );
    }

    #[test]
    fn empty_group_table_means_no_folders() {
        let (mut tree, public) = loaded_public(&["users"]);
        let users = child(&tree, Parent::Node(public), "users");

        load(&mut tree, users, columns(&["id"]));

        assert_eq!(shape(&tree, Parent::Node(public)), ["users"]);
        assert_eq!(shape(&tree, Parent::Node(users)), ["id"]);
    }

    #[test]
    fn folder_loads_objects_of_its_place() {
        let (mut tree, public) = grouped_public();
        let orders = child(&tree, Parent::Node(public), "orders");
        load(&mut tree, orders, columns(&["id"]));
        let functions = tree.children(Parent::Node(public))[0];
        let indexes = tree.children(Parent::Node(orders))[2];

        let (_, schema_target) = tree.request(Parent::Node(functions)).unwrap();
        let (id, relation_target) = tree.request(Parent::Node(indexes)).unwrap();

        assert_eq!(
            schema_target,
            LoadTarget::Objects {
                schema: "public".into(),
                relation: None,
                group: ObjectGroup::Functions,
            }
        );
        assert_eq!(
            relation_target,
            LoadTarget::Objects {
                schema: "public".into(),
                relation: Some("orders".into()),
                group: ObjectGroup::Indexes,
            }
        );
        tree.apply(ok(
            id,
            Loaded::Objects(vec![ObjectInfo {
                name: Some("orders_pkey".into()),
                detail: ObjectDetail::Index {
                    key: IndexKey::Primary,
                    columns: Box::new(["id".into()]),
                },
            }]),
        ));
        assert_eq!(shape(&tree, Parent::Node(indexes)), ["orders_pkey"]);
        let index = tree.children(Parent::Node(indexes))[0];
        assert_eq!(tree.target(Parent::Node(index)), None, "객체는 자식이 없다");
    }

    /// 이름이 같고 인자만 다른 함수는 새로고침 뒤에도 각자 제 노드로 남는다. 자리가 바뀌어도 인자로 맞춘다.
    #[test]
    fn same_name_functions_keep_their_nodes() {
        let (mut tree, public) = grouped_public();
        let functions = tree.children(Parent::Node(public))[0];
        load(
            &mut tree,
            functions,
            Loaded::Objects(vec![function("f", "integer"), function("f", "text")]),
        );
        let (integer, text) = (
            tree.children(Parent::Node(functions))[0],
            tree.children(Parent::Node(functions))[1],
        );

        let loads = tree.refresh(Parent::Node(functions), |_| false);
        tree.apply(ok(
            loads[0].0,
            Loaded::Objects(vec![
                function("f", "bigint"),
                function("f", "integer"),
                function("f", "text"),
            ]),
        ));

        let after = tree.children(Parent::Node(functions));
        assert_eq!(after.len(), 3);
        assert_eq!((after[1], after[2]), (integer, text));
        assert!(![integer, text].contains(&after[0]), "새 함수는 새 노드다");
    }

    /// 이름이 없는 객체는 내용으로 맞춘다. 내용까지 같은 것은 나온 차례로 맞춘다.
    #[test]
    fn unnamed_objects_match_by_what_they_are() {
        let (mut tree, public) = grouped_public();
        let orders = child(&tree, Parent::Node(public), "orders");
        load(&mut tree, orders, columns(&["id"]));
        let constraints = tree.children(Parent::Node(orders))[1];
        load(
            &mut tree,
            constraints,
            Loaded::Objects(vec![
                unnamed(ConstraintKind::PrimaryKey, &["id"]),
                unnamed(ConstraintKind::Unique, &["code"]),
                unnamed(ConstraintKind::Unique, &["code"]),
            ]),
        );
        let before = tree.children(Parent::Node(constraints)).to_vec();

        let loads = tree.refresh(Parent::Node(constraints), |_| false);
        tree.apply(ok(
            loads[0].0,
            Loaded::Objects(vec![
                unnamed(ConstraintKind::Unique, &["code"]),
                unnamed(ConstraintKind::PrimaryKey, &["id"]),
                unnamed(ConstraintKind::Unique, &["email"]),
            ]),
        ));

        let after = tree.children(Parent::Node(constraints));
        assert_eq!(shape(&tree, Parent::Node(constraints)), ["?", "?", "?"]);
        assert_eq!((after[0], after[1]), (before[1], before[0]));
        assert!(!before.contains(&after[2]));
        assert_eq!(&*tree.node(before[2]).name, "", "사라진 고유 제약");
    }

    /// 관계를 새로고침하면 펼쳐 둔 폴더도 다시 불러오고, 접어 둔 폴더는 낡은 것으로 둔다.
    #[test]
    fn refresh_reloads_expanded_folders() {
        let (mut tree, public) = grouped_public();
        let (functions, sequences) = (
            tree.children(Parent::Node(public))[0],
            tree.children(Parent::Node(public))[1],
        );
        load(
            &mut tree,
            functions,
            Loaded::Objects(vec![function("f", "")]),
        );
        load(&mut tree, sequences, Loaded::Objects(Vec::new()));

        let loads = tree.refresh(Parent::Node(public), |parent| {
            parent == Parent::Node(functions)
        });

        let targets: Vec<&LoadTarget> = loads.iter().map(|(_, target)| target).collect();
        assert_eq!(
            targets,
            [
                &LoadTarget::Relations {
                    schema: "public".into()
                },
                &LoadTarget::Objects {
                    schema: "public".into(),
                    relation: None,
                    group: ObjectGroup::Functions,
                },
            ]
        );
        assert_eq!(*tree.state(Parent::Node(sequences)), LoadState::Stale);
        tree.apply(ok(
            loads[0].0,
            relations_of(&[("orders", RelationKind::Table)]),
        ));
        assert_eq!(
            tree.children(Parent::Node(public))[..2],
            [functions, sequences],
            "폴더는 새로고침 뒤에도 같은 노드다"
        );
    }

    /// 새로고침에서 관계 종류가 바뀌면(테이블을 지우고 같은 이름의 뷰를 만든 경우) 노드는 그대로이고, 폴더는 열을
    /// 다시 불러올 때 새 종류를 따른다.
    #[test]
    fn relation_kind_change_follows_new_folders() {
        let (mut tree, public) = grouped_public();
        let orders = child(&tree, Parent::Node(public), "orders");
        load(&mut tree, orders, columns(&["id"]));
        assert_eq!(
            shape(&tree, Parent::Node(orders)),
            ["id", "[Constraints]", "[Indexes]"]
        );

        let loads = tree.refresh(Parent::Node(public), |parent| {
            parent == Parent::Node(orders)
        });
        assert_eq!(loads.len(), 2, "관계 목록과 펼쳐 둔 관계의 열");
        tree.apply(ok(
            loads[0].0,
            relations_of(&[("orders", RelationKind::View)]),
        ));
        tree.apply(ok(loads[1].0, columns(&["id"])));

        assert_eq!(child(&tree, Parent::Node(public), "orders"), orders);
        assert!(matches!(
            tree.node(orders).kind,
            NodeKind::Relation(RelationKind::View)
        ));
        assert_eq!(
            shape(&tree, Parent::Node(orders)),
            ["id"],
            "뷰는 폴더가 없습니다"
        );
    }

    #[test]
    fn group_table_reads_each_parent() {
        static ALL: [ObjectGroup; 6] = [
            ObjectGroup::Functions,
            ObjectGroup::Procedures,
            ObjectGroup::Sequences,
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers,
        ];
        let parents = [
            GroupParent::Schema,
            GroupParent::Relation(RelationKind::Table),
            GroupParent::Relation(RelationKind::PartitionedTable),
            GroupParent::Relation(RelationKind::View),
            GroupParent::Relation(RelationKind::MaterializedView),
            GroupParent::Relation(RelationKind::ForeignTable),
        ];
        // 부모마다 다른 길이의 목록을 주어, 부모마다 제 자리를 읽는지 본다.
        let table = GroupTable::read(|parent| {
            let at = parents.iter().position(|p| *p == parent).unwrap();
            &ALL[..at]
        });

        for (at, parent) in parents.into_iter().enumerate() {
            assert_eq!(table.groups(parent).len(), at, "{parent:?}");
        }
        assert_eq!(GroupTable::default().groups(GroupParent::Schema), []);
    }

    /// 이름 범위(#69)는 읽기 전에는 묶음이 사는 높이고, 읽으면 묶음마다 제 값이다.
    #[test]
    fn group_table_reads_name_scopes() {
        let levels = GroupTable::default();
        for group in ALL_GROUPS {
            let expected = match group {
                ObjectGroup::Functions | ObjectGroup::Procedures | ObjectGroup::Sequences => {
                    NameScope::Schema
                }
                ObjectGroup::Constraints | ObjectGroup::Indexes | ObjectGroup::Triggers => {
                    NameScope::Relation
                }
            };
            assert_eq!(levels.name_scope(group), expected, "{group:?}");
        }
        // 묶음마다 다른 값을 주어, 묶음마다 제 자리를 읽는지 본다(PostgreSQL 인덱스, MySQL 트리거처럼 높이와
        // 다른 범위도 있다).
        let flipped = table_groups().with_scopes(|group| match levels.name_scope(group) {
            NameScope::Schema => NameScope::Relation,
            NameScope::Relation | NameScope::Server => NameScope::Schema,
        });
        for group in ALL_GROUPS {
            assert_ne!(
                flipped.name_scope(group),
                levels.name_scope(group),
                "{group:?}"
            );
        }
        assert_eq!(
            flipped.groups(GroupParent::Schema),
            table_groups().groups(GroupParent::Schema),
            "묶음 표는 그대로다"
        );
    }

    /// 객체 패널의 요청(#69)은 트리의 요청과 같은 차례로 늘기만 하는 번호를 받는다. 트리는 그 결과를 제 것으로
    /// 보지 않는다.
    #[test]
    fn panel_loads_share_increasing_numbers() {
        let (mut tree, public) = loaded_public(&["orders"]);
        let orders = child(&tree, Parent::Node(public), "orders");

        let panel = tree.issue_load();
        let (load, _) = tree.request(Parent::Node(orders)).unwrap();
        let next = tree.issue_load();

        assert!(panel < load && load < next, "{panel:?} {load:?} {next:?}");
        tree.apply(ok(panel, columns(&["id"])));
        assert_eq!(
            *tree.state(Parent::Node(orders)),
            LoadState::Loading(load),
            "패널 번호의 결과는 트리 자리에 붙지 않는다"
        );
    }

    /// 패널 요청이 연결 끊김으로 실패하면 트리도 끊긴 것으로 둔다. 다른 실패는 트리에 남기지 않는다.
    #[test]
    fn panel_failure_marks_lost_connection() {
        let (mut tree, _) = loaded_public(&["orders"]);

        tree.note_failure(&denied());
        assert_eq!(tree.lost(), None);

        tree.note_failure(&QueryError::ConnectionLost("server closed".into()));
        assert_eq!(tree.lost(), Some("server closed"));
        let audit = child(&tree, Parent::Root, "audit");
        assert_eq!(
            tree.request(Parent::Node(audit)),
            None,
            "끊긴 뒤에는 보내지 않는다"
        );
    }

    /// 객체 패널에 열 대상(#69): 관계는 그 종류의 묶음과 함께, 객체는 자리와 함수 인자와 함께다. 스키마, 열,
    /// 폴더는 열지 않는다.
    #[test]
    fn inspect_target_of_relations_and_objects() {
        let (mut tree, public) = grouped_public();
        let (orders, totals) = (
            child(&tree, Parent::Node(public), "orders"),
            child(&tree, Parent::Node(public), "totals"),
        );
        load(&mut tree, orders, columns(&["id"]));
        let functions = tree.children(Parent::Node(public))[0];
        load(
            &mut tree,
            functions,
            Loaded::Objects(vec![function("touch", "integer")]),
        );
        let constraints = tree.children(Parent::Node(orders))[1];
        load(
            &mut tree,
            constraints,
            Loaded::Objects(vec![unnamed(ConstraintKind::Check, &[])]),
        );
        let touch = tree.children(Parent::Node(functions))[0];
        let check = tree.children(Parent::Node(constraints))[0];

        assert_eq!(
            tree.inspect_target(orders),
            Some((
                InspectTarget::Relation {
                    schema: "public".into(),
                    name: "orders".into(),
                    kind: RelationKind::Table,
                },
                &[ObjectGroup::Constraints, ObjectGroup::Indexes][..]
            ))
        );
        assert_eq!(
            tree.inspect_target(totals).map(|(_, groups)| groups),
            Some(&[][..])
        );
        assert_eq!(
            tree.inspect_target(touch),
            Some((
                InspectTarget::Object {
                    schema: "public".into(),
                    relation: None,
                    group: ObjectGroup::Functions,
                    name: "touch".into(),
                    arguments: Some("integer".into()),
                },
                &[][..]
            ))
        );
        assert_eq!(
            tree.inspect_target(check),
            Some((
                InspectTarget::Object {
                    schema: "public".into(),
                    relation: Some("orders".into()),
                    group: ObjectGroup::Constraints,
                    name: "".into(),
                    arguments: None,
                },
                &[][..]
            ))
        );
        let id = tree.children(Parent::Node(orders))[0];
        for node in [public, functions, id] {
            assert_eq!(tree.inspect_target(node), None, "{node:?}");
        }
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

    fn databases(names: &[&str]) -> Loaded {
        Loaded::Databases(
            names
                .iter()
                .map(|name| DatabaseInfo {
                    name: (*name).into(),
                })
                .collect(),
        )
    }

    /// 다른 DB가 있는 서버의 트리와 그 폴더. 스키마 목록까지 불러왔다.
    fn with_databases(names: &[&str]) -> (CatalogTree, NodeId) {
        let mut tree = CatalogTree::new();
        tree.set_other_databases(OtherDatabases::Listed);
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(ok(id, schemas(names)));
        let folder = tree.children(Parent::Root)[0];
        (tree, folder)
    }

    /// 다른 DB 폴더는 스키마 앞에 오고, 원할 때만 목록을 읽는다. 그 안의 DB는 자식이 없다(#161).
    #[test]
    fn other_databases_come_before_schemas() {
        let (mut tree, folder) = with_databases(&["audit", "public"]);

        assert_eq!(tree.node(folder).kind, NodeKind::Databases);
        assert_eq!(tree.children(Parent::Root).len(), 3);
        assert_eq!(*tree.state(Parent::Node(folder)), LoadState::NotLoaded);
        let (id, target) = tree.request(Parent::Node(folder)).unwrap();
        assert_eq!(target, LoadTarget::Databases);
        tree.apply(ok(id, databases(&["sales", "public"])));

        let found = tree.children(Parent::Node(folder)).to_vec();
        let names: Vec<&str> = found.iter().map(|id| &*tree.node(*id).name).collect();
        assert_eq!(names, ["sales", "public"]);
        assert_eq!(tree.node(found[0]).kind, NodeKind::Database);
        assert_eq!(tree.request(Parent::Node(found[0])), None);
        assert_eq!(tree.inspect_target(found[0]), None);
        assert_eq!(tree.inspect_target(folder), None);
    }

    /// 스키마만 볼 때는 폴더도, 스키마와 이름이 같은 DB도 섞이지 않는다.
    #[test]
    fn schemas_leave_out_the_database_folder() {
        let (mut tree, folder) = with_databases(&["public"]);
        let (id, _) = tree.request(Parent::Node(folder)).unwrap();
        tree.apply(ok(id, databases(&["public", "sales"])));

        let public = tree.children(Parent::Root)[1];
        assert_eq!(tree.schemas().collect::<Vec<_>>(), [public]);
        assert_eq!(tree.find_schema("public"), Some(public));
        assert_eq!(tree.find_schema("sales"), None);
        assert_eq!(tree.find_schema(""), None);
    }

    /// 새로고침해도 폴더와 그 안의 DB는 같은 노드다(펼침과 선택이 남는다).
    #[test]
    fn refresh_keeps_the_database_folder() {
        let (mut tree, folder) = with_databases(&["public"]);
        let (id, _) = tree.request(Parent::Node(folder)).unwrap();
        tree.apply(ok(id, databases(&["archive", "sales"])));
        let sales = tree.children(Parent::Node(folder))[1];

        let loads = tree.refresh(Parent::Root, |parent| parent == Parent::Node(folder));
        let targets: Vec<&LoadTarget> = loads.iter().map(|(_, target)| target).collect();
        assert_eq!(targets, [&LoadTarget::Schemas, &LoadTarget::Databases]);
        tree.apply(ok(loads[0].0, schemas(&["audit", "public"])));
        tree.apply(ok(loads[1].0, databases(&["sales"])));

        assert_eq!(tree.children(Parent::Root)[0], folder);
        assert_eq!(tree.children(Parent::Node(folder)), [sales]);
    }
}
