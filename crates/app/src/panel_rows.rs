//! 왼쪽 패널 목록의 행. 저장된 연결 행과, 연결된 행 아래의 스키마 트리 행을 한 목록으로 만든다. I/O와
//! GPUI가 없는 순수 함수다.
//!
//! 행은 번호(`NodeId`, 연결 목록 번호)만 든다. 이름은 그릴 때 저장소에서 읽는다. 관계가 1만 개인 스키마를
//! 펼쳐도 이름을 복제하지 않는다.

use std::collections::HashSet;
use std::ops::Range;

use dadb_core::{ColumnKey, Nullability, RelationKind};

use crate::catalog_model::CatalogStatus;
use crate::catalog_tree::{CatalogTree, LoadState, NodeId, NodeKind, Parent};

/// 펼칠 수 있는 것. 연결된 행(트리 전체)과 스키마·관계 노드다.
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

/// 연결된 행. 저장된 연결이면 목록 번호, 측정 모드 연결(목록에 없음)이면 `Probe`다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveRow {
    Saved(usize),
    Probe,
}

/// 패널 목록의 행 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelRow {
    /// 저장된 연결(목록 번호)
    Connection { index: usize },
    /// 측정 모드 연결
    Probe,
    /// 트리 노드. 깊이는 스키마 1, 관계 2, 열 3이다.
    Node {
        id: NodeId,
        depth: usize,
        expandable: bool,
    },
    /// 펼친 자리의 자식을 불러오는 중
    Loading { parent: Parent, depth: usize },
    /// 펼친 자리의 자식을 불러오지 못했다. 원인은 그릴 때 저장소에서 읽는다.
    Failed { parent: Parent, depth: usize },
    /// 펼친 자리에 자식이 없다.
    Empty { parent: Parent, depth: usize },
    /// 트리 연결을 열지 못했거나 끊겼다.
    TreeStatus,
}

impl PanelRow {
    /// 들여쓰기 깊이. 연결 행은 0이다.
    pub fn depth(self) -> usize {
        match self {
            Self::Connection { .. } | Self::Probe => 0,
            Self::TreeStatus => 1,
            Self::Node { depth, .. }
            | Self::Loading { depth, .. }
            | Self::Failed { depth, .. }
            | Self::Empty { depth, .. } => depth,
        }
    }

    /// 이 행을 펼칠 수 있으면 그 열쇠.
    pub fn tree_key(self, live: Option<LiveRow>) -> Option<TreeKey> {
        match self {
            Self::Connection { index } if live == Some(LiveRow::Saved(index)) => {
                Some(TreeKey::Live)
            }
            Self::Probe if live == Some(LiveRow::Probe) => Some(TreeKey::Live),
            Self::Node {
                id,
                expandable: true,
                ..
            } => Some(TreeKey::Node(id)),
            _ => None,
        }
    }
}

/// 패널 목록의 행을 만든다.
///
/// - 측정 모드 연결이면 `Probe` 행이 맨 앞이다.
/// - 연결된 행이 펼쳐져 있으면(`TreeKey::Live`) 그 바로 뒤에 트리가 온다. 트리 연결을 열지 못했거나
///   끊겼으면 트리 맨 앞에 `TreeStatus` 행을 둔다. 열지 못했으면 그 행뿐이다.
/// - 펼친 자리는 상태에 따라 자식 행, `Loading`, `Failed`, `Empty` 가운데 하나를 그 아래에 둔다.
pub fn panel_rows(
    connections: usize,
    live: Option<LiveRow>,
    tree: Option<(&CatalogTree, CatalogStatus<'_>)>,
    expanded: &HashSet<TreeKey>,
) -> Vec<PanelRow> {
    let mut rows = Vec::with_capacity(connections + 1);
    let push_tree = |rows: &mut Vec<PanelRow>| {
        let Some((tree, status)) = tree else {
            return;
        };
        if !expanded.contains(&TreeKey::Live) {
            return;
        }
        match status {
            CatalogStatus::Connecting | CatalogStatus::Open => {}
            CatalogStatus::Unavailable(_) => {
                rows.push(PanelRow::TreeStatus);
                return;
            }
            CatalogStatus::Lost(_) => rows.push(PanelRow::TreeStatus),
        }
        push_children(rows, tree, Parent::Root, 1, expanded);
    };
    if live == Some(LiveRow::Probe) {
        rows.push(PanelRow::Probe);
        push_tree(&mut rows);
    }
    for index in 0..connections {
        rows.push(PanelRow::Connection { index });
        if live == Some(LiveRow::Saved(index)) {
            push_tree(&mut rows);
        }
    }
    rows
}

fn push_children(
    rows: &mut Vec<PanelRow>,
    tree: &CatalogTree,
    parent: Parent,
    depth: usize,
    expanded: &HashSet<TreeKey>,
) {
    match tree.state(parent) {
        // 펼쳤는데 아직 요청하지 않은 자리는 잠깐 생긴다(펼친 직후). 불러오는 중으로 보인다.
        LoadState::NotLoaded | LoadState::Loading(_) => {
            rows.push(PanelRow::Loading { parent, depth });
        }
        // 새로고침이 실패했으면 불러온 자식이 남아 있어 실패 행 뒤에 그대로 보인다.
        LoadState::Failed(_) => {
            rows.push(PanelRow::Failed { parent, depth });
            push_nodes(rows, tree, parent, depth, expanded);
        }
        LoadState::Loaded | LoadState::Refreshing(_) | LoadState::Stale => {
            if tree.children(parent).is_empty() {
                rows.push(PanelRow::Empty { parent, depth });
            }
            push_nodes(rows, tree, parent, depth, expanded);
        }
    }
}

fn push_nodes(
    rows: &mut Vec<PanelRow>,
    tree: &CatalogTree,
    parent: Parent,
    depth: usize,
    expanded: &HashSet<TreeKey>,
) {
    for &id in tree.children(parent) {
        let expandable = !matches!(tree.node(id).kind, NodeKind::Column { .. });
        rows.push(PanelRow::Node {
            id,
            depth,
            expandable,
        });
        if expandable && expanded.contains(&TreeKey::Node(id)) {
            push_children(rows, tree, Parent::Node(id), depth + 1, expanded);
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
    Expand(TreeKey),
    Collapse(TreeKey),
    Stay,
}

/// 목록 키보드 이동(수행계획서 3.6절).
///
/// - 위·아래는 한 칸, Home·End는 처음과 끝이다. 고른 행이 없으면 첫 행을 고른다.
/// - →는 접힌 행을 펼치고, 펼친 행에서는 첫 자식으로 간다. 펼칠 수 없는 행(연결되지 않은 연결, 열,
///   자리표시)에서는 아무것도 하지 않는다. 연결하지 않는다.
/// - ←는 펼친 행을 접고, 접힌 행에서는 부모로 간다.
pub fn navigate(
    rows: &[PanelRow],
    selected: Option<usize>,
    key: NavKey,
    expanded: &HashSet<TreeKey>,
    live: Option<LiveRow>,
) -> Nav {
    let Some(last) = rows.len().checked_sub(1) else {
        return Nav::Stay;
    };
    let Some(current) = selected.filter(|ix| *ix <= last) else {
        return Nav::Select(0);
    };
    let row = rows[current];
    match key {
        NavKey::Up => Nav::Select(current.saturating_sub(1)),
        NavKey::Down => Nav::Select((current + 1).min(last)),
        NavKey::Home => Nav::Select(0),
        NavKey::End => Nav::Select(last),
        NavKey::Right => match row.tree_key(live) {
            Some(key) if !expanded.contains(&key) => Nav::Expand(key),
            Some(_) => match rows.get(current + 1) {
                Some(next) if next.depth() > row.depth() => Nav::Select(current + 1),
                _ => Nav::Stay,
            },
            None => Nav::Stay,
        },
        NavKey::Left => match row.tree_key(live) {
            Some(key) if expanded.contains(&key) => Nav::Collapse(key),
            _ => rows[..current]
                .iter()
                .rposition(|above| above.depth() < row.depth())
                .map_or(Nav::Stay, Nav::Select),
        },
    }
}

/// 관계 종류의 화면 문구.
pub fn relation_kind_text(kind: RelationKind) -> &'static str {
    match kind {
        RelationKind::Table => "테이블",
        RelationKind::PartitionedTable => "파티션 테이블",
        RelationKind::View => "뷰",
        RelationKind::MaterializedView => "구체화 뷰",
        RelationKind::ForeignTable => "외부 테이블",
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

    use dadb_core::{ColumnKey, Nullability, QueryError, RelationInfo, RelationKind, SchemaInfo};

    use super::{
        LiveRow, Nav, NavKey, PanelRow, TreeKey, changed_span, column_detail_text, navigate,
        panel_rows, relation_kind_text,
    };
    use crate::catalog_model::CatalogStatus;
    use crate::catalog_session::{CatalogEvent, Loaded};
    use crate::catalog_tree::{CatalogTree, NodeId, Parent};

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

    fn node(id: NodeId, depth: usize) -> PanelRow {
        PanelRow::Node {
            id,
            depth,
            expandable: true,
        }
    }

    #[test]
    fn rows_put_tree_under_live_connection() {
        let tree = schemas();
        let (audit, public) = (schema(&tree, "audit"), schema(&tree, "public"));

        let rows = panel_rows(
            3,
            Some(LiveRow::Saved(1)),
            Some((&tree, CatalogStatus::Open)),
            &keys(&[TreeKey::Live]),
        );

        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0 },
                PanelRow::Connection { index: 1 },
                node(audit, 1),
                node(public, 1),
                PanelRow::Connection { index: 2 },
            ]
        );
    }

    #[test]
    fn collapsed_live_connection_hides_tree() {
        let tree = schemas();

        let rows = panel_rows(
            3,
            Some(LiveRow::Saved(1)),
            Some((&tree, CatalogStatus::Open)),
            &keys(&[]),
        );

        assert_eq!(rows, [0, 1, 2].map(|index| PanelRow::Connection { index }));
    }

    #[test]
    fn placeholder_rows_follow_state() {
        let mut tree = schemas();
        let public = schema(&tree, "public");
        let expanded = keys(&[TreeKey::Live, TreeKey::Node(public)]);
        let under_public = |tree: &CatalogTree| {
            panel_rows(
                1,
                Some(LiveRow::Saved(0)),
                Some((tree, CatalogStatus::Open)),
                &expanded,
            )
            .last()
            .copied()
        };

        let (id, _) = tree.request(Parent::Node(public)).unwrap();
        assert_eq!(
            under_public(&tree),
            Some(PanelRow::Loading {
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
                parent: Parent::Node(public),
                depth: 2
            })
        );
    }

    #[test]
    fn probe_row_comes_first() {
        let tree = schemas();
        let (audit, public) = (schema(&tree, "audit"), schema(&tree, "public"));

        let rows = panel_rows(
            1,
            Some(LiveRow::Probe),
            Some((&tree, CatalogStatus::Open)),
            &keys(&[TreeKey::Live]),
        );

        assert_eq!(
            rows,
            [
                PanelRow::Probe,
                node(audit, 1),
                node(public, 1),
                PanelRow::Connection { index: 0 },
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

        let rows = panel_rows(
            1,
            Some(LiveRow::Saved(0)),
            Some((&tree, CatalogStatus::Lost("closed"))),
            &keys(&[TreeKey::Live, TreeKey::Node(public)]),
        );

        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0 },
                PanelRow::TreeStatus,
                node(audit, 1),
                node(public, 1),
                PanelRow::Failed {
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

        let rows = panel_rows(
            1,
            Some(LiveRow::Saved(0)),
            Some((&tree, CatalogStatus::Open)),
            &keys(&[TreeKey::Live, TreeKey::Node(public)]),
        );

        assert_eq!(
            rows,
            [
                PanelRow::Connection { index: 0 },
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
            1,
            Some(LiveRow::Saved(0)),
            Some((&empty, CatalogStatus::Unavailable("refused"))),
            &expanded,
        );
        let lost = panel_rows(
            1,
            Some(LiveRow::Saved(0)),
            Some((&tree, CatalogStatus::Lost("closed"))),
            &expanded,
        );

        assert_eq!(
            unavailable,
            [PanelRow::Connection { index: 0 }, PanelRow::TreeStatus]
        );
        assert_eq!(
            lost,
            [
                PanelRow::Connection { index: 0 },
                PanelRow::TreeStatus,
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
            }])),
        });
        let column = tree.children(Parent::Node(users))[0];

        let rows = panel_rows(
            1,
            Some(LiveRow::Saved(0)),
            Some((&tree, CatalogStatus::Open)),
            &keys(&[TreeKey::Live, TreeKey::Node(public), TreeKey::Node(users)]),
        );

        assert_eq!(
            rows.last(),
            Some(&PanelRow::Node {
                id: column,
                depth: 3,
                expandable: false
            })
        );
    }

    #[test]
    fn navigation_moves_expands_and_climbs() {
        let mut tree = schemas();
        let audit = schema(&tree, "audit");
        let public = load_public(&mut tree, &["orders", "users"]);
        let live = Some(LiveRow::Saved(0));
        let collapsed = keys(&[TreeKey::Live]);
        let open = keys(&[TreeKey::Live, TreeKey::Node(public)]);
        let rows_collapsed = panel_rows(2, live, Some((&tree, CatalogStatus::Open)), &collapsed);
        let rows_open = panel_rows(2, live, Some((&tree, CatalogStatus::Open)), &open);
        // rows_open: [conn 0, audit, public, orders, users, conn 1]

        assert_eq!(
            navigate(&rows_open, Some(1), NavKey::Down, &open, live),
            Nav::Select(2)
        );
        assert_eq!(
            navigate(&rows_open, Some(2), NavKey::Up, &open, live),
            Nav::Select(1)
        );
        assert_eq!(
            navigate(&rows_open, None, NavKey::Down, &open, live),
            Nav::Select(0)
        );
        assert_eq!(
            navigate(&rows_open, Some(3), NavKey::Home, &open, live),
            Nav::Select(0)
        );
        assert_eq!(
            navigate(&rows_open, Some(0), NavKey::End, &open, live),
            Nav::Select(5)
        );
        assert_eq!(
            navigate(&rows_collapsed, Some(2), NavKey::Right, &collapsed, live),
            Nav::Expand(TreeKey::Node(public))
        );
        assert_eq!(
            navigate(&rows_open, Some(2), NavKey::Right, &open, live),
            Nav::Select(3)
        );
        assert_eq!(
            navigate(&rows_open, Some(2), NavKey::Left, &open, live),
            Nav::Collapse(TreeKey::Node(public))
        );
        assert_eq!(
            navigate(&rows_open, Some(4), NavKey::Left, &open, live),
            Nav::Select(2)
        );
        assert_eq!(
            navigate(&rows_open, Some(1), NavKey::Left, &open, live),
            Nav::Select(0)
        );
        assert_eq!(
            navigate(&rows_open, Some(0), NavKey::Left, &open, live),
            Nav::Collapse(TreeKey::Live)
        );
        assert_eq!(
            navigate(&rows_open, Some(5), NavKey::Right, &open, live),
            Nav::Stay
        );
        assert_eq!(rows_open[1], node(audit, 1));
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

    #[test]
    fn changed_span_keeps_common_ends() {
        let a = PanelRow::Connection { index: 0 };
        let b = PanelRow::Connection { index: 1 };
        let c = PanelRow::Connection { index: 2 };
        let x = PanelRow::TreeStatus;

        assert_eq!(changed_span(&[a, b, c], &[a, x, x, b, c]), (1..1, 2));
        assert_eq!(changed_span(&[a, x, x, b, c], &[a, b, c]), (1..3, 0));
        assert_eq!(changed_span(&[a, b], &[a, b]), (2..2, 0));
        assert_eq!(changed_span(&[], &[a, b]), (0..0, 2));
        assert_eq!(changed_span(&[a, a], &[a]), (1..2, 0));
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
                10,
                Some(LiveRow::Saved(0)),
                Some((&tree, CatalogStatus::Open)),
                &expanded,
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
