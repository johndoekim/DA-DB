//! 상자의 자리 정하기.
//!
//! 외래 키로 이어진 덩어리마다 층을 나눈다. 가리켜지는 테이블이 왼쪽, 가리키는 테이블이 오른쪽이다. 층 안의 순서는 이웃의 평균
//! 높이로 몇 번 고쳐 선이 덜 엇갈리게 한다. 층이 너무 길면 옆으로 나눈다. 덩어리는 큰 것부터 줄지어 놓고, 이어지지 않은
//! 테이블은 그 아래에 모은다.
//!
//! 테이블이 수천 개일 수 있어 되부르기(재귀)를 쓰지 않는다.

use super::{DiagramLink, DiagramTable, count};

/// 층 사이의 틈. 선이 꺾이는 자리다.
pub(super) const LAYER_GAP: f32 = 88.;
/// 위아래 상자 사이의 틈.
const TABLE_GAP: f32 = 28.;
/// 덩어리 사이의 틈.
const BLOCK_GAP: f32 = 72.;
/// 그림의 너비를 높이의 몇 배로 하려는지.
const ASPECT: f32 = 1.6;
/// 층 안의 순서를 고치는 횟수.
const SWEEPS: usize = 6;

/// 왼쪽 위에서 자리를 정한 덩어리. 안의 상자는 이미 그 자리에 있다.
struct Block {
    members: Vec<usize>,
    width: f32,
    height: f32,
}

/// 상자의 자리를 정한다. 같은 단의 상자는 너비를 가장 넓은 것에 맞춘다. 그래야 선이 꺾이는 자리가 상자에 가리지 않는다.
pub(super) fn place(tables: &mut [DiagramTable], links: &[DiagramLink]) {
    let graph = Graph::new(tables.len(), links);
    let mut blocks = Vec::new();
    let mut alone = Vec::new();
    for members in graph.components() {
        match members[..] {
            [only] => alone.push(only),
            _ => blocks.push(arrange(members, &graph, tables)),
        }
    }
    // 높이가 비슷한 덩어리끼리 한 줄에 놓이게 한다. 같으면 앞의 것부터다.
    blocks.sort_by(|a, b| b.height.total_cmp(&a.height));

    let area: f32 = blocks
        .iter()
        .map(|block| (block.width + BLOCK_GAP) * (block.height + BLOCK_GAP))
        .chain(alone.iter().map(|&index| {
            let rect = tables[index].rect;
            (rect.width + TABLE_GAP) * (rect.height + TABLE_GAP)
        }))
        .sum();
    let width = blocks
        .iter()
        .map(|block| block.width)
        .fold((area * ASPECT).sqrt(), f32::max);

    let (mut left, mut top, mut line) = (0., 0., 0_f32);
    for block in blocks {
        if left > 0. && left + block.width > width {
            top += line + BLOCK_GAP;
            (left, line) = (0., 0.);
        }
        for index in block.members {
            tables[index].rect.x += left;
            tables[index].rect.y += top;
        }
        left += block.width + BLOCK_GAP;
        line = line.max(block.height);
    }
    if line > 0. {
        top += line + BLOCK_GAP;
    }
    gather(&alone, tables, width, top);
}

/// 이어지지 않은 테이블을 `top` 아래에 모은다. 같은 너비의 단을 놓고 가장 짧은 단에 차례로 붙인다.
fn gather(alone: &[usize], tables: &mut [DiagramTable], width: f32, top: f32) {
    let widest = alone
        .iter()
        .map(|&index| tables[index].rect.width)
        .fold(0., f32::max);
    let step = widest + TABLE_GAP;
    let mut bottoms = vec![top];
    let mut right = step + widest;
    while right <= width && bottoms.len() < alone.len() {
        bottoms.push(top);
        right += step;
    }
    for &index in alone {
        let Some((column, bottom)) = bottoms
            .iter_mut()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
        else {
            return;
        };
        let rect = &mut tables[index].rect;
        (rect.x, rect.y) = (step * count(column), *bottom);
        *bottom += rect.height + TABLE_GAP;
    }
}

/// 테이블 사이의 연결. 자기 자신을 가리키는 것과 겹친 것은 뺐다.
struct Graph {
    /// 가리키는 테이블.
    targets: Vec<Vec<usize>>,
    /// 나를 가리키는 테이블.
    sources: Vec<Vec<usize>>,
}

impl Graph {
    fn new(size: usize, links: &[DiagramLink]) -> Self {
        let mut graph = Self {
            targets: vec![Vec::new(); size],
            sources: vec![Vec::new(); size],
        };
        for link in links.iter().filter(|link| link.from != link.to) {
            graph.targets[link.from].push(link.to);
            graph.sources[link.to].push(link.from);
        }
        for list in graph.targets.iter_mut().chain(&mut graph.sources) {
            list.sort_unstable();
            list.dedup();
        }
        graph
    }

    /// 이어진 덩어리마다 그 테이블. 번호순이다.
    fn components(&self) -> Vec<Vec<usize>> {
        let mut seen = vec![false; self.targets.len()];
        let mut found = Vec::new();
        for start in 0..self.targets.len() {
            if seen[start] {
                continue;
            }
            seen[start] = true;
            let mut members = vec![start];
            let mut next = 0;
            while let Some(&index) = members.get(next) {
                next += 1;
                for &near in self.targets[index].iter().chain(&self.sources[index]) {
                    if !seen[near] {
                        seen[near] = true;
                        members.push(near);
                    }
                }
            }
            members.sort_unstable();
            found.push(members);
        }
        found
    }

    /// `members`를 가리켜지는 것이 앞에 오게 늘어놓은 것과, 순환을 끊고 남은 `targets`. 순환에서는 나중에 만난 연결을 버린다.
    fn ordered(&self, members: &[usize]) -> (Vec<usize>, Vec<Vec<usize>>) {
        #[derive(Clone, Copy, PartialEq)]
        enum Visit {
            New,
            Open,
            Done,
        }
        let mut visits = vec![Visit::New; self.targets.len()];
        let mut kept = vec![Vec::new(); self.targets.len()];
        let mut order = Vec::with_capacity(members.len());
        for &start in members {
            if visits[start] != Visit::New {
                continue;
            }
            visits[start] = Visit::Open;
            // 테이블과, 그 `targets`에서 다음에 볼 차례.
            let mut path = vec![(start, 0)];
            while let Some((index, next)) = path.last_mut() {
                let index = *index;
                let Some(&target) = self.targets[index].get(*next) else {
                    visits[index] = Visit::Done;
                    order.push(index);
                    path.pop();
                    continue;
                };
                *next += 1;
                match visits[target] {
                    Visit::New => {
                        kept[index].push(target);
                        visits[target] = Visit::Open;
                        path.push((target, 0));
                    }
                    Visit::Done => kept[index].push(target),
                    Visit::Open => {}
                }
            }
        }
        (order, kept)
    }

    /// `members`의 층. 0이 가장 왼쪽이다.
    fn layers(&self, members: &[usize]) -> Vec<Vec<usize>> {
        let (order, targets) = self.ordered(members);
        let mut rank = vec![0_usize; self.targets.len()];
        for &index in &order {
            rank[index] = targets[index]
                .iter()
                .map(|&target| rank[target] + 1)
                .max()
                .unwrap_or(0);
        }
        // 가리키는 테이블이 모두 멀면 그 바로 앞으로 당긴다. 선이 짧아진다.
        let mut nearest = vec![usize::MAX; self.targets.len()];
        for &index in order.iter().rev() {
            if nearest[index] != usize::MAX {
                rank[index] = rank[index].max(nearest[index] - 1);
            }
            for &target in &targets[index] {
                nearest[target] = nearest[target].min(rank[index]);
            }
        }
        let last = members.iter().map(|&index| rank[index]).max().unwrap_or(0);
        let mut layers = vec![Vec::new(); last + 1];
        for &index in members {
            layers[rank[index]].push(index);
        }
        layers.retain(|layer| !layer.is_empty());
        layers
    }

    /// 층 안의 순서를 고친다. 이웃이 있는 높이(0~1)의 평균으로 늘어놓기를 왼쪽에서 오른쪽, 오른쪽에서 왼쪽으로 되풀이한다.
    fn untangle(&self, layers: &mut [Vec<usize>]) {
        let mut height = vec![0.5_f32; self.targets.len()];
        let settle = |layer: &[usize], height: &mut [f32]| {
            for (at, &index) in layer.iter().enumerate() {
                height[index] = (count(at) + 0.5) / count(layer.len());
            }
        };
        for layer in layers.iter() {
            settle(layer, &mut height);
        }
        for sweep in 0..SWEEPS {
            let rightward = sweep % 2 == 0;
            let near = if rightward {
                &self.targets
            } else {
                &self.sources
            };
            let mut reorder = |layer: &mut Vec<usize>| {
                let mut wanted: Vec<(f32, usize)> = layer
                    .iter()
                    .map(|&index| {
                        let around = &near[index];
                        let middle = if around.is_empty() {
                            height[index]
                        } else {
                            around.iter().map(|&near| height[near]).sum::<f32>()
                                / count(around.len())
                        };
                        (middle, index)
                    })
                    .collect();
                wanted.sort_by(|(a, _), (b, _)| a.total_cmp(b));
                layer.clear();
                layer.extend(wanted.into_iter().map(|(_, index)| index));
                settle(layer, &mut height);
            };
            if rightward {
                layers.iter_mut().for_each(&mut reorder);
            } else {
                layers.iter_mut().rev().for_each(&mut reorder);
            }
        }
    }
}

/// 이어진 덩어리 하나를 놓는다.
fn arrange(members: Vec<usize>, graph: &Graph, tables: &mut [DiagramTable]) -> Block {
    let mut layers = graph.layers(&members);
    graph.untangle(&mut layers);

    // 한 단의 높이. 테이블 하나에 수백 개가 붙은 구조에서 한 층이 끝없이 길어지지 않게 한다.
    let area: f32 = members
        .iter()
        .map(|&index| {
            let rect = tables[index].rect;
            (rect.width + LAYER_GAP) * (rect.height + TABLE_GAP)
        })
        .sum();
    let tallest = members
        .iter()
        .map(|&index| tables[index].rect.height)
        .fold(0., f32::max);
    let limit = (area / ASPECT).sqrt().max(tallest);

    // 단마다 그 테이블과 너비, 높이.
    let mut columns: Vec<(Vec<usize>, f32, f32)> = Vec::new();
    for layer in &layers {
        let mut column: (Vec<usize>, f32, f32) = (Vec::new(), 0., 0.);
        for &index in layer {
            let rect = tables[index].rect;
            if !column.0.is_empty() && column.2 + TABLE_GAP + rect.height > limit {
                columns.push(std::mem::take(&mut column));
            }
            if !column.0.is_empty() {
                column.2 += TABLE_GAP;
            }
            column.0.push(index);
            column.1 = column.1.max(rect.width);
            column.2 += rect.height;
        }
        columns.push(column);
    }

    let height = columns
        .iter()
        .map(|(_, _, height)| *height)
        .fold(0., f32::max);
    let mut left = 0.;
    for (column, width, tall) in &columns {
        let mut top = ((height - tall) / 2.).round();
        for &index in column {
            let rect = &mut tables[index].rect;
            (rect.x, rect.y, rect.width) = (left, top, *width);
            top += rect.height + TABLE_GAP;
        }
        left += width + LAYER_GAP;
    }
    Block {
        members,
        width: left - LAYER_GAP,
        height,
    }
}
