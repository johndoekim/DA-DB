//! 왼쪽 패널 목록의 행. 연결 폴더 행(#73), 저장된 연결 행, 연결된 행 아래의 스키마 트리 행을 한 목록으로
//! 만든다. I/O와 GPUI가 없는 순수 함수다.
//!
//! 행은 번호(`NodeId`, 연결 목록 번호, 트리 번호)만 든다. 이름은 그릴 때 저장소에서 읽는다. 관계가 1만 개인
//! 스키마를 펼쳐도 이름을 복제하지 않는다. 연결을 여러 개 열면(#62) 연결마다 트리가 있다. 트리 행은 몇 번째
//! 트리([`LiveTree`] 목록의 자리)인지를 함께 든다.

use std::collections::HashSet;
use std::ops::Range;

use dadb_core::{
    ColumnKey, ConstraintKind, IndexKey, Nullability, ObjectDetail, ObjectGroup, RelationKind,
    RoutineKind, TriggerEvent, TriggerTiming, tr, tr_format,
};

use crate::catalog_model::CatalogStatus;
use crate::catalog_tree::{CatalogTree, LoadState, Naming, NodeId, NodeKind, Parent};

/// 트리 하나 안에서 펼칠 수 있는 것. 연결된 행(트리 전체)과 스키마·관계·폴더 노드다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TreeKey {
    Live,
    Node(NodeId),
}

impl TreeKey {
    /// 이 자리의 자식이 있는 곳.
    pub fn parent(self) -> Parent {
        match self {
            Self::Live => Parent::Root,
            Self::Node(id) => Parent::Node(id),
        }
    }
}

/// 펼칠 수 있는 자리: 몇 번째 트리의 어디인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    /// [`LiveTree`] 목록의 자리.
    pub live: usize,
    pub key: TreeKey,
}

/// 트리를 다는 연결 행. 저장된 연결이면 목록 번호, 측정 모드 연결(목록에 없음)이면 그 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveRow {
    Saved(usize),
    /// 저장된 연결(목록 번호)의 서버에서 연 다른 DB(#161)
    Database {
        connection: usize,
    },
    Probe(usize),
}

/// 열린 연결 하나(연결 중, 연결됨, 실패 포함)와 그 트리.
#[derive(Clone, Copy)]
pub struct LiveTree<'a> {
    pub row: LiveRow,
    /// 트리 모델과 그 상태. 아직 연결되지 않았으면(연결 중, 실패) `None`이고 행에 펼침이 없다.
    pub tree: Option<(&'a CatalogTree, CatalogStatus<'a>)>,
    pub expanded: &'a HashSet<TreeKey>,
}

impl LiveTree<'_> {
    fn has_tree(&self) -> bool {
        self.tree.is_some()
    }
}

/// 트리 노드를 펼칠 수 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    /// 자식이 있는 자리다(스키마, 관계, 폴더).
    Expandable,
    /// 자식이 없다(열, 객체).
    Leaf,
}

/// 폴더 하나가 펼쳐 있는지(#73).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderFold {
    Open,
    Closed,
}

/// 폴더 하나의 자리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderSlot {
    /// 위 폴더(폴더 번호). 맨 위 폴더는 `None`이다.
    pub parent: Option<usize>,
    pub fold: FolderFold,
}

/// 폴더와 연결의 자리(#73). 번호는 저장소 목록의 폴더·연결 자리다. 순환은 없다(파일을 읽을 때 거른다).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    /// 폴더(파일 순서).
    pub folders: Vec<FolderSlot>,
    /// 연결마다 든 폴더(폴더 번호). 맨 위 연결은 `None`이다.
    pub connections: Vec<Option<usize>>,
}

impl Layout {
    /// 폴더 없이 맨 위에 연결 `count`개.
    #[cfg(test)]
    pub fn flat(count: usize) -> Self {
        Self {
            folders: Vec::new(),
            connections: vec![None; count],
        }
    }

    fn fold(&self, index: usize) -> Option<FolderFold> {
        self.folders.get(index).map(|folder| folder.fold)
    }
}

/// 패널 목록의 행 하나. `live`는 그 행이 속한 트리의 자리([`LiveTree`] 목록)다. `depth`는 들여쓰기 깊이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelRow {
    /// 연결 폴더(폴더 번호). 깊이는 위 폴더 수다.
    Folder { index: usize, depth: usize },
    /// 저장된 연결(목록 번호). 깊이는 든 폴더의 깊이 + 1(맨 위면 0)이다.
    Connection { index: usize, depth: usize },
    /// 저장된 연결의 서버에서 연 다른 DB(#161). 깊이는 연결 행 깊이 + 1이고, 그 DB의 트리는 이 행 아래에 온다.
    Database { live: usize, depth: usize },
    /// 측정 모드 연결(번호)
    Probe { index: usize },
    /// 트리 노드. 깊이는 연결 행 깊이에 스키마 1, 관계와 스키마의 폴더 2, 열과 관계의 폴더 3을 더한다(폴더 안의
    /// 객체는 한 칸 더).
    Node {
        live: usize,
        id: NodeId,
        depth: usize,
        fold: Fold,
    },
    /// 펼친 자리의 자식을 불러오는 중
    Loading {
        live: usize,
        parent: Parent,
        depth: usize,
    },
    /// 펼친 자리의 자식을 불러오지 못했다. 원인은 그릴 때 저장소에서 읽는다.
    Failed {
        live: usize,
        parent: Parent,
        depth: usize,
    },
    /// 펼친 자리에 자식이 없다.
    Empty {
        live: usize,
        parent: Parent,
        depth: usize,
    },
    /// 트리 연결을 열지 못했거나 끊겼다. 깊이는 연결 행 깊이 + 1이다.
    TreeStatus { live: usize, depth: usize },
}

impl PanelRow {
    /// 들여쓰기 깊이. 맨 위 연결 행과 측정 모드 연결 행은 0이다.
    pub fn depth(self) -> usize {
        match self {
            Self::Probe { .. } => 0,
            Self::Folder { depth, .. }
            | Self::Connection { depth, .. }
            | Self::Database { depth, .. }
            | Self::TreeStatus { depth, .. }
            | Self::Node { depth, .. }
            | Self::Loading { depth, .. }
            | Self::Failed { depth, .. }
            | Self::Empty { depth, .. } => depth,
        }
    }

    /// 이 행을 펼칠 수 있으면 그 자리. 연결 행은 트리 모델이 있을 때만 펼친다.
    pub fn spot(self, lives: &[LiveTree<'_>]) -> Option<Spot> {
        let live_of = |row: LiveRow| {
            lives
                .iter()
                .position(|live| live.row == row && live.has_tree())
                .map(|live| Spot {
                    live,
                    key: TreeKey::Live,
                })
        };
        match self {
            Self::Connection { index, .. } => live_of(LiveRow::Saved(index)),
            Self::Probe { index } => live_of(LiveRow::Probe(index)),
            Self::Database { live, .. } => lives[live].has_tree().then_some(Spot {
                live,
                key: TreeKey::Live,
            }),
            Self::Node {
                live,
                id,
                fold: Fold::Expandable,
                ..
            } => Some(Spot {
                live,
                key: TreeKey::Node(id),
            }),
            _ => None,
        }
    }
}

/// 패널 목록의 행을 만든다.
///
/// - 측정 모드 연결 행이 맨 앞에 번호 순서로 온다.
/// - 이어서 맨 위의 폴더들, 맨 위의 연결들이 온다. 펼친 폴더 안도 하위 폴더 먼저, 연결 나중이다. 같은 종류는
///   목록 순서다. 접은 폴더 안은 모두 숨긴다(#73).
/// - 연결된 행이 펼쳐져 있으면(`TreeKey::Live`) 그 바로 뒤에 그 연결의 트리가 온다. 트리 연결을 열지
///   못했거나 끊겼으면 트리 맨 앞에 `TreeStatus` 행을 둔다. 열지 못했으면 그 행뿐이다.
/// - 저장된 연결의 서버에서 연 다른 DB(#161)는 연 순서대로 그 연결 행 바로 아래에 오고, 이어서 연결의 트리가 온다. 연결
///   행을 접으면 함께 숨고, 연결 자신은 닫혀 트리가 없으면 늘 보인다.
/// - 펼친 자리는 상태에 따라 자식 행, `Loading`, `Failed`, `Empty` 가운데 하나를 그 아래에 둔다.
pub fn panel_rows(layout: &Layout, lives: &[LiveTree<'_>]) -> Vec<PanelRow> {
    collect_rows(layout, lives, Walk::Shown)
}

/// 찾기 글(#85). 앞뒤 공백을 빼고 소문자로 바꿔 둔다. 빈 글은 없다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery(String);

impl SearchQuery {
    /// 앞뒤 공백을 뺀 글이 비었으면 `None`이다.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        (!text.is_empty()).then(|| Self(text.to_lowercase()))
    }

    /// 이름에 찾기 글이 드는지. 대소문자는 가리지 않는다(유니코드 소문자로 견준다).
    pub fn matches(&self, name: &str) -> bool {
        name.to_lowercase().contains(&self.0)
    }
}

/// 찾기 결과의 행(#85).
///
/// - 모든 폴더와 불러온 노드를 펼친 것처럼 행을 만들고, 이름에 찾기 글이 든 행과 그 조상만 남긴다. 맞는 행의
///   자식은 맞지 않으면 남기지 않는다.
/// - 불러오는 중·실패·빈 자리·트리 상태 행은 없다. 이름이 없고 아래에 자식 행을 두지 않아 맞지도, 조상으로 남지도
///   않는다. 불러온 적 없는 자리는 찾지 않는다.
/// - 묶음 폴더와 이름 없는 객체는 화면 글(묶음 이름, 종류와 열)로 맞추지 않는다. 자식이 맞을 때 조상으로만 남는다.
/// - 펼침(`expanded`, 접은 폴더)은 읽지 않는다. 찾기 글을 지우면 [`panel_rows`]가 찾기 전 펼침 그대로 만든다.
///
/// 폴더·연결·측정 연결 행의 이름은 `name_of`가 준다(없으면 맞지 않는다). 행 순서와 깊이는 [`panel_rows`]와 같고,
/// 행을 한 번 훑는다.
pub fn search_rows<'n>(
    layout: &Layout,
    lives: &[LiveTree<'_>],
    name_of: impl Fn(PanelRow) -> Option<&'n str>,
    query: &SearchQuery,
) -> Found {
    let mut rows = Vec::new();
    let mut first_match = None;
    // 지금 행의 조상들(얕은 것부터). 앞의 `kept`개는 이미 남겼다.
    let mut ancestors: Vec<PanelRow> = Vec::new();
    let mut kept = 0;
    for row in collect_rows(layout, lives, Walk::Everything) {
        while ancestors
            .last()
            .is_some_and(|above| above.depth() >= row.depth())
        {
            ancestors.pop();
        }
        kept = kept.min(ancestors.len());
        let name = match row {
            PanelRow::Node { live, id, .. } => node_name(lives, live, id),
            _ => name_of(row),
        };
        ancestors.push(row);
        if name.is_some_and(|name| query.matches(name)) {
            rows.extend_from_slice(&ancestors[kept..]);
            kept = ancestors.len();
            first_match.get_or_insert(rows.len() - 1);
        }
    }
    Found { rows, first_match }
}

/// 찾기 결과(#85).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub rows: Vec<PanelRow>,
    /// 이름이 맞는 첫 행의 자리. 그 앞의 행은 조상이다. 결과가 없으면 `None`이다.
    pub first_match: Option<usize>,
}

/// 찾기에서 견줄 노드 이름. 묶음 폴더와 이름 없는 객체는 없다.
fn node_name<'a>(lives: &[LiveTree<'a>], live: usize, id: NodeId) -> Option<&'a str> {
    let (tree, _) = lives.get(live)?.tree?;
    let node = tree.node(id);
    match node.kind {
        NodeKind::Databases
        | NodeKind::Group(_)
        | NodeKind::Object {
            naming: Naming::Unnamed,
            ..
        } => None,
        NodeKind::Database
        | NodeKind::Schema
        | NodeKind::Relation(_)
        | NodeKind::Column { .. }
        | NodeKind::Object {
            naming: Naming::Named,
            ..
        } => Some(&node.name),
    }
}

/// 행을 만드는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Walk {
    /// 펼친 자리만 펼친다.
    Shown,
    /// 모든 폴더와 불러온 노드를 펼친 것처럼 만든다(찾기, #85).
    Everything,
}

/// 트리 하나를 훑는 데 드는 것.
struct TreeWalk<'a> {
    live: usize,
    tree: &'a CatalogTree,
    expanded: &'a HashSet<TreeKey>,
    walk: Walk,
}

impl TreeWalk<'_> {
    fn opens(&self, key: TreeKey) -> bool {
        self.walk == Walk::Everything || self.expanded.contains(&key)
    }
}

fn collect_rows(layout: &Layout, lives: &[LiveTree<'_>], walk: Walk) -> Vec<PanelRow> {
    let mut rows =
        Vec::with_capacity(layout.folders.len() + layout.connections.len() + lives.len());
    let mut probes: Vec<(usize, usize)> = lives
        .iter()
        .enumerate()
        .filter_map(|(slot, live)| match live.row {
            LiveRow::Probe(index) => Some((index, slot)),
            LiveRow::Saved(_) | LiveRow::Database { .. } => None,
        })
        .collect();
    probes.sort_unstable();
    for (index, slot) in probes {
        rows.push(PanelRow::Probe { index });
        push_tree(&mut rows, slot, &lives[slot], 0, walk);
    }
    let shelves = Shelves::new(layout);
    push_shelf(&mut rows, (&shelves, walk), lives, Shelf::Top, 0);
    rows
}

/// 폴더나 맨 위.
#[derive(Clone, Copy)]
enum Shelf {
    Top,
    Folder(usize),
}

/// 자리마다 바로 아래의 폴더와 연결(번호). 한 번 나눠 두어 폴더마다 목록 전체를 다시 훑지 않는다.
struct Shelves<'a> {
    layout: &'a Layout,
    top: (Vec<usize>, Vec<usize>),
    inside: Vec<(Vec<usize>, Vec<usize>)>,
}

impl<'a> Shelves<'a> {
    fn new(layout: &'a Layout) -> Self {
        let mut top = (Vec::new(), Vec::new());
        let mut inside = vec![(Vec::new(), Vec::new()); layout.folders.len()];
        for (index, folder) in layout.folders.iter().enumerate() {
            match folder.parent.and_then(|parent| inside.get_mut(parent)) {
                Some((folders, _)) => folders.push(index),
                None => top.0.push(index),
            }
        }
        for (index, folder) in layout.connections.iter().enumerate() {
            match folder.and_then(|folder| inside.get_mut(folder)) {
                Some((_, connections)) => connections.push(index),
                None => top.1.push(index),
            }
        }
        Self {
            layout,
            top,
            inside,
        }
    }

    fn children(&self, at: Shelf) -> (&[usize], &[usize]) {
        let (folders, connections) = match at {
            Shelf::Top => &self.top,
            Shelf::Folder(index) => &self.inside[index],
        };
        (folders, connections)
    }
}

fn push_shelf(
    rows: &mut Vec<PanelRow>,
    (shelves, walk): (&Shelves<'_>, Walk),
    lives: &[LiveTree<'_>],
    shelf: Shelf,
    depth: usize,
) {
    // 순환은 읽을 때 거르지만, 폴더 수보다 깊이 들어가지 않게 막아 둔다.
    if depth > shelves.layout.folders.len() {
        return;
    }
    let (folders, connections) = shelves.children(shelf);
    for &index in folders {
        rows.push(PanelRow::Folder { index, depth });
        if walk == Walk::Everything || shelves.layout.fold(index) == Some(FolderFold::Open) {
            push_shelf(
                rows,
                (shelves, walk),
                lives,
                Shelf::Folder(index),
                depth + 1,
            );
        }
    }
    for &index in connections {
        rows.push(PanelRow::Connection { index, depth });
        let slot = lives
            .iter()
            .position(|live| live.row == LiveRow::Saved(index));
        let folded = slot.is_some_and(|slot| {
            let live = &lives[slot];
            live.has_tree() && !live.expanded.contains(&TreeKey::Live)
        });
        if walk == Walk::Everything || !folded {
            push_databases(rows, lives, index, depth + 1, walk);
        }
        if let Some(slot) = slot {
            push_tree(rows, slot, &lives[slot], depth, walk);
        }
    }
}

/// `connection`번 연결의 서버에서 연 다른 DB들과 그 트리(#161).
fn push_databases(
    rows: &mut Vec<PanelRow>,
    lives: &[LiveTree<'_>],
    connection: usize,
    depth: usize,
    walk: Walk,
) {
    let opened = lives
        .iter()
        .enumerate()
        .filter(|(_, live)| live.row == LiveRow::Database { connection });
    for (slot, live) in opened {
        rows.push(PanelRow::Database { live: slot, depth });
        push_tree(rows, slot, live, depth, walk);
    }
}

/// `base`는 연결 행의 깊이다. 트리 행은 그보다 1부터 깊다.
fn push_tree(rows: &mut Vec<PanelRow>, live: usize, tree: &LiveTree<'_>, base: usize, walk: Walk) {
    let Some((catalog, status)) = tree.tree else {
        return;
    };
    let at = TreeWalk {
        live,
        tree: catalog,
        expanded: tree.expanded,
        walk,
    };
    if !at.opens(TreeKey::Live) {
        return;
    }
    let depth = base + 1;
    match status {
        CatalogStatus::Connecting | CatalogStatus::Open => {}
        CatalogStatus::Unavailable(_) => {
            rows.push(PanelRow::TreeStatus { live, depth });
            return;
        }
        CatalogStatus::Lost(_) => rows.push(PanelRow::TreeStatus { live, depth }),
    }
    push_children(rows, &at, Parent::Root, depth);
}

fn push_children(rows: &mut Vec<PanelRow>, at: &TreeWalk<'_>, parent: Parent, depth: usize) {
    let live = at.live;
    match at.tree.state(parent) {
        // 펼쳤는데 아직 요청하지 않은 자리는 잠깐 생긴다(펼친 직후). 불러오는 중으로 보인다.
        LoadState::NotLoaded | LoadState::Loading(_) => {
            rows.push(PanelRow::Loading {
                live,
                parent,
                depth,
            });
        }
        // 새로고침이 실패했으면 불러온 자식이 남아 있어 실패 행 뒤에 그대로 보인다.
        LoadState::Failed(_) => {
            rows.push(PanelRow::Failed {
                live,
                parent,
                depth,
            });
            push_nodes(rows, at, parent, depth);
        }
        LoadState::Loaded | LoadState::Refreshing(_) | LoadState::Stale => {
            if at.tree.children(parent).is_empty() {
                rows.push(PanelRow::Empty {
                    live,
                    parent,
                    depth,
                });
            }
            push_nodes(rows, at, parent, depth);
        }
    }
}

fn push_nodes(rows: &mut Vec<PanelRow>, at: &TreeWalk<'_>, parent: Parent, depth: usize) {
    for &id in at.tree.children(parent) {
        let fold = match at.tree.node(id).kind {
            NodeKind::Databases | NodeKind::Schema | NodeKind::Relation(_) | NodeKind::Group(_) => {
                Fold::Expandable
            }
            NodeKind::Database | NodeKind::Column { .. } | NodeKind::Object { .. } => Fold::Leaf,
        };
        rows.push(PanelRow::Node {
            live: at.live,
            id,
            depth,
            fold,
        });
        if fold == Fold::Expandable && at.opens(TreeKey::Node(id)) {
            push_children(rows, at, Parent::Node(id), depth + 1);
        }
    }
}

/// 목록에서 쓰는 키.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Home,
    End,
    Right,
    Left,
}

/// 키를 누른 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Select(usize),
    Expand(Spot),
    Collapse(Spot),
    /// 폴더(번호)를 펼친다.
    ExpandFolder(usize),
    /// 폴더(번호)를 접는다.
    CollapseFolder(usize),
    Stay,
}

/// 목록 키보드 이동(Task #24 수행계획서 3.6절).
///
/// - 위·아래는 한 칸, Home·End는 처음과 끝이다. 고른 행이 없으면 첫 행을 고른다.
/// - →는 접힌 행을 펼치고, 펼친 행에서는 첫 자식으로 간다. 자식이 없는 행(연결되지 않은 연결, 열,
///   자리표시)에서는 아무것도 하지 않는다. 연결하지 않는다.
/// - ←는 펼친 행을 접고, 접힌 행에서는 부모로 간다. 폴더 안 연결의 부모는 그 폴더다.
/// - 폴더 행도 트리 행과 같다(#73). 비어 있는 펼친 폴더의 →는 아무것도 하지 않는다.
pub fn navigate(
    rows: &[PanelRow],
    selected: Option<usize>,
    key: NavKey,
    lives: &[LiveTree<'_>],
    layout: &Layout,
) -> Nav {
    let Some(last) = rows.len().checked_sub(1) else {
        return Nav::Stay;
    };
    let Some(current) = selected.filter(|ix| *ix <= last) else {
        return Nav::Select(0);
    };
    let row = rows[current];
    let expanded = |spot: Spot| {
        lives
            .get(spot.live)
            .is_some_and(|live| live.expanded.contains(&spot.key))
    };
    let into_child = || match rows.get(current + 1) {
        Some(next) if next.depth() > row.depth() => Nav::Select(current + 1),
        _ => Nav::Stay,
    };
    let to_parent = || {
        rows[..current]
            .iter()
            .rposition(|above| above.depth() < row.depth())
            .map_or(Nav::Stay, Nav::Select)
    };
    let folder = match row {
        PanelRow::Folder { index, .. } => layout.fold(index).map(|fold| (index, fold)),
        _ => None,
    };
    match key {
        NavKey::Up => Nav::Select(current.saturating_sub(1)),
        NavKey::Down => Nav::Select((current + 1).min(last)),
        NavKey::Home => Nav::Select(0),
        NavKey::End => Nav::Select(last),
        NavKey::Right => match (folder, row.spot(lives)) {
            (Some((index, FolderFold::Closed)), _) => Nav::ExpandFolder(index),
            (None, Some(spot)) if !expanded(spot) => Nav::Expand(spot),
            // 닫힌 저장된 연결은 펼칠 트리가 없어도 거기서 연 다른 DB가 아래에 있을 수 있다(#161).
            (Some((_, FolderFold::Open)) | None, _) => into_child(),
        },
        NavKey::Left => match (folder, row.spot(lives)) {
            (Some((index, FolderFold::Open)), _) => Nav::CollapseFolder(index),
            (None, Some(spot)) if expanded(spot) => Nav::Collapse(spot),
            _ => to_parent(),
        },
    }
}

/// 찾기 결과에서의 키 이동(#85). 찾기 결과는 펼침과 상관없이 모두 보이므로 펼치거나 접지 않는다. 위·아래,
/// Home·End는 [`navigate`]와 같고, →는 바로 아래 자식 행으로, ←는 부모 행으로 간다.
pub fn navigate_found(rows: &[PanelRow], selected: Option<usize>, key: NavKey) -> Nav {
    let Some(last) = rows.len().checked_sub(1) else {
        return Nav::Stay;
    };
    let Some(current) = selected.filter(|ix| *ix <= last) else {
        return Nav::Select(0);
    };
    let depth = rows[current].depth();
    match key {
        NavKey::Up => Nav::Select(current.saturating_sub(1)),
        NavKey::Down => Nav::Select((current + 1).min(last)),
        NavKey::Home => Nav::Select(0),
        NavKey::End => Nav::Select(last),
        NavKey::Right => match rows.get(current + 1) {
            Some(next) if next.depth() > depth => Nav::Select(current + 1),
            _ => Nav::Stay,
        },
        NavKey::Left => rows[..current]
            .iter()
            .rposition(|above| above.depth() < depth)
            .map_or(Nav::Stay, Nav::Select),
    }
}

/// 관계 종류의 화면 문구.
pub fn relation_kind_text(kind: RelationKind) -> &'static str {
    match kind {
        RelationKind::Table => tr!("테이블", "Table"),
        RelationKind::PartitionedTable => tr!("파티션 테이블", "Partitioned table"),
        RelationKind::View => tr!("뷰", "View"),
        RelationKind::MaterializedView => tr!("구체화 뷰", "Materialized view"),
        RelationKind::ForeignTable => tr!("외부 테이블", "Foreign table"),
    }
}

/// 열의 타입과 표시. PK 열은 늘 NOT NULL이라 둘을 함께 쓰지 않는다.
pub fn column_detail_text(type_name: &str, nullability: Nullability, key: ColumnKey) -> String {
    match (key, nullability) {
        (ColumnKey::Primary, _) => format!("{type_name} · PK"),
        (ColumnKey::Plain, Nullability::NotNull) => format!("{type_name} · NOT NULL"),
        (ColumnKey::Plain, Nullability::Nullable) => type_name.to_owned(),
    }
}

/// 폴더(객체 묶음)의 이름.
pub fn group_text(group: ObjectGroup) -> &'static str {
    match group {
        ObjectGroup::Functions => tr!("함수", "Functions"),
        ObjectGroup::Procedures => tr!("프로시저", "Procedures"),
        ObjectGroup::Sequences => tr!("시퀀스", "Sequences"),
        ObjectGroup::Constraints => tr!("제약", "Constraints"),
        ObjectGroup::Indexes => tr!("인덱스", "Indexes"),
        ObjectGroup::Triggers => tr!("트리거", "Triggers"),
    }
}

/// 객체 하나의 이름 앞에 붙이는 종류. 폴더 이름([`group_text`])은 영어에서 복수라 따로 둔다.
pub fn group_item_text(group: ObjectGroup) -> &'static str {
    match group {
        ObjectGroup::Functions => tr!("함수", "Function"),
        ObjectGroup::Procedures => tr!("프로시저", "Procedure"),
        ObjectGroup::Sequences => tr!("시퀀스", "Sequence"),
        ObjectGroup::Constraints => tr!("제약", "Constraint"),
        ObjectGroup::Indexes => tr!("인덱스", "Index"),
        ObjectGroup::Triggers => tr!("트리거", "Trigger"),
    }
}

/// 함수나 프로시저가 드는 묶음.
pub fn routine_group(kind: RoutineKind) -> ObjectGroup {
    match kind {
        RoutineKind::Procedure => ObjectGroup::Procedures,
        RoutineKind::Function | RoutineKind::Aggregate | RoutineKind::Window => {
            ObjectGroup::Functions
        }
    }
}

/// 객체 행 오른쪽의 흐린 글. 이름이 없는 객체(SQLite 제약)는 이 글을 이름 자리에 보인다. 보일 것이 없으면
/// (시퀀스) `None`이다.
pub fn object_detail_text(detail: &ObjectDetail) -> Option<String> {
    let list = |items: &[Box<str>]| items.join(", ");
    Some(match detail {
        ObjectDetail::Routine { kind, arguments } => match kind {
            RoutineKind::Function | RoutineKind::Procedure => format!("({arguments})"),
            RoutineKind::Aggregate => {
                tr_format!("({arguments}) · 집계", "({arguments}) · aggregate")
            }
            RoutineKind::Window => tr_format!("({arguments}) · 윈도", "({arguments}) · window"),
        },
        ObjectDetail::Sequence => return None,
        ObjectDetail::Index { key, columns } => match key {
            IndexKey::Primary => tr_format!("기본 키 ({})", "Primary key ({})", list(columns)),
            IndexKey::Unique => tr_format!("고유 ({})", "Unique ({})", list(columns)),
            IndexKey::Plain => format!("({})", list(columns)),
        },
        ObjectDetail::Constraint { kind, columns } => match kind {
            ConstraintKind::PrimaryKey => {
                tr_format!("기본 키 ({})", "Primary key ({})", list(columns))
            }
            ConstraintKind::Unique => tr_format!("고유 ({})", "Unique ({})", list(columns)),
            ConstraintKind::ForeignKey(target) => tr_format!(
                "외래 키 ({}) → {}.{}",
                "Foreign key ({}) → {}.{}",
                list(columns),
                target.schema,
                target.relation
            ),
            ConstraintKind::Check => tr!("검사", "Check").to_owned(),
            ConstraintKind::Exclusion => tr!("배제", "Exclusion").to_owned(),
        },
        ObjectDetail::Trigger { timing, events } => {
            let timing = match timing {
                TriggerTiming::Before => "BEFORE",
                TriggerTiming::After => "AFTER",
                TriggerTiming::InsteadOf => "INSTEAD OF",
            };
            let events: Vec<&str> = events
                .iter()
                .map(|event| match event {
                    TriggerEvent::Insert => "INSERT",
                    TriggerEvent::Update => "UPDATE",
                    TriggerEvent::Delete => "DELETE",
                    TriggerEvent::Truncate => "TRUNCATE",
                })
                .collect();
            if events.is_empty() {
                timing.to_owned()
            } else {
                format!("{timing} {}", events.join(", "))
            }
        }
    })
}

/// 옛 행 목록에서 새 행 목록으로 바뀐 구간. 앞뒤의 같은 행은 두고, 옛 목록의 `range`를 새 행 `count`개로
/// 바꾸면 된다. 가상 목록을 처음부터 다시 만들면 스크롤 자리를 잃어서, 바뀐 구간만 바꾸려고 쓴다.
pub fn changed_span(old: &[PanelRow], new: &[PanelRow]) -> (Range<usize>, usize) {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let limit = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(limit)
        .take_while(|(a, b)| a == b)
        .count();
    (prefix..old.len() - suffix, new.len() - prefix - suffix)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use dadb_core::{
        ColumnKey, ConstraintKind, DatabaseInfo, ForeignTarget, GroupParent, IndexKey, Nullability,
        ObjectDetail, ObjectGroup, ObjectInfo, OtherDatabases, QueryError, RelationInfo,
        RelationKind, RoutineKind, SchemaInfo, TriggerEvent, TriggerTiming,
    };

    use super::{
        Fold, FolderFold, FolderSlot, Found, Layout, LiveRow, LiveTree, Nav, NavKey, PanelRow,
        SearchQuery, Spot, TreeKey, changed_span, column_detail_text, group_text, navigate,
        navigate_found, object_detail_text, panel_rows, relation_kind_text, search_rows,
    };
    use crate::catalog_model::CatalogStatus;
    use crate::catalog_session::{CatalogEvent, Loaded};
    use crate::catalog_tree::{CatalogTree, GroupTable, NodeId, Parent};

    /// 스키마 `[audit, public]`을 불러 둔 트리.
    fn schemas() -> CatalogTree {
        let mut tree = CatalogTree::new();
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Schemas(
                ["audit", "public"]
                    .iter()
                    .map(|name| SchemaInfo {
                        name: (*name).into(),
                    })
                    .collect(),
            )),
        });
        tree
    }

    fn schema(tree: &CatalogTree, name: &str) -> NodeId {
        tree.find_schema(name).unwrap()
    }

    /// `public`을 펼쳐 관계 `relations`를 불러 둔다.
    fn load_public(tree: &mut CatalogTree, relations: &[&str]) -> NodeId {
        let public = schema(tree, "public");
        let (id, _) = tree.request(Parent::Node(public)).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Relations(
                relations
                    .iter()
                    .map(|name| RelationInfo {
                        name: (*name).into(),
                        kind: RelationKind::Table,
                    })
                    .collect(),
            )),
        });
        public
    }

    fn keys(items: &[TreeKey]) -> HashSet<TreeKey> {
        items.iter().copied().collect()
    }

    /// `row` 연결 하나와 그 트리.
    fn live<'a>(
        row: LiveRow,
        tree: &'a CatalogTree,
        status: CatalogStatus<'a>,
        expanded: &'a HashSet<TreeKey>,
    ) -> LiveTree<'a> {
        LiveTree {
            row,
            tree: Some((tree, status)),
            expanded,
        }
    }

    /// 첫 트리(자리 0)의 노드 행.
    fn node(id: NodeId, depth: usize) -> PanelRow {
        node_in(0, id, depth)
    }

    fn node_in(live: usize, id: NodeId, depth: usize) -> PanelRow {
        PanelRow::Node {
            live,
            id,
            depth,
            fold: Fold::Expandable,
        }
    }

    #[test]
    fn rows_put_tree_under_live_connection() {
        let tree = schemas();
        let (audit, public) = (schema(&tree, "audit"), schema(&tree, "public"));
        let expanded = keys(&[TreeKey::Live]);

        let rows = panel_rows(
            &Layout::flat(3),
            &[live(
                LiveRow::Saved(1),
                &tree,
                CatalogStatus::Open,
                &expanded,
            )],
        );

        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                PanelRow::Connection { index: 1, depth: 0 },
                node(audit, 1),
                node(public, 1),
                PanelRow::Connection { index: 2, depth: 0 },
            ]
        );
    }

    /// 연결이 여러 개면 연결마다 제 트리를 그 행 아래에 둔다. 트리 행은 몇 번째 트리인지 든다.
    #[test]
    fn each_live_connection_has_its_tree() {
        let (first, second) = (schemas(), schemas());
        let expanded = keys(&[TreeKey::Live]);
        let collapsed = keys(&[]);
        let lives = [
            live(LiveRow::Saved(2), &first, CatalogStatus::Open, &expanded),
            live(LiveRow::Saved(0), &second, CatalogStatus::Open, &expanded),
            live(LiveRow::Saved(1), &second, CatalogStatus::Open, &collapsed),
        ];

        let rows = panel_rows(&Layout::flat(3), &lives);

        let (audit, public) = (schema(&first, "audit"), schema(&first, "public"));
        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                node_in(1, audit, 1),
                node_in(1, public, 1),
                PanelRow::Connection { index: 1, depth: 0 },
                PanelRow::Connection { index: 2, depth: 0 },
                node_in(0, audit, 1),
                node_in(0, public, 1),
            ]
        );
        assert_eq!(
            rows[3].spot(&lives),
            Some(Spot {
                live: 2,
                key: TreeKey::Live
            })
        );
    }

    /// 저장된 연결의 서버에서 연 다른 DB는 그 연결 행 바로 아래에 제 트리와 함께 온다. 연결 행을 접으면 숨는다(#161).
    #[test]
    fn opened_databases_come_under_their_connection() {
        let (main, sales, audit) = (schemas(), schemas(), schemas());
        let (open, closed) = (keys(&[TreeKey::Live]), keys(&[]));
        let public = schema(&main, "public");
        let audit_schema = schema(&main, "audit");
        let on_first = LiveRow::Database { connection: 0 };
        let lives = |first| {
            [
                live(on_first, &sales, CatalogStatus::Open, &open),
                live(LiveRow::Saved(0), &main, CatalogStatus::Open, first),
                live(on_first, &audit, CatalogStatus::Open, &closed),
            ]
        };

        let opened = lives(&open);
        let rows = panel_rows(&Layout::flat(2), &opened);
        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                PanelRow::Database { live: 0, depth: 1 },
                node_in(0, audit_schema, 2),
                node_in(0, public, 2),
                PanelRow::Database { live: 2, depth: 1 },
                node_in(1, audit_schema, 1),
                node_in(1, public, 1),
                PanelRow::Connection { index: 1, depth: 0 },
            ]
        );
        assert_eq!(
            rows[4].spot(&opened),
            Some(Spot {
                live: 2,
                key: TreeKey::Live
            })
        );

        assert_eq!(
            panel_rows(&Layout::flat(2), &lives(&closed)),
            [0, 1].map(|index| PanelRow::Connection { index, depth: 0 })
        );
    }

    /// 저장된 연결은 닫혀 있고 다른 DB만 열려 있으면 접을 트리가 없어 늘 보이고, 키로 드나든다(#161).
    #[test]
    fn databases_of_closed_connection_are_shown() {
        let sales = schemas();
        let closed = keys(&[]);
        let lives = [live(
            LiveRow::Database { connection: 0 },
            &sales,
            CatalogStatus::Open,
            &closed,
        )];
        let layout = Layout::flat(1);

        let rows = panel_rows(&layout, &lives);

        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                PanelRow::Database { live: 0, depth: 1 },
            ]
        );
        let press = |selected, key| navigate(&rows, Some(selected), key, &lives, &layout);
        assert_eq!(press(0, NavKey::Right), Nav::Select(1));
        assert_eq!(press(1, NavKey::Left), Nav::Select(0));
        assert!(matches!(press(1, NavKey::Right), Nav::Expand(_)));
    }

    /// 트리 모델이 아직 없는 연결(연결 중, 실패)은 행만 있고 펼칠 수 없다.
    #[test]
    fn connection_without_tree_is_not_expandable() {
        let expanded = keys(&[TreeKey::Live]);
        let lives = [LiveTree {
            row: LiveRow::Saved(0),
            tree: None,
            expanded: &expanded,
        }];

        let rows = panel_rows(&Layout::flat(1), &lives);

        assert_eq!(rows, [PanelRow::Connection { index: 0, depth: 0 }]);
        assert_eq!(rows[0].spot(&lives), None);
    }

    #[test]
    fn collapsed_live_connection_hides_tree() {
        let tree = schemas();
        let expanded = keys(&[]);

        let rows = panel_rows(
            &Layout::flat(3),
            &[live(
                LiveRow::Saved(1),
                &tree,
                CatalogStatus::Open,
                &expanded,
            )],
        );

        assert_eq!(
            rows,
            [0, 1, 2].map(|index| PanelRow::Connection { index, depth: 0 })
        );
    }

    #[test]
    fn placeholder_rows_follow_state() {
        let mut tree = schemas();
        let public = schema(&tree, "public");
        let expanded = keys(&[TreeKey::Live, TreeKey::Node(public)]);
        let under_public = |tree: &CatalogTree| {
            panel_rows(
                &Layout::flat(1),
                &[live(
                    LiveRow::Saved(0),
                    tree,
                    CatalogStatus::Open,
                    &expanded,
                )],
            )
            .last()
            .copied()
        };

        let (id, _) = tree.request(Parent::Node(public)).unwrap();
        assert_eq!(
            under_public(&tree),
            Some(PanelRow::Loading {
                live: 0,
                parent: Parent::Node(public),
                depth: 2
            })
        );

        tree.apply(CatalogEvent {
            id,
            result: Err(dadb_core::QueryError::Cancelled),
        });
        assert_eq!(
            under_public(&tree),
            Some(PanelRow::Failed {
                live: 0,
                parent: Parent::Node(public),
                depth: 2
            })
        );

        let (id, _) = tree.retry(Parent::Node(public)).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Relations(Vec::new())),
        });
        assert_eq!(
            under_public(&tree),
            Some(PanelRow::Empty {
                live: 0,
                parent: Parent::Node(public),
                depth: 2
            })
        );
    }

    #[test]
    fn probe_rows_come_first_in_order() {
        let tree = schemas();
        let (audit, public) = (schema(&tree, "audit"), schema(&tree, "public"));
        let expanded = keys(&[TreeKey::Live]);
        let collapsed = keys(&[]);

        let rows = panel_rows(
            &Layout::flat(1),
            &[
                live(LiveRow::Probe(1), &tree, CatalogStatus::Open, &collapsed),
                live(LiveRow::Probe(0), &tree, CatalogStatus::Open, &expanded),
            ],
        );

        assert_eq!(
            rows,
            [
                PanelRow::Probe { index: 0 },
                node_in(1, audit, 1),
                node_in(1, public, 1),
                PanelRow::Probe { index: 1 },
                PanelRow::Connection { index: 0, depth: 0 },
            ]
        );
    }

    /// 새로고침이 실패한 자리는 실패 행 뒤에 불러온 자식을 그대로 보인다.
    #[test]
    fn failed_refresh_shows_failure_then_children() {
        let mut tree = schemas();
        let audit = schema(&tree, "audit");
        let public = load_public(&mut tree, &["orders", "users"]);
        let loads = tree.refresh(Parent::Node(public), |_| false);
        tree.apply(CatalogEvent {
            id: loads[0].0,
            result: Err(QueryError::ConnectionLost("closed".into())),
        });
        let (orders, users) = (
            tree.children(Parent::Node(public))[0],
            tree.children(Parent::Node(public))[1],
        );
        let expanded = keys(&[TreeKey::Live, TreeKey::Node(public)]);

        let rows = panel_rows(
            &Layout::flat(1),
            &[live(
                LiveRow::Saved(0),
                &tree,
                CatalogStatus::Lost("closed"),
                &expanded,
            )],
        );

        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                PanelRow::TreeStatus { live: 0, depth: 1 },
                node(audit, 1),
                node(public, 1),
                PanelRow::Failed {
                    live: 0,
                    parent: Parent::Node(public),
                    depth: 2
                },
                node(orders, 2),
                node(users, 2),
            ]
        );
    }

    /// 새로고침 뒤 낡은 것으로 표시된 자리도 다시 불러오기 전까지 자식을 보인다.
    #[test]
    fn stale_branch_shows_children() {
        let mut tree = schemas();
        let audit = schema(&tree, "audit");
        let public = load_public(&mut tree, &["orders"]);
        let _ = tree.refresh(Parent::Root, |_| false);
        let orders = tree.children(Parent::Node(public))[0];
        let expanded = keys(&[TreeKey::Live, TreeKey::Node(public)]);

        let rows = panel_rows(
            &Layout::flat(1),
            &[live(
                LiveRow::Saved(0),
                &tree,
                CatalogStatus::Open,
                &expanded,
            )],
        );

        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                node(audit, 1),
                node(public, 1),
                node(orders, 2),
            ]
        );
    }

    #[test]
    fn tree_status_row_when_unavailable_or_lost() {
        let tree = schemas();
        let (audit, public) = (schema(&tree, "audit"), schema(&tree, "public"));
        let expanded = keys(&[TreeKey::Live]);
        let empty = CatalogTree::new();

        let unavailable = panel_rows(
            &Layout::flat(1),
            &[live(
                LiveRow::Saved(0),
                &empty,
                CatalogStatus::Unavailable("refused"),
                &expanded,
            )],
        );
        let lost = panel_rows(
            &Layout::flat(1),
            &[live(
                LiveRow::Saved(0),
                &tree,
                CatalogStatus::Lost("closed"),
                &expanded,
            )],
        );

        assert_eq!(
            unavailable,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                PanelRow::TreeStatus { live: 0, depth: 1 }
            ]
        );
        assert_eq!(
            lost,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                PanelRow::TreeStatus { live: 0, depth: 1 },
                node(audit, 1),
                node(public, 1),
            ]
        );
    }

    #[test]
    fn columns_are_not_expandable() {
        let mut tree = schemas();
        let public = load_public(&mut tree, &["users"]);
        let users = tree.children(Parent::Node(public))[0];
        let (id, _) = tree.request(Parent::Node(users)).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Columns(vec![dadb_core::ColumnMeta {
                name: "id".into(),
                type_name: "int8".into(),
                nullability: Nullability::NotNull,
                key: ColumnKey::Primary,
                fill: dadb_core::ColumnFill::Client,
            }])),
        });
        let column = tree.children(Parent::Node(users))[0];
        let expanded = keys(&[TreeKey::Live, TreeKey::Node(public), TreeKey::Node(users)]);

        let rows = panel_rows(
            &Layout::flat(1),
            &[live(
                LiveRow::Saved(0),
                &tree,
                CatalogStatus::Open,
                &expanded,
            )],
        );

        assert_eq!(
            rows.last(),
            Some(&PanelRow::Node {
                live: 0,
                id: column,
                depth: 3,
                fold: Fold::Leaf
            })
        );
    }

    #[test]
    fn navigation_moves_expands_and_climbs() {
        let mut tree = schemas();
        let audit = schema(&tree, "audit");
        let public = load_public(&mut tree, &["orders", "users"]);
        let collapsed = keys(&[TreeKey::Live]);
        let open = keys(&[TreeKey::Live, TreeKey::Node(public)]);
        let lives_collapsed = [live(
            LiveRow::Saved(0),
            &tree,
            CatalogStatus::Open,
            &collapsed,
        )];
        let lives_open = [live(LiveRow::Saved(0), &tree, CatalogStatus::Open, &open)];
        let rows_collapsed = panel_rows(&Layout::flat(2), &lives_collapsed);
        let rows_open = panel_rows(&Layout::flat(2), &lives_open);
        let spot = |key| Spot { live: 0, key };
        // rows_open: [conn 0, audit, public, orders, users, conn 1]

        let flat = Layout::flat(2);
        let nav = |rows: &[PanelRow], at, key, lives: &[LiveTree<'_>]| {
            navigate(rows, at, key, lives, &flat)
        };
        assert_eq!(
            nav(&rows_open, Some(1), NavKey::Down, &lives_open),
            Nav::Select(2)
        );
        assert_eq!(
            nav(&rows_open, Some(2), NavKey::Up, &lives_open),
            Nav::Select(1)
        );
        assert_eq!(
            nav(&rows_open, None, NavKey::Down, &lives_open),
            Nav::Select(0)
        );
        assert_eq!(
            nav(&rows_open, Some(3), NavKey::Home, &lives_open),
            Nav::Select(0)
        );
        assert_eq!(
            nav(&rows_open, Some(0), NavKey::End, &lives_open),
            Nav::Select(5)
        );
        assert_eq!(
            nav(&rows_collapsed, Some(2), NavKey::Right, &lives_collapsed),
            Nav::Expand(spot(TreeKey::Node(public)))
        );
        assert_eq!(
            nav(&rows_open, Some(2), NavKey::Right, &lives_open),
            Nav::Select(3)
        );
        assert_eq!(
            nav(&rows_open, Some(2), NavKey::Left, &lives_open),
            Nav::Collapse(spot(TreeKey::Node(public)))
        );
        assert_eq!(
            nav(&rows_open, Some(4), NavKey::Left, &lives_open),
            Nav::Select(2)
        );
        assert_eq!(
            nav(&rows_open, Some(1), NavKey::Left, &lives_open),
            Nav::Select(0)
        );
        assert_eq!(
            nav(&rows_open, Some(0), NavKey::Left, &lives_open),
            Nav::Collapse(spot(TreeKey::Live))
        );
        assert_eq!(
            nav(&rows_open, Some(5), NavKey::Right, &lives_open),
            Nav::Stay
        );
        assert_eq!(rows_open[1], node(audit, 1));
    }

    /// 두 번째 트리에서 ←·→는 그 트리의 펼침을 본다.
    #[test]
    fn navigation_uses_the_rows_tree() {
        let (first, second) = (schemas(), schemas());
        let public = schema(&second, "public");
        let only_live = keys(&[TreeKey::Live]);
        let lives = [
            live(LiveRow::Saved(0), &first, CatalogStatus::Open, &only_live),
            live(LiveRow::Saved(1), &second, CatalogStatus::Open, &only_live),
        ];
        let rows = panel_rows(&Layout::flat(2), &lives);
        // [conn 0, audit, public, conn 1, audit, public]

        assert_eq!(rows[5], node_in(1, public, 1));
        assert_eq!(
            navigate(&rows, Some(5), NavKey::Right, &lives, &Layout::flat(2)),
            Nav::Expand(Spot {
                live: 1,
                key: TreeKey::Node(public)
            })
        );
        assert_eq!(
            navigate(&rows, Some(3), NavKey::Left, &lives, &Layout::flat(2)),
            Nav::Collapse(Spot {
                live: 1,
                key: TreeKey::Live
            })
        );
    }

    /// 폴더 0 ⊃ 폴더 1 ⊃ 연결 1, 폴더 0 ⊃ 연결 0, 폴더 2, 맨 위 연결 2. `closed`의 폴더는 접혀 있다.
    fn folders(closed: &[usize]) -> Layout {
        let slot = |index: usize, parent: Option<usize>| FolderSlot {
            parent,
            fold: if closed.contains(&index) {
                FolderFold::Closed
            } else {
                FolderFold::Open
            },
        };
        Layout {
            folders: vec![slot(0, None), slot(1, Some(0)), slot(2, None)],
            connections: vec![Some(0), Some(1), None],
        }
    }

    fn folder_row(index: usize, depth: usize) -> PanelRow {
        PanelRow::Folder { index, depth }
    }

    fn connection_row(index: usize, depth: usize) -> PanelRow {
        PanelRow::Connection { index, depth }
    }

    #[test]
    fn folders_come_first_then_connections() {
        let rows = panel_rows(&folders(&[]), &[]);

        assert_eq!(
            rows,
            [
                folder_row(0, 0),
                folder_row(1, 1),
                connection_row(1, 2),
                connection_row(0, 1),
                folder_row(2, 0),
                connection_row(2, 0),
            ]
        );
    }

    #[test]
    fn closed_folder_hides_everything_below() {
        assert_eq!(
            panel_rows(&folders(&[0]), &[]),
            [folder_row(0, 0), folder_row(2, 0), connection_row(2, 0)]
        );
        assert_eq!(
            panel_rows(&folders(&[1]), &[]),
            [
                folder_row(0, 0),
                folder_row(1, 1),
                connection_row(0, 1),
                folder_row(2, 0),
                connection_row(2, 0),
            ]
        );
    }

    /// 폴더 안 연결의 트리 행은 연결 행 깊이만큼 더 들여쓴다. 접은 폴더 안이면 트리도 숨긴다.
    #[test]
    fn tree_under_folder_is_indented() {
        let tree = schemas();
        let (audit, public) = (schema(&tree, "audit"), schema(&tree, "public"));
        let expanded = keys(&[TreeKey::Live]);
        let lives = [live(
            LiveRow::Saved(1),
            &tree,
            CatalogStatus::Open,
            &expanded,
        )];

        let rows = panel_rows(&folders(&[]), &lives);

        assert_eq!(rows[2], connection_row(1, 2));
        assert_eq!(rows[3..5], [node(audit, 3), node(public, 3)]);
        assert_eq!(rows[5], connection_row(0, 1));
        assert_eq!(panel_rows(&folders(&[1]), &lives).len(), 5, "트리도 숨긴다");

        let lost = [live(
            LiveRow::Saved(0),
            &tree,
            CatalogStatus::Lost("끊김"),
            &expanded,
        )];
        let rows = panel_rows(&folders(&[]), &lost);
        assert_eq!(rows[4], PanelRow::TreeStatus { live: 0, depth: 2 });
        assert_eq!(rows[5], node_in(0, audit, 2));
    }

    #[test]
    fn probes_stay_first() {
        let tree = schemas();
        let collapsed = keys(&[]);
        let lives = [live(
            LiveRow::Probe(0),
            &tree,
            CatalogStatus::Open,
            &collapsed,
        )];

        let rows = panel_rows(&folders(&[0]), &lives);

        assert_eq!(rows[0], PanelRow::Probe { index: 0 });
        assert_eq!(rows[1], folder_row(0, 0));
    }

    #[test]
    fn right_expands_folder_then_enters() {
        let closed = folders(&[0]);
        let open = folders(&[]);
        let rows_closed = panel_rows(&closed, &[]);
        let rows_open = panel_rows(&open, &[]);

        assert_eq!(
            navigate(&rows_closed, Some(0), NavKey::Right, &[], &closed),
            Nav::ExpandFolder(0)
        );
        assert_eq!(
            navigate(&rows_open, Some(0), NavKey::Right, &[], &open),
            Nav::Select(1)
        );
        let empty = Layout {
            folders: vec![FolderSlot {
                parent: None,
                fold: FolderFold::Open,
            }],
            connections: vec![None],
        };
        let rows_empty = panel_rows(&empty, &[]);
        assert_eq!(
            navigate(&rows_empty, Some(0), NavKey::Right, &[], &empty),
            Nav::Stay,
            "빈 폴더는 들어갈 자식이 없다"
        );
    }

    #[test]
    fn left_collapses_folder_then_goes_up() {
        let open = folders(&[]);
        let rows = panel_rows(&open, &[]);
        // [폴더 0, 폴더 1, 연결 1, 연결 0, 폴더 2, 연결 2]

        assert_eq!(
            navigate(&rows, Some(1), NavKey::Left, &[], &open),
            Nav::CollapseFolder(1)
        );
        assert_eq!(
            navigate(&rows, Some(2), NavKey::Left, &[], &open),
            Nav::Select(1),
            "연결의 ←는 든 폴더로"
        );
        assert_eq!(
            navigate(&rows, Some(3), NavKey::Left, &[], &open),
            Nav::Select(0)
        );
        let closed = folders(&[1]);
        let rows = panel_rows(&closed, &[]);
        assert_eq!(
            navigate(&rows, Some(1), NavKey::Left, &[], &closed),
            Nav::Select(0),
            "접힌 폴더의 ←는 위 폴더로"
        );
        assert_eq!(
            navigate(&rows, Some(0), NavKey::Left, &[], &closed),
            Nav::CollapseFolder(0)
        );
    }

    #[test]
    fn detail_texts() {
        assert_eq!(relation_kind_text(RelationKind::Table), "테이블");
        assert_eq!(
            relation_kind_text(RelationKind::PartitionedTable),
            "파티션 테이블"
        );
        assert_eq!(relation_kind_text(RelationKind::View), "뷰");
        assert_eq!(
            relation_kind_text(RelationKind::MaterializedView),
            "구체화 뷰"
        );
        assert_eq!(
            relation_kind_text(RelationKind::ForeignTable),
            "외부 테이블"
        );
        assert_eq!(
            column_detail_text("int8", Nullability::NotNull, ColumnKey::Primary),
            "int8 · PK"
        );
        assert_eq!(
            column_detail_text("text", Nullability::NotNull, ColumnKey::Plain),
            "text · NOT NULL"
        );
        assert_eq!(
            column_detail_text("text", Nullability::Nullable, ColumnKey::Plain),
            "text"
        );
    }

    /// 폴더는 펼칠 수 있고, 그 안의 객체는 펼칠 수 없다.
    #[test]
    fn folders_expand_and_objects_do_not() {
        let mut tree = CatalogTree::new();
        tree.set_groups(GroupTable::read(|parent| match parent {
            GroupParent::Schema => &[ObjectGroup::Sequences],
            GroupParent::Relation(_) => &[],
        }));
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Schemas(vec![SchemaInfo {
                name: "public".into(),
            }])),
        });
        let public = load_public(&mut tree, &["users"]);
        let (sequences, users) = (
            tree.children(Parent::Node(public))[0],
            tree.children(Parent::Node(public))[1],
        );
        let (id, _) = tree.request(Parent::Node(sequences)).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Objects(vec![ObjectInfo {
                name: Some("users_id_seq".into()),
                detail: ObjectDetail::Sequence,
            }])),
        });
        let sequence = tree.children(Parent::Node(sequences))[0];
        let expanded = keys(&[
            TreeKey::Live,
            TreeKey::Node(public),
            TreeKey::Node(sequences),
        ]);

        let rows = panel_rows(
            &Layout::flat(1),
            &[live(
                LiveRow::Saved(0),
                &tree,
                CatalogStatus::Open,
                &expanded,
            )],
        );

        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                node(public, 1),
                node(sequences, 2),
                PanelRow::Node {
                    live: 0,
                    id: sequence,
                    depth: 3,
                    fold: Fold::Leaf
                },
                node(users, 2),
            ]
        );
    }

    fn cols(names: &[&str]) -> Box<[Box<str>]> {
        names.iter().map(|name| (*name).into()).collect()
    }

    #[test]
    fn folder_routine_and_index_texts() {
        assert_eq!(group_text(ObjectGroup::Functions), "함수");
        assert_eq!(group_text(ObjectGroup::Procedures), "프로시저");
        assert_eq!(group_text(ObjectGroup::Sequences), "시퀀스");
        assert_eq!(group_text(ObjectGroup::Constraints), "제약");
        assert_eq!(group_text(ObjectGroup::Indexes), "인덱스");
        assert_eq!(group_text(ObjectGroup::Triggers), "트리거");

        let routine = |kind, arguments: &str| ObjectDetail::Routine {
            kind,
            arguments: arguments.into(),
        };
        let text = |detail: ObjectDetail| object_detail_text(&detail);
        assert_eq!(
            text(routine(RoutineKind::Function, "a integer, b text")).as_deref(),
            Some("(a integer, b text)")
        );
        assert_eq!(
            text(routine(RoutineKind::Function, "")).as_deref(),
            Some("()")
        );
        assert_eq!(
            text(routine(RoutineKind::Aggregate, "numeric")).as_deref(),
            Some("(numeric) · 집계")
        );
        assert_eq!(
            text(routine(RoutineKind::Window, "")).as_deref(),
            Some("() · 윈도")
        );
        assert_eq!(
            text(routine(RoutineKind::Procedure, "IN n integer")).as_deref(),
            Some("(IN n integer)")
        );
        assert_eq!(text(ObjectDetail::Sequence), None);

        let index = |key, columns: &[&str]| ObjectDetail::Index {
            key,
            columns: cols(columns),
        };
        assert_eq!(
            text(index(IndexKey::Primary, &["id"])).as_deref(),
            Some("기본 키 (id)")
        );
        assert_eq!(
            text(index(IndexKey::Unique, &["a", "lower(b)"])).as_deref(),
            Some("고유 (a, lower(b))")
        );
        assert_eq!(text(index(IndexKey::Plain, &["a"])).as_deref(), Some("(a)"));
    }

    #[test]
    fn constraint_and_trigger_texts() {
        let text = |detail: ObjectDetail| object_detail_text(&detail);
        let constraint = |kind, columns: &[&str]| ObjectDetail::Constraint {
            kind,
            columns: cols(columns),
        };
        assert_eq!(
            text(constraint(ConstraintKind::PrimaryKey, &["a", "b"])).as_deref(),
            Some("기본 키 (a, b)")
        );
        assert_eq!(
            text(constraint(ConstraintKind::Unique, &["code"])).as_deref(),
            Some("고유 (code)")
        );
        assert_eq!(
            text(constraint(
                ConstraintKind::ForeignKey(ForeignTarget {
                    schema: "app".into(),
                    relation: "parent".into(),
                    columns: cols(&["x", "y"]),
                }),
                &["a", "b"]
            ))
            .as_deref(),
            Some("외래 키 (a, b) → app.parent")
        );
        assert_eq!(
            text(constraint(ConstraintKind::Check, &["a"])).as_deref(),
            Some("검사")
        );
        assert_eq!(
            text(constraint(ConstraintKind::Exclusion, &[])).as_deref(),
            Some("배제")
        );

        let trigger = |timing, events: &[TriggerEvent]| ObjectDetail::Trigger {
            timing,
            events: events.into(),
        };
        assert_eq!(
            text(trigger(
                TriggerTiming::Before,
                &[TriggerEvent::Insert, TriggerEvent::Update]
            ))
            .as_deref(),
            Some("BEFORE INSERT, UPDATE")
        );
        assert_eq!(
            text(trigger(TriggerTiming::InsteadOf, &[TriggerEvent::Delete])).as_deref(),
            Some("INSTEAD OF DELETE")
        );
        assert_eq!(
            text(trigger(TriggerTiming::After, &[TriggerEvent::Truncate])).as_deref(),
            Some("AFTER TRUNCATE")
        );
        assert_eq!(
            text(trigger(TriggerTiming::After, &[])).as_deref(),
            Some("AFTER"),
            "때만 아는 트리거"
        );
    }

    #[test]
    fn changed_span_keeps_common_ends() {
        let a = PanelRow::Connection { index: 0, depth: 0 };
        let b = PanelRow::Connection { index: 1, depth: 0 };
        let c = PanelRow::Connection { index: 2, depth: 0 };
        let x = PanelRow::TreeStatus { live: 0, depth: 1 };

        assert_eq!(changed_span(&[a, b, c], &[a, x, x, b, c]), (1..1, 2));
        assert_eq!(changed_span(&[a, x, x, b, c], &[a, b, c]), (1..3, 0));
        assert_eq!(changed_span(&[a, b], &[a, b]), (2..2, 0));
        assert_eq!(changed_span(&[], &[a, b]), (0..0, 2));
        assert_eq!(changed_span(&[a, a], &[a]), (1..2, 0));
    }

    /// 찾기 글 `text`로 `lives`를 거른다. 연결 이름은 `connections`, 폴더 이름은 `folders`(자리 순서)다.
    fn found(
        layout: &Layout,
        lives: &[LiveTree<'_>],
        (folders, connections): (&[&str], &[&str]),
        text: &str,
    ) -> Vec<PanelRow> {
        found_all(layout, lives, (folders, connections), text).rows
    }

    fn found_all(
        layout: &Layout,
        lives: &[LiveTree<'_>],
        (folders, connections): (&[&str], &[&str]),
        text: &str,
    ) -> Found {
        let query = SearchQuery::new(text).expect("빈 찾기 글이 아니다");
        search_rows(
            layout,
            lives,
            |row| match row {
                PanelRow::Folder { index, .. } => folders.get(index).copied(),
                PanelRow::Connection { index, .. } => connections.get(index).copied(),
                _ => None,
            },
            &query,
        )
    }

    fn leaf(id: NodeId, depth: usize) -> PanelRow {
        PanelRow::Node {
            live: 0,
            id,
            depth,
            fold: Fold::Leaf,
        }
    }

    /// 이름이 맞는 행과 그 조상만 남는다. 맞지 않는 형제와 다른 연결은 빠진다.
    #[test]
    fn search_keeps_matches_and_ancestors() {
        let mut tree = schemas();
        let public = load_public(&mut tree, &["orders", "users", "order_items"]);
        let children = tree.children(Parent::Node(public)).to_vec();
        let expanded = keys(&[TreeKey::Live, TreeKey::Node(public)]);
        let lives = [live(
            LiveRow::Saved(1),
            &tree,
            CatalogStatus::Open,
            &expanded,
        )];

        let found = found_all(&Layout::flat(2), &lives, (&[], &["local", "prod"]), "order");

        assert_eq!(
            found,
            Found {
                rows: vec![
                    PanelRow::Connection { index: 1, depth: 0 },
                    node(public, 1),
                    node(children[0], 2),
                    node(children[2], 2),
                ],
                first_match: Some(2),
            }
        );
        assert_eq!(
            found_all(&Layout::flat(2), &lives, (&[], &["local", "prod"]), "zzz"),
            Found {
                rows: Vec::new(),
                first_match: None
            }
        );
    }

    /// 접은 연결, 접은 노드, 접은 폴더 안이라도 불러온 노드면 찾는다. 펼침은 바뀌지 않는다.
    #[test]
    fn search_reveals_collapsed_loaded_nodes() {
        let mut tree = schemas();
        let public = load_public(&mut tree, &["orders", "users"]);
        let users = tree.children(Parent::Node(public))[1];
        let collapsed = keys(&[]);
        let layout = Layout {
            folders: vec![FolderSlot {
                parent: None,
                fold: FolderFold::Closed,
            }],
            connections: vec![None, Some(0)],
        };
        let lives = [live(
            LiveRow::Saved(1),
            &tree,
            CatalogStatus::Open,
            &collapsed,
        )];

        let rows = found(&layout, &lives, (&["운영"], &["local", "prod"]), "users");

        assert_eq!(
            rows,
            [
                PanelRow::Folder { index: 0, depth: 0 },
                PanelRow::Connection { index: 1, depth: 1 },
                node(public, 2),
                node(users, 3),
            ]
        );
        assert_eq!(
            panel_rows(&layout, &lives),
            [
                PanelRow::Folder { index: 0, depth: 0 },
                PanelRow::Connection { index: 0, depth: 0 },
            ],
            "찾은 뒤에도 접힌 그대로다"
        );
    }

    /// 불러오는 중·실패·빈 자리·트리 상태 행은 찾기 결과에 없고, 불러온 적 없는 자리는 찾지 않는다.
    #[test]
    fn search_ignores_unloaded_and_placeholders() {
        let mut tree = schemas();
        let (audit, public) = (schema(&tree, "audit"), schema(&tree, "public"));
        let (id, _) = tree.request(Parent::Node(audit)).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Err(QueryError::Cancelled),
        });
        tree.request(Parent::Node(public)).unwrap();
        let expanded = keys(&[TreeKey::Live, TreeKey::Node(audit), TreeKey::Node(public)]);
        let lost = live(
            LiveRow::Saved(0),
            &tree,
            CatalogStatus::Lost("closed"),
            &expanded,
        );
        assert!(
            panel_rows(&Layout::flat(1), &[lost])
                .iter()
                .any(|row| matches!(row, PanelRow::TreeStatus { .. })),
            "펼친 목록에는 상태 행이 있다"
        );

        let rows = found(&Layout::flat(1), &[lost], (&[], &["db"]), "u");

        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0, depth: 0 },
                node(audit, 1),
                node(public, 1),
            ]
        );
        let unavailable = live(
            LiveRow::Saved(0),
            &tree,
            CatalogStatus::Unavailable("refused"),
            &expanded,
        );
        assert_eq!(
            found(&Layout::flat(1), &[unavailable], (&[], &["db"]), "u"),
            [],
            "열지 못한 트리는 찾지 않는다"
        );
        assert_eq!(
            found(&Layout::flat(1), &[lost], (&[], &["db"]), "불러"),
            [],
            "상태 행의 화면 글(불러오는 중, 불러오지 못했다)로 맞추지 않는다"
        );
    }

    /// 대소문자를 가리지 않고, 한글 이름도 찾는다. 앞뒤 공백은 뺀다.
    #[test]
    fn search_is_case_insensitive() {
        let mut tree = schemas();
        let public = load_public(&mut tree, &["ORDERS", "주문_내역", "Users"]);
        let children = tree.children(Parent::Node(public)).to_vec();
        let expanded = keys(&[]);
        let lives = [live(
            LiveRow::Saved(0),
            &tree,
            CatalogStatus::Open,
            &expanded,
        )];
        let last = |text: &str| {
            found(&Layout::flat(1), &lives, (&[], &["db"]), text)
                .last()
                .copied()
        };

        assert_eq!(last("orders"), Some(node(children[0], 2)));
        assert_eq!(last("  oRdErS "), Some(node(children[0], 2)));
        assert_eq!(last("USERS"), Some(node(children[2], 2)));
        assert_eq!(last("주문"), Some(node(children[1], 2)));
        assert_eq!(SearchQuery::new("  "), None, "공백뿐이면 찾지 않는다");
    }

    /// 폴더와 연결도 이름으로 찾는다. 맞는 폴더의 안은 맞지 않으면 남기지 않는다.
    #[test]
    fn search_matches_folders_and_connections() {
        let layout = Layout {
            folders: vec![
                FolderSlot {
                    parent: None,
                    fold: FolderFold::Open,
                },
                FolderSlot {
                    parent: None,
                    fold: FolderFold::Closed,
                },
                FolderSlot {
                    parent: Some(1),
                    fold: FolderFold::Open,
                },
            ],
            connections: vec![Some(0), Some(2), None],
        };
        let names: (&[&str], &[&str]) = (&["운영", "개발", "팀"], &["prod-db", "dev-db", "local"]);

        assert_eq!(
            found(&layout, &[], names, "개발"),
            [PanelRow::Folder { index: 1, depth: 0 }]
        );
        assert_eq!(
            found(&layout, &[], names, "DB"),
            [
                PanelRow::Folder { index: 0, depth: 0 },
                PanelRow::Connection { index: 0, depth: 1 },
                PanelRow::Folder { index: 1, depth: 0 },
                PanelRow::Folder { index: 2, depth: 1 },
                PanelRow::Connection { index: 1, depth: 2 },
            ]
        );
        assert_eq!(
            found(&layout, &[], names, "loc"),
            [PanelRow::Connection { index: 2, depth: 0 }]
        );
    }

    /// 묶음 폴더와 이름 없는 객체는 화면 글로 맞추지 않고, 안의 객체가 맞을 때 조상으로만 남는다.
    #[test]
    fn empty_group_folder_kept_only_as_ancestor() {
        let mut tree = CatalogTree::new();
        tree.set_groups(GroupTable::read(|parent| match parent {
            GroupParent::Schema => &[ObjectGroup::Constraints],
            GroupParent::Relation(_) => &[],
        }));
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Schemas(vec![SchemaInfo {
                name: "public".into(),
            }])),
        });
        let public = load_public(&mut tree, &[]);
        let group = tree.children(Parent::Node(public))[0];
        let (id, _) = tree.request(Parent::Node(group)).unwrap();
        let constraint = |name: Option<&str>, kind| ObjectInfo {
            name: name.map(Into::into),
            detail: ObjectDetail::Constraint {
                kind,
                columns: cols(&["a"]),
            },
        };
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Objects(vec![
                constraint(Some("users_pk"), ConstraintKind::PrimaryKey),
                constraint(None, ConstraintKind::Check),
            ])),
        });
        let named = tree.children(Parent::Node(group))[0];
        let expanded = keys(&[]);
        let lives = [live(
            LiveRow::Saved(0),
            &tree,
            CatalogStatus::Open,
            &expanded,
        )];
        let search = |text: &str| found(&Layout::flat(1), &lives, (&[], &["db"]), text);

        assert_eq!(search(group_text(ObjectGroup::Constraints)), []);
        assert_eq!(search("검사"), [], "이름 없는 제약의 화면 글");
        assert_eq!(
            search("pk"),
            [
                PanelRow::Connection { index: 0, depth: 0 },
                node(public, 1),
                node(group, 2),
                leaf(named, 3),
            ]
        );
    }

    /// 다른 DB 폴더(#161)는 펼칠 수 있고 그 안의 DB는 펼칠 수 없다. DB는 이름으로 찾고, 폴더는 화면 글로 찾지 않는다.
    #[test]
    fn other_databases_are_leaves_found_by_name() {
        let mut tree = CatalogTree::new();
        tree.set_other_databases(OtherDatabases::Listed);
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Schemas(vec![SchemaInfo {
                name: "public".into(),
            }])),
        });
        let (folder, public) = (
            tree.children(Parent::Root)[0],
            tree.children(Parent::Root)[1],
        );
        let (id, _) = tree.request(Parent::Node(folder)).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Databases(vec![DatabaseInfo {
                name: "sales".into(),
            }])),
        });
        let sales = tree.children(Parent::Node(folder))[0];
        let expanded = keys(&[TreeKey::Live, TreeKey::Node(folder)]);
        let lives = [live(
            LiveRow::Saved(0),
            &tree,
            CatalogStatus::Open,
            &expanded,
        )];
        let search = |text: &str| found(&Layout::flat(1), &lives, (&[], &["db"]), text);

        assert_eq!(
            panel_rows(&Layout::flat(1), &lives),
            [
                PanelRow::Connection { index: 0, depth: 0 },
                node(folder, 1),
                leaf(sales, 2),
                node(public, 1),
            ]
        );
        assert_eq!(
            search("sal"),
            [
                PanelRow::Connection { index: 0, depth: 0 },
                node(folder, 1),
                leaf(sales, 2),
            ]
        );
        assert_eq!(search("데이터베이스"), []);
    }

    /// 찾기 결과에서 →는 자식으로, ←는 부모로만 간다. 펼치거나 접지 않는다.
    #[test]
    fn found_rows_move_without_folding() {
        let rows = [
            PanelRow::Folder { index: 0, depth: 0 },
            PanelRow::Connection { index: 0, depth: 1 },
            PanelRow::Connection { index: 1, depth: 0 },
        ];

        assert_eq!(navigate_found(&rows, None, NavKey::Down), Nav::Select(0));
        assert_eq!(
            navigate_found(&rows, Some(0), NavKey::Right),
            Nav::Select(1)
        );
        assert_eq!(navigate_found(&rows, Some(1), NavKey::Right), Nav::Stay);
        assert_eq!(navigate_found(&rows, Some(1), NavKey::Left), Nav::Select(0));
        assert_eq!(navigate_found(&rows, Some(0), NavKey::Left), Nav::Stay);
        assert_eq!(navigate_found(&rows, Some(2), NavKey::Right), Nav::Stay);
        assert_eq!(navigate_found(&rows, Some(1), NavKey::End), Nav::Select(2));
        assert_eq!(navigate_found(&[], None, NavKey::Down), Nav::Stay);
    }

    /// 측정용: 관계 1만 개 스키마와 열 5만 개를 불러 둔 트리에서 찾기 한 번의 시간(#85, 판정 16.7 ms 안).
    /// `cargo test -p dadb-app --release -- --ignored search_ten_thousand_relations_time --nocapture`
    #[test]
    #[ignore = "측정용: 관계 1만 개와 열 5만 개 찾기(release로 돌린다)"]
    fn search_ten_thousand_relations_time() {
        let mut tree = schemas();
        let names: Vec<String> = (0..10_000).map(|i| format!("t{i:05}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let public = load_public(&mut tree, &refs);
        let relations = tree.children(Parent::Node(public)).to_vec();
        for relation in relations.iter().take(10_000 / 2) {
            let (id, _) = tree.request(Parent::Node(*relation)).unwrap();
            tree.apply(CatalogEvent {
                id,
                result: Ok(Loaded::Columns(
                    (0..10)
                        .map(|i| dadb_core::ColumnMeta {
                            name: format!("c{i}").into(),
                            type_name: "int4".into(),
                            nullability: Nullability::Nullable,
                            key: ColumnKey::Plain,
                            fill: dadb_core::ColumnFill::Client,
                        })
                        .collect(),
                )),
            });
        }
        let expanded = keys(&[TreeKey::Live]);
        let lives = [live(
            LiveRow::Saved(0),
            &tree,
            CatalogStatus::Open,
            &expanded,
        )];

        let mut times = Vec::new();
        for _ in 0..20 {
            let start = std::time::Instant::now();
            let rows = found(&Layout::flat(10), &lives, (&[], &[]), "t0999");
            times.push(start.elapsed());
            assert_eq!(rows.len(), 1 + 1 + 10);
        }
        times.sort();
        println!(
            "관계 1만 개·열 5만 개 찾기: 중앙값 {:?}, 최대 {:?}",
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }

    /// 측정용: 관계 1만 개를 펼친 행 목록을 만드는 시간.
    /// `cargo test -p dadb-app --release -- --ignored ten_thousand_relation_rows_time --nocapture`
    #[test]
    #[ignore = "측정용: 관계 1만 개 행 목록 만들기(release로 돌린다)"]
    fn ten_thousand_relation_rows_time() {
        let mut tree = schemas();
        let names: Vec<String> = (0..10_000).map(|i| format!("t{i:05}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let public = load_public(&mut tree, &refs);
        let expanded = keys(&[TreeKey::Live, TreeKey::Node(public)]);

        let mut times = Vec::new();
        for _ in 0..20 {
            let start = std::time::Instant::now();
            let rows = panel_rows(
                &Layout::flat(10),
                &[live(
                    LiveRow::Saved(0),
                    &tree,
                    CatalogStatus::Open,
                    &expanded,
                )],
            );
            times.push(start.elapsed());
            assert_eq!(rows.len(), 10 + 2 + 10_000);
        }
        times.sort();
        println!(
            "관계 1만 개 행 목록: 중앙값 {:?}, 최대 {:?}",
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}
