//! 외래 키의 선. 상자의 옆면에서 나와 세로 길을 지나 다른 상자의 옆면으로 들어간다.

use super::{DiagramLink, DiagramPoint, DiagramTable, count};

/// 세로 길의 수. 상자 옆에서 이만큼 갈라 놓는다.
pub(super) const LANES: usize = 6;
/// 상자의 옆면에서 첫 길까지, 길과 길 사이.
const FIRST_LANE: f32 = 20.;
const LANE_GAP: f32 = 9.;
/// 옆에서 옆으로 바로 이으려면 상자 사이가 이만큼은 떨어져야 한다.
const SIDE_ROOM: f32 = 24.;
/// 자기 자신의 같은 줄을 가리킬 때 두 끝을 벌리는 거리.
const LOOP_SPREAD: f32 = 5.;

/// 직각으로 꺾은 선. 첫 점이 외래 키를 가진 쪽이고 마지막 점이 가리키는 쪽이다.
///
/// 첫째와 셋째 토막은 가로, 가운데 토막은 세로다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkPath {
    /// 지나는 점.
    pub points: [DiagramPoint; 4],
}

pub(super) fn path(link: &DiagramLink, from: &DiagramTable, to: &DiagramTable) -> LinkPath {
    let (mut start, mut end) = (from.row_middle(link.from_row), to.row_middle(link.to_row));
    let lane = FIRST_LANE + LANE_GAP * count(link.lane.into());
    let (from, to) = (&from.rect, &to.rect);
    let (left, middle, right) = if to.right() + SIDE_ROOM <= from.x {
        // 가리키는 상자의 오른쪽에서 갈라진다. 사이가 좁으면 가운데로 당긴다.
        let room = from.x - to.right();
        (from.x, to.right() + lane.min(room / 2.), to.right())
    } else if from.right() + SIDE_ROOM <= to.x {
        let room = to.x - from.right();
        (from.right(), to.x - lane.min(room / 2.), to.x)
    } else {
        // 위아래로 놓였거나 겹쳤다. 두 상자의 오른쪽으로 돌아간다.
        let out = from.right().max(to.right()) + lane;
        (from.right(), out, to.right())
    };
    if link.from == link.to && (start - end).abs() < LOOP_SPREAD {
        start += LOOP_SPREAD;
        end -= LOOP_SPREAD;
    }
    LinkPath {
        points: [
            DiagramPoint { x: left, y: start },
            DiagramPoint {
                x: middle,
                y: start,
            },
            DiagramPoint { x: middle, y: end },
            DiagramPoint { x: right, y: end },
        ],
    }
}
