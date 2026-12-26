//! 결과 열의 순서와 숨긴 열(#166). 표가 그리는 열의 목록을 여기서 만든다. 복사, 내보내기, 레코드 보기도 이 목록을 따른다.

/// 결과 열의 순서와 숨긴 열. 열은 결과 열 번호로 가리킨다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnLayout {
    /// 모든 열의 순서. 숨긴 열도 자리를 지켜, 다시 보이면 그 자리로 온다.
    all: Vec<usize>,
    /// 보이는 열의 순서. 셀마다 읽으므로 따로 들고 있다.
    shown: Vec<usize>,
}

impl ColumnLayout {
    /// 결과 순서대로 모두 보인다.
    pub fn new(count: usize) -> Self {
        let all: Vec<usize> = (0..count).collect();
        Self {
            shown: all.clone(),
            all,
        }
    }

    /// 보이는 열(보이는 순서).
    pub fn shown(&self) -> &[usize] {
        &self.shown
    }

    /// 보이는 `ix`번째 열.
    pub fn at(&self, ix: usize) -> Option<usize> {
        self.shown.get(ix).copied()
    }

    /// `col`열이 보이는 자리. 숨겼으면 `None`.
    pub fn position(&self, col: usize) -> Option<usize> {
        self.shown.iter().position(|&shown| shown == col)
    }

    /// 숨긴 열(다시 보일 순서).
    pub fn hidden(&self) -> impl Iterator<Item = usize> + '_ {
        self.all
            .iter()
            .copied()
            .filter(|col| !self.shown.contains(col))
    }

    pub fn hidden_count(&self) -> usize {
        self.all.len() - self.shown.len()
    }

    /// 보이는 `from`번째 열을 `to`번째로 옮긴다. 자리가 없으면 그대로 두고 `false`.
    pub fn move_shown(&mut self, from: usize, to: usize) -> bool {
        let (Some(col), Some(target)) = (self.at(from), self.at(to)) else {
            return false;
        };
        if from == to {
            return true;
        }
        self.all.retain(|&other| other != col);
        // 옮긴 방향의 이웃 바로 옆에 둔다. 그 사이에 숨긴 열이 있어도 보이는 순서가 맞다.
        if let Some(at) = self.all.iter().position(|&other| other == target) {
            self.all.insert(if from < to { at + 1 } else { at }, col);
        }
        self.shown.remove(from);
        self.shown.insert(to, col);
        true
    }

    /// `cols`를 숨기고 숨긴 열 수를 돌려준다. 보이는 열이 모두 들었으면 맨 앞의 열은 남긴다.
    pub fn hide(&mut self, cols: &[usize]) -> usize {
        let before = self.shown.len();
        let first = self.at(0);
        self.shown.retain(|col| !cols.contains(col));
        if self.shown.is_empty() {
            self.shown.extend(first);
        }
        before - self.shown.len()
    }

    /// 숨긴 `col`열을 원래 자리에 다시 보인다. 숨긴 열이 아니면 `false`.
    pub fn show(&mut self, col: usize) -> bool {
        if self.shown.contains(&col) || !self.all.contains(&col) {
            return false;
        }
        let shown = std::mem::take(&mut self.shown);
        self.shown = self
            .all
            .iter()
            .copied()
            .filter(|&other| other == col || shown.contains(&other))
            .collect();
        true
    }

    /// 숨긴 열을 모두 다시 보인다.
    pub fn show_all(&mut self) {
        self.shown.clone_from(&self.all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(layout: &ColumnLayout) -> Vec<usize> {
        layout.hidden().collect()
    }

    #[test]
    fn hidden_columns_come_back_to_their_place() {
        let mut layout = ColumnLayout::new(5);
        assert_eq!(layout.hide(&[1, 2]), 2);
        assert_eq!(layout.shown(), [0, 3, 4]);
        assert_eq!(hidden(&layout), [1, 2]);
        assert!(layout.show(2));
        assert_eq!(layout.shown(), [0, 2, 3, 4]);
        layout.show_all();
        assert_eq!(layout, ColumnLayout::new(5));
    }

    #[test]
    fn moved_columns_keep_their_order_when_the_rest_come_back() {
        let mut layout = ColumnLayout::new(5);
        layout.hide(&[1, 2]);
        assert!(layout.move_shown(0, 1));
        assert_eq!(layout.shown(), [3, 0, 4]);
        layout.show_all();
        assert_eq!(layout.shown(), [1, 2, 3, 0, 4]);

        let mut layout = ColumnLayout::new(5);
        layout.hide(&[1, 2]);
        assert!(layout.move_shown(2, 0));
        assert_eq!(layout.shown(), [4, 0, 3]);
        layout.show_all();
        assert_eq!(layout.shown(), [4, 0, 1, 2, 3]);
    }

    /// 옮기고 숨기고 보이기를 섞어도 보이는 순서는 전체 순서를 따른다.
    #[test]
    fn shown_columns_follow_the_whole_order() {
        for from in 0..4 {
            for to in 0..4 {
                for start in 0..4 {
                    let mut layout = ColumnLayout::new(6);
                    layout.hide(&[start, start + 1]);
                    assert!(layout.move_shown(from, to));
                    let before = layout.shown().to_vec();
                    layout.show_all();
                    let after: Vec<usize> = layout
                        .shown()
                        .iter()
                        .copied()
                        .filter(|col| before.contains(col))
                        .collect();
                    assert_eq!(after, before, "{from} → {to}, 숨긴 자리 {start}");
                    assert_eq!(layout.shown().len(), 6);
                }
            }
        }
    }

    #[test]
    fn one_column_always_stays() {
        let mut layout = ColumnLayout::new(3);
        assert_eq!(layout.hide(&[0, 1, 2]), 2);
        assert_eq!(layout.shown(), [0]);
        assert_eq!(layout.hide(&[0]), 0);
        assert_eq!(layout.hidden_count(), 2);
    }

    #[test]
    fn unknown_columns_change_nothing() {
        let mut layout = ColumnLayout::new(2);
        assert!(!layout.show(0));
        assert!(!layout.show(7));
        assert!(!layout.move_shown(0, 2));
        assert_eq!(layout.hide(&[7]), 0);
        assert_eq!(layout, ColumnLayout::new(2));
        assert_eq!(ColumnLayout::default().hide(&[0]), 0);
    }
}
