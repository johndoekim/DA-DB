//! 결과 표의 보이는 행 → 받은 행. 정렬과 거르기는 값을 옮기지 않고 이 번호 배열만 바꾼다.
//!
//! 결과 표, 복사, CSV 쓰기가 같은 갈래로 보이는 행을 찾는다.

use std::sync::Arc;

/// 보이는 행 → 받은 행 번호. 배열은 `Arc`라 복사(열 복사·CSV 작업에 넘기기)가 싸다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RowView {
    /// 받은 순서 그대로. 받은 행이 모두 보인다.
    #[default]
    Received,
    /// 정렬했다. 순서를 만든 뒤에 붙은 행(다시 정렬하는 중)은 맨 뒤에 받은 순서로 보인다.
    Sorted(Arc<[u32]>),
    /// 걸렀다(정렬했을 수도 있다). 이 행만 이 순서로 보인다. 만든 뒤에 붙은 행은 다시 거를 때까지 보이지
    /// 않는다.
    Filtered(Arc<[u32]>),
}

impl RowView {
    /// 보이는 행 수. `received`는 받은 행 수다.
    pub fn len(&self, received: usize) -> usize {
        match self {
            Self::Received | Self::Sorted(_) => received,
            Self::Filtered(order) => order.len(),
        }
    }

    /// 보이는 `shown`행의 받은 행 번호. 보이는 행 수 밖이면 `None`. `received`는 받은 행 수다.
    pub fn received(&self, shown: usize, received: usize) -> Option<usize> {
        match self {
            Self::Received => (shown < received).then_some(shown),
            Self::Sorted(order) => match order.get(shown) {
                Some(&row) => Some(row as usize),
                // 순서를 만든 뒤에 붙은 행은 받은 번호 그대로 뒤에 있다.
                None => (shown < received).then_some(shown),
            },
            Self::Filtered(order) => order.get(shown).map(|&row| row as usize),
        }
    }

    /// 걸렀는지.
    pub fn is_filtered(&self) -> bool {
        matches!(self, Self::Filtered(_))
    }

    /// 받은 행에서 `removed`(오름차순 받은 행 번호)를 뺀 뒤의 보기(#71 저장한 삭제). 정렬·거르기를 다시 하지 않는다.
    /// 남은 행의 차례는 그대로이고, 뒤 번호는 뺀 만큼 당긴다.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "저장한 뒤 반영(#71 4단계)에서 쓴다")
    )]
    pub fn without_rows(&self, removed: &[usize]) -> Self {
        let keep = |order: &[u32]| -> Arc<[u32]> {
            order
                .iter()
                .filter_map(|&row| {
                    let row_ix = row as usize;
                    if removed.binary_search(&row_ix).is_ok() {
                        return None;
                    }
                    let before = u32::try_from(removed.partition_point(|&gone| gone < row_ix))
                        .expect("지운 행 수는 받은 행 번호(u32)보다 작다");
                    Some(row - before)
                })
                .collect()
        };
        match self {
            Self::Received => Self::Received,
            Self::Sorted(order) => Self::Sorted(keep(order)),
            Self::Filtered(order) => Self::Filtered(keep(order)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RowView;

    #[test]
    fn row_view_without_removed_rows() {
        assert_eq!(RowView::Received.without_rows(&[1]), RowView::Received);
        let sorted = RowView::Sorted([4, 0, 3, 1, 2].into());
        assert_eq!(
            sorted.without_rows(&[1, 3]),
            RowView::Sorted([2, 0, 1].into())
        );
        let filtered = RowView::Filtered([5, 2, 0].into());
        assert_eq!(
            filtered.without_rows(&[0, 3]),
            RowView::Filtered([3, 1].into())
        );
        assert_eq!(filtered.without_rows(&[]), filtered);
    }

    #[test]
    fn received_shows_every_row() {
        let view = RowView::Received;
        assert_eq!(view.len(3), 3);
        assert_eq!(view.received(2, 3), Some(2));
        assert_eq!(view.received(3, 3), None);
    }

    #[test]
    fn sorted_shows_later_rows_after_the_order() {
        let view = RowView::Sorted(vec![2, 0, 1].into());
        assert_eq!(view.len(5), 5);
        assert_eq!(view.received(0, 5), Some(2));
        assert_eq!(view.received(3, 5), Some(3));
        assert_eq!(view.received(5, 5), None);
    }

    #[test]
    fn filtered_shows_only_its_rows() {
        let view = RowView::Filtered(vec![4, 1].into());
        assert_eq!(view.len(10), 2);
        assert_eq!(view.received(0, 10), Some(4));
        assert_eq!(view.received(1, 10), Some(1));
        assert_eq!(view.received(2, 10), None);
        assert!(view.is_filtered());
    }
}
