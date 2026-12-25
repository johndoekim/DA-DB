//! 결과 표 전체의 메모리 상한(22-10, #62). 모든 결과 패널이 받은 묶음의 대략 크기를 한곳에서 센다.
//!
//! 결과 패널은 묶음을 받을 때 그 크기([`dadb_core::ResultChunk::approx_bytes`])를 더하고, 결과를 비우거나 버릴
//! 때 뺀다([`BudgetShare`]). 다음 묶음을 요청하기 전에 한도를 넘었으면 요청하지 않는다. 탭과 연결이 늘어도
//! 앱 전체가 쓰는 결과 메모리를 지킨다. 값의 크기는 어림이다(문자열 길이, 값 자리). 앞 문장 탭(첫 묶음 하나씩, 결과
//! 패널마다 많아야 `EARLIER_TABS`개)은 세지 않는다.
//!
//! 고정 탭(#82)은 고정할 때 결과 크기를 더하고 풀 때 뺀다([`PinnedShare`]). 고정 탭 합계는 따로
//! [`PINNED_BUDGET_BYTES`]까지라, 고정 탭이 많아도 새 결과는 나머지 한도를 쓴다.

use std::cell::Cell;
use std::rc::Rc;

use dadb_core::Text;
use gpui_kit::{App, Global};

/// 결과 표 전체가 쓸 수 있는 메모리(대략). 넘으면 다음 묶음을 받지 않는다.
pub const RESULT_BUDGET_BYTES: usize = 1 << 30;

/// 고정 탭(#82) 합계 상한(대략). 넘는 고정은 하지 않는다.
pub const PINNED_BUDGET_BYTES: usize = 256 << 20;

/// 한도에 닿아 다음 묶음을 받지 않았을 때 상태 줄에 붙는 문구.
pub const BUDGET_HELD_TEXT: Text = Text::new(
    "결과 메모리 한도(1 GiB)가 차서 더 받지 않습니다. 다른 탭을 닫으면 이어 받습니다",
    "The memory limit for results (1 GiB) was reached, so no more rows are fetched. Close other \
     tabs to continue",
);

/// 결과 표 전체가 받은 묶음의 크기와 한도. 앱에 하나다(GPUI 전역).
#[derive(Debug)]
pub struct ResultBudget {
    used: Cell<usize>,
    limit: Cell<usize>,
    /// `used` 가운데 고정 탭 몫.
    pinned: Cell<usize>,
    pinned_limit: Cell<usize>,
}

impl ResultBudget {
    pub fn new(limit: usize) -> Self {
        Self {
            used: Cell::new(0),
            limit: Cell::new(limit),
            pinned: Cell::new(0),
            pinned_limit: Cell::new(PINNED_BUDGET_BYTES),
        }
    }

    /// 결과 `bytes`를 고정 탭으로 센다. 고정 탭 합계가 상한을 넘으면 세지 않고 `None`.
    pub fn pin(self: &Rc<Self>, bytes: usize) -> Option<PinnedShare> {
        let pinned = self.pinned.get().saturating_add(bytes);
        if pinned > self.pinned_limit.get() {
            return None;
        }
        self.pinned.set(pinned);
        self.add(bytes);
        Some(PinnedShare {
            budget: Rc::clone(self),
            bytes,
        })
    }

    /// 앱의 셈. 처음 부르면 [`RESULT_BUDGET_BYTES`] 한도로 만든다.
    pub fn global(cx: &mut App) -> Rc<Self> {
        Rc::clone(&cx.default_global::<GlobalBudget>().0)
    }

    /// 한도에 닿았다. 다음 묶음을 요청하지 않는다.
    pub fn exhausted(&self) -> bool {
        self.used.get() >= self.limit.get()
    }

    /// 지금 센 크기.
    #[cfg(test)]
    pub fn used(&self) -> usize {
        self.used.get()
    }

    /// 한도를 바꾼다. 화면 테스트가 작은 한도로 본다.
    #[cfg(test)]
    pub fn set_limit(&self, limit: usize) {
        self.limit.set(limit);
    }

    /// 고정 탭 합계 상한을 바꾼다. 화면 테스트가 작은 상한으로 본다.
    #[cfg(test)]
    pub fn set_pinned_limit(&self, limit: usize) {
        self.pinned_limit.set(limit);
    }

    fn add(&self, bytes: usize) {
        self.used.set(self.used.get().saturating_add(bytes));
    }

    fn release(&self, bytes: usize) {
        self.used.set(self.used.get().saturating_sub(bytes));
    }
}

/// 앱 전역의 셈.
struct GlobalBudget(Rc<ResultBudget>);

impl Default for GlobalBudget {
    fn default() -> Self {
        Self(Rc::new(ResultBudget::new(RESULT_BUDGET_BYTES)))
    }
}

impl Global for GlobalBudget {}

/// 결과 하나가 셈에 더한 몫. 결과를 비우면 [`Self::clear`], 결과를 버리면(탭을 닫음) 함께 버려 셈에서 뺀다.
#[derive(Debug)]
pub struct BudgetShare {
    budget: Rc<ResultBudget>,
    held: usize,
}

impl BudgetShare {
    pub fn new(budget: Rc<ResultBudget>) -> Self {
        Self { budget, held: 0 }
    }

    /// 받은 묶음의 크기를 더한다.
    pub fn add(&mut self, bytes: usize) {
        self.held = self.held.saturating_add(bytes);
        self.budget.add(bytes);
    }

    /// 결과를 비웠다. 더한 몫을 모두 뺀다.
    pub fn clear(&mut self) {
        self.budget.release(std::mem::take(&mut self.held));
    }

    /// 한도에 닿았다.
    pub fn exhausted(&self) -> bool {
        self.budget.exhausted()
    }
}

impl Drop for BudgetShare {
    fn drop(&mut self) {
        self.clear();
    }
}

/// 고정 탭 하나가 셈에 더한 몫(#82). 고정을 풀거나 결과 패널이 없어지면 함께 버려 셈에서 뺀다.
#[derive(Debug)]
pub struct PinnedShare {
    budget: Rc<ResultBudget>,
    bytes: usize,
}

impl Drop for PinnedShare {
    fn drop(&mut self) {
        let budget = &self.budget;
        budget
            .pinned
            .set(budget.pinned.get().saturating_sub(self.bytes));
        budget.release(self.bytes);
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::{BudgetShare, ResultBudget};

    #[test]
    fn shares_add_up_and_release_on_clear_and_drop() {
        let budget = Rc::new(ResultBudget::new(100));
        let mut first = BudgetShare::new(Rc::clone(&budget));
        let mut second = BudgetShare::new(Rc::clone(&budget));

        first.add(60);
        assert!(!budget.exhausted());
        second.add(40);
        assert!(budget.exhausted());
        assert!(first.exhausted());

        first.clear();
        assert_eq!(budget.used(), 40);
        assert!(!budget.exhausted());

        drop(second);
        assert_eq!(budget.used(), 0);
        // 비운 몫은 다시 빼지 않는다.
        first.clear();
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn pins_count_in_budget_up_to_pinned_limit() {
        let budget = Rc::new(ResultBudget::new(1000));
        budget.set_pinned_limit(100);

        let first = budget.pin(60).expect("상한 안");
        assert_eq!(budget.used(), 60);
        assert!(budget.pin(41).is_none(), "합계가 상한을 넘는다");
        assert_eq!(budget.used(), 60);
        let second = budget.pin(40).expect("상한까지는 된다");
        assert_eq!(budget.used(), 100);

        drop(first);
        assert_eq!(budget.used(), 40);
        assert!(budget.pin(60).is_some(), "푼 만큼 다시 고정할 수 있다");
        drop(second);
        assert_eq!(budget.used(), 0);
    }
}
